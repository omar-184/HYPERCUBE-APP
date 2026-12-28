//! Spreadsheets in the viewer, edited on the sheet: Excel and CSV files as
//! a grid with an edit line, the looks of their cells, and the charts,
//! pictures and shapes that lie over them. Saving writes a copy beside the
//! file, as for Word files.
//!
//! `hc_office::book` knows the workbook; `hc_ui::grid` where rows and
//! columns are. Only what is near the view is handed to the window
//! (`lay`); `hands` turns presses and drags into changes, `menus` lists
//! what the menus offer.

mod hands;
mod lay;
mod menus;
mod ruler;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use hc_office::asks_password;
use hc_office::book::{Area, Book, FilterValue, Lost, Object, Page, Paging, Paper, Side, Typing};
use hc_ui::bars::Edge;
use hc_ui::grid::Grid;
use hc_ui::{Language, zoom};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::deck::key_name;
use crate::keys::latin;
use crate::ui::{AppWindow, SheetBridge, SheetLine, SheetTab, SheetTrace, SheetWords};
use crate::word::{copied, size_label};
use crate::{all_tools, file_name, language, save_settings, sync_bars, with_state};

/// Whether a path is a spreadsheet this opens.
pub use hc_office::kinds::is_sheet;

/// The open workbook.
pub struct SheetState {
    pub(crate) book: Book,
    grid: Grid,
    /// What the grid was laid out for: the workbook's count of changes, the
    /// sheet, the zoom, and how pages are shown.
    laid: Option<(u64, usize, f32, Paging)>,
    /// The paper it lies on, when it is shown on pages.
    paper: Option<Paper>,
    /// The last rows and columns of the pages, and the cells those have.
    ends: Option<(Vec<u32>, Vec<u32>, Area)>,
    /// The pages to mark with their numbers.
    marked: Vec<Page>,
    /// The view: its top left on the sheet, and its size.
    view: (f32, f32, f32, f32),
    zoom: f32,
    /// The rows and columns handed to the window.
    window: (Range<usize>, Range<usize>),
    /// What lies over the sheet, and the pictures drawn of it.
    objects: Vec<Object>,
    drawn: lay::Drawn,
    /// The object picked, by number and kind.
    picked: Option<(u32, &'static str)>,
    /// The comments of the sheet, by cell.
    notes: HashMap<(u32, u32), String>,
    /// The tool used on the sheet, and what the pointer holds.
    tool: Option<hands::Tool>,
    held: hands::Held,
    /// The values offered by the open filter list.
    filter: Vec<FilterValue>,
    /// A formula that could not be read as its tab was left: it waits here.
    half_typed: Option<String>,
    /// In a formula being typed, where the last cell pointed at was put.
    pointed: Option<usize>,
}

impl SheetState {
    pub(crate) fn new(book: Book) -> Self {
        let zoom = zoom::clamp(f32::from(book.view().zoom) / 100.0);
        Self {
            book,
            grid: Grid::default(),
            laid: None,
            paper: None,
            ends: None,
            marked: Vec::new(),
            view: (0.0, 0.0, 800.0, 600.0),
            zoom,
            window: (0..0, 0..0),
            objects: Vec::new(),
            drawn: lay::Drawn::new(),
            picked: None,
            notes: HashMap::new(),
            tool: None,
            held: hands::Held::Nothing,
            filter: Vec::new(),
            half_typed: None,
            pointed: None,
        }
    }

    /// How many rows and columns are frozen, on the grid there is.
    fn stay(&self) -> (usize, usize) {
        // On paper everything moves together.
        if self.paper.is_some() {
            return (0, 0);
        }
        let (r, c) = self.book.view().frozen;
        (
            (r as usize).min(self.grid.row_count()),
            (c as usize).min(self.grid.col_count()),
        )
    }

    /// The part of the view that frozen columns and rows take.
    fn stay_size(&self) -> (f32, f32) {
        let (r, c) = self.stay();
        let wide = if c > 0 {
            self.grid.area(0, 0, 0, c - 1).2
        } else {
            0.0
        };
        let tall = if r > 0 { self.grid.row_span(r).0 } else { 0.0 };
        // Frozen up to the last row there is.
        let tall = if r > 0 && r >= self.grid.row_count() {
            self.grid.height()
        } else {
            tall
        };
        (wide, tall)
    }

    /// Lays the sheet out again when it changed. True when it did.
    fn lay(&mut self) -> bool {
        let paging = self.book.paging();
        let key = (self.book.revision(), self.book.current(), self.zoom, paging);
        let full = self.grid.width() >= self.view.2 && self.grid.height() >= self.view.3;
        let (r, c) = self.book.cell();
        let holds = (r as usize) < self.grid.row_count() && (c as usize) < self.grid.col_count();
        if self.laid == Some(key) && full && holds {
            return false;
        }
        let same = self.laid.is_some_and(|l| l.1 == key.1 && l.2 == key.2);
        let before = self.grid.width();
        (self.grid, self.paper) = lay::grid(&self.book, self.zoom, (self.view.2, self.view.3));
        self.ends = (paging == Paging::Lines)
            .then(|| self.book.page_ends())
            .flatten();
        self.marked = match paging {
            Paging::Marked => self.book.pages(),
            _ => Vec::new(),
        };
        if same && self.grid.rtl {
            // Counted from the right edge, the place in view stays.
            self.view.0 += self.grid.width() - before;
        }
        self.laid = Some(key);
        self.objects = self.book.objects();
        self.notes = self
            .book
            .comments()
            .into_iter()
            .map(|(at, said)| {
                let all: Vec<String> = said
                    .into_iter()
                    .map(|(who, text)| {
                        if who.is_empty() {
                            text
                        } else {
                            format!("{who}: {text}")
                        }
                    })
                    .collect();
                (at, all.join("\n\n"))
            })
            .collect();
        if let Some((id, _)) = self.picked
            && !self.objects.iter().any(|o| o.id == id)
        {
            self.pick_object(None);
        }
        true
    }

    /// Picks an object, or none.
    fn pick_object(&mut self, id: Option<u32>) {
        self.picked = id.and_then(|id| {
            let o = self.objects.iter().find(|o| o.id == id)?;
            Some((o.id, o.kind))
        });
        self.book.choose(self.picked.map(|p| p.0));
    }

    /// Where the view must be for a cell to be seen beside what is frozen.
    fn reveal(&self, row: u32, col: u32) -> (f32, f32) {
        let (x, y, w, h) = self.view;
        let (wide, tall) = self.stay_size();
        let (fr, fc) = self.stay();
        let row = (row as usize).min(self.grid.row_count().saturating_sub(1));
        let col = (col as usize).min(self.grid.col_count().saturating_sub(1));
        let left = if self.grid.rtl { 0.0 } else { wide };
        let to = self.grid.reveal(
            row,
            col,
            (
                x + left,
                y + tall,
                (w - wide).max(10.0),
                (h - tall).max(10.0),
            ),
        );
        (
            if col < fc { x } else { (to.0 - left).max(0.0) },
            if row < fr { y } else { (to.1 - tall).max(0.0) },
        )
    }
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    let text = match language() {
        Language::English => english,
        Language::Arabic => arabic,
    };
    ui.set_page_label(crate::errors::told(text));
}

fn cannot(ui: &AppWindow, why: &str) {
    say(
        ui,
        format!("That could not be done: {why}"),
        format!("تعذّر ذلك: {why}"),
    );
}

fn reads_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// Whether a workbook is in view.
pub fn is_open() -> bool {
    with_state(|s| s.sheet.is_some())
}

/// Opens a spreadsheet.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let name = file_name(&path);
    let password = crate::password::take(&path);
    let mut lost = Vec::new();
    let read = crate::recovery::read(&path)
        .map_err(|e| hc_office::OfficeError(e.to_string()))
        .and_then(|(name, b)| {
            lost = hc_office::damage::find(&b);
            crate::recovery::read_with(|| Book::open(&name, &b, password.as_deref()))
        });
    match read {
        Ok(book) => {
            resume(ui, path.clone(), SheetState::new(book));
            // An old .xls file is never written; Save is ready to make the
            // .xlsx file.
            ui.set_md_unsaved(name.to_lowercase().ends_with(".xls"));
            crate::tabs::opened(ui, &path, &lost);
        }
        Err(e) => {
            if let Some(wrong) = asks_password(&e) {
                crate::password::ask(ui, &path, wrong);
                crate::tabs::failed(ui);
                ui.set_viewing(false);
                return;
            }
            let text = match language() {
                Language::English => format!("Could not open {name}: {e}"),
                Language::Arabic => format!("تعذّر فتح {name}: {e}"),
            };
            ui.set_message(crate::errors::told(text));
            crate::tabs::failed(ui);
            ui.set_viewing(false);
        }
    }
}

