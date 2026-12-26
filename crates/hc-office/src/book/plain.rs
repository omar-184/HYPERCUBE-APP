//! Workbooks from and to plain values: CSV files, and tables found in PDFs
//! and pictures. A value becomes a number or a date only when it will be
//! written again exactly as it stood, so IDs, phone numbers and codes come
//! through unharmed.

use std::sync::Arc;

use gridcraft_core::Value as Held;
use gridcraft_core::date::{DateSystem, serial_from_ymd};
use gridcraft_engine::{Trust, display, io};
use gridcraft_model::{NumFmt, Sheet, StyleId, Workbook};

use super::typed::{self, Field};
use super::{Book, at, fail};
use crate::Result;

/// A table to make a sheet of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// The sheet's name; made to fit and unique.
    pub name: String,
    /// Whether the sheet runs from right to left.
    pub rtl: bool,
    /// Its rows, each cell as written.
    pub rows: Vec<Vec<String>>,
}

/// Whether the text's first letter is Arabic.
pub(super) fn arabic(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}'))
}

/// Whether a file with this name is commas, semicolons or tabs.
pub(super) fn is_plain(name: &str) -> bool {
    let name = name.to_lowercase();
    [".csv", ".tsv", ".txt"].iter().any(|e| name.ends_with(e))
}

/// The text files are read here; None for other kinds of file.
pub(super) fn open(name: &str, bytes: &[u8]) -> Option<Result<Book>> {
    // A workbook under a wrong name is read as what it is.
    if !is_plain(name) || bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"\xD0\xCF\x11\xE0")
    {
        return None;
    }
    let bom = bytes.starts_with(b"\xEF\xBB\xBF");
    let text = hc_core::text::decode(bytes);
    let bytes = text.as_bytes();
    let made = io::open_bytes_with(name, bytes, None, true)
        .map_err(fail)
        .map(|(mut wb, _)| {
            for i in 0..wb.sheets.len() {
                read_values(&mut wb, i);
            }
            if let Some(first) = wb.sheets.first_mut() {
                let words = first.cells.iter().find_map(|(_, c)| match &c.value {
                    Held::Text(t) if t.chars().any(char::is_alphabetic) => Some(arabic(t)),
                    _ => None,
                });
                if words == Some(true) {
                    Arc::make_mut(first).right_to_left = true;
                }
            }
            let mut book = Book::of(name, wb, Trust::FromFile);
            book.csv_bom = Some(bom);
            book
        });
    Some(made)
}

/// Turns the text cells of a sheet into the numbers and dates they are.
fn read_values(wb: &mut Workbook, sheet: usize) {
    let Some(sh) = wb.sheets.get(sheet).cloned() else {
        return;
    };
    let mut columns: std::collections::HashMap<u32, Vec<(gridcraft_core::CellRef, Arc<str>)>> =
        Default::default();
    for (c, cell) in sh.cells.iter() {
        if let Held::Text(t) = &cell.value {
            columns.entry(c.col).or_default().push((c, t.clone()));
        }
    }
    let mut styles: std::collections::HashMap<String, StyleId> = Default::default();
    let mut found = Vec::new();
    for cells in columns.into_values() {
        let order = typed::order(cells.iter().map(|(_, t)| &**t), typed::month_first());
        for (c, text) in cells {
            let (value, code) = match typed::field(&text, order) {
                None => continue,
                Some(Field::Bool(b)) => (Held::Bool(b), "General".to_string()),
                Some(Field::Number(n, code)) => (Held::Number(n), code),
                Some(Field::Date(y, m, d, code)) => {
                    let Some(n) = serial_from_ymd(DateSystem::D1900, y.into(), m.into(), d.into())
                    else {
                        continue;
                    };
                    (Held::Number(n), code.to_string())
                }
            };
            let style = *styles.entry(code).or_insert_with_key(|code| {
                wb.styles
                    .derive(StyleId::DEFAULT, |s| s.num_fmt = NumFmt::new(code))
            });
            found.push((c, value, style, text));
        }
    }
    let sh = Arc::make_mut(&mut wb.sheets[sheet]);
    let mut before = Vec::with_capacity(found.len());
    for (c, value, style, text) in found {
        sh.set_value(c, value);
        sh.set_style(c, style);
        before.push((c, text));
    }
    // The promise: what would be written differently goes back to text.
    let sh = wb.sheets[sheet].clone();
    let wrong: Vec<_> = before
        .into_iter()
        .filter(|(c, text)| full_text(wb, &sh, c.row, c.col) != **text)
        .collect();
    let sh = Arc::make_mut(&mut wb.sheets[sheet]);
    for (c, text) in wrong {
        sh.set_value(c, Held::Text(text));
        sh.set_style(c, StyleId::DEFAULT);
    }
    let mut sh = (*wb.sheets[sheet]).clone();
    fit_columns(&mut sh, wb);
    wb.sheets[sheet] = Arc::new(sh);
}

