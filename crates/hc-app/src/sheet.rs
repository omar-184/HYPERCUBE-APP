//! Spreadsheets in the viewer: Excel and CSV files shown as a grid with an
//! edit line, sheet tabs and tools (rows, columns, sort, filter, undo).
//! Saving writes a copy beside the file, as for Word files.
//!
//! Only the cells near the view are handed to the window; the grid's
//! geometry lives in `hc_ui::grid`.

use std::ops::Range;
use std::path::{Path, PathBuf};

use hc_office::sheet::{Align, Area, Block, Kind, Value, Workbook, formula};
use hc_ui::Language;
use hc_ui::bars::Edge;
use hc_ui::grid::{self, Grid};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, SheetBridge, SheetCell, SheetChart, SheetHead, SheetLine, SheetTab};
use crate::{file_name, language, save_settings, sync_bars, with_state};

/// Rows and columns shown past the used ones, to type into.
const EXTRA_ROWS: u32 = 60;
const EXTRA_COLS: u32 = 8;
/// Cells drawn beyond each side of the view, so small scrolls need no work.
const MARGIN: f32 = 300.0;
/// Changes that can be undone.
const UNDO: usize = 40;

/// Whether a path is a spreadsheet this opens.
pub fn is_sheet(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "xlsx" | "xlsm" | "csv" | "tsv" | "xls"
        )
    })
}

/// The open spreadsheet.
pub struct SheetState {
    wb: Workbook,
    sheet: usize,
    /// The selected cell, which takes what is typed.
    row: u32,
    col: u32,
    /// The other corner of the selected block (the cell itself when only
    /// one is selected).
    to: (u32, u32),
    grid: Grid,
    /// The view: its top-left in the grid, and its size.
    view: (f32, f32, f32, f32),
    /// The rows and columns handed to the window.
    window: (Range<usize>, Range<usize>),
    undo: Vec<(Workbook, usize)>,
    redo: Vec<(Workbook, usize)>,
    /// What was copied or cut here.
    clip: Option<Clip>,
    /// The charts drawn for the sheet in view, kept until they change.
    charts: Vec<ChartShown>,
}

/// A block copied or cut in this workbook. It is pasted as long as the
/// system clipboard still holds its text.
struct Clip {
    block: Block,
    text: String,
    cut: bool,
}

impl SheetState {
    /// The selected block, grown to hold whole merged cells.
    fn area(&self) -> Area {
        let mut a = Area {
            top: self.row.min(self.to.0),
            left: self.col.min(self.to.1),
            bottom: self.row.max(self.to.0),
            right: self.col.max(self.to.1),
        };
        let merges = &self.wb.sheets[self.sheet].merges;
        loop {
            let before = a;
            for m in merges {
                let apart =
                    m.bottom < a.top || m.top > a.bottom || m.right < a.left || m.left > a.right;
                if !apart {
                    a.top = a.top.min(m.top);
                    a.left = a.left.min(m.left);
                    a.bottom = a.bottom.max(m.bottom);
                    a.right = a.right.max(m.right);
                }
            }
            if a == before {
                return a;
            }
        }
    }

    /// Selects one cell.
    fn pick(&mut self, row: u32, col: u32) {
        self.row = row;
        self.col = col;
        self.to = (row, col);
    }

    /// Selects a block, its first cell taking what is typed.
    fn pick_area(&mut self, area: Area) {
        self.row = area.top;
        self.col = area.left;
        self.to = (area.bottom, area.right);
    }
}

/// A chart drawn as a picture for the grid.
struct ChartShown {
    /// What it was drawn from (chart, sheet and size), to know when to draw
    /// it again.
    key: String,
    image: slint::Image,
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    let text = match language() {
        Language::English => english,
        Language::Arabic => arabic,
    };
    ui.set_page_label(text.into());
}

fn reads_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// Opens a spreadsheet.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let name = file_name(&path);
    let read = std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| {
            // An old Excel file is read into a new workbook; Save writes
            // it as an .xlsx copy.
            if name.to_lowercase().ends_with(".xls") {
                hc_office::legacy::xls_workbook(&b).map_err(|e| e.0)
            } else {
                Workbook::open(&b, &name).map_err(|e| e.0)
            }
        });
    let wb = match read {
        Ok(wb) => wb,
        Err(e) => {
            let text = match language() {
                Language::English => format!("Could not open {name}: {e}"),
                Language::Arabic => format!("تعذّر فتح {name}: {e}"),
            };
            ui.set_message(text.into());
            crate::tabs::failed(ui);
            ui.set_viewing(false);
            return;
        }
    };
    let first = wb.sheets.iter().position(|s| !s.hidden).unwrap_or(0);
    let st = SheetState {
        wb,
        sheet: first,
        row: 0,
        col: 0,
        grid: Grid::default(),
        view: (0.0, 0.0, 800.0, 600.0),
        window: (0..0, 0..0),
        to: (0, 0),
        undo: Vec::new(),
        redo: Vec::new(),
        clip: None,
        charts: Vec::new(),
    };
    resume(ui, path, st);
    // An old .xls file is never written; Save is ready to make the .xlsx copy.
    ui.set_md_unsaved(name.to_lowercase().ends_with(".xls"));
}

