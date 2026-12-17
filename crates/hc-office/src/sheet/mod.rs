//! Spreadsheets: a workbook read from Excel (`.xlsx`) or CSV, edited cell
//! by cell, worked out again after each change, and written back.
//!
//! What this does not understand in an Excel file (charts, pictures,
//! conditional formats, pivot tables, macros) is kept as it was; references
//! in them move with added or removed rows and columns.

pub mod csv;
pub mod format;
pub mod formula;
pub mod xlsx;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use formula::{Context, Shift, Unsupported};

use crate::package::Package;
use crate::{OfficeError, Result};

/// A cell's value.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Value {
    /// Nothing.
    #[default]
    Empty,
    /// A number (dates and times are numbers too).
    Number(f64),
    /// Text.
    Text(String),
    /// TRUE or FALSE.
    Bool(bool),
    /// An error like `#DIV/0!`.
    Error(String),
}

/// One cell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    /// What the cell holds (for a formula, its last worked-out value).
    pub value: Value,
    /// The formula, without the leading `=`.
    pub formula: Option<String>,
    /// The cell's look in the file (an index into its styles).
    pub style: u32,
    /// Other attributes of the cell in the file, kept as they were.
    pub(crate) keep: String,
    /// Attributes of the formula (array formulas), kept as they were.
    pub(crate) f_attrs: String,
}

/// A block of cells, 0-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// First row.
    pub top: u32,
    /// First column.
    pub left: u32,
    /// Last row.
    pub bottom: u32,
    /// Last column.
    pub right: u32,
}

impl Area {
    /// Whether a cell is inside.
    pub fn contains(&self, row: u32, col: u32) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }

    /// Written like `A1:C4`.
    pub fn text(&self) -> String {
        if self.top == self.bottom && self.left == self.right {
            formula::cell_name(self.top, self.left)
        } else {
            format!(
                "{}:{}",
                formula::cell_name(self.top, self.left),
                formula::cell_name(self.bottom, self.right)
            )
        }
    }

    /// Reads `A1:C4`.
    pub fn parse(text: &str) -> Option<Self> {
        let (top, left, bottom, right) = formula::parse_area(text)?;
        Some(Self {
            top,
            left,
            bottom,
            right,
        })
    }

    fn shifted(&self, shift: Shift) -> Option<Self> {
        formula::shift_list(&self.text(), shift).and_then(|t| Self::parse(&t))
    }
}

/// Columns `min..=max` (0-based) with their width.
#[derive(Debug, Clone, PartialEq)]
pub struct ColSpan {
    /// First column.
    pub min: u32,
    /// Last column.
    pub max: u32,
    /// Width in characters, if set.
    pub width: Option<f64>,
    /// Hidden.
    pub hidden: bool,
    pub(crate) keep: String,
}

/// A row's height and whether it is hidden.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowInfo {
    /// Height in points, if set.
    pub height: Option<f64>,
    /// Hidden by hand (not by a filter).
    pub hidden: bool,
    pub(crate) keep: String,
}

/// Show only the rows whose value in one column is one of some values.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    /// The filtered block; its first row is the header and always shows.
    pub area: Area,
    /// The column tested.
    pub col: u32,
    /// The shown values (as shown in cells).
    pub values: Vec<String>,
}

/// One sheet.
#[derive(Debug, Clone, Default)]
pub struct Sheet {
    /// The name on its tab.
    pub name: String,
    /// The cells that hold something, by (row, column), 0-based.
    pub cells: BTreeMap<(u32, u32), Cell>,
    /// Column widths.
    pub cols: Vec<ColSpan>,
    /// Row heights and hidden rows.
    pub rows: BTreeMap<u32, RowInfo>,
    /// Merged cells.
    pub merges: Vec<Area>,
    /// The sheet reads right to left.
    pub rtl: bool,
    /// The filter, if any.
    pub filter: Option<Filter>,
    /// The sheet is hidden in the workbook.
    pub hidden: bool,
    /// A sheet that is not cells (a chart sheet): kept as it is.
    pub kept: Option<String>,
    /// Excel tables on the sheet.
    pub tables: Vec<Area>,
    pub(crate) id: u32,
    pub(crate) part: Option<String>,
    pub(crate) wb_attrs: String,
}

