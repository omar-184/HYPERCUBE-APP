//! Excel files edited on the sheet: typing in cells, formulas, looks,
//! charts, tables and every other tool, in place.
//!
//! The work is done by GridCraft's engine (see docs/specs/v0.4.md). This
//! module is the only place that knows it: the app and the `hc` command
//! speak of sheets, rows and columns counted from 0, and the plain actions
//! named in [`Book::act`]. Sizes on the sheet are in pixels at 96 to the
//! inch, as Excel counts them, from the corner where the sheet starts: the
//! top left, or the top right of a right-to-left sheet.

mod axes;
mod careful;
mod cells;
mod debug;
mod draw;
mod maps;
mod models;
mod pages;
mod pivot_parts;
mod pivot_slicers;
mod python;
mod queries;
mod query_data;
mod query_place;
#[cfg(test)]
mod query_tests;
mod ruler;
mod slicers;
mod spelling;

use std::sync::{Arc, OnceLock};

use gridcraft_core::{CellRef, RangeRef, Value as Held};
use gridcraft_engine::{DocState, Session, Trust, UiRequest, display, io, selection};
use gridcraft_model::{Color, HAlign, Sheet, Underline, VAlign, Visibility, Workbook};
use serde_json::{Value, json};

use crate::tools::{self, Raw, Tool};
use crate::word::Copied;
use crate::{OfficeError, Result};

mod plain;
mod plots;
mod script;
mod typed;
pub use crate::tools::grid::FORMATS;
pub use careful::{FilterValue, Lost};
pub use cells::{Border, Line, Shown, Side, Upright};
pub use debug::{Go, Run, Stand, Step};
pub use draw::{Note, Object};
pub use pages::{Page, Paging, Paper, Words};
pub use plain::Table;
pub use queries::Query;
pub(crate) use query_data::parts_of;
pub use ruler::Margin;
pub use script::{Area, cell_name, col_name, parse_cell};
pub use typed::{month_first, set_month_first};

/// The most rows a sheet has.
pub const ROWS: u32 = gridcraft_core::MAX_ROWS;
/// The most columns a sheet has.
pub const COLS: u32 = gridcraft_core::MAX_COLS;

/// A sheet's tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    /// Its name.
    pub name: String,
    /// The colour of its tab, if it was given one.
    pub color: Option<[u8; 3]>,
    /// Not shown among the tabs.
    pub hidden: bool,
}

/// How the current sheet is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Its first column is on the right.
    pub rtl: bool,
    /// Lines between the cells.
    pub gridlines: bool,
    /// Row numbers and column letters.
    pub headings: bool,
    /// Rows and columns that stay in place while the rest scrolls.
    pub frozen: (u32, u32),
    /// Size on screen, in percent.
    pub zoom: u16,
}

/// What the toolbar shows about the active cell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    /// The font's name.
    pub font: String,
    /// Its size in points.
    pub size: f32,
    /// Thick letters.
    pub bold: bool,
    /// Slanted letters.
    pub italic: bool,
    /// A line under the letters.
    pub underline: bool,
    /// A line through the letters.
    pub strike: bool,
    /// Text goes on to a new line at the cell's side.
    pub wrap: bool,
    /// Where the text is, when that was chosen.
    pub side: Option<Side>,
    /// Its number format, as Excel writes it: `0.00`.
    pub format: String,
    /// The cell is part of a merged one.
    pub merged: bool,
    /// The sheet has a filter, or the table the cell is in has.
    pub filtered: bool,
}

/// The sums the status line shows for a block.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sums {
    /// Cells that hold something.
    pub count: usize,
    /// Those that hold a number.
    pub numbers: usize,
    /// Their sum.
    pub sum: f64,
}

/// The actions [`Book::act`] knows, for the help text and the toolbar.
pub const ACTIONS: &[&str] = &[
    "today",
    "now",
    "undo",
    "redo",
    "bold",
    "italic",
    "underline",
    "strike",
    "left",
    "center",
    "right",
    "top",
    "middle",
    "bottom",
    "wrap",
    "merge",
    "bigger",
    "smaller",
    "font:NAME",
    "size:POINTS",
    "color:RRGGBB",
    "fill:RRGGBB",
    "borders:all",
    "format:0.00",
    "percent",
    "comma",
    "more-decimals",
    "fewer-decimals",
    "sum",
    "row-add",
    "row-del",
    "col-add",
    "col-del",
    "sort-up",
    "sort-down",
    "filter",
    "clear-filter",
    "clear",
    "clear-looks",
    "freeze",
    "sheet-add",
    "sheet-del",
    "sheet-name:NAME",
    "rtl",
    "chart:column",
    "table",
    "comment:TEXT",
    "link:ADDRESS",
    "picture:FILE",
];

/// An open workbook.
pub struct Book {
    s: Session,
    /// The change count at the last save.
    saved: u64,
    /// The object the tools for objects are for.
    chosen: Option<u32>,
    /// The file's password, which it is saved with.
    password: Option<String>,
    /// For a file opened from CSV: whether it began with the mark that says
    /// the text is Unicode.
    csv_bom: Option<bool>,
    /// The text last copied here, which the engine pastes with its formulas
    /// and looks.
    copied: Option<String>,
    /// The macro being debugged.
    debug: Option<debug::Run>,
    /// The files queries may read: the person picked them, or said yes.
    allowed: std::collections::HashSet<String>,
}

/// What a tool wants typed in the cell in view, before the person goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typing {
    /// Start with this in the cell: `=VLOOKUP(`.
    Start(String),
    /// Put this where the caret is.
    Insert(String),
}