/// Shows a spreadsheet already read: just opened, or back from its tab
/// with its edits and place.
pub fn resume(ui: &AppWindow, path: PathBuf, st: SheetState) {
    let name = file_name(&path);
    with_state(|s| {
        s.generation += 1;
        s.file = Some(path.clone());
        s.sizes.clear();
        s.asked.clear();
        s.pages.set_vec(Vec::new());
        s.note_opened(&path);
        s.bars = hc_ui::bars::Bars::default();
        // The tools above the grid need the toolbar (Save, Export).
        s.bars.toggle_pin(Edge::Top);
        s.sheet = Some(st);
    });
    save_settings();
    ui.set_file_name(name.into());
    ui.set_md_unsaved(false);
    ui.global::<SheetBridge>().set_open(true);
    ui.set_viewing(true);
    sync_bars(ui);
    show_sheet(ui, true);
    let bridge = ui.global::<SheetBridge>();
    bridge.set_focus_grid(bridge.get_focus_grid() + 1);
}

/// Leaves the spreadsheet.
pub fn close(ui: &AppWindow) {
    with_state(|s| s.sheet = None);
    ui.global::<SheetBridge>().set_editing(false);
    ui.global::<SheetBridge>().set_open(false);
}

/// Lays the current sheet out again (after a change or a new sheet).
fn show_sheet(ui: &AppWindow, to_start: bool) {
    let bridge = ui.global::<SheetBridge>();
    let (tabs, rtl, w, h, label) = with_state(|s| {
        let lang = s.settings.language;
        let st = s.sheet.as_mut()?;
        let sheet = &st.wb.sheets[st.sheet];
        let (rows, cols) = sheet.size();
        let rows = (rows + EXTRA_ROWS).max(100);
        let cols = (cols + EXTRA_COLS).max(26);
        let widths: Vec<f32> = (0..cols).map(|c| grid::width_px(sheet.width(c))).collect();
        let heights: Vec<f32> = (0..rows)
            .map(|r| {
                if sheet.row_hidden(r, &st.wb) {
                    0.0
                } else {
                    grid::height_px(sheet.rows.get(&r).and_then(|i| i.height))
                }
            })
            .collect();
        st.grid = Grid::new(&widths, &heights, sheet.rtl);
        st.window = (0..0, 0..0);
        let tabs: Vec<SheetTab> = st
            .wb
            .sheets
            .iter()
            .enumerate()
            .filter(|(_, sh)| !sh.hidden)
            .map(|(i, sh)| SheetTab {
                name: sh.name.clone().into(),
                on: i == st.sheet,
            })
            .collect();
        let visible = st.wb.sheets.iter().filter(|sh| !sh.hidden).count();
        let place = st.wb.sheets[..=st.sheet]
            .iter()
            .filter(|sh| !sh.hidden)
            .count();
        let label = match lang {
            Language::English => format!("Sheet {place} of {visible}"),
            Language::Arabic => format!("الورقة {place} من {visible}"),
        };
        Some((tabs, sheet.rtl, st.grid.width(), st.grid.height(), label))
    })
    .unwrap_or_default();
    bridge.set_tabs(ModelRc::new(VecModel::from(tabs)));
    bridge.set_rtl(rtl);
    let charts = charts(with_state(|s| s.sheet.as_mut().map(place_charts)).unwrap_or_default());
    let (w, h) = charts
        .iter()
        .fold((w, h), |(w, h), c| (w.max(c.x + c.w), h.max(c.y + c.h)));
    bridge.set_charts(ModelRc::new(VecModel::from(charts)));
    bridge.set_content_w(w);
    bridge.set_content_h(h);
    bridge.set_filtered(with_state(|s| {
        s.sheet
            .as_ref()
            .is_some_and(|st| st.wb.sheets[st.sheet].filter.is_some())
    }));
    bridge.set_can_undo(with_state(|s| {
        s.sheet.as_ref().is_some_and(|st| !st.undo.is_empty())
    }));
    bridge.set_can_redo(with_state(|s| {
        s.sheet.as_ref().is_some_and(|st| !st.redo.is_empty())
    }));
    ui.set_page_label(label.into());
    if to_start {
        let view_w = with_state(|s| s.sheet.as_ref().map_or(800.0, |st| st.view.2));
        // A right-to-left sheet starts at its right edge.
        let x = if rtl { (w - view_w).max(0.0) } else { 0.0 };
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(0.0);
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                st.view.0 = x;
                st.view.1 = 0.0;
            }
        });
    }
    fill(ui, true);
    show_selection(ui);
}

/// Where a column starts from the sheet's first column, in pixels (past
/// the grid, at the default width).
fn start_x(grid: &Grid, col: u32) -> f32 {
    let c = col as usize;
    if c < grid.col_count() {
        let (x, w) = grid.col_span(c);
        if grid.rtl { grid.width() - x - w } else { x }
    } else {
        grid.width() + (c - grid.col_count()) as f32 * grid::DEFAULT_WIDTH
    }
}

