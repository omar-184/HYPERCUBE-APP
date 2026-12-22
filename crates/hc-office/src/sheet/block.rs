//! Blocks of cells: copied, moved, pasted and cleared.
//!
//! A copied formula moves its relative references, as in Excel. A moved
//! (cut) block takes the references to it along, in cells and in defined
//! names; charts and conditional formats keep pointing where they did.

use super::formula::{self, MAX_COL, MAX_ROW, Moved};
use super::{Area, Cell, Value, Workbook, csv, parse_input};
use crate::{OfficeError, Result};

/// The most cells one paste or fill writes.
const MAX_CELLS: u64 = 1_000_000;

/// A copied block of cells.
#[derive(Debug, Clone)]
pub struct Block {
    /// Where it was copied from.
    pub area: Area,
    /// The sheet it was copied from.
    sheet: u32,
    /// The rows copied (rows hidden by a filter are left out).
    rows: Vec<u32>,
    /// The cells that hold something: row in `rows`, column from the left.
    cells: Vec<(u32, u32, Cell)>,
}

fn no_sheet() -> OfficeError {
    OfficeError("no such sheet".into())
}

fn off_sheet() -> OfficeError {
    OfficeError("There is no room for this here: it would run off the sheet.".into())
}

/// The block of `rows` by `cols` cells with its first cell at `row`, `col`.
fn block_at(row: u32, col: u32, rows: u64, cols: u64) -> Result<Area> {
    if rows * cols > MAX_CELLS {
        return Err(OfficeError("That is too many cells at once.".into()));
    }
    let bottom = u64::from(row) + rows.max(1) - 1;
    let right = u64::from(col) + cols.max(1) - 1;
    match (u32::try_from(bottom), u32::try_from(right)) {
        (Ok(bottom), Ok(right)) if bottom <= MAX_ROW && right <= MAX_COL => Ok(Area {
            top: row,
            left: col,
            bottom,
            right,
        }),
        _ => Err(off_sheet()),
    }
}

impl Workbook {
    /// Whether a sheet holds cells that can be changed.
    fn check_cells(&self, sheet: usize) -> Result<()> {
        match self.sheets.get(sheet) {
            None => Err(no_sheet()),
            Some(s) if s.kept.is_some() => Err(OfficeError(
                "This sheet is a chart; it has no cells.".into(),
            )),
            Some(_) => Ok(()),
        }
    }

    /// The part of an area that holds cells.
    fn used_part(&self, sheet: usize, area: Area) -> Option<Area> {
        let (rows, cols) = self.sheets.get(sheet)?.size();
        let bottom = area.bottom.min(rows.checked_sub(1)?);
        let right = area.right.min(cols.checked_sub(1)?);
        (area.top <= bottom && area.left <= right).then_some(Area {
            bottom,
            right,
            ..area
        })
    }

    /// The area itself, or for whole rows and columns only the part that
    /// holds cells.
    fn worth_keeping(&self, sheet: usize, area: Area) -> Area {
        let cells =
            (u64::from(area.bottom - area.top) + 1) * (u64::from(area.right - area.left) + 1);
        if cells <= 100_000 {
            return area;
        }
        self.used_part(sheet, area).unwrap_or(Area {
            bottom: area.top,
            right: area.left,
            ..area
        })
    }