/// Shows a spreadsheet already read: just opened, or back from its tab
/// with its edits and place.
pub fn resume(ui: &AppWindow, path: PathBuf, st: SheetState) {
    let name = file_name(&path);
    let first = st.laid.is_none();
    let (x, y) = (st.view.0, st.view.1);
    with_state(|s| {
        s.generation += 1;
        s.file = Some(path.clone());
        s.sizes.clear();
        s.asked.clear();
        s.pages.set_vec(Vec::new());
        s.note_opened(&path);
        s.bars = hc_ui::bars::Bars::default();
        // The tools above the sheet need the toolbar (Save, Export).
        s.bars.toggle_pin(Edge::Top);
        s.sheet = Some(st);
    });
    save_settings();
    ui.set_file_name(name.into());
    ui.set_md_unsaved(false);
    let bridge = ui.global::<SheetBridge>();
    bridge.set_bar("".into());
    bridge.set_menu("".into());
    bridge.set_find_status("".into());
    bridge.set_open(true);
    crate::languages::show_fonts();
    ui.set_viewing(true);
    sync_bars(ui);
    if first {
        show_from_start(ui);
    } else {
        show(ui, false);
        scroll(ui, x, y);
    }
    focus(ui);
    let half_typed = with_state(|s| s.sheet.as_mut().and_then(|st| st.half_typed.take()));
    if let Some(text) = half_typed {
        begin(ui, Some(&text));
        ui.global::<SheetBridge>().set_quick(false);
    }
}

/// Leaves the spreadsheet.
pub fn close(ui: &AppWindow) {
    with_state(|s| s.sheet = None);
    let bridge = ui.global::<SheetBridge>();
    if bridge.get_open() {
        all_tools::close(ui);
    }
    bridge.set_editing(false);
    bridge.set_open(false);
    bridge.set_parts(ModelRc::default());
    bridge.set_objects(ModelRc::default());
}

/// Gives the keys back to the sheet.
pub(crate) fn focus(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    bridge.set_focus_grid(bridge.get_focus_grid() + 1);
}

/// Puts the view at a place on the sheet.
fn scroll(ui: &AppWindow, x: f32, y: f32) {
    let moved = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let x = x.clamp(0.0, (st.grid.width() - st.view.2).max(0.0));
        let y = y.clamp(0.0, (st.grid.height() - st.view.3).max(0.0));
        (st.view.0, st.view.1) = (x, y);
        Some((x, y))
    });
    if let Some((x, y)) = moved {
        let bridge = ui.global::<SheetBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
        fill(ui, false);
    }
}

/// Shows the sheet in view from its first cell.
fn show_from_start(ui: &AppWindow) {
    show(ui, false);
    let x = with_state(|s| {
        s.sheet
            .as_ref()
            .map_or(0.0, |st| if st.grid.rtl { st.grid.width() } else { 0.0 })
    });
    scroll(ui, x, 0.0);
    follow(ui);
}

/// Brings the active cell into view.
fn follow(ui: &AppWindow) {
    let to = with_state(|s| {
        s.sheet.as_ref().map(|st| {
            let (r, c) = st.book.cell();
            st.reveal(r, c)
        })
    });
    if let Some((x, y)) = to {
        scroll(ui, x, y);
    }
}

fn sheet_tabs(book: &Book) -> Vec<SheetTab> {
    book.tabs()
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.hidden)
        .map(|(i, t)| SheetTab {
            name: t.name.clone().into(),
            on: i == book.current(),
            color: t
                .color
                .map_or(slint::Color::from_argb_u8(0, 0, 0, 0), lay::color),
        })
        .collect()
}

/// Shows the sheet after a change to it, to the sheet in view or the zoom;
/// with `to_cell` the active cell is brought into view.
pub(crate) fn show(ui: &AppWindow, to_cell: bool) {
    let bridge = ui.global::<SheetBridge>();
    let lang = language();
    let Some((tabs, view, size, stay, at, changed, zoom, on_paper)) = with_state(|s| {
        let st = s.sheet.as_mut()?;
        st.lay();
        Some((
            sheet_tabs(&st.book),
            st.book.view(),
            (st.grid.width(), st.grid.height()),
            st.stay_size(),
            (st.view.0, st.view.1),
            st.book.changed(),
            st.zoom,
            st.paper.is_some(),
        ))
    }) else {
        return;
    };
    let place = tabs.iter().position(|t| t.on).unwrap_or(0) + 1;
    let label = match lang {
        Language::English => format!("Sheet {place} of {}", tabs.len()),
        Language::Arabic => format!("الورقة {place} من {}", tabs.len()),
    };
    bridge.set_tabs(ModelRc::new(VecModel::from(tabs)));
    bridge.set_rtl(view.rtl);
    bridge.set_on_paper(on_paper);
    bridge.set_heads(view.headings);
    bridge.set_content_w(size.0);
    bridge.set_content_h(size.1);
    bridge.set_stay_w(stay.0);
    bridge.set_stay_h(stay.1);
    bridge.set_frozen(view.frozen != (0, 0));
    ui.set_zoom_label(zoom::label(zoom).into());
    ui.set_page_label(label.into());
    if changed {
        ui.set_md_unsaved(true);
    }
    fill(ui, true);
    scroll(ui, at.0, at.1);
    if to_cell {
        follow(ui);
    }
    show_selection(ui);
}

/// Hands the cells near the view to the window.
fn fill(ui: &AppWindow, force: bool) {
    let ratio = ui.window().scale_factor();
    let lang = language();
    let built = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (rows, cols) = lay::near(st, 0.0);
        let inside = |a: &Range<usize>, b: &Range<usize>| b.start >= a.start && b.end <= a.end;
        if !force && inside(&st.window.0, &rows) && inside(&st.window.1, &cols) {
            return None;
        }
        let held = st.held.object();
        let seen = lay::build(st, ratio);
        Some((
            seen,
            lay::objects(st, ratio, held),
            lay::pages(st, lang),
            open_notes(st),
            st.book.ruler(),
            [true, false].map(|across| ruler::side(st, across, lang)),
        ))
    });
    let Some((seen, objects, pages, notes, ruled, [across, down])) = built else {
        return;
    };
    let bridge = ui.global::<SheetBridge>();
    bridge.set_parts(ModelRc::new(VecModel::from(seen.parts)));
    bridge.set_papers(ModelRc::new(VecModel::from(pages.papers)));
    bridge.set_marks(ModelRc::new(VecModel::from(pages.marks)));
    bridge.set_words(ModelRc::new(VecModel::from(pages.words)));
    bridge.set_open_notes(ModelRc::new(VecModel::from(notes)));
    bridge.set_ruler(ruled);
    bridge.set_ruler_across(across.into());
    bridge.set_ruler_down(down.into());
    bridge.set_objects(ModelRc::new(VecModel::from(objects)));
    bridge.set_col_heads(ModelRc::new(VecModel::from(seen.col_heads)));
    bridge.set_row_heads(ModelRc::new(VecModel::from(seen.row_heads)));
    bridge.set_col_heads_stay(ModelRc::new(VecModel::from(seen.col_stay)));
    bridge.set_row_heads_stay(ModelRc::new(VecModel::from(seen.row_stay)));
}