/// A defined name, like `Prices` for `Sheet1!$A$1:$B$9`.
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    /// The name.
    pub name: String,
    /// The sheet it belongs to, or None for the whole workbook.
    pub sheet: Option<usize>,
    /// What it stands for (a formula, without `=`).
    pub formula: String,
    pub(crate) keep: String,
}

/// How a cell's text lines up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// Where reading starts (left in English, right in Arabic sheets).
    Start,
    /// Centred.
    Center,
    /// Where reading ends.
    End,
}

/// The looks of cells that matter for showing them.
#[derive(Debug, Clone, Default)]
pub struct Styles {
    /// Format code per style.
    pub formats: Vec<String>,
    /// Bold per style.
    pub bold: Vec<bool>,
    /// Alignment set in the file, per style.
    pub align: Vec<Option<Align>>,
}

/// What a sheet change did, kept so the parts of the file this does not
/// understand can be moved the same way when it is saved.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change {
    Shift {
        sheet: u32,
        name: String,
        shift: Shift,
    },
    Rename {
        from: String,
        to: String,
    },
    Remove {
        name: String,
    },
}

/// Where a workbook came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Kind {
    /// An Excel workbook.
    #[default]
    Xlsx,
    /// Text with values between commas (or `;` or tabs).
    Csv {
        /// The separator.
        delimiter: char,
        /// The file started with a byte order mark.
        bom: bool,
    },
}

/// A workbook: its sheets and what is kept from the file.
#[derive(Debug, Clone, Default)]
pub struct Workbook {
    /// The sheets in order.
    pub sheets: Vec<Sheet>,
    /// Defined names.
    pub names: Vec<Name>,
    /// Dates count from 1904 (old Mac files).
    pub date1904: bool,
    /// Cell looks.
    pub styles: Styles,
    /// The file type it came from.
    pub kind: Kind,
    pub(crate) package: Option<Arc<Package>>,
    pub(crate) rich: HashMap<String, String>,
    pub(crate) workbook_part: String,
    pub(crate) changes: Vec<Change>,
    pub(crate) next_id: u32,
}

impl Sheet {
    /// The used rows and columns (one past the last).
    pub fn size(&self) -> (u32, u32) {
        let rows = self.cells.keys().map(|(r, _)| r + 1).max().unwrap_or(0);
        let cols = self.cells.keys().map(|(_, c)| c + 1).max().unwrap_or(0);
        (rows, cols)
    }

    /// The value of a cell.
    pub fn value(&self, row: u32, col: u32) -> &Value {
        static EMPTY: Value = Value::Empty;
        self.cells.get(&(row, col)).map_or(&EMPTY, |c| &c.value)
    }

    /// Whether a row is hidden, by hand or by the filter.
    pub fn row_hidden(&self, row: u32, wb: &Workbook) -> bool {
        if self.rows.get(&row).is_some_and(|r| r.hidden) {
            return true;
        }
        match &self.filter {
            Some(f) if row > f.area.top && row <= f.area.bottom => {
                let shown = wb.shown_in(self, row, f.col);
                !f.values.iter().any(|v| v == &shown)
            }
            _ => false,
        }
    }

    /// Width of a column in characters.
    pub fn width(&self, col: u32) -> Option<f64> {
        self.cols
            .iter()
            .find(|c| (c.min..=c.max).contains(&col))
            .and_then(|c| if c.hidden { Some(0.0) } else { c.width })
    }