/// A cell's value as shown, but with every digit: never `2.9901E+13`, and
/// never cut to the width of its column.
fn full_text(wb: &Workbook, sheet: &Sheet, row: u32, col: u32) -> String {
    let c = at(row, col);
    let full = display::value_text(wb, sheet, c);
    // The engine writes this the American way; dates in the computer's own
    // way are shown so.
    if full.contains('/') && matches!(sheet.value(c), Held::Number(_)) {
        return display::cell_text(wb, sheet, c);
    }
    full
}

/// Makes room for numbers and dates: a column too narrow for one is made
/// wider, and long whole numbers (IDs) get all their digits.
pub(super) fn fit_numbers(wb: &mut Workbook, sheet: usize) {
    let Some(sh) = wb.sheets.get(sheet).cloned() else {
        return;
    };
    let mut wide: std::collections::BTreeMap<u32, f32> = Default::default();
    let mut long = Vec::new();
    for (c, cell) in sh.cells.iter() {
        let Held::Number(n) = sh.value(c) else {
            continue;
        };
        let look = wb.styles.get(cell.style);
        if look.align.shrink || sh.merges.iter().any(|m| m.contains(c)) {
            continue;
        }
        let mut chars = display::cell_text(wb, &sh, c).chars().count();
        if look.num_fmt.as_str() == "General" {
            if n.fract() != 0.0 || !(1e11..1e15).contains(&n.abs()) {
                continue;
            }
            chars = format!("{n}").len();
            long.push((c, cell.style));
        }
        // The widest digits and capitals of the printed fonts, in pixels.
        let each = look.font.size / 0.75 * if look.font.bold { 0.62 } else { 0.58 };
        let need = chars as f32 * each + look.align.indent as f32 * 9.0 + 8.0;
        let w = wide.entry(c.col).or_default();
        *w = w.max(need);
    }
    let mut styles: std::collections::HashMap<StyleId, StyleId> = Default::default();
    for (_, style) in &long {
        styles
            .entry(*style)
            .or_insert_with(|| wb.styles.derive(*style, |s| s.num_fmt = NumFmt::new("0")));
    }
    wide.retain(|col, need| sh.col_width(*col) > 0.0 && *need > sh.col_width(*col));
    if wide.is_empty() && long.is_empty() {
        return;
    }
    let sh = Arc::make_mut(&mut wb.sheets[sheet]);
    for (c, style) in long {
        sh.set_style(c, styles[&style]);
    }
    for (col, need) in wide {
        sh.cols
            .entry(col)
            .or_default()
            .set_size(Some(need.ceil().min(1785.0)));
    }
}

/// Makes the columns of a sheet that says no widths (a text file, a table)
/// as wide as their text, up to about forty letters.
pub(super) fn fit_columns(sh: &mut Sheet, wb: &Workbook) {
    let mut wide: std::collections::BTreeMap<u32, usize> = Default::default();
    for (c, _) in sh.cells.iter().take(100_000) {
        let n = full_text(wb, sh, c.row, c.col)
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        let w = wide.entry(c.col).or_default();
        *w = (*w).max(n);
    }
    for (col, chars) in wide {
        let need = chars.min(40) as f32 * 8.0 + 12.0;
        if need > sh.col_width(col) {
            sh.cols.entry(col).or_default().set_size(Some(need));
        }
    }
}