/// The comments that stay open, beside their cells.
fn open_notes(st: &SheetState) -> Vec<SheetWords> {
    let mut out = Vec::new();
    for note in st.book.open_notes() {
        let (row, col) = note.cell;
        let there = (row as usize) < st.grid.row_count() && (col as usize) < st.grid.col_count();
        let Some(text) = st.notes.get(&note.cell).filter(|_| there) else {
            continue;
        };
        let (x, y, w, _) = st
            .grid
            .area(row as usize, col as usize, row as usize, col as usize);
        let (wide, tall) = (note.size.0 * st.zoom, note.size.1 * st.zoom);
        let x = if st.grid.rtl {
            x - 12.0 - wide
        } else {
            x + w + 12.0
        };
        out.push(SheetWords {
            x,
            y: (y - 6.0).max(0.0),
            w: wide,
            h: tall,
            text: text.into(),
            side: if reads_rtl(text) { 2 } else { 0 },
            size: 12.0 * st.zoom,
            ..SheetWords::default()
        });
    }
    out
}

/// Shows only where the objects are (one is being dragged).
fn show_objects(ui: &AppWindow) {
    let ratio = ui.window().scale_factor();
    let objects = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let held = st.held.object();
        Some(lay::objects(st, ratio, held))
    });
    if let Some(objects) = objects {
        let bridge = ui.global::<SheetBridge>();
        bridge.set_objects(ModelRc::new(VecModel::from(objects)));
    }
    show_frame(ui);
}

/// A box as the window draws one.
fn boxed((x, y, w, h): (f32, f32, f32, f32)) -> SheetLine {
    SheetLine {
        x,
        y,
        w,
        h,
        color: slint::Color::default(),
    }
}

/// The box round the picked object, and what the pointer draws.
fn show_frame(ui: &AppWindow) {
    let Some((frame, dots, ghost, trace, hand)) = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let rect = st.held.object().map(|h| h.1).or_else(|| {
            let (id, _) = st.picked?;
            Some(st.objects.iter().find(|o| o.id == id)?.rect)
        });
        let frame = rect.map(|r| lay::from_start(&st.grid, st.zoom, r));
        let dots: Vec<SheetLine> = rect
            .map(|r| {
                hands::GRIPS
                    .iter()
                    .map(|g| {
                        let (x, y) = hands::grip_at(r, *g);
                        boxed(lay::from_start(&st.grid, st.zoom, [x, y, 0.0, 0.0]))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some((
            frame,
            dots,
            st.held.ghost(st),
            st.held.trace(st),
            st.tool.as_ref().map(hands::Tool::id),
        ))
    }) else {
        return;
    };
    let bridge = ui.global::<SheetBridge>();
    bridge.set_picked(frame.is_some());
    bridge.set_frame(boxed(frame.unwrap_or_default()));
    bridge.set_dots(ModelRc::new(VecModel::from(dots)));
    bridge.set_ghost(boxed(ghost.unwrap_or_default()));
    let trace = trace.map_or_else(SheetTrace::default, |(path, color, width)| SheetTrace {
        path: path.into(),
        color: lay::color(color),
        width,
    });
    bridge.set_trace(trace);
    bridge.set_hand(hand.map(all_tools::label).unwrap_or_default().into());
}

/// A number for the line under the sheet.
fn number(n: f64) -> String {
    let text = format!("{:.4}", n);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// Shows what is selected: its boxes, address, what the cell holds and how
/// it looks.
fn show_selection(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    let lang = language();
    let editing = bridge.get_editing();
    struct Now {
        cell: (f32, f32, f32, f32),
        blocks: Vec<SheetLine>,
        many: bool,
        entry: String,
        address: String,
        sums: hc_office::book::Sums,
        looks: hc_office::book::Looks,
        has_list: bool,
        can: (bool, bool),
        rtl: bool,
        zoom: f32,
        heads: [Vec<crate::ui::SheetHead>; 4],
    }
    let Some(now) = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (row, col) = st.book.cell();
        let one = hc_office::book::Area {
            top: row,
            left: col,
            bottom: row,
            right: col,
        };
        // A joined cell is one box.
        let own = st.book.cells(one).first().map_or(one, |c| {
            if c.at.top <= row && c.at.left <= col {
                c.at
            } else {
                one
            }
        });
        let blocks = st.book.blocks();
        let many = blocks.len() > 1 || blocks.first().is_some_and(|b| *b != own);
        let (fr, fc) = st.stay();
        let (rows, cols) = st.window.clone();
        Some(Now {
            cell: lay::area(&st.grid, own),
            blocks: blocks
                .iter()
                .map(|b| boxed(lay::area(&st.grid, *b)))
                .collect(),
            many,
            entry: st.book.entry(),
            address: st.book.address(),
            sums: st.book.sums(),
            looks: st.book.looks(),
            has_list: !st.book.list().is_empty(),
            can: (st.book.can_undo(), st.book.can_redo()),
            rtl: st.grid.rtl,
            zoom: st.zoom,
            heads: [
                lay::col_heads(st, cols),
                lay::row_heads(st, rows),
                lay::col_heads(st, 0..fc),
                lay::row_heads(st, 0..fr),
            ],
        })
    }) else {
        return;
    };
    let (x, y, w, h) = now.cell;
    bridge.set_sel_x(x);
    bridge.set_sel_y(y);
    bridge.set_sel_w(w);
    bridge.set_sel_h(h);
    if let Some(last) = now.blocks.last() {
        bridge.set_corner_x(if now.rtl {
            last.x
        } else {
            last.x + last.w - 1.0
        });
        bridge.set_corner_y(last.y + last.h - 1.0);
    }
    bridge.set_blocks(ModelRc::new(VecModel::from(now.blocks)));
    bridge.set_many(now.many);
    let [cols, rows, col_stay, row_stay] = now.heads;
    bridge.set_col_heads(ModelRc::new(VecModel::from(cols)));
    bridge.set_row_heads(ModelRc::new(VecModel::from(rows)));
    bridge.set_col_heads_stay(ModelRc::new(VecModel::from(col_stay)));
    bridge.set_row_heads_stay(ModelRc::new(VecModel::from(row_stay)));
    bridge.set_address(now.address.into());
    if !editing {
        bridge.set_entry_rtl(reads_rtl(&now.entry) || (now.entry.is_empty() && now.rtl));
        bridge.set_entry(now.entry.into());
    }
    let l = now.looks;
    bridge.set_entry_size(l.size * 4.0 / 3.0 * now.zoom);
    bridge.set_bold(l.bold);
    bridge.set_italic(l.italic);
    bridge.set_underline(l.underline);
    bridge.set_strike(l.strike);
    bridge.set_wrap(l.wrap);
    bridge.set_merged(l.merged);
    bridge.set_filtered(l.filtered);
    bridge.set_align(match l.side {
        Some(Side::Left) => 0,
        Some(Side::Center) => 1,
        Some(Side::Right) => 2,
        None => -1,
    });
    bridge.set_font(l.font.into());
    bridge.set_size(size_label(l.size).into());
    bridge.set_format(menus::format_name(&l.format, lang).into());
    bridge.set_has_list(now.has_list);
    bridge.set_can_undo(now.can.0);
    bridge.set_can_redo(now.can.1);
    let t = now.sums;
    let sums = match lang {
        _ if t.count < 2 => String::new(),
        Language::English if t.numbers == 0 => format!("Count: {}", t.count),
        Language::Arabic if t.numbers == 0 => format!("العدد: {}", t.count),
        Language::English => format!(
            "Average: {}   Count: {}   Sum: {}",
            number(t.sum / t.numbers as f64),
            t.count,
            number(t.sum)
        ),
        Language::Arabic => format!(
            "المتوسط: {}   العدد: {}   المجموع: {}",
            number(t.sum / t.numbers as f64),
            t.count,
            number(t.sum)
        ),
    };
    bridge.set_sums(sums.into());
    show_note(ui, None);
    show_frame(ui);
    all_tools::refresh(ui);
}

/// Shows the comment of the cell under the pointer, or of the active one.
fn show_note(ui: &AppWindow, over: Option<(u32, u32)>) {
    let found = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let at = over
            .filter(|at| st.notes.contains_key(at))
            .unwrap_or(st.book.cell());
        if st.book.open_notes().iter().any(|n| n.cell == at) {
            return None;
        }
        let text = st.notes.get(&at)?.clone();
        let one = hc_office::book::Area {
            top: at.0,
            left: at.1,
            bottom: at.0,
            right: at.1,
        };
        let (x, y, w, _) = lay::area(&st.grid, one);
        let (x, y) = st.in_view(x, y);
        Some((text, if st.grid.rtl { x - 228.0 } else { x + w + 8.0 }, y))
    });
    let bridge = ui.global::<SheetBridge>();
    let (text, x, y) = found.unwrap_or_default();
    if bridge.get_note() != text.as_str() {
        bridge.set_note(text.into());
    }
    bridge.set_note_x(x);
    bridge.set_note_y(y);
}