fn start_y(grid: &Grid, row: u32) -> f32 {
    let r = row as usize;
    if r < grid.row_count() {
        grid.row_span(r).0
    } else {
        grid.height() + (r - grid.row_count()) as f32 * grid::DEFAULT_HEIGHT
    }
}

/// The sheet's charts with where they sit on the grid in pixels, drawing
/// again only those that changed.
fn place_charts(st: &mut SheetState) -> Vec<(f32, f32, f32, f32, slint::Image)> {
    let px = 4.0 / 3.0;
    let found = st.wb.charts(st.sheet);
    let mut kept = std::mem::take(&mut st.charts);
    let mut out = Vec::new();
    for (chart, place) in found {
        let (c0, r0, dx, dy) = place.from;
        let x0 = start_x(&st.grid, c0) + dx * px;
        let y0 = start_y(&st.grid, r0) + dy * px;
        let (w, h) = match (place.to, place.size) {
            (Some((c1, r1, dx1, dy1)), _) => (
                start_x(&st.grid, c1) + dx1 * px - x0,
                start_y(&st.grid, r1) + dy1 * px - y0,
            ),
            (None, Some((w, h))) => (w * px, h * px),
            (None, None) => (480.0, 288.0),
        };
        if w < 8.0 || h < 8.0 {
            continue;
        }
        let x = if st.grid.rtl {
            st.grid.width() - x0 - w
        } else {
            x0
        };
        let key = format!("{chart:?}{w}{h}");
        let image = match kept.iter().position(|k| k.key == key) {
            Some(i) => kept.swap_remove(i).image,
            None => match draw_chart(&chart, w, h) {
                Some(img) => img,
                None => continue,
            },
        };
        st.charts.push(ChartShown {
            key,
            image: image.clone(),
        });
        out.push((x, y0, w, h, image));
    }
    out
}

/// A chart drawn as a picture `w` by `h` pixels (at twice that, for sharp
/// edges on high-density screens).
fn draw_chart(chart: &hc_office::chart::Chart, w: f32, h: f32) -> Option<slint::Image> {
    let (wp, hp) = (w * 0.75, h * 0.75);
    let canvas = hc_pdf::typeset::Canvas {
        width: wp,
        height: hp,
        background: None,
        items: chart.draw([0.0, 0.0, wp, hp]),
    };
    let doc = hc_pdf::Document::draw_canvases(&[canvas])
        .map_err(|e| eprintln!("chart: {e}"))
        .ok()?;
    let bmp = doc.render(1, (w * 2.0).round() as u32).ok()?;
    let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &bmp.rgba, bmp.width, bmp.height,
    );
    Some(slint::Image::from_rgba8(pixels))
}

fn charts(found: Vec<(f32, f32, f32, f32, slint::Image)>) -> Vec<SheetChart> {
    found
        .into_iter()
        .map(|(x, y, w, h, image)| SheetChart { x, y, w, h, image })
        .collect()
}

/// Hands the cells near the view to the window.
fn fill(ui: &AppWindow, force: bool) {
    let built = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (x, y, w, h) = st.view;
        let (rows, cols) = st.grid.visible(x, y, w, h);
        let inside = |a: &Range<usize>, b: &Range<usize>| b.start >= a.start && b.end <= a.end;
        if !force && inside(&st.window.0, &rows) && inside(&st.window.1, &cols) {
            return None;
        }
        let (rows, cols) =
            st.grid
                .visible(x - MARGIN, y - MARGIN, w + 2.0 * MARGIN, h + 2.0 * MARGIN);
        st.window = (rows.clone(), cols.clone());
        Some(build(st, rows, cols))
    });
    let Some((cells, lines, col_heads, row_heads)) = built else {
        return;
    };
    let bridge = ui.global::<SheetBridge>();
    bridge.set_cells(ModelRc::new(VecModel::from(cells)));
    bridge.set_lines(ModelRc::new(VecModel::from(lines)));
    bridge.set_col_heads(ModelRc::new(VecModel::from(col_heads)));
    bridge.set_row_heads(ModelRc::new(VecModel::from(row_heads)));
}

type Built = (
    Vec<SheetCell>,
    Vec<SheetLine>,
    Vec<SheetHead>,
    Vec<SheetHead>,
);

