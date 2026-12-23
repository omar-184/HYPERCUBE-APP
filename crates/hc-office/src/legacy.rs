//! Old binary Word files (.doc, from Word 97 to 2003), read only. They are
//! compound files: a little file system of streams. The document's text is
//! read paragraph by paragraph (tables as rows of cells), from the piece
//! table; styles and pictures are not, which [`crate::word`] does.
//!
//! Old Excel and PowerPoint files are read by [`crate::book`] and
//! [`crate::deck`]. Nothing is ever written in these formats; the app saves
//! a new file instead.

use std::io::{Cursor, Read};

use hc_core::flow::{Block, Span};

use crate::{OfficeError, Result};

fn damaged(what: &str) -> OfficeError {
    OfficeError(format!("damaged or unsupported old Office file: {what}"))
}

/// Reads one stream of a compound file.
fn stream(bytes: &[u8], names: &[&str]) -> Result<Vec<u8>> {
    let mut file = cfb::CompoundFile::open(Cursor::new(bytes))
        .map_err(|_| OfficeError("not an old Office file".into()))?;
    for name in names {
        let path = format!("/{name}");
        if file.is_stream(&path) {
            let mut s = file
                .open_stream(&path)
                .map_err(|e| damaged(&e.to_string()))?;
            let mut out = Vec::new();
            s.read_to_end(&mut out)
                .map_err(|e| damaged(&e.to_string()))?;
            return Ok(out);
        }
    }
    Err(damaged(&format!("no {} stream", names[0])))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Windows-1252 bytes 0x80 to 0x9F, which differ from Latin-1.
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

fn cp1252(b: u8) -> char {
    if (0x80..0xA0).contains(&b) {
        CP1252[usize::from(b - 0x80)]
    } else {
        char::from(b)
    }
}

fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

// ----------------------------------------------------------------------
// Word

/// The text of an old Word file, in reading order, with Word's own marks:
/// `\r` ends a paragraph, `\x07` a table cell (and row).
fn doc_raw(bytes: &[u8]) -> Result<String> {
    let word = stream(bytes, &["WordDocument"])?;
    if u16_at(&word, 0) != Some(0xA5EC) {
        return Err(damaged("not a Word 97-2003 document"));
    }
    let flags = u16_at(&word, 0x0A).ok_or_else(|| damaged("header"))?;
    if flags & 0x0100 != 0 {
        return Err(OfficeError(
            "this Word file has a password; open it in Word and save it without one".into(),
        ));
    }
    let table = stream(
        bytes,
        if flags & 0x0200 != 0 {
            &["1Table"]
        } else {
            &["0Table"]
        },
    )?;
    // The header: fixed part, then counted lists of shorts, longs and
    // (offset, length) pairs.
    let csw = usize::from(u16_at(&word, 32).ok_or_else(|| damaged("header"))?);
    let lw_at = 34 + csw * 2;
    let cslw = usize::from(u16_at(&word, lw_at).ok_or_else(|| damaged("header"))?);
    let ccp_text = u32_at(&word, lw_at + 2 + 3 * 4).ok_or_else(|| damaged("header"))? as usize;
    let pairs_at = lw_at + 2 + cslw * 4 + 2;
    let fc_clx = u32_at(&word, pairs_at + 33 * 8).ok_or_else(|| damaged("header"))? as usize;
    let lcb_clx = u32_at(&word, pairs_at + 33 * 8 + 4).ok_or_else(|| damaged("header"))? as usize;
    let clx = table
        .get(fc_clx..fc_clx + lcb_clx)
        .ok_or_else(|| damaged("piece table"))?;
    // Skip property runs to reach the piece table.
    let mut at = 0;
    while clx.get(at) == Some(&1) {
        at += 3 + usize::from(u16_at(clx, at + 1).ok_or_else(|| damaged("piece table"))?);
    }
    if clx.get(at) != Some(&2) {
        return Err(damaged("piece table"));
    }
    let lcb = u32_at(clx, at + 1).ok_or_else(|| damaged("piece table"))? as usize;
    let plc = clx
        .get(at + 5..at + 5 + lcb)
        .ok_or_else(|| damaged("piece table"))?;
    let n = lcb.saturating_sub(4) / 12;
    let mut text = String::new();
    let mut taken = 0;
    for i in 0..n {
        let (Some(a), Some(b)) = (u32_at(plc, i * 4), u32_at(plc, i * 4 + 4)) else {
            break;
        };
        let len = (b.saturating_sub(a)) as usize;
        let pcd = (n + 1) * 4 + i * 8;
        let fc = u32_at(plc, pcd + 2).ok_or_else(|| damaged("piece"))?;
        let len = len.min(ccp_text.saturating_sub(taken));
        if fc & 0x4000_0000 != 0 {
            let start = ((fc & !0x4000_0000) / 2) as usize;
            let Some(piece) = word.get(start..start + len) else {
                break;
            };
            text.extend(piece.iter().map(|&b| cp1252(b)));
        } else {
            let start = fc as usize;
            let Some(piece) = word.get(start..start + len * 2) else {
                break;
            };
            text.push_str(&utf16(piece));
        }
        taken += len;
        if taken >= ccp_text {
            break;
        }
    }
    Ok(text)
}

/// Drops field codes (keeping what fields show) and object marks.
fn clean(text: &str) -> String {
    let mut out = String::new();
    // For each open field: whether its code is still being read.
    let mut fields: Vec<bool> = Vec::new();
    for c in text.chars() {
        match c {
            '\u{13}' => fields.push(true),
            '\u{14}' => {
                if let Some(f) = fields.last_mut() {
                    *f = false;
                }
            }
            '\u{15}' => {
                fields.pop();
            }
            _ if fields.iter().any(|&code| code) => {}
            '\u{0b}' => out.push('\n'),
            '\u{0c}' => out.push('\r'),
            '\u{1e}' => out.push('-'),
            '\u{1f}' | '\u{01}' | '\u{08}' | '\u{02}' | '\u{05}' => {}
            c => out.push(c),
        }
    }
    out
}

/// An old Word file's text as blocks: paragraphs and tables.
pub fn doc_blocks(bytes: &[u8]) -> Result<Vec<Block>> {
    let text = clean(&doc_raw(bytes)?);
    let mut blocks = Vec::new();
    let mut rows: Vec<Vec<Vec<Span>>> = Vec::new();
    let mut row: Vec<Vec<Span>> = Vec::new();
    let mut width = 0;
    let flush_table = |rows: &mut Vec<Vec<Vec<Span>>>, blocks: &mut Vec<Block>| {
        if !rows.is_empty() {
            blocks.push(Block::Table {
                rows: std::mem::take(rows),
                header: true,
            });
        }
    };
    // Cells end with \x07; a row ends with one more \x07 of its own.
    let mut cell = String::new();
    let mut last_was_cell = false;
    for c in text.chars() {
        match c {
            '\u{07}' => {
                if last_was_cell && cell.is_empty() && (width == 0 || row.len() >= width) {
                    if width == 0 {
                        width = row.len();
                    }
                    rows.push(std::mem::take(&mut row));
                    last_was_cell = false;
                } else {
                    row.push(vec![Span::plain(cell.trim().replace('\r', " "))]);
                    cell.clear();
                    last_was_cell = true;
                }
            }
            '\r' if !row.is_empty() || last_was_cell => cell.push('\r'),
            '\r' => {
                flush_table(&mut rows, &mut blocks);
                width = 0;
                let para = std::mem::take(&mut cell);
                if !para.trim().is_empty() {
                    blocks.push(Block::Paragraph {
                        depth: 0,
                        quote: false,
                        spans: vec![Span::plain(para.trim_end())],
                    });
                }
                last_was_cell = false;
            }
            c => {
                cell.push(c);
                if !c.is_whitespace() {
                    last_was_cell = false;
                }
            }
        }
    }
    flush_table(&mut rows, &mut blocks);
    if !cell.trim().is_empty() {
        blocks.push(Block::Paragraph {
            depth: 0,
            quote: false,
            spans: vec![Span::plain(cell.trim())],
        });
    }
    Ok(blocks)
}

/// An old Word file as Markdown (paragraphs and tables).
pub fn doc_markdown(bytes: &[u8]) -> Result<String> {
    let blocks = doc_blocks(bytes)?;
    let esc = |t: &str| {
        let mut s = String::new();
        for c in t.chars() {
            if matches!(
                c,
                '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '|' | '#'
            ) {
                s.push('\\');
            }
            s.push(c);
        }
        s
    };
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Paragraph { spans, .. } => {
                out.push(
                    spans
                        .iter()
                        .map(|s| esc(&s.text))
                        .collect::<String>()
                        .replace('\n', "  \n"),
                );
            }
            Block::Table { rows, .. } => {
                let width = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let mut t = String::new();
                for (i, r) in rows.iter().enumerate() {
                    t.push('|');
                    for c in 0..width {
                        let cell = r
                            .get(c)
                            .map(|s| s.iter().map(|x| esc(&x.text)).collect::<String>())
                            .unwrap_or_default();
                        t.push_str(&format!(" {cell} |"));
                    }
                    t.push('\n');
                    if i == 0 {
                        t.push('|');
                        t.push_str(&" --- |".repeat(width));
                        t.push('\n');
                    }
                }
                out.push(t.trim_end().to_string());
            }
            _ => {}
        }
    }
    Ok(out.join("\n\n") + "\n")
}

/// Whether a file is an old Word document, by its name.
pub fn is_doc(name: &str) -> bool {
    name.to_lowercase().ends_with(".doc")
}

#[cfg(test)]
mod tests;