    fn shift(&mut self, shift: Shift) {
        let rows = matches!(shift, Shift::InsertRows { .. } | Shift::DeleteRows { .. });
        let (at, count, insert) = match shift {
            Shift::InsertRows { at, count } | Shift::InsertCols { at, count } => (at, count, true),
            Shift::DeleteRows { at, count } | Shift::DeleteCols { at, count } => (at, count, false),
        };
        let moved = |n: u32| -> Option<u32> {
            if insert {
                Some(if n >= at { n + count } else { n })
            } else if n >= at + count {
                Some(n - count)
            } else if n >= at {
                None
            } else {
                Some(n)
            }
        };
        let cells = std::mem::take(&mut self.cells);
        for ((r, c), cell) in cells {
            let key = if rows {
                moved(r).map(|r| (r, c))
            } else {
                moved(c).map(|c| (r, c))
            };
            if let Some(key) = key {
                self.cells.insert(key, cell);
            }
        }
        if rows {
            let info = std::mem::take(&mut self.rows);
            self.rows = info
                .into_iter()
                .filter_map(|(r, i)| moved(r).map(|r| (r, i)))
                .collect();
        } else {
            let spans = std::mem::take(&mut self.cols);
            for mut s in spans {
                if insert {
                    if s.min >= at {
                        s.min += count;
                        s.max += count;
                    } else if s.max >= at {
                        s.max += count;
                    }
                    self.cols.push(s);
                } else {
                    let end = at + count;
                    if s.min >= at && s.max < end {
                        continue;
                    }
                    let lo = if s.min >= end {
                        s.min - count
                    } else {
                        s.min.min(at)
                    };
                    let hi = if s.max >= end {
                        s.max - count
                    } else if s.max >= at {
                        at.saturating_sub(1)
                    } else {
                        s.max
                    };
                    s.min = lo;
                    s.max = hi.max(lo);
                    self.cols.push(s);
                }
            }
        }
        self.merges = self
            .merges
            .iter()
            .filter_map(|m| m.shifted(shift))
            .collect();
        self.tables = self
            .tables
            .iter()
            .filter_map(|m| m.shifted(shift))
            .collect();
        if let Some(f) = &mut self.filter {
            match f.area.shifted(shift) {
                Some(a) => {
                    f.area = a;
                    if !rows {
                        match moved(f.col) {
                            Some(c) => f.col = c,
                            None => self.filter = None,
                        }
                    }
                }
                None => self.filter = None,
            }
        }
    }
}

/// What a typed entry means.
fn parse_input(text: &str) -> (Value, Option<String>) {
    let t = text.trim();
    if let Some(f) = text.strip_prefix('=')
        && !f.trim().is_empty()
    {
        return (Value::Empty, Some(f.trim().to_string()));
    }
    if let Some(rest) = text.strip_prefix('\'') {
        return (Value::Text(rest.to_string()), None);
    }
    if t.is_empty() {
        return (Value::Empty, None);
    }
    if t.eq_ignore_ascii_case("TRUE") {
        return (Value::Bool(true), None);
    }
    if t.eq_ignore_ascii_case("FALSE") {
        return (Value::Bool(false), None);
    }
    let plain = t.trim_start_matches(['-', '+']);
    // Keep codes like 007 as text, as typed.
    let leading_zero = plain.len() > 1 && plain.starts_with('0') && !plain.starts_with("0.");
    if !leading_zero
        && t.chars()
            .all(|c| c.is_ascii_digit() || ".-+eE,".contains(c))
        && let Ok(n) = t.replace(',', "").parse::<f64>()
        && n.is_finite()
        && (!t.contains(',') || t.split('.').next().is_some_and(grouped))
    {
        return (Value::Number(n), None);
    }
    (Value::Text(text.to_string()), None)
}

/// Whether `1,234,567` groups digits by threes.
fn grouped(int: &str) -> bool {
    let int = int.trim_start_matches(['-', '+']);
    let parts: Vec<&str> = int.split(',').collect();
    parts[0].len() <= 3 && parts[1..].iter().all(|p| p.len() == 3)
}

impl Workbook {
    /// A new workbook with one empty sheet.
    pub fn new(sheet_name: &str) -> Self {
        let mut wb = Self {
            styles: Styles {
                formats: vec!["General".into()],
                bold: vec![false],
                align: vec![None],
            },
            ..Self::default()
        };
        wb.push_sheet(sheet_name);
        wb
    }

    fn push_sheet(&mut self, name: &str) -> usize {
        self.next_id += 1;
        self.sheets.push(Sheet {
            name: name.to_string(),
            id: self.next_id,
            ..Sheet::default()
        });
        self.sheets.len() - 1
    }

