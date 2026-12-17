//! Old binary Office files (.doc, .xls, .ppt, from Office 97 to 2003),
//! read only. They are compound files: a little file system of streams.
//!
//! - Word: the document's text, paragraph by paragraph (tables as rows of
//!   cells), from the piece table. Styles and pictures are not read.
//! - Excel: every sheet's values (numbers, text, true/false, errors and the
//!   last results of formulas) with their number formats. Formulas
//!   themselves are not read.
//! - PowerPoint: each slide's text, title first.
//!
//! Nothing is ever written in these formats; the app saves a new
//! .docx or .xlsx copy instead (an .xlsx copy keeps the number formats
//! and bold text).

use std::collections::HashMap;
use std::io::{Cursor, Read};

use hc_core::flow::{Block, Span};

use crate::sheet::{Cell, Value, Workbook, format};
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

// ----------------------------------------------------------------------
// Excel

/// Reads BIFF records, joining each record with the CONTINUE records after
/// it. Returns (type, data, where each continuation starts in data).
fn records(stream: &[u8]) -> Vec<(u16, Vec<u8>, Vec<usize>)> {
    let mut out: Vec<(u16, Vec<u8>, Vec<usize>)> = Vec::new();
    let mut at = 0;
    while at + 4 <= stream.len() {
        let kind = u16_at(stream, at).unwrap_or(0);
        let len = usize::from(u16_at(stream, at + 2).unwrap_or(0));
        let data = stream.get(at + 4..at + 4 + len).unwrap_or(&[]);
        if kind == 0x003C
            && let Some(last) = out.last_mut()
        {
            last.2.push(last.1.len());
            last.1.extend_from_slice(data);
        } else {
            out.push((kind, data.to_vec(), Vec::new()));
        }
        at += 4 + len;
    }
    out
}

/// Reads an Excel string (count, flags, characters) at `at`; strings split
/// across CONTINUE records restart with a new flags byte at each break.
fn xl_string(data: &[u8], at: &mut usize, breaks: &[usize], count: usize) -> String {
    let Some(&flags) = data.get(*at) else {
        return String::new();
    };
    *at += 1;
    let mut wide = flags & 1 != 0;
    let rich = if flags & 8 != 0 {
        let r = u16_at(data, *at).unwrap_or(0) as usize;
        *at += 2;
        r
    } else {
        0
    };
    let ext = if flags & 4 != 0 {
        let e = u32_at(data, *at).unwrap_or(0) as usize;
        *at += 4;
        e
    } else {
        0
    };
    let mut s = String::new();
    let mut left = count;
    while left > 0 && *at < data.len() {
        // Characters up to the next break.
        let end = breaks
            .iter()
            .copied()
            .find(|&b| b > *at)
            .unwrap_or(data.len());
        let fit = if wide { (end - *at) / 2 } else { end - *at };
        let take = left.min(fit);
        if wide {
            s.push_str(&utf16(&data[*at..*at + take * 2]));
            *at += take * 2;
        } else {
            s.extend(data[*at..*at + take].iter().map(|&b| char::from(b)));
            *at += take;
        }
        left -= take;
        if left > 0 && breaks.contains(&*at) {
            wide = data.get(*at).is_some_and(|f| f & 1 != 0);
            *at += 1;
        } else if take == 0 {
            break;
        }
    }
    *at += rich * 4 + ext;
    s
}

fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 {
        f64::from((v as i32) >> 2)
    } else {
        f64::from_bits(u64::from(v & 0xFFFF_FFFC) << 32)
    };
    if v & 1 != 0 { n / 100.0 } else { n }
}