/// Changes the workbook and shows it. False when it could not be done,
/// after saying why.
fn change(ui: &AppWindow, f: impl FnOnce(&mut Book) -> hc_office::Result<()>) -> bool {
    let done = crate::recovery::guard(ui, || {
        let done = with_state(|s| s.sheet.as_mut().map(|st| f(&mut st.book)));
        show(ui, false);
        done
    });
    let Some(done) = done.flatten() else {
        return false;
    };
    match done {
        Ok(()) => true,
        Err(e) => {
            cannot(ui, &e.0);
            false
        }
    }
}

/// The values a step would delete from the workbook in view.
pub(crate) fn lost_by(step: impl FnOnce(&Book) -> Vec<Lost>) -> Vec<Lost> {
    with_state(|s| s.sheet.as_ref().map_or_else(Vec::new, |st| step(&st.book)))
}

/// Does a step, after a question when it deletes values.
pub(crate) fn ask_to_delete(
    ui: &AppWindow,
    lost: &[Lost],
    step: impl FnOnce(&AppWindow) + 'static,
) {
    if lost.is_empty() {
        step(ui);
        return;
    }
    let mut cells: Vec<String> = (lost.iter().take(5))
        .map(|(cell, text)| format!("{cell}: {}", text.chars().take(40).collect::<String>()))
        .collect();
    if lost.len() > cells.len() {
        cells.push(format!("+ {}", lost.len() - cells.len()));
    }
    let cells = cells.join("\n");
    let (title, text, answers) = match language() {
        Language::English => (
            "Delete these values?",
            format!("This deletes what is in these cells:\n{cells}"),
            ["Cancel", "Delete them"],
        ),
        Language::Arabic => (
            "حذف هذه القيم؟",
            format!("سيُحذف ما في هذه الخلايا:\n{cells}"),
            ["إلغاء", "حذفها"],
        ),
    };
    crate::ask::ask(ui, title, &text, &answers, move |ui, answer| {
        if answer == 1 {
            step(ui);
        } else {
            focus(ui);
        }
    });
}

// ----------------------------------------------------------------------
// Typing

/// Starts typing in the active cell: on what it holds, or on `text`.
pub(crate) fn begin(ui: &AppWindow, text: Option<&str>) {
    let bridge = ui.global::<SheetBridge>();
    if bridge.get_editing() && text.is_none() {
        return;
    }
    let locked = with_state(|s| s.sheet.as_ref().and_then(|st| st.book.locked()));
    if let Some(why) = locked {
        say(ui, why.clone(), why);
        return;
    }
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut() {
            st.pointed = None;
            st.pick_object(None);
        }
    });
    follow(ui);
    show_frame(ui);
    if let Some(text) = text {
        bridge.set_entry_rtl(reads_rtl(text));
        bridge.set_entry(text.into());
    }
    bridge.set_quick(text.is_some());
    bridge.set_editing(true);
    bridge.set_focus_entry(bridge.get_focus_entry() + 1);
}

/// What a tool wants typed before the person goes on (`=VLOOKUP(`).
pub(crate) fn go_on_typing(ui: &AppWindow) -> bool {
    let wants = with_state(|s| s.sheet.as_mut().and_then(|st| st.book.typing()));
    match wants {
        Some(Typing::Start(text)) => begin(ui, Some(&text)),
        Some(Typing::Insert(text)) => {
            let bridge = ui.global::<SheetBridge>();
            let now = bridge.get_entry().to_string();
            let start = if now.starts_with('=') {
                now
            } else {
                "=".into()
            };
            begin(ui, Some(&format!("{start}{text}")));
        }
        None => return false,
    }
    ui.global::<SheetBridge>().set_quick(false);
    true
}

/// Puts what is being typed in its cell. False when it cannot go there (a
/// formula that cannot be read): the cell stays open to put it right.
pub fn flush(ui: &AppWindow) -> bool {
    put_in(ui, false)
}

/// Before the tab is left: what is being typed goes in its cell or, when it
/// cannot, waits in the tab. True when something waits.
pub fn park_typing(ui: &AppWindow) -> bool {
    if flush(ui) {
        return false;
    }
    let bridge = ui.global::<SheetBridge>();
    let text = bridge.get_entry().to_string();
    bridge.set_editing(false);
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut() {
            st.half_typed = Some(text);
        }
    });
    true
}

fn put_in(ui: &AppWindow, everywhere: bool) -> bool {
    let bridge = ui.global::<SheetBridge>();
    if !bridge.get_editing() {
        return true;
    }
    let text = bridge.get_entry().to_string();
    let done = with_state(|s| {
        let st = s.sheet.as_mut()?;
        Some(if everywhere {
            st.book.enter_all(&text)
        } else if st.book.entry() == text {
            Ok(())
        } else {
            st.book.enter(&text)
        })
    });
    if let Some(Err(e)) = done {
        say(ui, e.0.clone(), e.0);
        return false;
    }
    bridge.set_editing(false);
    show(ui, false);
    true
}

/// Typing in a cell was finished: `how` is 1 to go down, 2 to the next
/// column, 3 up, 4 to the column before, 5 to fill every selected cell and
/// stay, -1 to cancel.
fn commit(ui: &AppWindow, text: &str, how: i32) {
    let bridge = ui.global::<SheetBridge>();
    if how < 0 {
        bridge.set_editing(false);
        show_selection(ui);
        focus(ui);
        return;
    }
    bridge.set_entry(text.into());
    if !put_in(ui, how == 5) {
        return;
    }
    match how {
        1 => next(ui, true, false),
        2 => next(ui, true, true),
        3 => next(ui, false, false),
        4 => next(ui, false, true),
        _ => show_selection(ui),
    }
    focus(ui);
}