fn build(st: &SheetState, rows: Range<usize>, cols: Range<usize>) -> Built {
    let g = &st.grid;
    let wb = &st.wb;
    let si = st.sheet;
    let sheet = &wb.sheets[si];
    let rtl = sheet.rtl;
    let mut lines = Vec::new();
    let (top, _) = g.row_span(rows.start);
    let bottom =
        g.row_span(rows.end.saturating_sub(1)).0 + g.row_span(rows.end.saturating_sub(1)).1;
    let (left, _) = g.col_span(if rtl {
        cols.end.saturating_sub(1)
    } else {
        cols.start
    });
    let right = {
        let c = if rtl {
            cols.start
        } else {
            cols.end.saturating_sub(1)
        };
        let (x, w) = g.col_span(c);
        x + w
    };
    for c in cols.clone() {
        let (x, w) = g.col_span(c);
        if w > 0.0 {
            lines.push(SheetLine {
                x: if rtl { x } else { x + w - 1.0 },
                y: top,
                w: 1.0,
                h: bottom - top,
            });
        }
    }
    for r in rows.clone() {
        let (y, h) = g.row_span(r);
        if h > 0.0 {
            lines.push(SheetLine {
                x: left,
                y: y + h - 1.0,
                w: right - left,
                h: 1.0,
            });
        }
    }
    let align = |a: Align| -> i32 {
        match (a, rtl) {
            (Align::Center, _) => 1,
            (Align::Start, false) | (Align::End, true) => 0,
            _ => 2,
        }
    };
    let mut cells = Vec::new();
    let merged: Vec<_> = sheet
        .merges
        .iter()
        .filter(|m| {
            (m.top as usize) < rows.end
                && m.bottom as usize >= rows.start
                && (m.left as usize) < cols.end
                && m.right as usize >= cols.start
        })
        .collect();
    let in_merge = |r: u32, c: u32| merged.iter().any(|m| m.contains(r, c));
    for m in &merged {
        let (x, y, w, h) = g.area(
            m.top as usize,
            m.left as usize,
            m.bottom as usize,
            m.right as usize,
        );
        // A merge whose rows or columns are all hidden (a filter) is not drawn.
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        cells.push(SheetCell {
            x,
            y,
            w,
            h,
            text: wb.shown(si, m.top, m.left).into(),
            align: align(wb.align(si, m.top, m.left)),
            bold: wb.bold(si, m.top, m.left),
            error: matches!(sheet.value(m.top, m.left), Value::Error(_)),
            cover: true,
        });
    }
    for r in rows.clone() {
        let r = r as u32;
        if g.row_span(r as usize).1 <= 0.0 {
            continue;
        }
        let from = (r, cols.start as u32);
        let to = (r, cols.end.saturating_sub(1) as u32);
        for (&(_, c), cell) in sheet.cells.range(from..=to) {
            if in_merge(r, c) || g.col_span(c as usize).1 <= 0.0 {
                continue;
            }
            let text = wb.shown(si, r, c);
            if text.is_empty() {
                continue;
            }
            let a = wb.align(si, r, c);
            // Text starting at the reading start spills over empty cells.
            let mut last = c;
            if matches!(cell.value, Value::Text(_)) && a == Align::Start {
                while last + 1 < cols.end as u32
                    && last - c < 12
                    && !sheet.cells.contains_key(&(r, last + 1))
                    && !in_merge(r, last + 1)
                {
                    last += 1;
                }
                // Only as far as the text needs (about 7 px a letter).
                let need = text.chars().count() as f32 * 7.5 + 8.0;
                while last > c {
                    let (_, _, w, _) =
                        g.area(r as usize, c as usize, r as usize, (last - 1) as usize);
                    if w >= need {
                        last -= 1;
                    } else {
                        break;
                    }
                }
            }
            let (x, y, w, h) = g.area(r as usize, c as usize, r as usize, last as usize);
            cells.push(SheetCell {
                x,
                y,
                w,
                h,
                text: text.into(),
                align: align(a),
                bold: wb.bold(si, r, c),
                error: matches!(cell.value, Value::Error(_)),
                cover: last > c,
            });
        }
    }
    let chosen = st.area();
    let col_heads = cols
        .clone()
        .filter(|c| g.col_span(*c).1 > 0.0)
        .map(|c| {
            let (x, w) = g.col_span(c);
            SheetHead {
                pos: x,
                size: w,
                label: formula::col_name(c as u32).into(),
                on: (chosen.left..=chosen.right).contains(&(c as u32)),
            }
        })
        .collect();
    let row_heads = rows
        .filter(|r| g.row_span(*r).1 > 0.0)
        .map(|r| {
            let (y, h) = g.row_span(r);
            SheetHead {
                pos: y,
                size: h,
                label: (r + 1).to_string().into(),
                on: (chosen.top..=chosen.bottom).contains(&(r as u32)),
            }
        })
        .collect();
    (cells, lines, col_heads, row_heads)
}