/// An old Excel workbook's values and number formats. Formulas show their
/// last results; the formulas themselves are not read.
pub fn xls_workbook(bytes: &[u8]) -> Result<Workbook> {
    let book = stream(bytes, &["Workbook", "Book"])?;
    let recs = records(&book);
    if recs.first().map(|r| r.0) != Some(0x0809) || u16_at(&recs[0].1, 0) != Some(0x0600) {
        return Err(OfficeError(
            "only Excel 97-2003 files are read (this one is older)".into(),
        ));
    }
    let mut wb = Workbook::new("Sheet1");
    wb.sheets.clear();
    let mut sst: Vec<String> = Vec::new();
    let mut formats: HashMap<u16, String> = HashMap::new();
    let mut xf_formats: Vec<u16> = Vec::new();
    let mut xf_fonts: Vec<u16> = Vec::new();
    let mut bold_fonts: Vec<bool> = Vec::new();
    let mut sheet_names: Vec<(String, bool)> = Vec::new();
    // Which sheet the records belong to: None in the workbook globals.
    let mut current: Option<usize> = None;
    let mut seen_globals = false;
    let mut pending_string: Option<(u32, u32, u32)> = None;
    let mut sheet_no = 0;
    for (kind, data, breaks) in &recs {
        match *kind {
            0x0809 => {
                if seen_globals {
                    let dt = u16_at(data, 2).unwrap_or(0);
                    current = if dt == 0x0010 {
                        let (name, hidden) = sheet_names
                            .get(sheet_no)
                            .cloned()
                            .unwrap_or_else(|| (format!("Sheet{}", sheet_no + 1), false));
                        sheet_no += 1;
                        let i = wb.add_sheet(&name);
                        wb.sheets[i].hidden = hidden;
                        Some(i)
                    } else {
                        sheet_no += 1;
                        None
                    };
                }
                seen_globals = true;
            }
            0x000A => current = None,
            0x0022 => wb.date1904 = u16_at(data, 0) == Some(1),
            0x0085 => {
                let hidden = data.get(4).is_some_and(|v| *v != 0);
                let cch = usize::from(*data.get(6).unwrap_or(&0));
                let mut at = 7;
                let name = xl_string(data, &mut at, &[], cch);
                sheet_names.push((name, hidden));
            }
            0x00FC => {
                let unique = u32_at(data, 4).unwrap_or(0) as usize;
                let mut at = 8;
                while sst.len() < unique && at + 3 <= data.len() {
                    let count = usize::from(u16_at(data, at).unwrap_or(0));
                    at += 2;
                    sst.push(xl_string(data, &mut at, breaks, count));
                }
            }
            0x041E => {
                let id = u16_at(data, 0).unwrap_or(0);
                let count = usize::from(u16_at(data, 2).unwrap_or(0));
                let mut at = 4;
                formats.insert(id, xl_string(data, &mut at, breaks, count));
            }
            // FONT: weight 700 and up is bold.
            0x0031 => bold_fonts.push(u16_at(data, 6).unwrap_or(400) >= 700),
            0x00E0 => {
                xf_fonts.push(u16_at(data, 0).unwrap_or(0));
                xf_formats.push(u16_at(data, 2).unwrap_or(0));
            }
            _ => {}
        }
        let Some(si) = current else { continue };
        let row = u32::from(u16_at(data, 0).unwrap_or(0));
        let col = u32::from(u16_at(data, 2).unwrap_or(0));
        let xf = u32::from(u16_at(data, 4).unwrap_or(0));
        let put = |wb: &mut Workbook, r: u32, c: u32, xf: u32, value: Value| {
            wb.sheets[si].cells.insert(
                (r, c),
                Cell {
                    value,
                    style: xf,
                    ..Cell::default()
                },
            );
        };
        match *kind {
            0x00FD => {
                let i = u32_at(data, 6).unwrap_or(0) as usize;
                put(
                    &mut wb,
                    row,
                    col,
                    xf,
                    Value::Text(sst.get(i).cloned().unwrap_or_default()),
                );
            }
            0x0203 => {
                let v = data
                    .get(6..14)
                    .and_then(|b| b.try_into().ok())
                    .map_or(0.0, f64::from_le_bytes);
                put(&mut wb, row, col, xf, Value::Number(v));
            }
            0x027E => put(
                &mut wb,
                row,
                col,
                xf,
                Value::Number(rk(u32_at(data, 6).unwrap_or(0))),
            ),
            0x00BD => {
                let n = (data.len().saturating_sub(6)) / 6;
                for k in 0..n {
                    let at = 4 + k * 6;
                    let xf = u32::from(u16_at(data, at).unwrap_or(0));
                    let v = rk(u32_at(data, at + 2).unwrap_or(0));
                    put(&mut wb, row, col + k as u32, xf, Value::Number(v));
                }
            }
            0x0204 => {
                let count = usize::from(u16_at(data, 6).unwrap_or(0));
                let mut at = 8;
                let s = xl_string(data, &mut at, breaks, count);
                put(&mut wb, row, col, xf, Value::Text(s));
            }
            0x0205 => {
                let v = *data.get(6).unwrap_or(&0);
                let value = if data.get(7) == Some(&1) {
                    Value::Error(error_name(v).into())
                } else {
                    Value::Bool(v != 0)
                };
                put(&mut wb, row, col, xf, value);
            }
            0x0006 => {
                let res = data.get(6..14).unwrap_or(&[0; 8]);
                let value = if res[6] == 0xFF && res[7] == 0xFF {
                    match res[0] {
                        0 => {
                            pending_string = Some((row, col, xf));
                            Value::Text(String::new())
                        }
                        1 => Value::Bool(res[2] != 0),
                        2 => Value::Error(error_name(res[2]).into()),
                        _ => Value::Empty,
                    }
                } else {
                    Value::Number(f64::from_le_bytes(res.try_into().unwrap_or([0; 8])))
                };
                put(&mut wb, row, col, xf, value);
            }
            0x0207 => {
                if let Some((r, c, x)) = pending_string.take() {
                    let count = usize::from(u16_at(data, 0).unwrap_or(0));
                    let mut at = 2;
                    let s = xl_string(data, &mut at, breaks, count);
                    put(&mut wb, r, c, x, Value::Text(s));
                }
            }
            _ => {}
        }
    }
    if wb.sheets.is_empty() {
        return Err(damaged("no sheets"));
    }
    // One style per XF: its number format.
    wb.styles.formats = xf_formats
        .iter()
        .map(|id| {
            formats
                .get(id)
                .cloned()
                .or_else(|| format::builtin(u32::from(*id)).map(str::to_string))
                .unwrap_or_else(|| "General".into())
        })
        .collect();
    if wb.styles.formats.is_empty() {
        wb.styles.formats.push("General".into());
    }
    // Font 4 does not exist in these files: numbers above it count one less.
    wb.styles.bold = (0..wb.styles.formats.len())
        .map(|i| {
            let f = usize::from(xf_fonts.get(i).copied().unwrap_or(0));
            let f = if f > 4 { f - 1 } else { f };
            bold_fonts.get(f).copied().unwrap_or(false)
        })
        .collect();
    wb.styles.align = vec![None; wb.styles.formats.len()];
    // Arabic sheet names or text read right to left.
    for s in &mut wb.sheets {
        let arabic = |t: &str| t.chars().any(|c| matches!(c as u32, 0x0600..=0x06FF));
        s.rtl = arabic(&s.name)
            || s.cells
                .values()
                .take(50)
                .any(|c| matches!(&c.value, Value::Text(t) if arabic(t)));
    }
    Ok(wb)
}