/// To the next cell, as Enter and Tab go: inside a selected block, or on
/// from the cell.
fn next(ui: &AppWindow, forward: bool, sideways: bool) {
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut()
            && !st.book.next_inside(forward, sideways)
        {
            let by = if forward { 1 } else { -1 };
            let (rows, cols) = if sideways { (0, by) } else { (by, 0) };
            st.book.step(rows, cols, false, false);
        }
    });
    moved(ui);
}

/// The active cell is another now.
fn moved(ui: &AppWindow) {
    let grew = with_state(|s| {
        let st = s.sheet.as_mut()?;
        st.pick_object(None);
        Some(st.lay())
    });
    if grew == Some(true) {
        show(ui, true);
        return;
    }
    // A stretched block is followed at its other end.
    let to = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (r, c) = st.book.cell();
        let b = st.book.block();
        let far = |at: u32, a: u32, z: u32| if at == a { z } else { a };
        // Whole rows and columns stay where they are.
        if b.bottom - b.top > 100_000 || b.right - b.left > 10_000 {
            return None;
        }
        Some(st.reveal(far(r, b.top, b.bottom), far(c, b.left, b.right)))
    });
    if let Some((x, y)) = to {
        scroll(ui, x, y);
    }
    show_selection(ui);
}

// ----------------------------------------------------------------------
// Keys and buttons

/// What Ctrl and a key do. None when the window should see the key.
fn shortcut(key: &str, shift: bool) -> Option<&'static str> {
    Some(match (latin(key).as_str(), shift) {
        ("z", false) => "undo",
        ("z", true) | ("y", _) => "redo",
        ("c", _) => "copy",
        ("x", false) => "cut",
        ("x", true) | ("5", false) => "strike",
        ("v", false) => "paste",
        ("v", true) => "ask:edit.pasteSpecial",
        ("a", _) => "select-all",
        ("b", _) => "bold",
        ("i", _) => "italic",
        ("u", _) => "underline",
        ("e", _) => "center",
        ("l", false) => "left",
        ("l", true) => "filter",
        ("d", _) => "run:edit.fillDown",
        ("r", _) => "run:edit.fillRight",
        ("t", _) => "table",
        ("k", _) => "ask:insert.link",
        ("g", _) => "ask:edit.goTo",
        ("f" | "h", _) => "find",
        ("1", false) => "ask:home.formatCells",
        ("9", false) => "run:home.hideRows",
        ("0", false) => "run:home.hideColumns",
        ("9" | "(", true) => "run:home.unhideRows",
        ("0" | ")", true) => "run:home.unhideColumns",
        ("8" | "*", true) => "run:selection.currentRegion",
        ("5" | "%", true) => "percent",
        ("=" | "+", _) => "row-add",
        ("-" | "_", _) => "row-del",
        ("." | ">", true) => "bigger",
        ("," | "<", true) => "smaller",
        ("`", _) => "run:formulas.showFormulas",
        ("[", _) => "run:formulas.selectPrecedents",
        ("]", _) => "run:formulas.selectDependents",
        ("p", _) => "print",
        (";", false) => "today",
        (":" | ";", true) => "now",
        _ => return None,
    })
}

/// A key pressed over the sheet. False when it is not for the sheet.
fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    use slint::platform::Key;
    let is = |k: Key| text == slint::SharedString::from(k).as_str();
    if is(Key::F2) {
        if shift {
            act(ui, "ask:review.newComment");
        } else {
            begin(ui, None);
        }
        return true;
    }
    if is(Key::F9) {
        act(ui, "run:formulas.calculateNow");
        return true;
    }
    if let Some(name) = key_name(text) {
        return move_key(ui, name, ctrl, shift || is(Key::Backtab), alt);
    }
    if ctrl && !alt {
        if latin(text) == "s" {
            crate::tabs::save_in_view(ui);
            return true;
        }
        if text == " " {
            act(ui, "run:selection.column");
            return true;
        }
        let Some(id) = shortcut(text, shift) else {
            return false;
        };
        act(ui, id);
        return true;
    }
    if text == "=" && alt {
        act(ui, "sum");
        return true;
    }
    if text == " " && shift {
        act(ui, "run:selection.row");
        return true;
    }
    if text == " " && ticks(ui) {
        return true;
    }
    let printable = text.chars().count() == 1
        && text
            .chars()
            .all(|c| !c.is_control() && !matches!(c as u32, 0xE000..=0xF8FF));
    if printable {
        begin(ui, Some(text));
    }
    printable
}

/// Ticks the box in the active cell, if it has one.
fn ticks(ui: &AppWindow) -> bool {
    let there = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (row, col) = st.book.cell();
        let one = hc_office::book::Area {
            top: row,
            left: col,
            bottom: row,
            right: col,
        };
        st.book.cells(one).first().and_then(|c| c.tick)
    });
    if there.is_some() {
        change(ui, |b| b.use_tool("cell.toggleCheckbox", &[]).map(|_| ()));
    }
    there.is_some()
}

/// A key that moves, clears or goes on.
fn move_key(ui: &AppWindow, name: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    let picked = with_state(|s| s.sheet.as_ref().and_then(|st| st.picked)).is_some();
    let rtl = ui.global::<SheetBridge>().get_rtl();
    // Right is on to the next column, or back in a right-to-left sheet.
    let on = if rtl { -1 } else { 1 };
    match name {
        "Escape" => return escape(ui),
        "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" => {
            let (rows, cols) = match name {
                "ArrowUp" => (-1, 0),
                "ArrowDown" => (1, 0),
                "ArrowRight" => (0, on),
                _ => (0, -on),
            };
            if picked {
                nudge(ui, rows, cols, if ctrl { 1.0 } else { 8.0 });
            } else if alt && rows == 1 {
                open_list(ui);
            } else {
                step(ui, rows, cols, shift, ctrl);
            }
        }
        "PageUp" | "PageDown" if ctrl => {
            let by = if name == "PageUp" { -1 } else { 1 };
            turn_sheet(ui, by);
        }
        "PageUp" | "PageDown" => {
            let page = with_state(|s| {
                s.sheet.as_ref().map_or(20, |st| {
                    let (_, tall) = st.stay_size();
                    ((st.view.3 - tall) / (20.0 * st.zoom)).max(2.0) as i32 - 1
                })
            });
            step(
                ui,
                if name == "PageUp" { -page } else { page },
                0,
                shift,
                false,
            );
        }
        "Home" | "End" => {
            with_state(|s| {
                if let Some(st) = s.sheet.as_mut() {
                    let (row, _) = st.book.cell();
                    let (rows, cols) = st.book.size();
                    let at = match (name, ctrl) {
                        ("Home", false) => (row, 0),
                        ("Home", true) => (0, 0),
                        (_, false) => (row, cols.max(1) - 1),
                        (_, true) => (rows.max(1) - 1, cols.max(1) - 1),
                    };
                    if shift {
                        st.book.stretch(at.0, at.1);
                    } else {
                        st.book.pick(at.0, at.1);
                    }
                }
            });
            moved(ui);
        }
        "Enter" => next(ui, !shift, false),
        "Tab" => next(ui, !shift, true),
        "Delete" | "Backspace" if picked => act(ui, "object-del"),
        "Delete" | "Backspace" => act(ui, "clear"),
        _ => return false,
    }
    true
}