    /// Opens an Excel workbook or CSV text by its file name's extension.
    pub fn open(bytes: &[u8], file_name: &str) -> Result<Self> {
        let lower = file_name.to_lowercase();
        if lower.ends_with(".csv") || lower.ends_with(".tsv") || lower.ends_with(".txt") {
            let stem = std::path::Path::new(file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Sheet1".into());
            csv::read(bytes, &stem)
        } else {
            xlsx::read(bytes)
        }
    }

    /// A sheet's number by name (ignoring case).
    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        self.sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// The format code of a style.
    pub fn format_of(&self, style: u32) -> &str {
        self.styles
            .formats
            .get(style as usize)
            .map_or("General", String::as_str)
    }

    fn shown_in(&self, sheet: &Sheet, row: u32, col: u32) -> String {
        match sheet.cells.get(&(row, col)) {
            Some(c) => format::display(&c.value, self.format_of(c.style), self.date1904),
            None => String::new(),
        }
    }

    /// A cell as shown, with its number format.
    pub fn shown(&self, sheet: usize, row: u32, col: u32) -> String {
        self.sheets
            .get(sheet)
            .map(|s| self.shown_in(s, row, col))
            .unwrap_or_default()
    }

    /// What the edit line shows for a cell: its formula, or its value as
    /// it can be typed back.
    pub fn input(&self, sheet: usize, row: u32, col: u32) -> String {
        let Some(c) = self
            .sheets
            .get(sheet)
            .and_then(|s| s.cells.get(&(row, col)))
        else {
            return String::new();
        };
        if let Some(f) = &c.formula {
            return format!("={f}");
        }
        match &c.value {
            Value::Empty => String::new(),
            Value::Number(n) => {
                let code = self.format_of(c.style);
                if format::is_date(code) {
                    format::display(&c.value, code, self.date1904)
                } else {
                    format::general(*n)
                }
            }
            Value::Text(t) => {
                // A text that would read as a number or formula keeps its mark.
                if matches!(parse_input(t).0, Value::Text(_)) && !t.starts_with('=') {
                    t.clone()
                } else {
                    format!("'{t}")
                }
            }
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            Value::Error(e) => e.clone(),
        }
    }

    /// Whether a cell is shown bold.
    pub fn bold(&self, sheet: usize, row: u32, col: u32) -> bool {
        let style = self.sheets[sheet]
            .cells
            .get(&(row, col))
            .map_or(0, |c| c.style);
        self.styles
            .bold
            .get(style as usize)
            .copied()
            .unwrap_or(false)
    }

    /// How a cell's text lines up: as set in the file, else numbers at the
    /// end and text at the start.
    pub fn align(&self, sheet: usize, row: u32, col: u32) -> Align {
        let Some(c) = self.sheets[sheet].cells.get(&(row, col)) else {
            return Align::Start;
        };
        if let Some(Some(a)) = self.styles.align.get(c.style as usize) {
            return *a;
        }
        match c.value {
            Value::Number(_) => Align::End,
            Value::Bool(_) | Value::Error(_) => Align::Center,
            _ => Align::Start,
        }
    }

    /// Sets a cell from what was typed: a formula (`=…`), a number, TRUE
    /// or FALSE, or text (`'` keeps numbers as text). Then works out
    /// formulas again.
    pub fn set(&mut self, sheet: usize, row: u32, col: u32, typed: &str) -> Result<()> {
        if typed == self.input(sheet, row, col) {
            return Ok(());
        }
        let (value, formula) = parse_input(typed);
        if let Some(f) = &formula
            && formula::parse(f).is_none()
        {
            return Err(OfficeError(format!("This formula could not be read: ={f}")));
        }
        let s = self
            .sheets
            .get_mut(sheet)
            .ok_or_else(|| OfficeError("no such sheet".into()))?;
        let cell = s.cells.entry((row, col)).or_default();
        cell.value = value;
        cell.formula = formula;
        cell.f_attrs.clear();
        if cell.value == Value::Empty
            && cell.formula.is_none()
            && cell.style == 0
            && cell.keep.is_empty()
        {
            s.cells.remove(&(row, col));
        }
        self.recalc();
        Ok(())
    }

    fn apply_shift(&mut self, sheet: usize, shift: Shift) -> Result<()> {
        let s = self
            .sheets
            .get(sheet)
            .ok_or_else(|| OfficeError("no such sheet".into()))?;
        if s.kept.is_some() {
            return Err(OfficeError(
                "This sheet is a chart; it has no cells.".into(),
            ));
        }
        // Excel tables keep a list of their columns and a header row:
        // those cannot change here.
        for t in &s.tables {
            let clash = match shift {
                Shift::InsertCols { at, .. } => at > t.left && at <= t.right,
                Shift::DeleteCols { at, count } => at <= t.right && at + count > t.left,
                Shift::DeleteRows { at, count } => at <= t.top && at + count > t.top,
                Shift::InsertRows { .. } => false,
            };
            if clash {
                return Err(OfficeError(format!(
                    "This would change the columns or header of the table at {}. Change it in Excel.",
                    t.text()
                )));
            }
        }
        let changed = s.name.clone();
        let names: Vec<String> = self.sheets.iter().map(|s| s.name.clone()).collect();
        for (i, s) in self.sheets.iter_mut().enumerate() {
            for cell in s.cells.values_mut() {
                if let Some(f) = &cell.formula {
                    cell.formula = Some(formula::shift_formula(f, &names[i], &changed, shift));
                }
            }
        }
        for n in &mut self.names {
            let home = n
                .sheet
                .and_then(|i| names.get(i))
                .map_or("", String::as_str);
            n.formula = formula::shift_formula(&n.formula, home, &changed, shift);
        }
        self.sheets[sheet].shift(shift);
        let id = self.sheets[sheet].id;
        self.changes.push(Change::Shift {
            sheet: id,
            name: changed,
            shift,
        });
        self.recalc();
        Ok(())
    }

    /// Adds `count` empty rows before row `at`.
    pub fn insert_rows(&mut self, sheet: usize, at: u32, count: u32) -> Result<()> {
        self.apply_shift(sheet, Shift::InsertRows { at, count })
    }

    /// Removes rows `at..at+count`.
    pub fn delete_rows(&mut self, sheet: usize, at: u32, count: u32) -> Result<()> {
        self.apply_shift(sheet, Shift::DeleteRows { at, count })
    }

    /// Adds `count` empty columns before column `at`.
    pub fn insert_cols(&mut self, sheet: usize, at: u32, count: u32) -> Result<()> {
        self.apply_shift(sheet, Shift::InsertCols { at, count })
    }

    /// Removes columns `at..at+count`.
    pub fn delete_cols(&mut self, sheet: usize, at: u32, count: u32) -> Result<()> {
        self.apply_shift(sheet, Shift::DeleteCols { at, count })
    }

    /// Adds an empty sheet at the end and returns its number. The name is
    /// made unique.
    pub fn add_sheet(&mut self, name: &str) -> usize {
        let name = self.free_name(name);
        self.push_sheet(&name)
    }

    fn free_name(&self, name: &str) -> String {
        let base = name.trim();
        let base = if base.is_empty() { "Sheet" } else { base };
        if self.sheet_index(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|n| self.sheet_index(n).is_none())
            .unwrap_or_default()
    }

    /// Removes a sheet. References to it become `#REF!`. The last sheet
    /// cannot be removed.
    pub fn remove_sheet(&mut self, sheet: usize) -> Result<()> {
        if self.sheets.len() <= 1 {
            return Err(OfficeError("A workbook needs at least one sheet.".into()));
        }
        if sheet >= self.sheets.len() {
            return Err(OfficeError("no such sheet".into()));
        }
        let gone = self.sheets.remove(sheet);
        for s in &mut self.sheets {
            for cell in s.cells.values_mut() {
                if let Some(f) = &cell.formula {
                    cell.formula = Some(formula::rename_in_formula(f, &gone.name, None));
                }
            }
        }
        self.names.retain(|n| n.sheet != Some(sheet));
        for n in &mut self.names {
            if let Some(i) = n.sheet
                && i > sheet
            {
                n.sheet = Some(i - 1);
            }
            n.formula = formula::rename_in_formula(&n.formula, &gone.name, None);
        }
        self.changes.push(Change::Remove { name: gone.name });
        self.recalc();
        Ok(())
    }

    /// Renames a sheet, and every reference to it.
    pub fn rename_sheet(&mut self, sheet: usize, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.len() > 31 || name.contains(['\\', '/', '?', '*', '[', ']', ':'])
        {
            return Err(OfficeError(
                "A sheet name has 1 to 31 characters and no \\ / ? * [ ] :".into(),
            ));
        }
        if self.sheet_index(name).is_some_and(|i| i != sheet) {
            return Err(OfficeError(format!(
                "There is already a sheet named {name}."
            )));
        }
        let from = std::mem::replace(&mut self.sheets[sheet].name, name.to_string());
        for s in &mut self.sheets {
            for cell in s.cells.values_mut() {
                if let Some(f) = &cell.formula {
                    cell.formula = Some(formula::rename_in_formula(f, &from, Some(name)));
                }
            }
        }
        for n in &mut self.names {
            n.formula = formula::rename_in_formula(&n.formula, &from, Some(name));
        }
        self.changes.push(Change::Rename {
            from,
            to: name.to_string(),
        });
        Ok(())
    }

    /// The block of filled rows around a cell, up to the empty rows above
    /// and below it (what Excel sorts and filters).
    pub fn region(&self, sheet: usize, row: u32, col: u32) -> Option<Area> {
        let s = self.sheets.get(sheet)?;
        let filled = |r: u32| {
            s.cells
                .range((r, 0)..(r + 1, 0))
                .any(|(_, c)| c.value != Value::Empty || c.formula.is_some())
        };
        if !filled(row) {
            return None;
        }
        let mut top = row;
        while top > 0 && filled(top - 1) {
            top -= 1;
        }
        let mut bottom = row;
        while bottom < formula::MAX_ROW && filled(bottom + 1) {
            bottom += 1;
        }
        let cols = s
            .cells
            .range((top, 0)..(bottom + 1, 0))
            .filter(|(_, c)| c.value != Value::Empty || c.formula.is_some())
            .map(|((_, c), _)| *c);
        let (left, right) = cols.fold((col, col), |(a, b), c| (a.min(c), b.max(c)));
        Some(Area {
            top,
            left,
            bottom,
            right,
        })
    }

    /// Whether the first row of a block looks like a header: all text, and
    /// bold or above rows that are not all text.
    pub fn has_header(&self, sheet: usize, area: &Area) -> bool {
        let s = &self.sheets[sheet];
        let first: Vec<&Cell> = (area.left..=area.right)
            .filter_map(|c| s.cells.get(&(area.top, c)))
            .filter(|c| c.value != Value::Empty)
            .collect();
        let all_text = !first.is_empty()
            && first
                .iter()
                .all(|c| matches!(c.value, Value::Text(_)) && c.formula.is_none());
        if !all_text {
            return false;
        }
        let bold = first.iter().any(|c| {
            self.styles
                .bold
                .get(c.style as usize)
                .copied()
                .unwrap_or(false)
        });
        let below_not_text = (area.top + 1..=area.bottom).any(|r| {
            (area.left..=area.right)
                .any(|c| !matches!(s.value(r, c), Value::Text(_) | Value::Empty))
        });
        bold || below_not_text
    }

    /// Sorts the rows of the block around a cell by that cell's column
    /// (a header row stays on top; empty cells go last). Returns the rows
    /// sorted.
    pub fn sort(&mut self, sheet: usize, row: u32, col: u32, descending: bool) -> Result<Area> {
        let Some(mut area) = self.region(sheet, row, col) else {
            return Err(OfficeError("There is nothing to sort here.".into()));
        };
        if self.has_header(sheet, &area) {
            area.top += 1;
        }
        if area.top > area.bottom {
            return Err(OfficeError("There is nothing to sort.".into()));
        }
        let s = &self.sheets[sheet];
        if s.merges
            .iter()
            .any(|m| m.bottom >= area.top && m.top <= area.bottom)
        {
            return Err(OfficeError(
                "Rows with merged cells cannot be sorted. Unmerge them first.".into(),
            ));
        }
        let mut order: Vec<u32> = (area.top..=area.bottom).collect();
        order.sort_by(|a, b| {
            let x = s.value(*a, col);
            let y = s.value(*b, col);
            match (x, y) {
                (Value::Empty, Value::Empty) => std::cmp::Ordering::Equal,
                (Value::Empty, _) => std::cmp::Ordering::Greater,
                (_, Value::Empty) => std::cmp::Ordering::Less,
                _ if descending => formula::compare(y, x),
                _ => formula::compare(x, y),
            }
        });
        let s = &mut self.sheets[sheet];
        let mut moved: Vec<((u32, u32), Cell)> = Vec::new();
        let mut infos = Vec::new();
        for (new_row, old_row) in (area.top..).zip(order.iter().copied()) {
            let keys: Vec<(u32, u32)> = s
                .cells
                .range((old_row, area.left)..=(old_row, area.right))
                .map(|(k, _)| *k)
                .collect();
            for k in keys {
                if let Some(mut c) = s.cells.remove(&k) {
                    if let Some(f) = &c.formula {
                        c.formula =
                            Some(formula::move_formula(f, new_row as i64 - old_row as i64, 0));
                    }
                    moved.push(((new_row, k.1), c));
                }
            }
            infos.push((new_row, s.rows.remove(&old_row)));
        }
        for (k, c) in moved {
            s.cells.insert(k, c);
        }
        for (r, info) in infos {
            if let Some(i) = info {
                s.rows.insert(r, i);
            }
        }
        self.recalc();
        Ok(area)
    }

    /// Shows only the rows of the block around a cell whose value in that
    /// cell's column (as shown) is one of `values`. The block needs a
    /// header row, which stays.
    pub fn filter(&mut self, sheet: usize, row: u32, col: u32, values: Vec<String>) -> Result<()> {
        let Some(area) = self.region(sheet, row, col) else {
            return Err(OfficeError("There is nothing to filter here.".into()));
        };
        if !self.has_header(sheet, &area) {
            return Err(OfficeError(
                "Filtering needs a header row on top of the data. Add a row with column names first.".into(),
            ));
        }
        self.sheets[sheet].filter = Some(Filter { area, col, values });
        Ok(())
    }

    /// Shows all rows again.
    pub fn clear_filter(&mut self, sheet: usize) {
        self.sheets[sheet].filter = None;
    }

    /// Works out every formula again. A formula using something not worked
    /// out here keeps the value saved with the file.
    pub fn recalc(&mut self) {
        let values = {
            let wb = &*self;
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(256 << 20)
                    .spawn_scoped(scope, || Calc::new(wb).all())
                    .ok()
                    .and_then(|h| h.join().ok())
            })
        };
        let Some(values) = values else { return };
        for ((s, r, c), v) in values {
            if let Some(cell) = self.sheets[s].cells.get_mut(&(r, c)) {
                cell.value = v;
            }
        }
    }

    /// The charts on a sheet and where they sit, drawn from the current
    /// cell values.
    pub fn charts(&self, sheet: usize) -> Vec<(crate::chart::Chart, crate::chart::Place)> {
        xlsx::charts(self, sheet)
    }

    /// Where a chart sits on its sheet, in points from the top-left corner
    /// of cell A1 (from the top-right corner on a right-to-left sheet):
    /// left, top, width, height.
    pub fn chart_rect(&self, sheet: usize, place: &crate::chart::Place) -> [f32; 4] {
        let Some(s) = self.sheets.get(sheet) else {
            return [0.0, 0.0, 360.0, 216.0];
        };
        // Same sizes as the app's grid: characters * 7 + 5 pixels, rows
        // 15 points, pixels at 96 per inch.
        let col_w = |c: u32| -> f32 {
            match s.width(c) {
                None => 48.0,
                Some(w) if w <= 0.0 => 0.0,
                Some(w) => (w as f32 * 7.0 + 5.0).round() * 0.75,
            }
        };
        let row_h = |r: u32| -> f32 {
            match s.rows.get(&r) {
                Some(info) if info.hidden => 0.0,
                Some(RowInfo {
                    height: Some(h), ..
                }) => *h as f32,
                _ => 15.0,
            }
        };
        let x_of = |c: u32, off: f32| (0..c.min(16_384)).map(col_w).sum::<f32>() + off;
        let y_of = |r: u32, off: f32| (0..r.min(1_048_576)).map(row_h).sum::<f32>() + off;
        let (c0, r0, dx, dy) = place.from;
        let (x, y) = (x_of(c0, dx), y_of(r0, dy));
        let (w, h) = match (place.to, place.size) {
            (Some((c1, r1, dx1, dy1)), _) => (x_of(c1, dx1) - x, y_of(r1, dy1) - y),
            (None, Some(size)) => size,
            (None, None) => (360.0, 216.0),
        };
        [x, y, w.max(20.0), h.max(20.0)]
    }

    /// Writes the workbook as an Excel file.
    pub fn to_xlsx(&self) -> Result<Vec<u8>> {
        xlsx::write(self)
    }

    /// Writes one sheet as CSV text, values as shown.
    pub fn to_csv(&self, sheet: usize, delimiter: char, bom: bool) -> Vec<u8> {
        csv::write(self, sheet, delimiter, bom)
    }
}