fn error_name(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        _ => "#N/A",
    }
}

// ----------------------------------------------------------------------
// PowerPoint

/// One slide's text of an old PowerPoint file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OldSlide {
    /// The title.
    pub title: String,
    /// Other text, paragraph by paragraph.
    pub body: Vec<String>,
}

/// An old PowerPoint file's slides (their text) and slide size in points.
pub fn ppt_slides(bytes: &[u8]) -> Result<(Vec<OldSlide>, (f32, f32))> {
    let doc = stream(bytes, &["PowerPoint Document"])?;
    let mut size = (720.0, 540.0);
    let mut slides: Vec<OldSlide> = Vec::new();
    let mut listed: Vec<OldSlide> = Vec::new();
    walk(
        &doc,
        0,
        doc.len(),
        &mut Walk {
            size: &mut size,
            slides: &mut slides,
            listed: &mut listed,
            in_slide: false,
            in_list: false,
            kind: 0,
        },
    );
    // Newer files keep the text in the slides' shapes; older ones in a
    // list beside them.
    let found = if slides
        .iter()
        .any(|s| !s.title.is_empty() || !s.body.is_empty())
    {
        slides
    } else {
        listed
    };
    if found.is_empty() {
        return Err(damaged("no slides"));
    }
    Ok((found, size))
}

struct Walk<'a> {
    size: &'a mut (f32, f32),
    slides: &'a mut Vec<OldSlide>,
    listed: &'a mut Vec<OldSlide>,
    in_slide: bool,
    in_list: bool,
    /// The kind of the text that follows (title, body...).
    kind: u32,
}

