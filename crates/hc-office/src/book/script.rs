//! The parts of [`Book`] that `hc office` works by: places given as text,
//! and rows, columns, sheets and blocks changed without a screen.

use gridcraft_core::{RangeRef, col_to_letters};
use gridcraft_engine::selection;
use serde_json::json;

use super::{Book, area, at, tools};
use crate::word::Copied;
use crate::{OfficeError, Result};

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

/// Column letters for a 0-based column: 0 is A, 26 is AA.
pub fn col_name(col: u32) -> String {
    col_to_letters(col)
}

/// The address of a cell, like `B3`.
pub fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", col_name(col), row + 1)
}

/// Reads an address like `B3` or `$B$3` into (row, column).
pub fn parse_cell(text: &str) -> Option<(u32, u32)> {
    let a = Area::parse(text)?;
    ((a.top, a.left) == (a.bottom, a.right) && !text.contains(':')).then_some((a.top, a.left))
}

impl Area {
    /// Whether a cell is inside.
    pub fn contains(&self, row: u32, col: u32) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }

    /// Written like `A1:C4`.
    pub fn text(&self) -> String {
        let first = cell_name(self.top, self.left);
        if (self.top, self.left) == (self.bottom, self.right) {
            first
        } else {
            format!("{first}:{}", cell_name(self.bottom, self.right))
        }
    }

    /// Reads `A1:C4`, or one cell.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().replace('$', "").to_uppercase();
        // Whole rows and columns are not blocks here.
        let cell = |t: &str| {
            t.starts_with(|c: char| c.is_ascii_uppercase())
                && t.ends_with(|c: char| c.is_ascii_digit())
        };
        if !text.split(':').all(cell) {
            return None;
        }
        RangeRef::parse(&text).map(area)
    }
}

impl Book {
    /// The number of the sheet with this name, whatever its capitals.
    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.tabs()
            .iter()
            .position(|t| t.name.to_lowercase() == name)
    }

    /// How many formulas the sheet in view holds.
    pub fn formulas(&self) -> usize {
        let cells = self.sheet().cells.iter();
        cells.filter(|(_, c)| c.formula.is_some()).count()
    }

    /// Types in a cell of the sheet in view.
    pub fn set(&mut self, row: u32, col: u32, text: &str) -> Result<()> {
        self.pick(row, col);
        self.enter(text)
    }

    /// Adds an empty sheet at the end and shows it.
    pub fn add_sheet(&mut self, name: &str) -> Result<()> {
        let end = self.tabs().len();
        self.run("home.insertSheet", json!({ "before": end }))
            .map_err(tools::plainly)?;
        self.go_to(end);
        self.act(&format!("sheet-name:{name}"))
    }

    /// Whether the cells of the sheet in view are filtered.
    pub fn filtered(&self) -> bool {
        self.sheet().autofilter.is_some()
    }

    /// Whether a filter hides a row.
    pub fn row_hidden(&self, row: u32) -> bool {
        self.sheet().is_row_filtered(row)
    }

    /// The filled block around a cell.
    pub fn region(&self, row: u32, col: u32) -> Area {
        area(selection::current_region(self.sheet(), at(row, col)))
    }

    /// A block as text: tabs between columns, one line a row, without the
    /// rows a filter hides.
    pub fn block_text(&self, block: Area) -> String {
        let (rows, cols) = self.size();
        let mut lines = Vec::new();
        for r in block.top..=block.bottom.min(rows.max(1) - 1) {
            if self.row_hidden(r) {
                continue;
            }
            let line: Vec<String> = (block.left..=block.right.min(cols.max(1) - 1))
                .map(|c| {
                    let t = self.text(r, c);
                    if t.contains(['\t', '\n', '\r', '"']) {
                        format!("\"{}\"", t.replace('"', "\"\""))
                    } else {
                        t
                    }
                })
                .collect();
            lines.push(line.join("\t"));
        }
        lines.join("\n")
    }

    /// Copies (or moves) a block of the sheet in view to a place on any
    /// sheet, which is then in view. Returns what was written.
    pub fn send(&mut self, from: Area, cut: bool, sheet: usize, to: Area) -> Result<Area> {
        self.pick_area(from);
        let copied = self.copy(cut)?;
        self.go_to(sheet);
        self.pick_area(to);
        self.paste(&copied)?;
        Ok(self.block())
    }

    /// Pastes text with tabs between columns, each value as if typed.
    pub fn paste_text(&mut self, to: Area, text: &str) -> Result<Area> {
        if text.trim().is_empty() {
            return Err(OfficeError("There is nothing to paste.".into()));
        }
        self.pick_area(to);
        self.paste(&Copied {
            text: text.to_string(),
            html: String::new(),
        })?;
        Ok(self.block())
    }
}