/// Escape puts away one thing at a time.
fn escape(ui: &AppWindow) -> bool {
    let bridge = ui.global::<SheetBridge>();
    let margin = |st: &SheetState| matches!(st.held, hands::Held::Margin { .. });
    if with_state(|s| s.sheet.as_ref().is_some_and(margin)) {
        ruler::release(ui, false);
        return true;
    }
    if with_state(|s| s.sheet.as_ref().is_some_and(|st| st.tool.is_some())) {
        put_down(ui);
        return true;
    }
    if bridge.get_picked() {
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                st.pick_object(None);
            }
        });
        show_selection(ui);
        return true;
    }
    if bridge.get_bar() != "" {
        act(ui, "close-bar");
        return true;
    }
    if bridge.get_many() {
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                let (r, c) = st.book.cell();
                st.book.pick(r, c);
            }
        });
        show_selection(ui);
        return true;
    }
    false
}

/// The tool goes back: presses select cells again.
fn put_down(ui: &AppWindow) {
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut() {
            st.tool = None;
        }
    });
    show_frame(ui);
    all_tools::hush(ui);
    focus(ui);
}

/// Moves the active cell; `cols` forward is to the next column.
fn step(ui: &AppWindow, rows: i32, cols: i32, extend: bool, jump: bool) {
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut() {
            st.book.step(rows, cols, extend, jump);
        }
    });
    moved(ui);
}

/// Moves the picked object by a few pixels.
fn nudge(ui: &AppWindow, rows: i32, cols: i32, by: f32) {
    let to = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (id, _) = st.picked?;
        let mut r = st.objects.iter().find(|o| o.id == id)?.rect;
        r[0] = (r[0] + cols as f32 * by).max(0.0);
        r[1] = (r[1] + rows as f32 * by).max(0.0);
        Some((id, r))
    });
    if let Some((id, rect)) = to {
        change(ui, |b| b.place(id, rect));
    }
}

/// The sheets that are not hidden, by their place in the workbook.
fn seen_sheets(book: &Book) -> Vec<usize> {
    let tabs = book.tabs();
    (0..tabs.len()).filter(|i| !tabs[*i].hidden).collect()
}

fn turn_sheet(ui: &AppWindow, by: i32) {
    let to = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let all = seen_sheets(&st.book);
        let at = all.iter().position(|i| *i == st.book.current())?;
        let to = (at as i32 + by).clamp(0, all.len() as i32 - 1);
        (to != at as i32).then_some(to)
    });
    if let Some(to) = to {
        go_to_tab(ui, to);
    }
}

fn go_to_tab(ui: &AppWindow, i: i32) {
    if !flush(ui) {
        return;
    }
    let other = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let to = *seen_sheets(&st.book).get(i.max(0) as usize)?;
        if to == st.book.current() {
            return None;
        }
        st.book.go_to(to);
        st.pick_object(None);
        Some(())
    });
    if other.is_some() {
        show_from_start(ui);
    }
    focus(ui);
}

/// Fills a menu, for where it hangs now.
fn fill_menu(ui: &AppWindow, kind: &str) {
    let (items, more) = menus::items(kind);
    let bridge = ui.global::<SheetBridge>();
    bridge.set_items(ModelRc::new(VecModel::from(items)));
    bridge.set_more(ModelRc::new(VecModel::from(more)));
}

/// Opens a menu at a place in the view.
fn menu_at(ui: &AppWindow, menu: &str, kind: &str, x: f32, y: f32) {
    fill_menu(ui, kind);
    let bridge = ui.global::<SheetBridge>();
    bridge.set_menu_x(x);
    bridge.set_menu_y(y);
    bridge.set_menu(menu.into());
}

/// Opens a list below the active cell.
fn list_below(ui: &AppWindow, menu: &str, items: Vec<crate::ui::WordItem>) {
    let at = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (row, col) = st.book.cell();
        let one = hc_office::book::Area {
            top: row,
            left: col,
            bottom: row,
            right: col,
        };
        let (x, y, _, h) = lay::area(&st.grid, one);
        let (x, y) = st.in_view(x, y);
        Some((x, y + h))
    });
    let bridge = ui.global::<SheetBridge>();
    let (x, y) = at.unwrap_or_default();
    bridge.set_items(ModelRc::new(VecModel::from(items)));
    bridge.set_more(ModelRc::default());
    bridge.set_menu_x(x);
    bridge.set_menu_y(y);
    bridge.set_menu(menu.into());
}

/// The values a cell can be given.
fn open_list(ui: &AppWindow) {
    let list = with_state(|s| s.sheet.as_mut().map(|st| (st.book.list(), st.book.entry())));
    if let Some((list, now)) = list
        && !list.is_empty()
    {
        let items = list
            .into_iter()
            .map(|v| crate::ui::WordItem {
                id: format!("give:{v}").into(),
                on: v == now,
                label: v.into(),
                color: slint::Brush::default(),
            })
            .collect();
        list_below(ui, "list", items);
    }
}

/// The values a filtered column shows, to mark.
fn open_filter(ui: &AppWindow) {
    let values = with_state(|s| {
        let st = s.sheet.as_mut()?;
        st.filter = st.book.filter_values();
        Some(st.filter.clone())
    });
    if let Some(values) = values {
        list_below(ui, "filter-list", menus::filter_items(&values, language()));
    }
}

/// A press in the open filter list. True when it stays open.
fn filter_press(ui: &AppWindow, id: &str) -> bool {
    let stays = with_state(|s| {
        let st = s.sheet.as_mut()?;
        if id == "filter-more" {
            // Says something, does nothing.
        } else if id == "filter-all" {
            let all = st.filter.iter().all(|v| v.on);
            st.filter.iter_mut().for_each(|v| v.on = !all);
        } else {
            let i: usize = id.strip_prefix("filter-value:")?.parse().ok()?;
            let one = st.filter.get_mut(i)?;
            one.on = !one.on;
        }
        Some(st.filter.clone())
    });
    let Some(values) = stays else { return false };
    let bridge = ui.global::<SheetBridge>();
    let items = menus::filter_items(&values, language());
    bridge.set_items(ModelRc::new(VecModel::from(items)));
    true
}