/// A name a sheet can have, not yet taken.
pub(super) fn free_name(wb: &Workbook, name: &str) -> String {
    let base: String = name
        .trim()
        .trim_matches('\'')
        .chars()
        .map(|c| if "\\/?*[]:".contains(c) { ' ' } else { c })
        .take(31)
        .collect();
    let base = if base.trim().is_empty() {
        "Sheet".to_string()
    } else {
        base
    };
    let taken = |n: &str| {
        wb.sheets
            .iter()
            .any(|s| s.name.to_lowercase() == n.to_lowercase())
    };
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let end = format!(" {n}");
            let kept: String = base.chars().take(31 - end.len()).collect();
            format!("{kept}{end}")
        })
        .find(|n| !taken(n))
        .unwrap_or(base)
}

impl Book {
    /// A workbook with one sheet for each table. Numbers become numbers;
    /// what a number would change (00123, 1E5, long IDs) stays text.
    pub fn from_tables(tables: &[Table]) -> Self {
        let mut wb = Workbook::new();
        let blank = wb.sheets.first().cloned();
        wb.sheets.clear();
        for t in tables {
            let mut sh = Sheet::new(free_name(&wb, &t.name));
            sh.right_to_left = t.rtl;
            for (r, row) in t.rows.iter().enumerate() {
                for (c, text) in row.iter().enumerate() {
                    if !text.is_empty() {
                        sh.set_value(at(r as u32, c as u32), Held::text(text.as_str()));
                    }
                }
            }
            wb.sheets.push(Arc::new(sh));
            let i = wb.sheets.len() - 1;
            read_values(&mut wb, i);
        }
        if wb.sheets.is_empty() {
            wb.sheets.extend(blank);
        }
        Self::of("new.xlsx", wb, Trust::Local)
    }

    /// The whole value of a cell of the sheet in view, in its own format:
    /// unlike [`Book::shown`], long numbers keep all their digits.
    pub fn text(&self, row: u32, col: u32) -> String {
        full_text(self.wb(), self.sheet(), row, col)
    }

    /// The sheet in view with `between` between its values.
    pub(super) fn delimited(&self, between: char) -> String {
        let s = self.sheet();
        let (rows, cols) = s
            .used_range()
            .map_or((0, 0), |r| (r.end.row + 1, r.end.col + 1));
        let cols = cols.max(s.csv_min_columns);
        let mut out = String::new();
        for r in 0..rows {
            for c in 0..cols {
                if c > 0 {
                    out.push(between);
                }
                let text = self.text(r, c);
                if text.contains([between, '"', '\n', '\r']) {
                    out.push('"');
                    out.push_str(&text.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(&text);
                }
            }
            out.push_str("\r\n");
        }
        out
    }

    /// The sheet in view as the bytes of a .csv or .tsv file. The mark that
    /// tells Excel the text is Unicode is kept as it was in the file; new
    /// files get it when they hold more than plain English.
    pub(super) fn plain_bytes(&self, name: &str) -> Vec<u8> {
        let between = if name.to_lowercase().ends_with(".csv") {
            self.wb().csv_delimiter.map_or(',', char::from)
        } else {
            '\t'
        };
        let text = self.delimited(between);
        let mut out = Vec::new();
        if self.csv_bom.unwrap_or(!text.is_ascii()) {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        out.extend_from_slice(text.as_bytes());
        out
    }

    /// All sheets as text: each sheet's name, then its rows with tabs
    /// between the cells.
    pub fn to_text(&mut self) -> String {
        let here = self.current();
        let mut out = String::new();
        for (i, tab) in self.tabs().iter().enumerate() {
            self.go_to(i);
            out.push_str(&format!("# {}\n", tab.name));
            for line in self.delimited('\t').split("\r\n") {
                out.push_str(line.trim_end_matches('\t'));
                out.push('\n');
            }
        }
        self.go_to(here);
        out
    }
}