fn walk(doc: &[u8], from: usize, to: usize, w: &mut Walk) {
    let mut at = from;
    while at + 8 <= to {
        let ver = u16_at(doc, at).unwrap_or(0);
        let kind = u16_at(doc, at + 2).unwrap_or(0);
        let len = u32_at(doc, at + 4).unwrap_or(0) as usize;
        let body = at + 8;
        let end = (body + len).min(to);
        match kind {
            // Document atom: slide size in master units (576 a inch).
            0x03E9 => {
                let x = u32_at(doc, body).unwrap_or(5760) as f32;
                let y = u32_at(doc, body + 4).unwrap_or(4320) as f32;
                *w.size = (x / 8.0, y / 8.0);
            }
            // A slide.
            0x03EE => {
                w.slides.push(OldSlide::default());
                let (was, k) = (w.in_slide, w.kind);
                w.in_slide = true;
                walk(doc, body, end, w);
                w.in_slide = was;
                w.kind = k;
            }
            // Notes, masters and handouts: their text is not the slides'.
            0x03F0 | 0x03F8 | 0x0FC9 => {}
            // The slide text list (instance 0: slides).
            0x0FF0 if (ver >> 4) == 0 => {
                let was = w.in_list;
                w.in_list = true;
                walk(doc, body, end, w);
                w.in_list = was;
            }
            0x0FF0 => {}
            // Each slide in the list starts with its persist atom.
            0x03F3 if w.in_list => w.listed.push(OldSlide::default()),
            0x0F9F => w.kind = u32_at(doc, body).unwrap_or(4),
            0x0FA0 | 0x0FA8 => {
                let raw = doc.get(body..end).unwrap_or(&[]);
                let text = if kind == 0x0FA0 {
                    utf16(raw)
                } else {
                    raw.iter().map(|&b| cp1252(b)).collect()
                };
                let target = if w.in_slide {
                    w.slides.last_mut()
                } else if w.in_list {
                    w.listed.last_mut()
                } else {
                    None
                };
                if let Some(s) = target {
                    let text = text.replace('\u{0b}', "\n");
                    // Title kinds: title (0) and centred title (6).
                    if matches!(w.kind, 0 | 6) && s.title.is_empty() {
                        s.title = text.replace('\r', " ").trim().to_string();
                    } else {
                        s.body.extend(
                            text.split('\r')
                                .map(|p| p.trim().to_string())
                                .filter(|p| !p.is_empty()),
                        );
                    }
                }
            }
            _ if ver & 0x000F == 0x000F => walk(doc, body, end, w),
            _ => {}
        }
        at = body + len;
    }
}

/// Draws old slides: the title at the top, the rest below as a list.
pub fn ppt_canvases(slides: &[OldSlide], size: (f32, f32)) -> Vec<hc_pdf::typeset::Canvas> {
    use hc_pdf::typeset::{Anchor, Canvas, Item, Para, Run, TextAlign};
    let (w, h) = size;
    let para = |text: &str, size: f32, bullet: bool, align: TextAlign| Para {
        runs: vec![Run {
            span: Span::plain(text),
            size,
            color: [0, 0, 0],
        }],
        align,
        indent: if bullet { size * 1.2 } else { 0.0 },
        bullet: bullet.then(|| "•".to_string()),
        size,
        spacing: 1.2,
        before: if bullet { size * 0.4 } else { 0.0 },
    };
    slides
        .iter()
        .map(|s| {
            let items = vec![
                Item::Text {
                    rect: [w * 0.06, h * 0.05, w * 0.88, h * 0.18],
                    inset: [7.2, 3.6, 7.2, 3.6],
                    paras: vec![para(
                        &s.title,
                        (h * 0.07).clamp(18.0, 44.0),
                        false,
                        TextAlign::Center,
                    )],
                    anchor: Anchor::Middle,
                    fill: None,
                    line: None,
                    round: false,
                    scale: 1.0,
                },
                Item::Text {
                    rect: [w * 0.06, h * 0.26, w * 0.88, h * 0.68],
                    inset: [7.2, 3.6, 7.2, 3.6],
                    paras: s
                        .body
                        .iter()
                        .map(|t| para(t, (h * 0.045).clamp(12.0, 28.0), true, TextAlign::Start))
                        .collect(),
                    anchor: Anchor::Top,
                    fill: None,
                    line: None,
                    round: false,
                    scale: 1.0,
                },
            ];
            Canvas {
                width: w,
                height: h,
                background: Some([255, 255, 255]),
                items,
            }
        })
        .collect()
}

/// Which old format a file is, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Old {
    /// Word 97-2003.
    Doc,
    /// Excel 97-2003.
    Xls,
    /// PowerPoint 97-2003.
    Ppt,
}

impl Old {
    /// The old format of a file name, if it is one.
    pub fn of(name: &str) -> Option<Old> {
        let lower = name.to_lowercase();
        if lower.ends_with(".doc") {
            Some(Old::Doc)
        } else if lower.ends_with(".xls") {
            Some(Old::Xls)
        } else if lower.ends_with(".ppt") {
            Some(Old::Ppt)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests;