/// A toolbar button, menu item or shortcut.
pub(crate) fn act(ui: &AppWindow, id: &str) {
    let bridge = ui.global::<SheetBridge>();
    if id.starts_with("filter-") && filter_press(ui, id) {
        return;
    }
    bridge.set_menu("".into());
    if !flush(ui) {
        return;
    }
    if let Some(tool) = id.strip_prefix("ask:") {
        all_tools::open_at(ui, tool);
        return;
    }
    match id {
        "copy" => copy(ui, false),
        "cut" => copy(ui, true),
        "paste" => paste(ui),
        "list" => {
            open_list(ui);
            return;
        }
        "select-all" => {
            with_state(|s| {
                if let Some(st) = s.sheet.as_mut() {
                    st.book.use_tool("edit.selectAll", &[]).ok();
                }
            });
            show_selection(ui);
        }
        "draw" => {
            all_tools::open_at(ui, "draw.pen");
            return;
        }
        "painter" => {
            if let Err(e) = pick_up("edit.formatPainter", &[]) {
                cannot(ui, &e.0);
            } else {
                show_frame(ui);
            }
        }
        "object-del" => {
            let id = with_state(|s| s.sheet.as_ref().and_then(|st| st.picked));
            if let Some((id, _)) = id {
                change(ui, |b| b.remove(id));
            }
        }
        "picture-file" => pick_picture(ui),
        "screenshot" => {
            crate::capture::start(ui);
            return;
        }
        "find" => {
            bridge.set_find_status("".into());
            bridge.set_bar("find".into());
            bridge.set_focus_bar(bridge.get_focus_bar() + 1);
            return;
        }
        "close-bar" => bridge.set_bar("".into()),
        "print" => print(ui),
        "filter-done" => {
            let marked = with_state(|s| {
                (s.sheet.as_mut()).map_or_else(Vec::new, |st| std::mem::take(&mut st.filter))
            });
            if marked.iter().any(|v| v.on) {
                change(ui, |b| b.filter_marked(&marked));
            } else {
                say(
                    ui,
                    "Mark at least one value first.".into(),
                    "حدّد قيمة واحدة على الأقل أولًا.".into(),
                );
            }
        }
        "sheet-copy" | "sheet-before" | "sheet-after" => move_sheet(ui, id),
        "sheet-add" => {
            if change(ui, |b| b.act(id)) {
                show_from_start(ui);
            }
        }
        _ => {
            if let Some(tool) = id.strip_prefix("run:") {
                let lost = lost_by(|b| b.tool_deletes(tool, &[]));
                let tool = tool.to_string();
                ask_to_delete(ui, &lost, move |ui| {
                    change(ui, |b| b.use_tool(&tool, &[]).map(|_| ()));
                    go_on_typing(ui);
                });
                return;
            }
            let lost = lost_by(|b| b.act_deletes(id));
            if !lost.is_empty() {
                let id = id.to_string();
                ask_to_delete(ui, &lost, move |ui| {
                    change(ui, |b| b.act(&id));
                    focus(ui);
                });
                return;
            }
            if let Some(text) = id.strip_prefix("give:") {
                change(ui, |b| b.enter(text));
            } else {
                change(ui, |b| b.act(id));
            }
        }
    }
    focus(ui);
}

/// Copies the sheet in view, or moves it among the others.
fn move_sheet(ui: &AppWindow, id: &str) {
    let to = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let at = st.book.current();
        let last = st.book.tabs().len() - 1;
        Some(match id {
            "sheet-before" => at.saturating_sub(1),
            "sheet-copy" => at + 1,
            _ => (at + 1).min(last),
        })
    });
    if let Some(to) = to {
        let mut given = vec![("to".to_string(), (to + 1).to_string())];
        if id == "sheet-copy" {
            given.push(("copy".into(), "yes".into()));
        }
        change(ui, |b| b.use_tool("sheet.move", &given).map(|_| ()));
    }
}

/// Puts a picture, told by its file's bytes, at the active cell.
pub fn add_picture(ui: &AppWindow, data: &[u8]) {
    change(ui, |b| b.add_picture(data));
}

fn pick_picture(ui: &AppWindow) {
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "svg"])
        .pick_file(move |file| {
            let Some(ui) = w.upgrade() else { return };
            change(&ui, |b| {
                b.act(&format!("picture:{}", file.to_string_lossy()))
            });
            focus(&ui);
        });
}

fn copy(ui: &AppWindow, cut: bool) {
    let got = with_state(|s| s.sheet.as_mut().map(|st| st.book.copy(cut)));
    match got {
        Some(Ok(c)) => {
            if !crate::clip::copy_rich(&c.text, &c.html) {
                say(
                    ui,
                    "Copied inside Hypercube only: the clipboard could not be reached.".into(),
                    "نُسخ داخل Hypercube فقط: تعذّر الوصول إلى الحافظة.".into(),
                );
            }
        }
        Some(Err(e)) => cannot(ui, &e.0),
        None => {}
    }
}

fn paste(ui: &AppWindow) {
    let from = copied();
    if from.text.is_empty()
        && let Some(picture) = crate::clip::picture()
    {
        change(ui, |b| b.add_picture(&picture));
        return;
    }
    if from.text.is_empty() && from.html.is_empty() {
        say(
            ui,
            "There is nothing to paste.".into(),
            "لا شيء للصق.".into(),
        );
        return;
    }
    change(ui, |b| b.paste(&from));
}

/// Puts a tool in the hand, to use on the sheet.
pub(crate) fn pick_up(id: &str, given: &[(String, String)]) -> hc_office::Result<()> {
    with_state(|s| {
        let Some(st) = s.sheet.as_mut() else {
            return Ok(());
        };
        st.tool = Some(hands::Tool::new(&mut st.book, id, given)?);
        st.pick_object(None);
        Ok(())
    })
}

/// Changes the zoom, keeping the first cell in view in place.
pub fn set_zoom(ui: &AppWindow, to: impl Fn(f32) -> f32) {
    if !flush(ui) {
        return;
    }
    let at = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let new = zoom::clamp(to(st.zoom));
        let by = new / st.zoom;
        let from = if st.grid.rtl {
            st.grid.width() - st.view.0 - st.view.2
        } else {
            st.view.0
        };
        st.zoom = new;
        st.lay();
        let x = if st.grid.rtl {
            st.grid.width() - from * by - st.view.2
        } else {
            from * by
        };
        Some((x, st.view.1 * by))
    });
    if let Some((x, y)) = at {
        show(ui, false);
        scroll(ui, x, y);
        show_selection(ui);
    }
}

// ----------------------------------------------------------------------
// Find, save, export, print

/// Finds the next (or previous) cell and says which of how many it is.
fn find(ui: &AppWindow, back: bool) {
    let bridge = ui.global::<SheetBridge>();
    let text = bridge.get_find_text().to_string();
    let found = with_state(|s| {
        let st = s.sheet.as_mut()?;
        if !st.book.find(&text, back) {
            return None;
        }
        let all = st.book.find_all(&text);
        let at = all.iter().position(|c| *c == st.book.cell())?;
        Some((at + 1, all.len()))
    });
    moved(ui);
    let status = match (found, language()) {
        _ if text.is_empty() => String::new(),
        (Some((n, of)), Language::English) => format!("{n} of {of}"),
        (Some((n, of)), Language::Arabic) => format!("{n} من {of}"),
        (None, Language::English) => "Not found".into(),
        (None, Language::Arabic) => "غير موجود".into(),
    };
    bridge.set_find_status(status.into());
}

fn replace(ui: &AppWindow, all: bool) {
    let bridge = ui.global::<SheetBridge>();
    let text = bridge.get_find_text().to_string();
    let with = bridge.get_replace_text().to_string();
    if text.is_empty() {
        return;
    }
    if !all {
        change(ui, |b| b.replace_here(&text, &with));
        find(ui, false);
        return;
    }
    let done = with_state(|s| s.sheet.as_mut().map(|st| st.book.replace_all(&text, &with)));
    show(ui, false);
    match done {
        Some(Ok(n)) => {
            let status = match language() {
                Language::English => format!("{n} replaced"),
                Language::Arabic => format!("استُبدل {n}"),
            };
            bridge.set_find_status(status.into());
        }
        Some(Err(e)) => cannot(ui, &e.0),
        None => {}
    }
}

fn plain(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("tsv"))
}

/// Saves the workbook ([`crate::tabs::save_office`]). A CSV keeps the sheet
/// in view. False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    if !flush(ui) {
        return false;
    }
    let Some(file) = with_state(|s| s.sheet.as_ref().and(s.file.clone())) else {
        return false;
    };
    let sheets = with_state(|s| s.sheet.as_ref().map_or(1, |st| st.book.tabs().len()));
    let make = |name: &str| {
        with_state(|s| s.sheet.as_ref().map(|st| st.book.to_bytes(name)))
            .unwrap_or_else(|| Ok(Vec::new()))
            .map_err(|e| e.0)
    };
    let done = || {
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                st.book.mark_saved();
            }
        });
    };
    let Some(path) = crate::tabs::save_office(ui, &file, make, done) else {
        return false;
    };
    if plain(&path) && sheets > 1 {
        let name = file_name(&path);
        say(
            ui,
            format!("Saved {name} (a CSV file keeps one sheet: this one)"),
            format!("حُفظ {name} (ملف CSV يحفظ ورقة واحدة: هذه)"),
        );
    }
    true
}