/// Works out formulas with memory of what is done and what is under way.
struct Calc<'a> {
    wb: &'a Workbook,
    done: RefCell<HashMap<(usize, u32, u32), Value>>,
    busy: RefCell<HashSet<(usize, u32, u32)>>,
    now: f64,
}

impl<'a> Calc<'a> {
    fn new(wb: &'a Workbook) -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        Self {
            wb,
            done: RefCell::default(),
            busy: RefCell::default(),
            now: secs / 86_400.0 + 25_569.0,
        }
    }

    fn all(self) -> HashMap<(usize, u32, u32), Value> {
        for (s, sheet) in self.wb.sheets.iter().enumerate() {
            for (&(r, c), cell) in &sheet.cells {
                if cell.formula.is_some() {
                    let _ = self.cell(s, r, c);
                }
            }
        }
        self.done.into_inner()
    }
}

impl Context for Calc<'_> {
    fn cell(&self, sheet: usize, row: u32, col: u32) -> std::result::Result<Value, Unsupported> {
        let Some(cell) = self
            .wb
            .sheets
            .get(sheet)
            .and_then(|s| s.cells.get(&(row, col)))
        else {
            return Ok(Value::Empty);
        };
        let Some(f) = &cell.formula else {
            return Ok(cell.value.clone());
        };
        let key = (sheet, row, col);
        if let Some(v) = self.done.borrow().get(&key) {
            return Ok(v.clone());
        }
        if !self.busy.borrow_mut().insert(key) {
            // A loop of formulas: keep what the file had.
            return Ok(cell.value.clone());
        }
        let worked = formula::parse(f)
            .ok_or(Unsupported)
            .and_then(|e| formula::evaluate(&e, sheet, self));
        let value = match worked {
            Ok(Value::Empty) => Value::Number(0.0),
            Ok(v) => v,
            Err(Unsupported) => cell.value.clone(),
        };
        self.busy.borrow_mut().remove(&key);
        self.done.borrow_mut().insert(key, value.clone());
        Ok(value)
    }

    fn sheet(&self, name: &str) -> Option<usize> {
        self.wb.sheet_index(name)
    }

    fn used(&self, sheet: usize) -> (u32, u32) {
        self.wb.sheets.get(sheet).map_or((0, 0), Sheet::size)
    }

    fn name(&self, name: &str, sheet: usize) -> Option<String> {
        let local = self
            .wb
            .names
            .iter()
            .find(|n| n.sheet == Some(sheet) && n.name.eq_ignore_ascii_case(name));
        local
            .or_else(|| {
                self.wb
                    .names
                    .iter()
                    .find(|n| n.sheet.is_none() && n.name.eq_ignore_ascii_case(name))
            })
            .map(|n| n.formula.clone())
    }

    fn now(&self) -> f64 {
        self.now
    }
}
