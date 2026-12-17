//! CSV: one sheet of values between commas (or `;` or tabs), with quotes
//! around values that hold them. Values that look like `=…` stay text:
//! a CSV file never runs formulas.

use super::{Cell, Value, Workbook};
use crate::Result;

/// Picks the separator: the one of `,` `;` tab found most in the first
/// line (outside quotes).
fn delimiter(text: &str) -> char {
    let mut counts = [0usize; 3];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            ',' if !quoted => counts[0] += 1,
            ';' if !quoted => counts[1] += 1,
            '\t' if !quoted => counts[2] += 1,
            _ => {}
        }
    }
    let best = (0..3).max_by_key(|i| (counts[*i], 3 - *i)).unwrap_or(0);
    [',', ';', '\t'][best]
}

/// Splits CSV text into rows of fields.
pub fn rows(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            out.push(std::mem::take(&mut row));
            any = false;
        } else {
            field.push(c);
        }
    }
    if any {
        row.push(field);
        out.push(row);
    }
    out
}

/// A field as a value: plain numbers become numbers (not codes like 007),
/// everything else stays text.
fn value(field: &str) -> Value {
    let t = field.trim();
    if t.is_empty() {
        return Value::Empty;
    }
    let plain = t.trim_start_matches('-');
    let code = plain.len() > 1 && plain.starts_with('0') && !plain.starts_with("0.");
    if !code
        && t.chars().all(|c| c.is_ascii_digit() || ".-eE+".contains(c))
        && let Ok(n) = t.parse::<f64>()
        && n.is_finite()
    {
        return Value::Number(n);
    }
    Value::Text(field.to_string())
}

/// Reads CSV bytes (UTF-8, or Windows-1256/1252 when not UTF-8) into a
/// workbook with one sheet.
pub fn read(bytes: &[u8], sheet_name: &str) -> Result<Workbook> {
    let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    let body = if bom { &bytes[3..] } else { bytes };
    let text = match std::str::from_utf8(body) {
        Ok(t) => t.to_string(),
        Err(_) => legacy(body),
    };
    let delim = delimiter(&text);
    let mut wb = Workbook::new(sheet_name);
    wb.kind = super::Kind::Csv {
        delimiter: delim,
        bom,
    };
    let sheet = &mut wb.sheets[0];
    for (r, row) in rows(&text, delim).into_iter().enumerate() {
        for (c, field) in row.iter().enumerate() {
            let v = value(field);
            if v != Value::Empty {
                sheet.cells.insert(
                    (r as u32, c as u32),
                    Cell {
                        value: v,
                        ..Cell::default()
                    },
                );
            }
        }
    }
    // Arabic text first in the file: the sheet reads right to left.
    sheet.rtl = text
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    Ok(wb)
}

/// Bytes that are not UTF-8: read as Windows-1256 (Arabic) if they use its
/// Arabic letters, else as Latin-1.
fn legacy(bytes: &[u8]) -> String {
    // Windows-1256 from 0x80 to 0xFF.
    const AR: [char; 128] = [
        '\u{20AC}', '\u{067E}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0679}', '\u{2039}', '\u{0152}', '\u{0686}',
        '\u{0698}', '\u{0688}', '\u{06AF}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{06A9}', '\u{2122}', '\u{0691}', '\u{203A}',
        '\u{0153}', '\u{200C}', '\u{200D}', '\u{06BA}', '\u{00A0}', '\u{060C}', '\u{00A2}',
        '\u{00A3}', '\u{00A4}', '\u{00A5}', '\u{00A6}', '\u{00A7}', '\u{00A8}', '\u{00A9}',
        '\u{06BE}', '\u{00AB}', '\u{00AC}', '\u{00AD}', '\u{00AE}', '\u{00AF}', '\u{00B0}',
        '\u{00B1}', '\u{00B2}', '\u{00B3}', '\u{00B4}', '\u{00B5}', '\u{00B6}', '\u{00B7}',
        '\u{00B8}', '\u{00B9}', '\u{061B}', '\u{00BB}', '\u{00BC}', '\u{00BD}', '\u{00BE}',
        '\u{061F}', '\u{06C1}', '\u{0621}', '\u{0622}', '\u{0623}', '\u{0624}', '\u{0625}',
        '\u{0626}', '\u{0627}', '\u{0628}', '\u{0629}', '\u{062A}', '\u{062B}', '\u{062C}',
        '\u{062D}', '\u{062E}', '\u{062F}', '\u{0630}', '\u{0631}', '\u{0632}', '\u{0633}',
        '\u{0634}', '\u{0635}', '\u{0636}', '\u{00D7}', '\u{0637}', '\u{0638}', '\u{0639}',
        '\u{063A}', '\u{0640}', '\u{0641}', '\u{0642}', '\u{0643}', '\u{00E0}', '\u{0644}',
        '\u{00E2}', '\u{0645}', '\u{0646}', '\u{0647}', '\u{0648}', '\u{00E7}', '\u{00E8}',
        '\u{00E9}', '\u{00EA}', '\u{00EB}', '\u{0649}', '\u{064A}', '\u{00EE}', '\u{00EF}',
        '\u{064B}', '\u{064C}', '\u{064D}', '\u{064E}', '\u{00F4}', '\u{064F}', '\u{0650}',
        '\u{00F7}', '\u{0651}', '\u{00F9}', '\u{0652}', '\u{00FB}', '\u{00FC}', '\u{200E}',
        '\u{200F}', '\u{06D2}',
    ];
    let high = bytes.iter().filter(|b| **b >= 0x80).count();
    let letters = bytes
        .iter()
        .filter(|b| (0xC1..=0xDF).contains(*b) || matches!(**b, 0xE1 | 0xE3..=0xE6 | 0xEC | 0xED))
        .count();
    let arabic = letters * 2 > high;
    bytes
        .iter()
        .map(|&b| {
            if b < 0x80 {
                b as char
            } else if arabic {
                AR[(b - 0x80) as usize]
            } else {
                b as char
            }
        })
        .collect()
}

/// Writes one sheet as CSV, each value as shown.
pub fn write(wb: &Workbook, sheet: usize, delim: char, bom: bool) -> Vec<u8> {
    let mut out = String::new();
    if bom {
        out.push('\u{FEFF}');
    }
    let Some(s) = wb.sheets.get(sheet) else {
        return out.into_bytes();
    };
    let (rows, cols) = s.size();
    for r in 0..rows {
        let mut line = Vec::new();
        for c in 0..cols {
            let text = match s.cells.get(&(r, c)) {
                Some(cell) if cell.formula.is_none() => match &cell.value {
                    Value::Number(n) if wb.format_of(cell.style) == "General" => {
                        super::format::general(*n)
                    }
                    _ => wb.shown(sheet, r, c),
                },
                _ => wb.shown(sheet, r, c),
            };
            let needs = text.contains(delim)
                || text.contains('"')
                || text.contains('\n')
                || text.contains('\r');
            line.push(if needs {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                text
            });
        }
        out.push_str(&line.join(&delim.to_string()));
        out.push_str("\r\n");
    }
    out.into_bytes()
}