/// Exports as PDF, or as the other spreadsheet type (CSV or Excel).
pub fn export(ui: &AppWindow) {
    if !flush(ui) {
        return;
    }
    let Some(path) = with_state(|s| s.file.clone()) else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut dialog = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]);
    dialog = if plain(&path) {
        dialog.add_filter("Excel", &["xlsx"])
    } else {
        dialog.add_filter("CSV", &["csv"])
    };
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.set_file_name(format!("{stem}.pdf")).save_file() else {
        return;
    };
    let name = file_name(&out);
    match write_copy(&out) {
        Ok(()) => {
            say(ui, format!("Exported {name}"), format!("صُدّر {name}"));
            crate::dialog::written(&out, true);
        }
        Err(e) => say(
            ui,
            format!("Could not export: {e}"),
            format!("تعذّر التصدير: {e}"),
        ),
    }
}

/// Writes the workbook in the kind the name says; a PDF without an ending.
fn write_copy(out: &Path) -> Result<(), String> {
    let name = file_name(out);
    let other = ["xlsx", "csv", "tsv", "ods", "html"]
        .iter()
        .any(|e| out.extension().is_some_and(|x| x.eq_ignore_ascii_case(e)));
    let bytes = with_state(|s| {
        s.sheet.as_mut().map(|st| {
            if other {
                st.book.to_bytes(&name)
            } else {
                st.book.to_pdf()
            }
        })
    })
    .ok_or("no file is open")?
    .map_err(|e| e.0)?;
    hc_core::files::write(out, bytes).map_err(|e| e.to_string())
}

/// Prints every sheet, through a PDF in the temporary folder.
pub fn print(ui: &AppWindow) {
    if !flush(ui) {
        return;
    }
    let name = ui.get_file_name().to_string();
    let made = crate::scratch::dir("print").and_then(|dir| {
        let out = dir.join(format!("{name}.pdf"));
        write_copy(&out).map(|()| out)
    });
    match made {
        Ok(out) => crate::files::print(ui, Some(out)),
        Err(e) => say(
            ui,
            format!("Could not print: {e}"),
            format!("تعذّرت الطباعة: {e}"),
        ),
    }
}

/// Connects the spreadsheet callbacks.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    bridge.set_drag_scrolls(cfg!(target_os = "android"));

    let w = ui.as_weak();
    bridge.on_scrolled(move |x, y, width, height| {
        let ui = w.unwrap();
        let resized = with_state(|s| {
            let st = s.sheet.as_mut()?;
            let old = st.view;
            st.view = (x, y, width, height);
            if old.2 == width && old.3 == height {
                return Some(None);
            }
            // A right-to-left sheet keeps its right side in place.
            if st.grid.rtl {
                st.view.0 = old.0 + old.2 - width;
            }
            Some(Some((st.view.0, y)))
        });
        match resized {
            Some(Some((x, y))) => {
                show(&ui, false);
                scroll(&ui, x, y);
            }
            Some(None) => fill(&ui, false),
            None => {}
        }
    });
    hands::wire(ui);
    ruler::wire(ui);

    let w = ui.as_weak();
    bridge.on_edit(move || begin(&w.unwrap(), None));
    let w = ui.as_weak();
    bridge.on_commit(move |text, how| commit(&w.unwrap(), &text, how));
    let w = ui.as_weak();
    bridge.on_key(move |text, ctrl, shift, alt| key(&w.unwrap(), &text, ctrl, shift, alt));
    let w = ui.as_weak();
    bridge.on_action(move |id| act(&w.unwrap(), &id));
    let w = ui.as_weak();
    bridge.on_fill_menu(move |kind| fill_menu(&w.unwrap(), &kind));
    let w = ui.as_weak();
    bridge.on_go_to(move |to| {
        let ui = w.unwrap();
        if !flush(&ui) {
            return;
        }
        let done = with_state(|s| s.sheet.as_mut().map(|st| st.book.pick_named(&to)));
        if let Some(Err(e)) = done {
            cannot(&ui, &e.0);
        }
        show(&ui, true);
        focus(&ui);
    });
    let w = ui.as_weak();
    bridge.on_pick_tab(move |i| go_to_tab(&w.unwrap(), i));
    let w = ui.as_weak();
    bridge.on_tab_menu(move |i| {
        let ui = w.unwrap();
        go_to_tab(&ui, i);
        fill_menu(&ui, "tab");
    });
    let w = ui.as_weak();
    bridge.on_put_down(move || put_down(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_zoomed(move |by| {
        if by.is_finite() && (by - 1.0).abs() > 0.02 {
            set_zoom(&w.unwrap(), |z| z * by);
        }
    });
    let w = ui.as_weak();
    bridge.on_find(move |back| find(&w.unwrap(), back));
    let w = ui.as_weak();
    bridge.on_replace(move |all| replace(&w.unwrap(), all));
    let w = ui.as_weak();
    bridge.on_save(move || {
        save(&w.unwrap());
    });
    let w = ui.as_weak();
    bridge.on_export(move || export(&w.unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheets_are_recognised() {
        assert!(is_sheet(Path::new("a/Lab.XLSX")));
        assert!(is_sheet(Path::new("data.csv")));
        assert!(!is_sheet(Path::new("notes.md")));
        assert!(reads_rtl("مرحبا Hb") && !reads_rtl("Hb مرحبا"));
    }

    #[test]
    fn shortcuts_name_things_there_are() {
        let tools: Vec<&str> = Book::tools().iter().map(|t| t.id).collect();
        let actions = hc_office::book::ACTIONS;
        let own = ["copy", "cut", "paste", "select-all", "find", "print"];
        for key in "zcxvabiueldrtkgfh190858=-.,`[]p;:ض".chars() {
            for shift in [false, true] {
                let Some(id) = shortcut(&key.to_string(), shift) else {
                    continue;
                };
                let tool = id.strip_prefix("run:").or(id.strip_prefix("ask:"));
                assert!(
                    tool.is_some_and(|t| tools.contains(&t))
                        || own.contains(&id)
                        || actions.contains(&id),
                    "{id}"
                );
            }
        }
        // The Arabic keyboard has Z where ئ is.
        assert_eq!(shortcut("ئ", false), Some("undo"));
    }

    #[test]
    fn numbers_under_the_sheet_are_short() {
        assert_eq!(number(12.0), "12");
        assert_eq!(number(1.0 / 3.0), "0.3333");
        assert_eq!(number(-0.000001), "0");
    }

    #[test]
    fn a_cell_beside_frozen_ones_comes_into_view() {
        let mut b = Book::blank(false);
        b.pick(2, 1);
        b.act("freeze").unwrap();
        let mut st = SheetState::new(b);
        st.lay();
        assert_eq!(st.stay(), (2, 1));
        let (wide, tall) = st.stay_size();
        assert!(wide > 0.0 && tall > 0.0);
        st.view = (500.0, 400.0, 400.0, 300.0);
        // Not hidden behind the frozen part.
        let (x, y) = st.reveal(3, 2);
        let cell = st.grid.area(3, 2, 3, 2);
        assert!((cell.0 - x - wide).abs() < 0.5 && (cell.1 - y - tall).abs() < 0.5);
        // A frozen cell is always in view.
        assert_eq!(st.reveal(0, 0), (500.0, 400.0));
    }
}