/// Shows the selected cell: its box, address and what it holds.
fn show_selection(ui: &AppWindow) {
    let Some((rect, block, area, entry, rtl_sheet)) = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let sheet = &st.wb.sheets[st.sheet];
        let merge = sheet.merges.iter().find(|m| m.contains(st.row, st.col));
        let rect = match merge {
            Some(m) => st.grid.area(
                m.top as usize,
                m.left as usize,
                m.bottom as usize,
                m.right as usize,
            ),
            None => st.grid.area(
                st.row as usize,
                st.col as usize,
                st.row as usize,
                st.col as usize,
            ),
        };
        let area = st.area();
        let block = st.grid.area(
            area.top as usize,
            area.left as usize,
            (area.bottom as usize).min(st.grid.row_count().saturating_sub(1)),
            (area.right as usize).min(st.grid.col_count().saturating_sub(1)),
        );
        Some((
            rect,
            block,
            area,
            st.wb.input(st.sheet, st.row, st.col),
            sheet.rtl,
        ))
    }) else {
        return;
    };
    let bridge = ui.global::<SheetBridge>();
    bridge.set_sel_x(rect.0);
    bridge.set_sel_y(rect.1);
    bridge.set_sel_w(rect.2);
    bridge.set_sel_h(rect.3);
    bridge.set_block_x(block.0);
    bridge.set_block_y(block.1);
    bridge.set_block_w(block.2);
    bridge.set_block_h(block.3);
    bridge.set_many(rect != block);
    let address = if rect == block {
        formula::cell_name(area.top, area.left)
    } else {
        area.text()
    };
    bridge.set_address(address.into());
    bridge.set_entry_rtl(reads_rtl(&entry) || (entry.is_empty() && rtl_sheet));
    bridge.set_entry(entry.into());
    // Header marks follow the selection.
    let mark = |heads: ModelRc<SheetHead>, on: &dyn Fn(&str) -> bool| {
        for i in 0..heads.row_count() {
            if let Some(mut h) = heads.row_data(i) {
                let on = on(&h.label);
                if h.on != on {
                    h.on = on;
                    heads.set_row_data(i, h);
                }
            }
        }
    };
    mark(bridge.get_col_heads(), &|label| {
        formula::parse_cell(&format!("{label}1"))
            .is_some_and(|(_, c)| (area.left..=area.right).contains(&c))
    });
    mark(bridge.get_row_heads(), &|label| {
        label
            .parse::<u32>()
            .is_ok_and(|r| (area.top + 1..=area.bottom + 1).contains(&r))
    });
}

/// Moves the selection by rows and columns (columns as seen: right is
/// the next column in English sheets, the previous in Arabic ones),
/// skipping hidden ones, and scrolls it into view. With `extend` the other
/// corner of the block moves and the cell stays.
fn step(ui: &AppWindow, rows: i32, cols: i32, extend: bool) {
    let scroll = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let cols = if st.grid.rtl { -cols } else { cols };
        let (r0, c0) = if extend { st.to } else { (st.row, st.col) };
        let mut r = r0 as i64;
        let mut c = c0 as i64;
        let max_r = st.grid.row_count() as i64 - 1;
        let max_c = st.grid.col_count() as i64 - 1;
        let mut moved = false;
        for _ in 0..rows.unsigned_abs() {
            let mut n = r + rows.signum() as i64;
            while (0..=max_r).contains(&n) && st.grid.row_span(n as usize).1 <= 0.0 {
                n += rows.signum() as i64;
            }
            if (0..=max_r).contains(&n) {
                r = n;
                moved = true;
            }
        }
        for _ in 0..cols.unsigned_abs() {
            let mut n = c + cols.signum() as i64;
            while (0..=max_c).contains(&n) && st.grid.col_span(n as usize).1 <= 0.0 {
                n += cols.signum() as i64;
            }
            if (0..=max_c).contains(&n) {
                c = n;
                moved = true;
            }
        }
        if extend {
            st.to = (r as u32, c as u32);
        } else {
            st.pick(r as u32, c as u32);
        }
        if !moved {
            return None;
        }
        let (x, y) = st.grid.reveal(r as usize, c as usize, st.view);
        Some((x, y))
    });
    if let Some((x, y)) = scroll {
        let bridge = ui.global::<SheetBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                st.view.0 = x;
                st.view.1 = y;
            }
        });
        fill(ui, false);
    }
    show_selection(ui);
}

/// Runs a change on the workbook, keeping the state before it to undo.
/// False when it could not be made.
fn change(
    ui: &AppWindow,
    f: impl FnOnce(&mut Workbook, usize, u32, u32) -> Result<Option<(String, String)>, String>,
) -> bool {
    let result = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let before = st.wb.clone();
        match f(&mut st.wb, st.sheet, st.row, st.col) {
            Ok(note) => {
                st.undo.push((before, st.sheet));
                if st.undo.len() > UNDO {
                    st.undo.remove(0);
                }
                st.redo.clear();
                Some(Ok(note))
            }
            Err(e) => {
                st.wb = before;
                Some(Err(e))
            }
        }
    });
    match result {
        Some(Ok(note)) => {
            ui.set_md_unsaved(true);
            show_sheet(ui, false);
            if let Some((en, ar)) = note {
                say(ui, en, ar);
            }
            true
        }
        Some(Err(e)) => {
            say(ui, e.clone(), e);
            false
        }
        None => false,
    }
}