    /// Copies a block. Rows a filter hides are left out.
    pub fn copy_block(&self, sheet: usize, area: Area) -> Result<Block> {
        self.check_cells(sheet)?;
        let s = &self.sheets[sheet];
        let part = self.worth_keeping(sheet, area);
        let rows: Vec<u32> = (part.top..=part.bottom)
            .filter(|r| s.filter.is_none() || !s.row_hidden(*r, self))
            .collect();
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (&(_, c), cell) in s.cells.range((*r, part.left)..=(*r, part.right)) {
                cells.push((i as u32, c - part.left, cell.clone()));
            }
        }
        Ok(Block {
            area: part,
            sheet: s.id,
            rows,
            cells,
        })
    }

    /// A block as text for other apps: cells as shown, tabs between
    /// columns, one line a row.
    pub fn block_text(&self, sheet: usize, area: Area) -> String {
        let Some(s) = self.sheets.get(sheet) else {
            return String::new();
        };
        let Some(part) = self.used_part(sheet, area) else {
            return String::new();
        };
        let mut lines = Vec::new();
        for r in part.top..=part.bottom {
            if s.filter.is_some() && s.row_hidden(r, self) {
                continue;
            }
            let line: Vec<String> = (part.left..=part.right)
                .map(|c| {
                    let t = self.shown(sheet, r, c);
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

    /// Pastes a copied block with its looks and formulas. When `into` is a
    /// whole number of blocks high and wide it is filled with them; else
    /// one block goes at its first cell. Returns what was written.
    pub fn paste_block(&mut self, sheet: usize, into: Area, block: &Block) -> Result<Area> {
        self.check_cells(sheet)?;
        let high = block.rows.len().max(1) as u64;
        let wide = u64::from(block.area.right - block.area.left) + 1;
        let (into_h, into_w) = (
            u64::from(into.bottom - into.top) + 1,
            u64::from(into.right - into.left) + 1,
        );
        let (down, across) = if into_h.is_multiple_of(high) && into_w.is_multiple_of(wide) {
            (into_h / high, into_w / wide)
        } else {
            (1, 1)
        };
        let area = block_at(into.top, into.left, high * down, wide * across)?;
        let s = &mut self.sheets[sheet];
        remove(s, area);
        for d in 0..down {
            for a in 0..across {
                for (r, c, cell) in &block.cells {
                    let row = area.top + (d * high) as u32 + r;
                    let col = area.left + (a * wide) as u32 + c;
                    let mut cell = cell.clone();
                    if let Some(f) = &cell.formula {
                        cell.formula = Some(formula::move_formula(
                            f,
                            i64::from(row) - i64::from(block.rows[*r as usize]),
                            i64::from(col) - i64::from(block.area.left + c),
                        ));
                    }
                    cell.f_attrs.clear();
                    cell.keep.clear();
                    s.cells.insert((row, col), cell);
                }
            }
        }
        self.recalc();
        Ok(area)
    }

    /// Moves a block (cut and paste): its formulas stay as they are, and
    /// the references to it follow it. Returns where it went.
    pub fn move_block(
        &mut self,
        from: usize,
        area: Area,
        to: usize,
        row: u32,
        col: u32,
    ) -> Result<Area> {
        self.check_cells(from)?;
        self.check_cells(to)?;
        let part = self.worth_keeping(from, area);
        let dest = block_at(
            row,
            col,
            u64::from(part.bottom - part.top) + 1,
            u64::from(part.right - part.left) + 1,
        )?;
        if from == to && dest == part {
            return Ok(dest);
        }
        let taken = remove(&mut self.sheets[from], part);
        remove(&mut self.sheets[to], dest);
        let names: Vec<String> = self.sheets.iter().map(|s| s.name.clone()).collect();
        for ((r, c), mut cell) in taken {
            if from != to
                && let Some(f) = &cell.formula
            {
                cell.formula = Some(formula::name_home(f, &names[from]));
            }
            cell.f_attrs.clear();
            cell.keep.clear();
            self.sheets[to]
                .cells
                .insert((r - part.top + dest.top, c - part.left + dest.left), cell);
        }
        let moved = Moved {
            from: &names[from],
            to: &names[to],
            area: (part.top, part.left, part.bottom, part.right),
            rows: i64::from(dest.top) - i64::from(part.top),
            cols: i64::from(dest.left) - i64::from(part.left),
        };
        for (i, s) in self.sheets.iter_mut().enumerate() {
            for cell in s.cells.values_mut() {
                if let Some(f) = &cell.formula {
                    cell.formula = Some(formula::follow_moved(f, &names[i], moved));
                }
            }
        }
        for n in &mut self.names {
            let home = n
                .sheet
                .and_then(|i| names.get(i))
                .map_or("", String::as_str);
            n.formula = formula::follow_moved(&n.formula, home, moved);
        }
        self.recalc();
        Ok(dest)
    }

    /// The sheet a block was copied from, if it is still there.
    pub fn block_sheet(&self, block: &Block) -> Option<usize> {
        self.sheets.iter().position(|s| s.id == block.sheet)
    }

    /// Pastes text from another app: tabs between columns, one line a row.
    /// Each piece is read as if it were typed; cells keep their looks. One
    /// value fills all of `into`. Returns what was written.
    pub fn paste_text(&mut self, sheet: usize, into: Area, text: &str) -> Result<Area> {
        self.check_cells(sheet)?;
        let rows = csv::rows(text, '\t');
        let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
        if wide == 0 {
            return Err(OfficeError("There is nothing to paste.".into()));
        }
        let one = rows.len() == 1 && wide == 1;
        let area = if one {
            block_at(
                into.top,
                into.left,
                u64::from(into.bottom - into.top) + 1,
                u64::from(into.right - into.left) + 1,
            )?
        } else {
            block_at(into.top, into.left, rows.len() as u64, wide as u64)?
        };
        for r in area.top..=area.bottom {
            for c in area.left..=area.right {
                let (y, x) = if one {
                    (0, 0)
                } else {
                    ((r - area.top) as usize, (c - area.left) as usize)
                };
                let typed = rows
                    .get(y)
                    .and_then(|row| row.get(x))
                    .map_or("", String::as_str);
                let (mut value, mut f) = parse_input(typed);
                // Not a formula after all: keep it as the text it is.
                if f.as_deref().is_some_and(|f| formula::parse(f).is_none()) {
                    value = Value::Text(typed.to_string());
                    f = None;
                }
                put(&mut self.sheets[sheet], r, c, value, f);
            }
        }
        self.recalc();
        Ok(area)
    }

    /// Empties the cells of a block (their looks stay). Rows a filter
    /// hides are left alone.
    pub fn clear_block(&mut self, sheet: usize, area: Area) -> Result<()> {
        self.check_cells(sheet)?;
        let s = &self.sheets[sheet];
        let keys: Vec<(u32, u32)> = s
            .cells
            .range((area.top, 0)..=(area.bottom, MAX_COL))
            .map(|(k, _)| *k)
            .filter(|(r, c)| {
                area.contains(*r, *c) && (s.filter.is_none() || !s.row_hidden(*r, self))
            })
            .collect();
        for (r, c) in keys {
            put(&mut self.sheets[sheet], r, c, Value::Empty, None);
        }
        self.recalc();
        Ok(())
    }
}

/// Takes the cells of an area off a sheet.
fn remove(s: &mut super::Sheet, area: Area) -> Vec<((u32, u32), Cell)> {
    let keys: Vec<(u32, u32)> = s
        .cells
        .range((area.top, 0)..=(area.bottom, MAX_COL))
        .map(|(k, _)| *k)
        .filter(|(r, c)| area.contains(*r, *c))
        .collect();
    keys.into_iter()
        .filter_map(|k| s.cells.remove(&k).map(|cell| (k, cell)))
        .collect()
}

/// Puts a value or formula in a cell, keeping its look.
pub(super) fn put(s: &mut super::Sheet, row: u32, col: u32, value: Value, f: Option<String>) {
    let cell = s.cells.entry((row, col)).or_default();
    cell.value = value;
    cell.formula = f;
    cell.f_attrs.clear();
    if cell.value == Value::Empty
        && cell.formula.is_none()
        && cell.style == 0
        && cell.keep.is_empty()
    {
        s.cells.remove(&(row, col));
    }
}