fn fail(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

fn at(row: u32, col: u32) -> CellRef {
    CellRef::new(row, col)
}

fn range(area: Area) -> RangeRef {
    RangeRef::new(at(area.top, area.left), at(area.bottom, area.right))
}

fn area(r: RangeRef) -> Area {
    Area {
        top: r.start.row,
        left: r.start.col,
        bottom: r.end.row,
        right: r.end.col,
    }
}

/// Whether a file with this name can be locked with a password.
fn can_lock(name: &str) -> bool {
    let name = name.to_lowercase();
    [".xlsx", ".xlsm", ".xltx", ".xltm"]
        .iter()
        .any(|end| name.ends_with(end))
}

impl Book {
    /// Opens a workbook from its bytes: .xlsx, .xlsm, .xls, .ods, .csv or
    /// .tsv. `password` is for one that has it, and is then saved with it
    /// again; [`crate::asks_password`] tells whether an error is that one is
    /// needed.
    pub fn open(name: &str, bytes: &[u8], password: Option<&str>) -> Result<Self> {
        if let Some(made) = plain::open(name, bytes) {
            return made;
        }
        // The engine takes any bytes for text, and shows pages of signs.
        if name.to_lowercase().ends_with(".xls")
            && !bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
            && !bytes.starts_with(b"PK")
            && bytes.iter().take(4096).any(|b| *b == 0)
            // The oldest ones (Excel 2 to 4) start with this record.
            && !matches!(bytes, [0x09, 0x00 | 0x02 | 0x04 | 0x08, ..])
        {
            return Err(OfficeError(crate::DAMAGED.into()));
        }
        crate::package::check_size(bytes)?;
        let locked = craft_offcrypto::is_encrypted(bytes);
        // A file with maps, or what is under the password of one, as the
        // engine can read it.
        let under = (locked.then_some(password).flatten())
            .and_then(|p| craft_offcrypto::decrypt(bytes, Some(p)).ok());
        let bare = crate::models::parts::open(under.as_deref().unwrap_or(bytes));
        let plain = bare.as_deref().or(under.as_deref());
        let (ready, kept) = maps::open(plain.unwrap_or(bytes)).unzip();
        let of_file = ready.as_deref().or(bare.as_deref()).unwrap_or(bytes);
        let (mut wb, _) = io::open_bytes_with_password(name, of_file, password).map_err(|e| {
            let text = e.to_string();
            if text.contains(io::WRONG_PASSWORD) {
                OfficeError(crate::WRONG_PASSWORD.into())
            } else if text.contains(io::PASSWORD_REQUIRED) {
                OfficeError(crate::NEEDS_PASSWORD.into())
            } else {
                crate::unreadable(&text)
            }
        })?;
        axes::read(&mut wb);
        maps::read(&mut wb, &kept.unwrap_or_default());
        let open = plain.unwrap_or(bytes);
        slicers::read(&mut wb, open);
        pivot_parts::read(&mut wb, open);
        let mut book = Self::of(name, wb, Trust::FromFile);
        book.password = password.filter(|_| locked).map(str::to_string);
        Ok(book)
    }

    fn of(name: &str, wb: Workbook, trust: Trust) -> Self {
        let mut s = Session::new();
        s.prefs.user_name = crate::author::name();
        // How dates look, and how formulas read them.
        let region = if month_first() { "en-US" } else { "en-GB" };
        s.set_region(region).ok();
        // Files written by programs, not by a spreadsheet, hold formulas
        // without their results: those are worked out now.
        let unknown = wb.sheets.iter().any(|sheet| {
            sheet
                .cells
                .iter()
                .any(|(_, c)| c.formula.is_some() && c.value == Held::Empty)
        });
        let make = if unknown {
            DocState::new
        } else {
            DocState::from_saved
        };
        s.add_document(make(wb, None, name.into(), trust));
        let mut book = Self {
            s,
            saved: 0,
            chosen: None,
            password: None,
            csv_bom: None,
            copied: None,
            debug: None,
            allowed: Default::default(),
        };
        book.mark_saved();
        book
    }

    /// A new workbook with one empty sheet, running from right to left when
    /// `rtl`.
    pub fn blank(rtl: bool) -> Self {
        let mut wb = Workbook::new();
        if let Some(first) = wb.sheets.first_mut() {
            let first = Arc::make_mut(first);
            first.right_to_left = rtl;
            if rtl {
                first.name = "ورقة1".into();
            }
        }
        Self::of("new.xlsx", wb, Trust::Local)
    }

    /// The sheet in view as comma-separated text, to read it (not to save
    /// it: that is [`Book::to_bytes`], which keeps a password).
    pub fn to_csv(&self) -> String {
        self.delimited(',')
    }

    /// The file as .xlsx bytes, or in the kind its name's ending says:
    /// .xlsm, .xltx, .xltm, .csv, .tsv, .html, .json. A file with a
    /// password is locked with it again, and refused where that cannot be.
    pub fn to_bytes(&self, name: &str) -> Result<Vec<u8>> {
        if self.is_debugging() {
            return Err(OfficeError(debug::BUSY.into()));
        }
        if self.password.is_some() && !can_lock(name) {
            return Err(OfficeError(
                "This kind of file cannot hold a password. Save it as .xlsx or .xlsm, \
                 or take the password off first."
                    .into(),
            ));
        }
        if plain::is_plain(name) {
            return Ok(self.plain_bytes(name));
        }
        let wb = self.wb();
        // The engine's own kind of file holds everything as it is.
        let ready = (!name.to_lowercase().ends_with(".json"))
            .then(|| pivot_parts::prepare(wb))
            .flatten();
        let made = io::save_bytes(ready.as_ref().unwrap_or(wb), name).map_err(fail)?;
        let mut plain = slicers::write(wb, maps::write(wb, axes::write(wb, made)?)?)?;
        if let Some(ready) = &ready {
            plain = pivot_parts::write(wb, ready, plain)?;
        }
        plain = crate::models::parts::save(plain)?;
        match &self.password {
            Some(password) => craft_offcrypto::encrypt(&plain, password).map_err(fail),
            None => Ok(plain),
        }
    }

    /// Every sheet on its pages, as a PDF. A number too long for its column
    /// is not printed as ######: the column is wider on paper.
    pub fn to_pdf(&mut self) -> Result<Vec<u8>> {
        let mut wb = self.wb().clone();
        for i in 0..wb.sheets.len() {
            plain::fit_numbers(&mut wb, i);
        }
        let title = self.doc().title.clone();
        let mut paper = Self::of(&title, wb, Trust::Local);
        paper.put_on_paper();
        let done = paper.run("file.exportPdf", json!({ "sheets": "all" }))?;
        let pdf = (done["base64"].as_str())
            .and_then(io::base64_decode)
            .ok_or_else(|| OfficeError("There is nothing to print.".into()))?;
        hc_pdf::name_joined_shapes(pdf).map_err(|e| OfficeError(e.to_string()))
    }

    /// Whether the file is saved with a password.
    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }

    /// Saves the file with this password from now on, or without one.
    pub fn set_password(&mut self, password: Option<&str>) {
        self.password = password.filter(|p| !p.is_empty()).map(str::to_string);
        // Saving is what puts it in the file.
        self.saved = u64::MAX;
    }

    fn doc(&self) -> &DocState {
        // A session is only made with a workbook in it, and never closes it.
        self.s.active().expect("a book has its workbook")
    }

    fn wb(&self) -> &Workbook {
        &self.doc().wb
    }

    fn at(&self) -> usize {
        self.doc().sheet_index()
    }

    fn sheet(&self) -> &Sheet {
        let wb = self.wb();
        &wb.sheets[self.at().min(wb.sheets.len() - 1)]
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value> {
        // What charts are told beyond the engine's own goes with them.
        self.before_pivots(id);
        let new_kind = matches!(id, "chart.changeType" | "chart.set") && params["type"].is_string();
        let before = axes::before(self.doc(), id, &params);
        let done = match self.s.execute_headless(id, params.clone()) {
            // It asks before it covers what is there. The person was asked
            // already ([`Book::move_deletes`]); undo brings it back.
            Err(gridcraft_engine::EngineError::Confirm(_)) => {
                let mut params = params;
                params["overwrite"] = json!(true);
                self.s.execute_headless(id, params)
            }
            done => done,
        };
        if let (Some(before), Some(doc)) = (before, self.s.active_mut()) {
            axes::follow(doc, &before);
        }
        if done.is_ok() && new_kind {
            self.no_map();
            self.no_shape();
        }
        if done.is_ok() {
            self.after_pivots(id);
        }
        // Requests to open the engine's own windows mean nothing here.
        self.s.take_ui_requests();
        done.map_err(fail)
    }

    /// Counts up with every change to the workbook.
    pub fn revision(&self) -> u64 {
        self.doc().revision
    }

    /// Whether there are changes since the file was opened or last marked
    /// as saved.
    pub fn changed(&self) -> bool {
        self.saved == u64::MAX || self.doc().is_dirty() && self.revision() != self.saved
    }

    /// The workbook as it is now is saved.
    pub fn mark_saved(&mut self) {
        if let Some(doc) = self.s.active_mut() {
            doc.saved = doc.wb.clone();
        }
        self.saved = self.revision();
    }

    /// The sheets, in order.
    pub fn tabs(&self) -> Vec<Tab> {
        let wb = self.wb();
        wb.sheets
            .iter()
            .map(|s| Tab {
                name: s.name.clone(),
                color: s.tab_color.and_then(|c| c.resolve(&wb.theme)),
                hidden: s.visibility != Visibility::Visible,
            })
            .collect()
    }

    /// The sheet in view.
    pub fn current(&self) -> usize {
        self.at()
    }

    /// Shows another sheet.
    pub fn go_to(&mut self, sheet: usize) {
        self.run("sheet.activate", json!({ "sheet": sheet })).ok();
    }

    /// How the sheet in view is shown.
    pub fn view(&self) -> View {
        let s = self.sheet();
        View {
            rtl: s.right_to_left,
            gridlines: s.show_gridlines,
            headings: s.show_headings,
            frozen: s.freeze.unwrap_or((0, 0)),
            zoom: s.zoom.clamp(10, 400),
        }
    }

    /// Rows and columns in use, up to the last one that holds something.
    pub fn size(&self) -> (u32, u32) {
        let s = self.sheet();
        let (mut rows, mut cols) = s
            .used_range()
            .map_or((0, 0), |r| (r.end.row + 1, r.end.col + 1));
        for a in s.object_anchors() {
            let right = s.col_left(a.cell.col) + f64::from(a.dx + a.width);
            let bottom = s.row_top(a.cell.row) + f64::from(a.dy + a.height);
            rows = rows.max(s.row_at(bottom) + 1);
            cols = cols.max(s.col_at(right) + 1);
        }
        (rows.min(ROWS), cols.min(COLS))
    }

    /// A column's width in pixels; 0 when it is hidden.
    pub fn width(&self, col: u32) -> f32 {
        self.sheet().col_width(col)
    }

    /// A row's height in pixels; 0 when it is hidden or filtered out.
    pub fn height(&self, row: u32) -> f32 {
        self.sheet().row_height(row)
    }

    /// The name of a font every cell without its own uses, and its size.
    pub fn plain_font(&self) -> (String, f32) {
        let f = &self.wb().styles.get(gridcraft_model::StyleId(0)).font;
        (f.name.clone(), f.size)
    }

    /// The cell that takes what is typed.
    pub fn cell(&self) -> (u32, u32) {
        let c = self.doc().selection.active;
        (c.row, c.col)
    }

    /// The selected blocks; the last one holds the active cell.
    pub fn blocks(&self) -> Vec<Area> {
        let ranges = &self.doc().selection.ranges;
        ranges.iter().map(|r| area(*r)).collect()
    }

    /// The selected block the active cell is in.
    pub fn block(&self) -> Area {
        area(self.doc().selection.current())
    }

    /// The selection as Excel writes it: `B2:C5`.
    pub fn address(&self) -> String {
        let doc = self.doc();
        if doc.selection.is_one_merged_cell(self.sheet()) {
            doc.selection.active.a1()
        } else {
            doc.selection.a1()
        }
    }

    /// Selects one cell (the whole of it when it is merged).
    pub fn pick(&mut self, row: u32, col: u32) {
        self.pick_area(Area {
            top: row,
            left: col,
            bottom: row,
            right: col,
        });
    }

    /// Selects a block, its first cell taking what is typed.
    pub fn pick_area(&mut self, block: Area) {
        self.set_selection(selection::Selection::range(range(block)));
    }

    /// Adds a block to those selected.
    pub fn pick_more(&mut self, block: Area) {
        let mut sel = self.doc().selection.clone();
        let more = range(block);
        sel.ranges.push(more);
        sel.active = more.start;
        sel.anchor = more.start;
        self.set_selection(sel);
    }

    /// Stretches the selected block to a cell.
    pub fn stretch(&mut self, row: u32, col: u32) {
        let mut sel = self.doc().selection.clone();
        sel.extend_to(at(row.min(ROWS - 1), col.min(COLS - 1)));
        self.set_selection(sel);
    }

    fn set_selection(&mut self, mut sel: selection::Selection) {
        for r in &mut sel.ranges {
            r.end.row = r.end.row.min(ROWS - 1);
            r.end.col = r.end.col.min(COLS - 1);
        }
        sel.expand_merges(self.sheet());
        if let Some(doc) = self.s.active_mut() {
            doc.selection = sel;
        }
    }

    /// Selects what an address or a name says: `B2`, `A1:C4`, `Sheet2!B2`,
    /// `Rate`.
    pub fn pick_named(&mut self, text: &str) -> Result<()> {
        self.run("edit.goTo", json!({ "reference": text }))
            .map(|_| ())
            .map_err(tools::plainly)
    }

    /// Moves the active cell by rows and columns (forward is to the next
    /// column, whichever way the sheet runs), over hidden ones. `extend`
    /// stretches the block instead; `jump` goes to the edge of what is
    /// filled, as Ctrl with an arrow does.
    pub fn step(&mut self, rows: i32, cols: i32, extend: bool, jump: bool) {
        self.run(
            "selection.move",
            json!({ "dr": rows, "dc": cols, "extend": extend, "jump": jump }),
        )
        .ok();
    }

    /// The next cell inside a selected block, as Enter (`by_row` false) and
    /// Tab go. False when only one cell is selected.
    pub fn next_inside(&mut self, forward: bool, by_row: bool) -> bool {
        let doc = self.doc();
        if doc.selection.is_single_cell() || doc.selection.is_one_merged_cell(self.sheet()) {
            return false;
        }
        self.run(
            "selection.next",
            json!({ "forward": forward, "byRow": by_row }),
        )
        .is_ok()
    }

    /// What the edit line shows for the active cell.
    pub fn entry(&self) -> String {
        let (r, c) = self.cell();
        self.typed(r, c)
    }

    /// What was typed in a cell of this sheet.
    pub fn typed(&self, row: u32, col: u32) -> String {
        if let Some(python) = self.python_formula(row, col) {
            return python;
        }
        display::edit_text(self.wb(), self.sheet(), at(row, col))
    }

    /// What a cell of this sheet shows.
    pub fn shown(&self, row: u32, col: u32) -> String {
        display::cell_text(self.wb(), self.sheet(), at(row, col))
    }

    /// Whether a cell of this sheet is empty.
    pub fn is_empty(&self, row: u32, col: u32) -> bool {
        self.sheet()
            .value_ref(at(row, col))
            .is_none_or(Held::is_empty)
    }

    /// Types in the active cell: a number, a date, text or a formula. Dates
    /// are read in this computer's order and shown with the month in
    /// letters; IDs and phone numbers stay as typed. On an error (a formula
    /// that cannot be read, a value the cell does not take) nothing changes.
    pub fn enter(&mut self, text: &str) -> Result<()> {
        let (r, c) = self.cell();
        let cell = at(r, c).a1();
        self.enter_with(text, |input| {
            ("cell.set", json!({ "cell": cell, "input": input }))
        })
    }

    /// Types the same in every selected cell, as Ctrl+Enter does.
    pub fn enter_all(&mut self, text: &str) -> Result<()> {
        self.enter_with(text, |input| ("range.fill", json!({ "input": input })))
    }

    fn enter_with(
        &mut self,
        text: &str,
        told: impl Fn(&str) -> (&'static str, Value),
    ) -> Result<()> {
        if let Some(done) = self.enter_python(text) {
            return done;
        }
        let text = &*typed::commas(text);
        let (r, c) = self.cell();
        let wb = self.wb();
        let look = wb.styles.get(self.sheet().style_id(at(r, c)));
        let (id, told_of, format) = match look.num_fmt.as_str() {
            // A cell set to hold text takes everything as it is.
            "@" => {
                let (id, v) = told(text);
                (id, v, None)
            }
            code => {
                let entry = typed::read(text, month_first());
                let (id, v) = told(&entry.input);
                (id, v, entry.format.filter(|_| code == "General"))
            }
        };
        let Some(format) = format else {
            return self.run(id, told_of).map(|_| ()).map_err(tools::plainly);
        };
        let done = self.s.grouped("Typing", |s| {
            s.execute_headless(id, told_of)?;
            let mut look = json!({ "code": format });
            if id == "cell.set" {
                look["range"] = json!(at(r, c).a1());
            }
            s.execute_headless("home.numberFormat", look)
        });
        self.s.take_ui_requests();
        done.map(|_| ()).map_err(fail).map_err(tools::plainly)
    }

    /// Why the active cell cannot be typed in, if it cannot (a protected
    /// sheet).
    pub fn locked(&self) -> Option<String> {
        let (r, c) = self.cell();
        self.s.locked_cell_message(self.at(), at(r, c))
    }

    /// Where a cell's link goes: a place in this workbook, or, when true, an
    /// address outside it.
    pub fn link(&self, row: u32, col: u32) -> Option<(String, bool)> {
        let link = self.sheet().hyperlinks.get(&at(row, col))?;
        let outside =
            link.external || link.target.contains("://") || link.target.starts_with("mailto:");
        Some((link.target.clone(), outside))
    }

    /// The list a cell takes its value from, if it has one.
    pub fn list(&mut self) -> Vec<String> {
        self.run("data.validationList", json!({}))
            .ok()
            .and_then(|v| {
                Some(
                    v["items"]
                        .as_array()?
                        .iter()
                        .filter_map(|i| i.as_str().map(str::to_string))
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// Copies or cuts the selected block.
    pub fn copy(&mut self, cut: bool) -> Result<Copied> {
        let id = if cut { "edit.cut" } else { "edit.copy" };
        let v = self
            .run(id, json!({ "html": true }))
            .map_err(tools::plainly)?;
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        self.copied = Some(text("text"));
        Ok(Copied {
            text: text("text"),
            html: text("html"),
        })
    }

    /// Pastes at the selected block. The engine knows by the text whether
    /// it is what was copied here, with formulas and looks.
    pub fn paste(&mut self, from: &Copied) -> Result<()> {
        // From elsewhere: each value is read as if it were typed.
        let same = |t: &str| t.replace('\r', "").trim_end().to_string();
        let own = self
            .copied
            .as_ref()
            .is_some_and(|c| same(c) == same(&from.text));
        let text = if let Some(copied) = self.copied.as_ref().filter(|_| own) {
            copied.clone()
        } else if !from.html.is_empty() || from.text.contains('"') {
            from.text.clone()
        } else {
            let read = |t: &str| typed::read(t, month_first()).input;
            let line = |l: &str| l.split('\t').map(read).collect::<Vec<_>>().join("\t");
            from.text.lines().map(line).collect::<Vec<_>>().join("\n")
        };
        let mut told = json!({ "text": text });
        if !from.html.is_empty() {
            told["html"] = json!(from.html);
        }
        self.run("edit.paste", told)
            .map(|_| ())
            .map_err(tools::plainly)
    }

    /// Drags the selected block's border to a new corner, as cut and paste.
    pub fn move_to(&mut self, row: u32, col: u32) -> Result<()> {
        self.run("range.move", json!({ "to": at(row, col).a1() }))
            .map(|_| ())
            .map_err(tools::plainly)
    }

    /// Fills cells on from the selected block, as dragging its corner does:
    /// 1, 2 goes on with 3; `Mon` with `Tue`.
    pub fn fill_to(&mut self, row: u32, col: u32) -> Result<()> {
        let from = self.doc().selection.current();
        let to = at(row, col);
        // Along the way it was dragged further.
        let down = u64::from(
            row.saturating_sub(from.end.row)
                .max(from.start.row.saturating_sub(row)),
        );
        let across = u64::from(
            col.saturating_sub(from.end.col)
                .max(from.start.col.saturating_sub(col)),
        );
        if down == 0 && across == 0 {
            return Ok(());
        }
        let to = if down >= across {
            RangeRef::new(at(to.row, from.start.col), at(to.row, from.end.col))
        } else {
            RangeRef::new(at(from.start.row, to.col), at(from.end.row, to.col))
        };
        let target = from.union(&to);
        self.run(
            "edit.autoFill",
            json!({ "source": from.a1(), "target": target.a1() }),
        )
        .map_err(tools::plainly)?;
        self.pick_area(area(target));
        Ok(())
    }

    /// Makes a column this wide, in pixels (every selected column when it is
    /// one of them); 0 hides it.
    pub fn set_width(&mut self, col: u32, px: f32) -> Result<()> {
        let r = self.doc().selection.current();
        let cols = if r.is_full_cols() && (r.start.col..=r.end.col).contains(&col) {
            RangeRef::cols(r.start.col, r.end.col)
        } else {
            RangeRef::cols(col, col)
        };
        self.run(
            "home.columnWidth",
            json!({ "cols": cols.a1(), "width": px.round() }),
        )
        .map(|_| ())
        .map_err(tools::plainly)
    }

    /// Makes a row this tall, in pixels (every selected row when it is one
    /// of them); 0 hides it.
    pub fn set_height(&mut self, row: u32, px: f32) -> Result<()> {
        let r = self.doc().selection.current();
        let rows = if r.is_full_rows() && (r.start.row..=r.end.row).contains(&row) {
            RangeRef::rows(r.start.row, r.end.row)
        } else {
            RangeRef::rows(row, row)
        };
        self.run(
            "home.rowHeight",
            json!({ "rows": rows.a1(), "height": px.round() }),
        )
        .map(|_| ())
        .map_err(tools::plainly)
    }

    /// Makes a column as wide as what it holds.
    pub fn fit_width(&mut self, col: u32) -> Result<()> {
        self.run(
            "home.autofitColumnWidth",
            json!({ "cols": RangeRef::cols(col, col).a1() }),
        )
        .map(|_| ())
        .map_err(tools::plainly)
    }

    /// Selects whole columns.
    pub fn pick_cols(&mut self, from: u32, to: u32) {
        self.pick_area(area(RangeRef::cols(from.min(to), from.max(to))));
    }

    /// Selects whole rows.
    pub fn pick_rows(&mut self, from: u32, to: u32) {
        self.pick_area(area(RangeRef::rows(from.min(to), from.max(to))));
    }

    /// Shows only the rows whose cell in the active column shows one of
    /// these; an empty list shows them all.
    pub fn filter(&mut self, values: &[String]) -> Result<()> {
        let (row, col) = self.cell();
        let s = self.sheet();
        if s.autofilter.is_none() && s.table_at(at(row, col)).is_none() {
            self.run("data.filter", json!({})).map_err(tools::plainly)?;
        }
        let column = gridcraft_core::col_to_letters(col);
        let told = if values.is_empty() {
            json!({ "column": column, "clear": true })
        } else {
            let some: Vec<&String> = values.iter().filter(|v| !v.is_empty()).collect();
            json!({ "column": column, "values": some, "blanks": some.len() < values.len() })
        };
        self.run("data.filterBy", told)
            .map(|_| ())
            .map_err(tools::plainly)
    }

    /// Whether there is a change to undo.
    pub fn can_undo(&self) -> bool {
        !self.doc().undo.is_empty()
    }

    /// Whether there is a change to do again.
    pub fn can_redo(&self) -> bool {
        !self.doc().redo.is_empty()
    }

    /// Finds text from the active cell on (`back` for backwards) in what the
    /// cells show, and selects it. False when it is nowhere on the sheet.
    pub fn find(&mut self, text: &str, back: bool) -> bool {
        if text.is_empty() {
            return false;
        }
        let hits = self.find_all(text);
        let here = self.cell();
        let next = if back {
            hits.iter().rev().find(|h| **h < here).or(hits.last())
        } else {
            hits.iter().find(|h| **h > here).or(hits.first())
        };
        match next.copied() {
            Some((r, c)) => {
                self.pick(r, c);
                true
            }
            None => false,
        }
    }

    /// Every cell of the sheet whose text holds this, row by row.
    pub fn find_all(&self, text: &str) -> Vec<(u32, u32)> {
        let want = text.to_lowercase();
        let s = self.sheet();
        let Some(used) = s.used_range() else {
            return Vec::new();
        };
        let mut hits: Vec<(u32, u32)> = s
            .cells
            .iter_range(used)
            .map(|(c, _)| (c.row, c.col))
            .filter(|(r, c)| self.shown(*r, *c).to_lowercase().contains(&want))
            .collect();
        hits.sort_unstable();
        hits
    }

    /// Puts other text in place of a match in the active cell, if it has
    /// one.
    pub fn replace_here(&mut self, text: &str, with: &str) -> Result<()> {
        let (row, col) = self.cell();
        let has = |t: String| t.to_lowercase().contains(&text.to_lowercase());
        if text.is_empty() || !(has(self.typed(row, col)) || has(self.shown(row, col))) {
            return Ok(());
        }
        self.run(
            "edit.replace",
            json!({ "what": text, "with": with, "all": false }),
        )
        .map(|_| ())
        .map_err(tools::plainly)
    }

    /// Puts a picture, told by its file's bytes, at the active cell.
    pub fn add_picture(&mut self, data: &[u8]) -> Result<()> {
        let told = if crate::svg::is_svg(data) {
            let made = crate::svg::draw(data)?;
            let (w, h) = crate::svg::on_sheet(&made, None, None);
            json!({ "base64": crate::word::base64(&made.png), "width": w, "height": h })
        } else {
            json!({ "base64": crate::word::base64(data) })
        };
        self.run("insert.picture", told)
            .map(|_| ())
            .map_err(tools::plainly)
    }

    /// Puts other text in place of every match on the sheet; returns how
    /// many cells changed.
    pub fn replace_all(&mut self, text: &str, with: &str) -> Result<usize> {
        let v = self
            .run(
                "edit.replace",
                json!({ "what": text, "with": with, "all": true }),
            )
            .map_err(tools::plainly)?;
        Ok(v["replaced"].as_u64().unwrap_or(0) as usize)
    }

    /// What the selected cells add up to.
    pub fn sums(&self) -> Sums {
        let st = display::stats(self.sheet(), &self.doc().selection.ranges);
        Sums {
            count: st.count as usize,
            numbers: st.numeric as usize,
            sum: st.sum,
        }
    }

    /// What the toolbar shows about the active cell.
    pub fn looks(&self) -> Looks {
        let (s, wb) = (self.sheet(), self.wb());
        let c = self.doc().selection.active;
        let st = cells::style_of(wb, self.at(), s, c);
        Looks {
            font: st.font.name.clone(),
            size: st.font.size,
            bold: st.font.bold,
            italic: st.font.italic,
            underline: st.font.underline != Underline::None,
            strike: st.font.strike,
            wrap: st.align.wrap,
            side: match st.align.h {
                HAlign::Left => Some(Side::Left),
                HAlign::Center | HAlign::CenterAcross => Some(Side::Center),
                HAlign::Right => Some(Side::Right),
                _ => None,
            },
            format: st.num_fmt.as_str().to_string(),
            merged: s.merge_at(c).is_some(),
            filtered: s.autofilter.is_some()
                || s.table_at(c)
                    .is_some_and(|t| t.filter_button && t.header_row),
        }
    }

    /// Every tool the engine has for workbooks, in its order.
    pub fn tools() -> &'static [Tool] {
        static ALL: OnceLock<Vec<Tool>> = OnceLock::new();
        ALL.get_or_init(|| {
            let mut all = tools::offered(
                Session::new().commands().into_iter().map(|c| Raw {
                    engine: 'E',
                    id: c.id,
                    label: c.label,
                    place: c.menu.join(" › "),
                    params: c.params,
                }),
                tools::grid::LEFT_OUT,
            );
            spelling::simplify(&mut all);
            python::place(&mut all);
            debug::place(&mut all);
            all.extend(debug::tools());
            all.extend(axes::tools());
            all.extend(maps::tools());
            all.extend(plots::tools());
            all.extend(crate::models::tools());
            all.extend(queries::tools());
            all.extend(pivot_slicers::tools());
            all.extend(crate::fonts::tools());
            all.extend(crate::outside::tool());
            tools::settled(all)
        })
    }

    /// Whether a tool goes on with a macro that is being debugged: the app has
    /// buttons for these beside the macro's steps.
    pub fn is_debug_step(id: &str) -> bool {
        debug::goes_on(id)
    }

    /// Whether a tool is used on the sheet itself: the pen, the eraser and
    /// the format painter.
    pub fn by_hand(id: &str) -> bool {
        matches!(id, "draw.pen" | "draw.eraser" | "edit.formatPainter")
    }

    /// The tabs of [`tools::PASSING`] that are of use now.
    pub fn passing_tabs(&self) -> Vec<&'static str> {
        let (row, col) = self.cell();
        let at = CellRef::new(row, col);
        let sheet = self.sheet();
        let picked = self.chosen().map(|o| o.kind);
        let pivot = sheet
            .pivots
            .iter()
            .any(|p| p.anchor == at || p.last_range.is_some_and(|r| r.contains(at)));
        tools::PASSING
            .into_iter()
            .filter(|tab| match *tab {
                "Table Design" => sheet.table_at(at).is_some(),
                "PivotTable Analyze" | "PivotTable Design" => pivot,
                "Query" => self.query_table_here().is_some(),
                "Chart Design" => picked == Some("chart"),
                "Slicer" => picked == Some("slicer"),
                crate::models::TAB => {
                    picked == Some("image") && self.model_off("model3d.view").is_none()
                }
                "Shape Format" => picked.is_some_and(|k| k != "chart" && k != "slicer"),
                _ => false,
            })
            .collect()
    }

    /// Why a tool cannot be used right now, if it cannot.
    pub fn tool_off(&self, id: &str) -> Option<String> {
        if let Some(why) = self.debug_off(id) {
            return why;
        }
        if let Some(why) = self.axes_off(id) {
            return why;
        }
        if let Some(why) = self.map_off(id) {
            return why;
        }
        if crate::models::is_tool(id) {
            return self.model_off(id);
        }
        if let Some(why) = self.plot_off(id) {
            return why;
        }
        if let Some(why) = self.query_off(id) {
            return why;
        }
        if let Some(why) = self.pivot_slicer_off(id) {
            return why;
        }
        if crate::fonts::is_tool(id) {
            return crate::fonts::tool_off(id);
        }
        if id == ruler::RULER && self.paging() != Paging::Paper {
            return Some(ruler::NO_PAPER.into());
        }
        self.s
            .commands()
            .into_iter()
            .find(|c| c.id == id)
            .filter(|c| !c.enabled)
            .map(|c| {
                c.disabled_reason
                    .unwrap_or_else(|| "It cannot be used right now.".into())
            })
    }

    /// What can be given for one of a tool's asks, where the workbook has a
    /// list of it: sheets, tables, names, charts, macros. Empty for any text.
    pub fn choices(&mut self, id: &str, key: &str) -> Vec<String> {
        if let Some(steps) = self.debug_choices(id) {
            return steps;
        }
        if crate::fonts::is_tool(id) {
            return crate::fonts::choices(id);
        }
        if let ("field", Some(fields)) = (key, self.pivot_fields(id)) {
            return fields;
        }
        if let Some(words) = self.query_choices(id, key) {
            return words;
        }
        let wb = self.wb();
        let s = self.sheet();
        match (id, key) {
            (_, "sheet") => wb.sheets.iter().map(|s| s.name.clone()).collect(),
            (_, "table") => s.tables.iter().map(|t| t.name.clone()).collect(),
            ("home.fontName", "name") => crate::deck::font_names(),
            ("home.cellStyle", "name") => tools::grid::cell_styles()
                .into_iter()
                .chain(wb.cell_styles.iter().map(|c| c.0.clone()))
                .collect(),
            ("table.style" | "insert.table" | "home.formatAsTable", "style") => {
                gridcraft_engine::tables::gallery()
            }
            (_, "id" | "ids" | "chart" | "slicer") => self.listed(id, key),
            (_, "pivot") => s.pivots.iter().map(|p| p.name.clone()).collect(),
            ("formulas.deleteName" | "formulas.useInFormula", "name") => {
                wb.names.iter().map(|n| n.name.clone()).collect()
            }
            (_, "name" | "macro") if id.starts_with("macro.") || key == "macro" => {
                wb.macros.iter().map(|m| m.name.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The objects of the sheet for a form: `12: Chart, Sales`.
    fn listed(&self, id: &str, key: &str) -> Vec<String> {
        let kind = match (id.split('.').next().unwrap_or_default(), key) {
            ("chart", _) | (_, "chart") => Some("chart"),
            (_, "slicer") => Some("slicer"),
            ("control", _) => Some("control"),
            ("equation", _) => Some("equation"),
            _ => None,
        };
        self.objects()
            .into_iter()
            .filter(|o| kind.is_none_or(|k| o.kind == k))
            .map(|o| format!("{}: {}", o.id, o.name))
            .collect()
    }

    /// Uses a tool, told what `given` says. Returns what it answered, for
    /// people to read; empty when there is nothing to say.
    pub fn use_tool(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let tool = tools::find(Self::tools(), id)?;
        if crate::fonts::is_tool(id) {
            return crate::fonts::use_tool(id, given);
        }
        let mut params = tools::params(tool, given)?;
        if let Some(done) = self.check_words(id, &params) {
            return done;
        }
        self.complete(id, &mut params);
        if let Some(done) = self.use_python(id, &params) {
            return done;
        }
        if let Some(done) = self.use_debugger(id, given, &params) {
            return done;
        }
        if let Some(done) = self.use_axes(id, given, &params) {
            return done;
        }
        if let Some(done) = self.use_map(id, &params) {
            return done;
        }
        if crate::models::is_tool(id) {
            return self.use_model(tool, given);
        }
        if let Some(done) = self.use_plot(id, &params) {
            return done;
        }
        if let Some(done) = self.use_query(id, &params) {
            return done;
        }
        if let Some(done) = self.use_pivot_slicer(id, &params) {
            return done;
        }
        let before = self.revision();
        let answer = self.run(id, params).map_err(tools::plainly)?;
        Ok(tools::tell(&answer, self.revision() != before))
    }

    /// Chooses an object of the sheet in view for the tools that need one,
    /// or none.
    pub fn choose(&mut self, id: Option<u32>) {
        self.chosen = id;
    }

    /// The chosen object, while it is on the sheet in view.
    pub fn chosen(&self) -> Option<Object> {
        let id = self.chosen?;
        self.objects().into_iter().find(|o| o.id == id)
    }

    /// What the last tool wants typed, once.
    pub fn typing(&mut self) -> Option<Typing> {
        self.s.take_ui_requests().into_iter().find_map(|r| match r {
            UiRequest::EditCell(Some(text)) => Some(Typing::Start(text)),
            UiRequest::InsertName(name) => Some(Typing::Insert(name)),
            _ => None,
        })
    }

    /// Puts what a form gives in the engine's words: `12: Chart, Sales` is
    /// the chart 12, and an object's kind follows from its number.
    fn complete(&self, id: &str, params: &mut Value) {
        let Some(map) = params.as_object_mut() else {
            return;
        };
        tools::grid::assemble(id, map);
        let number = |v: &Value| -> Option<u64> {
            v.as_u64()
                .or_else(|| v.as_str()?.split(':').next()?.trim().parse().ok())
        };
        for key in ["id", "chart", "slicer"] {
            if let Some(n) = map.get(key).and_then(number) {
                map.insert(key.into(), json!(n));
            }
        }
        if let Some(Value::Array(ids)) = map.get("ids") {
            let ids: Vec<u64> = ids.iter().filter_map(number).collect();
            map.insert("ids".into(), json!(ids));
        }
        // What is not said is about the chosen object.
        if let Some(o) = self.chosen() {
            let tool = tools::find(Self::tools(), id);
            let asks_id = tool.is_ok_and(|t| t.asks.iter().any(|a| a.key == "id"));
            let own = id.split('.').next().unwrap_or_default();
            let key = match o.kind {
                _ if asks_id => Some("id"),
                "chart" if own == "chart" => Some("chart"),
                "slicer" if own == "slicer" => Some("slicer"),
                _ => None,
            };
            if let Some(key) = key {
                map.entry(key).or_insert(json!(o.id));
            }
        }
        let takes_kind = id.starts_with("object.")
            || id.starts_with("arrange.")
            || matches!(id, "chart.shapeFill" | "chart.shapeOutline");
        if id.starts_with("chart.shape")
            && let Some(o) = self.chosen()
        {
            map.entry("id").or_insert(json!(o.id));
        }
        if takes_kind && !map.contains_key("kind") {
            let n = map
                .get("id")
                .or_else(|| map.get("ids").and_then(|v| v.get(0)))
                .and_then(Value::as_u64);
            if let Some(o) = self.objects().iter().find(|o| Some(u64::from(o.id)) == n) {
                map.insert("kind".into(), json!(self.engine_kind(o)));
            }
        }
    }

    /// Does what a toolbar button or an `hc office sheet` step names: one
    /// of [`ACTIONS`], with its value after the colon (`size:14`,
    /// `borders:all`). On an error the workbook is as it was.
    pub fn act(&mut self, name: &str) -> Result<()> {
        let (what, value) = name.split_once(':').unwrap_or((name, ""));
        let number = || {
            value
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| OfficeError(format!("{name}: give a number")))
        };
        let none = json!({});
        let (id, told) = match what {
            // Today's date, or the time, as it is now: it does not change later.
            "today" | "now" => {
                let now = chrono::Local::now();
                let how = if what == "now" { "%H:%M" } else { "%Y-%m-%d" };
                return self.enter(&now.format(how).to_string());
            }
            "undo" => ("edit.undo", none),
            "redo" => ("edit.redo", none),
            "bold" => ("home.bold", none),
            "italic" => ("home.italic", none),
            "underline" => ("home.underline", none),
            "strike" => ("home.strikethrough", none),
            "left" => ("home.alignLeft", none),
            "center" => ("home.alignCenter", none),
            "right" => ("home.alignRight", none),
            "top" => ("home.alignTop", none),
            "middle" => ("home.alignMiddle", none),
            "bottom" => ("home.alignBottom", none),
            "wrap" => ("home.wrapText", none),
            "merge" if self.looks().merged => ("home.unmergeCells", none),
            "merge" => ("home.mergeCenter", none),
            "bigger" => ("home.increaseFontSize", none),
            "smaller" => ("home.decreaseFontSize", none),
            "font" => ("home.fontName", json!({ "name": value })),
            "size" => ("home.fontSize", json!({ "size": number()? })),
            "color" => ("home.fontColor", json!({ "color": colored(value) })),
            "fill" => ("home.fillColor", json!({ "color": colored(value) })),
            "borders" => ("home.borders", json!({ "preset": value })),
            "format" => (
                "home.numberFormat",
                if tools::grid::FORMATS.contains(&value) {
                    json!({ "format": value })
                } else {
                    json!({ "code": value })
                },
            ),
            "percent" => ("home.percent", none),
            "comma" => ("home.comma", none),
            "more-decimals" => ("home.increaseDecimal", none),
            "fewer-decimals" => ("home.decreaseDecimal", none),
            "sum" if value.is_empty() => ("formulas.autoSum", none),
            "sum" => ("formulas.autoSum", json!({ "function": value })),
            "row-add" => ("home.insertRows", none),
            "row-del" => ("home.deleteRows", none),
            "col-add" => ("home.insertColumns", none),
            "col-del" => ("home.deleteColumns", none),
            "sort-up" => ("data.sortAscending", none),
            "sort-down" => ("data.sortDescending", none),
            "filter" => ("data.filter", none),
            "clear-filter" => ("data.clearFilter", none),
            "clear" => ("edit.clearContents", none),
            "clear-looks" => ("edit.clearFormats", none),
            "freeze" if self.view().frozen != (0, 0) => ("view.unfreezePanes", none),
            "freeze" => {
                let (r, c) = self.cell();
                ("view.freezePanes", json!({ "cell": at(r, c).a1() }))
            }
            "sheet-add" => ("home.insertSheet", json!({ "before": self.at() + 1 })),
            "sheet-del" => ("home.deleteSheet", none),
            "sheet-name" => ("sheet.rename", json!({ "name": value })),
            "rtl" => ("view.rightToLeft", none),
            "chart" => ("insert.chart", json!({ "type": value })),
            "table" => ("insert.table", none),
            "comment" => ("review.newComment", json!({ "text": value })),
            "link" => ("insert.link", json!({ "target": value })),
            "picture" => {
                let data =
                    std::fs::read(value).map_err(|e| OfficeError(format!("{value}: {e}")))?;
                return self.add_picture(&data);
            }
            _ => return Err(OfficeError(format!("{name}: there is no such action"))),
        };
        self.run(id, told).map(|_| ()).map_err(tools::plainly)
    }
}

/// A colour as the engine reads it: `#RRGGBB`, `auto` or `none`.
pub(crate) fn colored(text: &str) -> String {
    if text.len() == 6 && text.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{text}")
    } else {
        text.to_string()
    }
}

fn rgb(c: Color, wb: &Workbook) -> Option<[u8; 3]> {
    c.resolve(&wb.theme)
}

fn upright(v: VAlign) -> Upright {
    match v {
        VAlign::Top => Upright::Top,
        VAlign::Center => Upright::Middle,
        _ => Upright::Bottom,
    }
}

#[cfg(test)]
mod tests;