/// Puts what is being typed in its cell. False when it cannot go there (a
/// formula that cannot be read): the cell stays open to put it right.
pub fn flush(ui: &AppWindow) -> bool {
    let bridge = ui.global::<SheetBridge>();
    if !bridge.get_editing() {
        return true;
    }
    let text = bridge.get_entry().to_string();
    let same = with_state(|s| {
        s.sheet
            .as_ref()
            .is_none_or(|st| st.wb.input(st.sheet, st.row, st.col) == text)
    });
    if !same {
        let done = change(ui, |wb, sheet, row, col| {
            wb.set(sheet, row, col, &text).map_err(|e| e.0)?;
            Ok(None)
        });
        if !done {
            // `change` left the workbook alone; so is what was typed.
            bridge.set_entry(text.into());
            return false;
        }
    }
    bridge.set_editing(false);
    true
}

/// Gives the keys back to the grid.
fn focus_grid(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    bridge.set_focus_grid(bridge.get_focus_grid() + 1);
}

/// Typing in a cell was finished: `how` is 1 to go down, 2 to the next
/// column, 3 up, 4 to the column before, -1 to cancel.
fn commit(ui: &AppWindow, text: &str, how: i32) {
    let bridge = ui.global::<SheetBridge>();
    if how < 0 {
        bridge.set_editing(false);
        show_selection(ui);
        focus_grid(ui);
        return;
    }
    bridge.set_entry(text.into());
    if !flush(ui) {
        return;
    }
    let next = if bridge.get_rtl() { -1 } else { 1 };
    match how {
        1 => step(ui, 1, 0, false),
        2 => step(ui, 0, next, false),
        3 => step(ui, -1, 0, false),
        4 => step(ui, 0, -next, false),
        _ => show_selection(ui),
    }
    focus_grid(ui);
}

/// Takes a step back (or forward again).
fn travel(ui: &AppWindow, forward: bool) {
    let moved = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (wb, sheet) = if forward {
            st.redo.pop()?
        } else {
            st.undo.pop()?
        };
        let now = (std::mem::replace(&mut st.wb, wb), st.sheet);
        if forward {
            st.undo.push(now);
        } else {
            st.redo.push(now);
        }
        st.sheet = sheet.min(st.wb.sheets.len() - 1);
        Some(())
    });
    if moved.is_some() {
        ui.set_md_unsaved(true);
        show_sheet(ui, false);
    }
}

/// Copies or cuts the selected block, for here and for other apps.
fn copy(ui: &AppWindow, cut: bool) {
    let taken = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let area = st.area();
        Some(st.wb.copy_block(st.sheet, area).map(|block| {
            let text = st.wb.block_text(st.sheet, area);
            st.clip = Some(Clip {
                block,
                text: text.clone(),
                cut,
            });
            (area, text)
        }))
    });
    match taken {
        Some(Ok((area, text))) => {
            crate::clip::copy(&text);
            let at = area.text();
            if cut {
                say(
                    ui,
                    format!("Cut {at}: paste to move it"),
                    format!("قُصّ {at}: ألصقه لنقله"),
                );
            } else {
                say(ui, format!("Copied {at}"), format!("نُسخ {at}"));
            }
        }
        Some(Err(e)) => say(ui, e.0.clone(), e.0),
        None => {}
    }
}

/// Pastes at the selected block: cells copied here with their looks and
/// formulas, anything else as text.
fn paste(ui: &AppWindow) {
    let text = crate::clip::text()
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let Some((into, clip)) = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let ours = st.clip.take_if(|c| c.text == text);
        Some((st.area(), ours))
    }) else {
        return;
    };
    if clip.is_none() && text.is_empty() {
        say(
            ui,
            "There is nothing to paste.".into(),
            "لا شيء للصق.".into(),
        );
        return;
    }
    let mut wrote = None;
    let done = change(ui, |wb, sheet, _, _| {
        let area = match &clip {
            Some(c) if c.cut => {
                let from = wb
                    .block_sheet(&c.block)
                    .ok_or("The sheet this was cut from is gone.")?;
                wb.move_block(from, c.block.area, sheet, into.top, into.left)
            }
            Some(c) => wb.paste_block(sheet, into, &c.block),
            None => wb.paste_text(sheet, into, &text),
        };
        wrote = Some(area.map_err(|e| e.0)?);
        Ok(None)
    });
    with_state(|s| {
        if let Some(st) = s.sheet.as_mut() {
            // A copy can be pasted again; a cut block moves once.
            st.clip = clip.filter(|c| !(done && c.cut));
            if let Some(area) = wrote.filter(|_| done) {
                st.pick_area(area);
            }
        }
    });
    show_selection(ui);
}

/// The first row and column of the selected block, and how many of each.
fn chosen(st: &SheetState) -> (u32, u32, u32, u32) {
    let a = st.area();
    (a.top, a.left, a.bottom - a.top + 1, a.right - a.left + 1)
}

fn action(ui: &AppWindow, kind: &str) {
    if !flush(ui) {
        return;
    }
    run_action(ui, kind);
    focus_grid(ui);
}

fn run_action(ui: &AppWindow, kind: &str) {
    let Some((top, left, high, wide)) = with_state(|s| s.sheet.as_ref().map(chosen)) else {
        return;
    };
    match kind {
        "undo" => travel(ui, false),
        "redo" => travel(ui, true),
        "copy" => copy(ui, false),
        "cut" => copy(ui, true),
        "paste" => paste(ui),
        "select-all" => {
            with_state(|s| {
                if let Some(st) = s.sheet.as_mut() {
                    let (rows, cols) = st.wb.sheets[st.sheet].size();
                    st.pick_area(Area {
                        top: 0,
                        left: 0,
                        bottom: rows.max(1) - 1,
                        right: cols.max(1) - 1,
                    });
                }
            });
            show_selection(ui);
        }
        "clear" => {
            let area = Area {
                top,
                left,
                bottom: top + high - 1,
                right: left + wide - 1,
            };
            change(ui, |wb, s, _, _| {
                wb.clear_block(s, area).map_err(|e| e.0)?;
                Ok(None)
            });
        }
        "insert-row" => {
            change(ui, |wb, s, _, _| {
                wb.insert_rows(s, top, high).map_err(|e| e.0)?;
                Ok(None)
            });
        }
        "delete-row" => {
            change(ui, |wb, s, _, _| {
                wb.delete_rows(s, top, high).map_err(|e| e.0)?;
                Ok(None)
            });
        }
        "insert-col" => {
            change(ui, |wb, s, _, _| {
                wb.insert_cols(s, left, wide).map_err(|e| e.0)?;
                Ok(None)
            });
        }
        "delete-col" => {
            change(ui, |wb, s, _, _| {
                wb.delete_cols(s, left, wide).map_err(|e| e.0)?;
                Ok(None)
            });
        }
        "sort-up" | "sort-down" => {
            let down = kind == "sort-down";
            change(ui, move |wb, s, r, c| {
                let area = wb.sort(s, r, c, down).map_err(|e| e.0)?;
                let col = formula::col_name(c);
                Ok(Some((
                    format!("Sorted {} by column {col}", area.text()),
                    format!("رُتّبت {} حسب العمود {col}", area.text()),
                )))
            });
        }
        "filter" => {
            change(ui, |wb, s, r, c| {
                let value = wb.shown(s, r, c);
                wb.filter(s, r, c, vec![value.clone()]).map_err(|e| e.0)?;
                Ok(Some((
                    format!("Showing rows with “{value}”"),
                    format!("تظهر الصفوف التي فيها «{value}»"),
                )))
            });
        }
        "clear-filter" => {
            change(ui, |wb, s, _, _| {
                wb.clear_filter(s);
                Ok(None)
            });
        }
        "add-sheet" => {
            let base = match language() {
                Language::English => "Sheet",
                Language::Arabic => "ورقة",
            };
            change(ui, move |wb, _, _, _| {
                let n = wb.sheets.len() + 1;
                wb.add_sheet(&format!("{base}{n}"));
                Ok(None)
            });
            with_state(|s| {
                if let Some(st) = s.sheet.as_mut() {
                    st.sheet = st.wb.sheets.len() - 1;
                    st.pick(0, 0);
                }
            });
            show_sheet(ui, true);
        }
        _ => {}
    }
}

/// Saves a copy beside the file (later saves go to the same copy). A CSV
/// keeps the sheet on show.
/// Saves the spreadsheet (a copy the first time). False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    if !flush(ui) {
        return false;
    }
    let Some(file) = with_state(|s| s.sheet.as_ref().and(s.file.clone())) else {
        return false;
    };
    // `copy_path` reads the language, so it runs outside the state borrow.
    let usual = if file == crate::markdown::copy_path_of(&file) {
        file.clone()
    } else {
        crate::markdown::copy_path(&file)
    };
    let Some(out) = crate::tabs::save_target(&file, usual) else {
        return false;
    };
    let Some((path, bytes, csv_note)) = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let bytes = match st.wb.kind {
            Kind::Csv { delimiter, bom } => Ok(st.wb.to_csv(st.sheet, delimiter, bom)),
            Kind::Xlsx => st.wb.to_xlsx().map_err(|e| e.0),
        };
        Some((
            out,
            bytes,
            matches!(st.wb.kind, Kind::Csv { .. }) && st.wb.sheets.len() > 1,
        ))
    }) else {
        return false;
    };
    let written = bytes.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()));
    match written {
        Ok(()) => {
            with_state(|s| {
                s.file = Some(path.clone());
                s.settings.opened(&path);
            });
            save_settings();
            crate::tabs::saved_as(ui, &file, &path);
            ui.set_file_name(file_name(&path).into());
            ui.set_md_unsaved(false);
            let name = file_name(&path);
            if csv_note {
                say(
                    ui,
                    format!("Saved {name} (a CSV file keeps one sheet: this one)"),
                    format!("حُفظ {name} (ملف CSV يحفظ ورقة واحدة: هذه)"),
                );
            } else {
                say(ui, format!("Saved {name}"), format!("حُفظ {name}"));
            }
            true
        }
        Err(e) => {
            say(
                ui,
                format!("Could not save: {e}"),
                format!("تعذّر الحفظ: {e}"),
            );
            false
        }
    }
}

/// Exports as PDF, or as the other spreadsheet type (CSV or Excel).
fn export(ui: &AppWindow) {
    if !flush(ui) {
        return;
    }
    let Some((path, csv)) = with_state(|s| {
        let st = s.sheet.as_ref()?;
        Some((s.file.clone()?, matches!(st.wb.kind, Kind::Csv { .. })))
    }) else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut dialog = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]);
    dialog = if csv {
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
    let done = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let ext = out
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Some(match ext.as_str() {
            "xlsx" => st
                .wb
                .to_xlsx()
                .map_err(|e| e.0)
                .and_then(|b| std::fs::write(&out, b).map_err(|e| e.to_string())),
            "csv" => {
                std::fs::write(&out, st.wb.to_csv(st.sheet, ',', true)).map_err(|e| e.to_string())
            }
            _ => hc_office::convert::workbook_to_pdf(&st.wb)
                .and_then(|d| d.save(&out))
                .map_err(|e| e.to_string()),
        })
    });
    match done {
        Some(Ok(())) => say(
            ui,
            format!("Exported {}", file_name(&out)),
            format!("صُدّر {}", file_name(&out)),
        ),
        Some(Err(e)) => say(
            ui,
            format!("Could not export: {e}"),
            format!("تعذّر التصدير: {e}"),
        ),
        None => {}
    }
}

/// Connects the spreadsheet callbacks.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    bridge.set_drag_scrolls(cfg!(target_os = "android"));

    let w = ui.as_weak();
    bridge.on_scrolled(move |x, y, width, height| {
        let ui = w.unwrap();
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                st.view = (x, y, width, height);
            }
        });
        fill(&ui, false);
    });

    let w = ui.as_weak();
    bridge.on_pressed(move |x, y, extend| {
        let ui = w.unwrap();
        if !flush(&ui) {
            return;
        }
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut()
                && let (Some(r), Some(c)) = (st.grid.row_at(y), st.grid.col_at(x))
            {
                if extend {
                    st.to = (r as u32, c as u32);
                } else {
                    st.pick(r as u32, c as u32);
                }
            }
        });
        show_selection(&ui);
        focus_grid(&ui);
    });

    let w = ui.as_weak();
    bridge.on_dragged(move |x, y| {
        let ui = w.unwrap();
        if ui.global::<SheetBridge>().get_editing() {
            return;
        }
        let scroll = with_state(|s| {
            let st = s.sheet.as_mut()?;
            let x = x.clamp(0.0, (st.grid.width() - 1.0).max(0.0));
            let y = y.clamp(0.0, (st.grid.height() - 1.0).max(0.0));
            let (r, c) = (st.grid.row_at(y)?, st.grid.col_at(x)?);
            if st.to == (r as u32, c as u32) {
                return None;
            }
            st.to = (r as u32, c as u32);
            Some(st.grid.reveal(r, c, st.view))
        });
        let Some((x, y)) = scroll else { return };
        let bridge = ui.global::<SheetBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
        show_selection(&ui);
    });

    let w = ui.as_weak();
    bridge.on_edit(move || {
        let bridge_ui = w.unwrap();
        let bridge = bridge_ui.global::<SheetBridge>();
        if bridge.get_editing() {
            return;
        }
        bridge.set_quick(false);
        bridge.set_editing(true);
        bridge.set_focus_entry(bridge.get_focus_entry() + 1);
    });

    let w = ui.as_weak();
    bridge.on_step(move |rows, cols, extend| step(&w.unwrap(), rows, cols, extend));

    let w = ui.as_weak();
    bridge.on_commit(move |text, how| commit(&w.unwrap(), &text, how));

    let w = ui.as_weak();
    bridge.on_action(move |kind| action(&w.unwrap(), &kind));

    let w = ui.as_weak();
    bridge.on_typed(move |text| {
        let ui = w.unwrap();
        let printable = text.chars().count() == 1
            && text
                .chars()
                .all(|c| !c.is_control() && !matches!(c as u32, 0xE000..=0xF8FF));
        if printable {
            let bridge = ui.global::<SheetBridge>();
            bridge.set_entry_rtl(reads_rtl(&text));
            bridge.set_entry(SharedString::from(text.as_str()));
            bridge.set_quick(true);
            bridge.set_editing(true);
            bridge.set_focus_entry(bridge.get_focus_entry() + 1);
        }
        printable
    });

    let w = ui.as_weak();
    bridge.on_pick_tab(move |i| {
        let ui = w.unwrap();
        if !flush(&ui) {
            return;
        }
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                // Tabs list the shown sheets only.
                let index = st
                    .wb
                    .sheets
                    .iter()
                    .enumerate()
                    .filter(|(_, sh)| !sh.hidden)
                    .nth(i.max(0) as usize)
                    .map(|(n, _)| n);
                if let Some(n) = index {
                    st.sheet = n;
                    st.pick(0, 0);
                }
            }
        });
        show_sheet(&ui, true);
        focus_grid(&ui);
    });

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
}
