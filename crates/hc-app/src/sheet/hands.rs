//! Presses and drags on the sheet: selecting, filling on, moving cells,
//! picking, moving and sizing what lies over them, drawing, and the widths
//! and heights at the heads.

use std::fmt::Write as _;

use hc_office::OfficeError;
use hc_office::book::{Area, Book, Margin};
use slint::ComponentHandle;

use super::{
    SheetState, act, begin, change, flush, focus, lay, menu_at, open_filter, scroll, show,
    show_frame, show_note, show_objects, show_selection,
};
use crate::ui::{AppWindow, SheetBridge};
use crate::{all_tools, with_state};

/// How near a corner, a line or a dot the mouse, and a finger, take it.
const REACH: f32 = 5.0;
const REACH_FINGER: f32 = 18.0;
/// The rubber's size, in pixels of the screen.
const RUBBER: f32 = 14.0;
/// Rows and columns are not made thinner than this by dragging.
const THIN: f32 = 4.0;

/// The dots round a picked object: which sides each moves, from the sheet's
/// start and the top.
pub const GRIPS: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

/// Where a dot is, on a box told from the sheet's start.
pub fn grip_at([x, y, w, h]: [f32; 4], (gx, gy): (i8, i8)) -> (f32, f32) {
    (
        x + w * (f32::from(gx) + 1.0) / 2.0,
        y + h * (f32::from(gy) + 1.0) / 2.0,
    )
}

/// A box with one of its dots (none: all of it) moved this far.
fn dragged(start: [f32; 4], grip: Option<(i8, i8)>, dx: f32, dy: f32, even: bool) -> [f32; 4] {
    let [x, y, w, h] = start;
    let Some((gx, gy)) = grip else {
        return [(x + dx).max(0.0), (y + dy).max(0.0), w, h];
    };
    let mut wide = (w + dx * f32::from(gx)).max(THIN);
    let mut tall = (h + dy * f32::from(gy)).max(THIN);
    if even && gx != 0 && gy != 0 && w > 0.0 && h > 0.0 {
        // Corners keep the shape of pictures.
        let by = (wide / w).max(tall / h);
        (wide, tall) = (w * by, h * by);
    }
    [
        if gx < 0 { (x + w - wide).max(0.0) } else { x },
        if gy < 0 { (y + h - tall).max(0.0) } else { y },
        wide,
        tall,
    ]
}

/// A tool used on the sheet itself.
pub enum Tool {
    Pen { color: [u8; 3], width: f32 },
    Rubber,
    Painter,
}

impl Tool {
    /// The tool of this name, with what its form gave.
    pub fn new(book: &mut Book, id: &str, given: &[(String, String)]) -> hc_office::Result<Self> {
        let said = |key: &str| {
            given
                .iter()
                .find(|(k, v)| k == key && !v.is_empty())
                .map(|(_, v)| v.as_str())
        };
        Ok(match id {
            "draw.pen" => Self::Pen {
                color: match said("color") {
                    None => [0; 3],
                    Some(c) => {
                        let hex = c.trim_start_matches('#');
                        let n = u32::from_str_radix(hex, 16)
                            .ok()
                            .filter(|_| hex.len() == 6)
                            .ok_or_else(|| OfficeError("color must be a color, RRGGBB".into()))?;
                        [(n >> 16) as u8, (n >> 8) as u8, n as u8]
                    }
                },
                width: match said("width") {
                    None => 2.0,
                    Some(w) => hc_core::digits::number::<f32>(w)
                        .filter(|w| (0.5..=50.0).contains(w))
                        .ok_or_else(|| OfficeError("width must be 0.5 to 50".into()))?,
                },
            },
            "draw.eraser" => Self::Rubber,
            _ => {
                book.use_tool("edit.formatPainter", &[])?;
                Self::Painter
            }
        })
    }

    /// The engine's name for it.
    pub fn id(&self) -> &'static str {
        match self {
            Self::Pen { .. } => "draw.pen",
            Self::Rubber => "draw.eraser",
            Self::Painter => "edit.formatPainter",
        }
    }
}

/// What the pointer holds while it is down.
pub enum Held {
    Nothing,
    /// The other end of the selected block.
    Block,
    /// The end of a block of cells pointed at for a formula, from this cell.
    Pointing((u32, u32)),
    /// The corner that fills cells on, up to this cell.
    Fill((u32, u32)),
    /// The block itself, held at a cell, over this one now.
    Cells {
        from: (u32, u32),
        now: (u32, u32),
    },
    /// An object or one of its dots: where it was pressed and is now, on
    /// the sheet.
    Object {
        id: u32,
        kind: &'static str,
        grip: Option<(i8, i8)>,
        start: [f32; 4],
        from: (f32, f32),
        now: [f32; 4],
        moved: bool,
        /// It was picked before this press.
        again: bool,
    },
    /// The edge of a column (or row): its size, and where it was pressed.
    Edge {
        cols: bool,
        at: u32,
        size: f32,
        from: f32,
        now: f32,
    },
    /// Whole columns (or rows) from this one.
    Heads {
        cols: bool,
        first: u32,
    },
    Ink(Vec<[f32; 2]>),
    Rub,
    /// The end of a margin on a ruler, on one page: its size now, in inches.
    Margin {
        which: Margin,
        page: usize,
        now: f32,
    },
}

impl Held {
    /// The object being dragged, and where it is now.
    pub fn object(&self) -> Option<(u32, [f32; 4])> {
        match self {
            Self::Object { id, now, .. } => Some((*id, *now)),
            _ => None,
        }
    }

    /// Where a drag would put cells, or the line of a new width.
    pub fn ghost(&self, st: &SheetState) -> Option<(f32, f32, f32, f32)> {
        let b = st.book.block();
        match self {
            Self::Fill(to) => Some(lay::area(&st.grid, filled(b, *to))),
            Self::Cells { from, now } => Some(lay::area(&st.grid, shifted(b, *from, *now))),
            Self::Edge {
                cols,
                at,
                size,
                from,
                now,
            } => {
                let size = (size + now - from).max(0.0);
                Some(if *cols {
                    let (x, w) = st.grid.col_span(*at as usize);
                    let x = if st.grid.rtl { x + w - size } else { x + size };
                    (x - 1.0, 0.0, 2.0, st.grid.height())
                } else {
                    let (y, _) = st.grid.row_span(*at as usize);
                    (0.0, y + size - 1.0, st.grid.width(), 2.0)
                })
            }
            _ => None,
        }
    }

    /// The line drawn by the pen so far: its path in the view, colour and
    /// width.
    pub fn trace(&self, st: &SheetState) -> Option<(String, [u8; 3], f32)> {
        let (Self::Ink(points), Some(Tool::Pen { color, width })) = (self, &st.tool) else {
            return None;
        };
        let mut path = String::new();
        for (i, [x, y]) in points.iter().enumerate() {
            let (x, y, ..) = lay::from_start(&st.grid, st.zoom, [*x, *y, 0.0, 0.0]);
            let (x, y) = st.in_view(x, y);
            let letter = if i == 0 { 'M' } else { 'L' };
            write!(path, "{letter}{x:.1} {y:.1}").ok();
        }
        // A dot is a very short line.
        if points.len() == 1 {
            path.push_str("l0.1 0");
        }
        Some((path, *color, width * st.zoom))
    }
}

/// The block that filling on from `b` to a cell makes: along the way it is
/// dragged further.
fn filled(b: Area, (row, col): (u32, u32)) -> Area {
    let down = row.saturating_sub(b.bottom).max(b.top.saturating_sub(row));
    let across = col.saturating_sub(b.right).max(b.left.saturating_sub(col));
    if down >= across {
        Area {
            top: b.top.min(row),
            bottom: b.bottom.max(row),
            ..b
        }
    } else {
        Area {
            left: b.left.min(col),
            right: b.right.max(col),
            ..b
        }
    }
}

/// The block moved by what lies between two cells, kept on the sheet.
fn shifted(b: Area, from: (u32, u32), now: (u32, u32)) -> Area {
    let move_by = |a: u32, z: u32, from: u32, now: u32| {
        let to = (i64::from(a) + i64::from(now) - i64::from(from)).max(0) as u32;
        (to, to + z - a)
    };
    let (top, bottom) = move_by(b.top, b.bottom, from.0, now.0);
    let (left, right) = move_by(b.left, b.right, from.1, now.1);
    Area {
        top,
        left,
        bottom,
        right,
    }
}

impl SheetState {
    /// Where on the sheet a place in the view is: over frozen parts they
    /// count, elsewhere what is scrolled there.
    fn on_sheet(&self, x: f32, y: f32) -> (f32, f32) {
        let (wide, tall) = self.stay_size();
        let across = if self.grid.rtl {
            if wide > 0.0 && x >= self.view.2 - wide {
                x + self.grid.width() - self.view.2
            } else {
                x + self.view.0
            }
        } else if x < wide {
            x
        } else {
            x + self.view.0
        };
        (across, if y < tall { y } else { y + self.view.1 })
    }

    /// Where in the view a place on the sheet is.
    pub(super) fn in_view(&self, x: f32, y: f32) -> (f32, f32) {
        let (wide, tall) = self.stay_size();
        let across = if self.grid.rtl {
            if wide > 0.0 && x >= self.grid.width() - wide {
                x - self.grid.width() + self.view.2
            } else {
                x - self.view.0
            }
        } else if x < wide {
            x
        } else {
            x - self.view.0
        };
        (across, if y < tall { y } else { y - self.view.1 })
    }

    /// A place on the sheet as objects count it: from the sheet's start, at
    /// 100 %.
    fn start_of(&self, x: f32, y: f32) -> (f32, f32) {
        let x = if self.grid.rtl {
            self.grid.width() - x
        } else {
            x
        };
        let (x, y) = self.grid.plain(x, y);
        (x / self.zoom, y / self.zoom)
    }

    /// The cell at a place on the sheet, the nearest one outside it.
    fn cell_at(&self, x: f32, y: f32) -> (u32, u32) {
        let x = x.clamp(0.0, (self.grid.width() - 1.0).max(0.0));
        let y = y.clamp(0.0, (self.grid.height() - 1.0).max(0.0));
        (
            self.grid.row_at(y).unwrap_or(0) as u32,
            self.grid.col_at(x).unwrap_or(0) as u32,
        )
    }

    /// The dot of the picked object at a place on the sheet.
    fn grip(&self, x: f32, y: f32, reach: f32) -> Option<(i8, i8)> {
        let (id, _) = self.picked?;
        let rect = self.objects.iter().find(|o| o.id == id)?.rect;
        GRIPS.into_iter().find(|g| {
            let (gx, gy) = grip_at(rect, *g);
            let (px, py, ..) = lay::from_start(&self.grid, self.zoom, [gx, gy, 0.0, 0.0]);
            (px - x).abs() <= reach && (py - y).abs() <= reach
        })
    }

    /// The object on top at a place on the sheet.
    fn object_under(&self, x: f32, y: f32) -> Option<(u32, &'static str)> {
        let (sx, sy) = self.start_of(x, y);
        let o = self.objects.iter().rev().find(|o| {
            let [l, t, w, h] = o.rect;
            // Lines are thin: near is enough.
            (l - 3.0..=l + w + 3.0).contains(&sx) && (t - 3.0..=t + h + 3.0).contains(&sy)
        })?;
        Some((o.id, o.kind))
    }

    /// The block's corner that fills on, and whether a place is on its
    /// border.
    fn edge(&self, x: f32, y: f32) -> (bool, bool) {
        let b = self.book.block();
        let (l, t, w, h) = lay::area(&self.grid, b);
        let (r, d) = (l + w, t + h);
        let corner = if self.grid.rtl { l } else { r - 1.0 };
        let on_corner = (x - corner).abs() <= REACH && (y - d + 1.0).abs() <= REACH;
        let near = |a: f32, z: f32| (a - z).abs() <= 2.5;
        let across = (l - 2.5..=r + 2.5).contains(&x);
        let along = (t - 2.5..=d + 2.5).contains(&y);
        let on_border =
            (across && (near(y, t) || near(y, d))) || (along && (near(x, l) || near(x, r)));
        (on_corner, on_border && self.book.blocks().len() == 1)
    }

    /// The edge of a column or row at a place along its heads, to size it.
    fn head_edge(&self, cols: bool, at: f32) -> Option<u32> {
        let on = |i: usize| {
            let (from, size) = if cols {
                self.grid.col_span(i)
            } else {
                self.grid.row_span(i)
            };
            let end = if cols && self.grid.rtl {
                from
            } else {
                from + size
            };
            (end - at).abs() <= REACH && size > 0.0
        };
        let here = if cols {
            self.grid
                .col_at(at.clamp(0.0, (self.grid.width() - 1.0).max(0.0)))
        } else {
            self.grid.row_at(at)
        }?;
        // The one before ends where this one starts.
        [Some(here), here.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|i| on(*i))
            .map(|i| i as u32)
    }
}

/// Whether a formula being typed can take a cell now.
fn wants_cell(text: &str) -> bool {
    text.starts_with('=')
        && text.trim_end().ends_with([
            '=', '(', ',', ';', '+', '-', '*', '/', '^', '&', '<', '>', ':',
        ])
}

/// Puts the cells pointed at in the formula being typed.
fn point(ui: &AppWindow, from: (u32, u32), to: (u32, u32)) {
    let bridge = ui.global::<SheetBridge>();
    let text = bridge.get_entry().to_string();
    let start = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let at = st.pointed.filter(|at| text.is_char_boundary(*at));
        let at = at.unwrap_or(text.len());
        st.pointed = Some(at);
        Some(at)
    });
    let Some(start) = start else { return };
    let name = hc_office::book::cell_name;
    let (a, z) = (
        (from.0.min(to.0), from.1.min(to.1)),
        (from.0.max(to.0), from.1.max(to.1)),
    );
    let told = if a == z {
        name(a.0, a.1)
    } else {
        format!("{}:{}", name(a.0, a.1), name(z.0, z.1))
    };
    bridge.set_quick(false);
    bridge.set_entry(format!("{}{told}", &text[..start]).into());
    bridge.set_focus_entry(bridge.get_focus_entry() + 1);
}

/// A press in the view. False when a finger found nothing to hold.
fn press(ui: &AppWindow, x: f32, y: f32, shift: bool, ctrl: bool, finger: bool) -> bool {
    let bridge = ui.global::<SheetBridge>();
    bridge.set_finger(finger);
    if bridge.get_editing() {
        let text = bridge.get_entry().to_string();
        let to = with_state(|s| {
            let st = s.sheet.as_mut()?;
            let (sx, sy) = st.on_sheet(x, y);
            let cell = st.cell_at(sx, sy);
            // Another cell in place of the one pointed at last.
            let still = st.pointed.is_some_and(|at| {
                text.get(at..)
                    .is_some_and(|t| t.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'))
                    && text.len() > at
            });
            if !still {
                st.pointed = None;
            }
            if (!still && !wants_cell(&text)) || cell == st.book.cell() {
                return None;
            }
            st.held = Held::Pointing(cell);
            Some(cell)
        });
        if let Some(cell) = to {
            point(ui, cell, cell);
            return true;
        }
        if !flush(ui) {
            return true;
        }
    }
    enum Then {
        Hold,
        Pick,
        Filter,
        Tick,
        Link(String),
        Scroll,
    }
    let reach = if finger { REACH_FINGER } else { REACH };
    let then = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (sx, sy) = st.on_sheet(x, y);
        let (ox, oy) = st.start_of(sx, sy);
        match st.tool {
            Some(Tool::Pen { .. }) => {
                st.held = Held::Ink(vec![[ox, oy]]);
                return Some(Then::Hold);
            }
            Some(Tool::Rubber) => {
                st.held = Held::Rub;
                return Some(Then::Hold);
            }
            _ => {}
        }
        let grip = st.grip(sx, sy, reach);
        let under = match grip {
            Some(_) => st.picked,
            None => st.object_under(sx, sy),
        };
        if let Some((id, kind)) = under
            && st.tool.is_none()
        {
            let again = st.picked.is_some_and(|p| p.0 == id);
            if finger && !again {
                return Some(Then::Scroll);
            }
            let start = st.objects.iter().find(|o| o.id == id)?.rect;
            st.pick_object(Some(id));
            st.held = Held::Object {
                id,
                kind,
                grip,
                start,
                from: (ox, oy),
                now: start,
                moved: false,
                again,
            };
            return Some(Then::Hold);
        }
        if finger {
            return Some(Then::Scroll);
        }
        let had_object = st.picked.is_some();
        st.pick_object(None);
        let cell = st.cell_at(sx, sy);
        if !had_object && !shift && !ctrl && st.tool.is_none() {
            let (corner, border) = st.edge(sx, sy);
            if corner {
                st.held = Held::Fill(cell);
                return Some(Then::Hold);
            }
            if border {
                // Held at the cell of the block nearest to the pointer.
                let b = st.book.block();
                let from = (cell.0.clamp(b.top, b.bottom), cell.1.clamp(b.left, b.right));
                st.held = Held::Cells { from, now: from };
                return Some(Then::Hold);
            }
        }
        if ctrl && let Some((to, outside)) = st.book.link(cell.0, cell.1) {
            if outside {
                return Some(Then::Link(to));
            }
            st.book.pick_named(&to).ok();
            return Some(Then::Pick);
        }
        match button(st, sx, sy, cell) {
            Some("filter") => {
                st.book.pick(cell.0, cell.1);
                return Some(Then::Filter);
            }
            Some(_) if !shift && !ctrl => {
                st.book.pick(cell.0, cell.1);
                return Some(Then::Tick);
            }
            _ => {}
        }
        let one = Area {
            top: cell.0,
            left: cell.1,
            bottom: cell.0,
            right: cell.1,
        };
        if shift {
            st.book.stretch(cell.0, cell.1);
        } else if ctrl {
            st.book.pick_more(one);
        } else {
            st.book.pick(cell.0, cell.1);
        }
        st.held = Held::Block;
        Some(Then::Pick)
    });
    focus(ui);
    match then {
        None | Some(Then::Scroll) => return false,
        Some(Then::Hold) => {
            if with_state(|s| matches!(s.sheet.as_ref().map(|st| &st.held), Some(Held::Rub))) {
                rub(ui, x, y);
            }
            show_selection(ui);
        }
        Some(Then::Pick) => show_selection(ui),
        Some(Then::Filter) => {
            show_selection(ui);
            open_filter(ui);
        }
        Some(Then::Tick) => {
            change(ui, |b| b.use_tool("cell.toggleCheckbox", &[]).map(|_| ()));
        }
        Some(Then::Link(to)) => {
            // The app opens nothing on the internet by itself: the address
            // is shown, and copied to open where the person likes.
            crate::clip::copy(&to);
            super::say(
                ui,
                format!("Link copied: {to}"),
                format!("نُسخ الرابط: {to}"),
            );
        }
    }
    true
}

/// The button in a cell at a place on the sheet: a filter's, or a box to
/// tick.
fn button(st: &SheetState, x: f32, y: f32, (row, col): (u32, u32)) -> Option<&'static str> {
    let one = Area {
        top: row,
        left: col,
        bottom: row,
        right: col,
    };
    let cell = st.book.cells(one).into_iter().next()?;
    let (l, t, w, h) = lay::area(&st.grid, cell.at);
    if cell.filter {
        let size = (h - 3.0).min(17.0);
        let from_end = if st.grid.rtl { x - l } else { l + w - x };
        if from_end <= size + 3.0 && y >= t + h - size - 3.0 {
            return Some("filter");
        }
    }
    cell.tick?;
    let size = h.min(18.0);
    let hit = if cell.text.is_empty() {
        (x - l - w / 2.0).abs() <= size / 2.0
    } else {
        let from_start = if st.grid.rtl { l + w - x } else { x - l };
        from_start <= size + 2.0
    };
    hit.then_some("tick")
}

/// A finger was lifted where it was put down: it picks what is there.
fn tap(ui: &AppWindow, x: f32, y: f32) {
    with_state(|s| {
        let Some(st) = s.sheet.as_mut() else { return };
        let (sx, sy) = st.on_sheet(x, y);
        let under = st.object_under(sx, sy).filter(|_| st.tool.is_none());
        st.pick_object(under.map(|u| u.0));
        if under.is_none() {
            let (row, col) = st.cell_at(sx, sy);
            st.book.pick(row, col);
        }
    });
    let button = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (sx, sy) = st.on_sheet(x, y);
        button(st, sx, sy, st.book.cell()).filter(|_| st.picked.is_none())
    });
    show_selection(ui);
    match button {
        Some("filter") => open_filter(ui),
        Some(_) => {
            change(ui, |b| b.use_tool("cell.toggleCheckbox", &[]).map(|_| ()));
        }
        None => paint(ui),
    }
    focus(ui);
}

/// The pointer moved while it holds something.
fn drag(ui: &AppWindow, x: f32, y: f32) {
    enum Then {
        Nothing,
        Selection((u32, u32)),
        Point((u32, u32), (u32, u32)),
        Frame,
        Object,
        Rub,
    }
    let then = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (sx, sy) = st.on_sheet(x, y);
        let (ox, oy) = st.start_of(sx, sy);
        let cell = st.cell_at(sx, sy);
        Some(match &mut st.held {
            Held::Block => {
                let before = st.book.block();
                st.book.stretch(cell.0, cell.1);
                if st.book.block() == before {
                    Then::Nothing
                } else {
                    Then::Selection(cell)
                }
            }
            Held::Pointing(from) => Then::Point(*from, cell),
            Held::Fill(to) | Held::Cells { now: to, .. } => {
                if *to == cell {
                    Then::Nothing
                } else {
                    *to = cell;
                    Then::Frame
                }
            }
            Held::Object {
                kind,
                grip,
                start,
                from,
                now,
                moved,
                ..
            } => {
                let (dx, dy) = (ox - from.0, oy - from.1);
                // A press that shakes a little moves nothing.
                if !*moved && dx.hypot(dy) * st.zoom < 4.0 {
                    return Some(Then::Nothing);
                }
                *moved = true;
                *now = dragged(*start, *grip, dx, dy, *kind == "image");
                Then::Object
            }
            Held::Ink(points) => {
                points.push([ox, oy]);
                Then::Frame
            }
            Held::Rub => Then::Rub,
            _ => Then::Nothing,
        })
    });
    match then {
        None | Some(Then::Nothing) => {}
        Some(Then::Selection(cell)) => {
            let to = with_state(|s| s.sheet.as_ref().map(|st| st.reveal(cell.0, cell.1)));
            if let Some((x, y)) = to {
                scroll(ui, x, y);
            }
            show_selection(ui);
        }
        Some(Then::Point(from, to)) => point(ui, from, to),
        Some(Then::Frame) => show_frame(ui),
        Some(Then::Object) => show_objects(ui),
        Some(Then::Rub) => rub(ui, x, y),
    }
}

/// Rubs out the ink at a place in the view.
fn rub(ui: &AppWindow, x: f32, y: f32) {
    let gone = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let (sx, sy) = st.on_sheet(x, y);
        let (ox, oy) = st.start_of(sx, sy);
        let size = RUBBER / st.zoom;
        let mut any = false;
        while st.book.rub(ox, oy, size).unwrap_or(false) {
            any = true;
        }
        Some(any)
    });
    if gone == Some(true) {
        show(ui, false);
    }
}

/// With the format painter in the hand, the selected cells take the looks.
fn paint(ui: &AppWindow) {
    let to = with_state(|s| {
        let st = s.sheet.as_mut()?;
        if !matches!(st.tool, Some(Tool::Painter)) {
            return None;
        }
        st.tool = None;
        let b = st.book.block();
        let name = hc_office::book::cell_name;
        Some(format!(
            "{}:{}",
            name(b.top, b.left),
            name(b.bottom, b.right)
        ))
    });
    if let Some(to) = to {
        let given = [("apply".to_string(), to)];
        change(ui, |b| b.use_tool("edit.formatPainter", &given).map(|_| ()));
        all_tools::hush(ui);
    }
}

/// The pointer let go.
fn release(ui: &AppWindow, _x: f32, _y: f32) {
    let held = with_state(|s| {
        let st = s.sheet.as_mut()?;
        Some(std::mem::replace(&mut st.held, Held::Nothing))
    });
    match held {
        Some(Held::Block) => paint(ui),
        Some(Held::Fill(to)) => {
            change(ui, |b| b.fill_to(to.0, to.1));
        }
        Some(Held::Cells { from, now }) => {
            if from == now {
                // A press on the border alone picks the cell there.
                with_state(|s| {
                    if let Some(st) = s.sheet.as_mut() {
                        st.book.pick(now.0, now.1);
                    }
                });
                show_selection(ui);
                return;
            }
            let to =
                with_state(|s| (s.sheet.as_ref()).map(|st| shifted(st.book.block(), from, now)));
            let Some(to) = to else { return };
            let lost = super::lost_by(|b| b.move_deletes(to.top, to.left));
            super::ask_to_delete(ui, &lost, move |ui| {
                change(ui, |b| b.move_to(to.top, to.left));
            });
        }
        Some(Held::Object {
            id,
            now,
            moved: true,
            ..
        }) => {
            change(ui, |b| b.place(id, now));
        }
        Some(Held::Object {
            id,
            kind: kind @ ("slicer" | "control"),
            grip: None,
            start,
            from,
            again,
            ..
        }) => {
            // Buttons and slicers do their work at the first press; a
            // second one can hold them to move.
            let _ = (kind, again);
            let (x, y) = (from.0 - start[0], from.1 - start[1]);
            let done = change(ui, |b| b.press(id, x, y).map(|_| ()));
            if done {
                super::go_on_typing(ui);
            }
        }
        Some(Held::Ink(points)) => {
            let pen = with_state(|s| match s.sheet.as_ref()?.tool {
                Some(Tool::Pen { color, width }) => Some((color, width)),
                _ => None,
            });
            if let Some((color, width)) = pen {
                change(ui, |b| b.ink(&points, color, width));
            }
        }
        _ => {}
    }
    show_frame(ui);
}

/// A double press: types in the cell, or opens what an object says.
fn double(ui: &AppWindow, x: f32, y: f32) {
    let picked = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (sx, sy) = st.on_sheet(x, y);
        // On the corner that fills, a double press fills down as far as the
        // cells beside it go; the engine has no such step, so it only does
        // not start typing.
        Some((st.picked, st.object_under(sx, sy).is_some()))
    });
    let form = match picked {
        Some((Some((_, kind)), _)) => match kind {
            "shape" => "shape.setText",
            "equation" => "equation.edit",
            "chart" => "chart.set",
            "control" => "control.format",
            _ => return,
        },
        Some((None, false)) => {
            begin(ui, None);
            return;
        }
        _ => return,
    };
    act(ui, &format!("ask:{form}"));
}

/// The pointer's shape over a place, and the comment of the cell there.
fn hover(ui: &AppWindow, x: f32, y: f32) {
    let Some((shape, cell)) = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (sx, sy) = st.on_sheet(x, y);
        let shape = if matches!(st.tool, Some(Tool::Pen { .. } | Tool::Rubber)) {
            3
        } else if let Some(grip) = st.grip(sx, sy, REACH) {
            match grip {
                (0, _) => 5,
                (_, 0) => 4,
                (a, b) if (a == b) != st.grid.rtl => 6,
                _ => 7,
            }
        } else if let Some((_, kind)) = st.object_under(sx, sy) {
            if matches!(kind, "slicer" | "control") {
                8
            } else {
                1
            }
        } else {
            match st.edge(sx, sy) {
                _ if st.picked.is_some() => 0,
                (true, _) => 3,
                (_, true) => 1,
                _ => 0,
            }
        };
        Some((shape, st.cell_at(sx, sy)))
    }) else {
        return;
    };
    let bridge = ui.global::<SheetBridge>();
    if bridge.get_pointer() != shape {
        bridge.set_pointer(shape);
    }
    let noted = with_state(|s| {
        s.sheet
            .as_ref()
            .is_some_and(|st| st.notes.contains_key(&cell))
    });
    if noted || !bridge.get_note().is_empty() {
        show_note(ui, Some(cell));
    }
}

/// The right button: picks what is there, unless it is selected, and opens
/// its menu.
fn press_other(ui: &AppWindow, x: f32, y: f32) {
    if !flush(ui) {
        return;
    }
    with_state(|s| {
        let Some(st) = s.sheet.as_mut() else { return };
        let (sx, sy) = st.on_sheet(x, y);
        let under = st.object_under(sx, sy);
        st.pick_object(under.map(|u| u.0));
        let (row, col) = st.cell_at(sx, sy);
        let inside = st
            .book
            .blocks()
            .iter()
            .any(|b| (b.top..=b.bottom).contains(&row) && (b.left..=b.right).contains(&col));
        if under.is_none() && !inside {
            st.book.pick(row, col);
        }
    });
    show_selection(ui);
    menu_at(ui, "here", "here", x, y);
}

/// Where along the sheet a place at the heads is.
fn along(st: &SheetState, cols: bool, at: f32) -> f32 {
    if cols {
        st.on_sheet(at, 0.0).0
    } else {
        st.on_sheet(0.0, at).1
    }
}

fn head_press(ui: &AppWindow, cols: bool, at: f32, shift: bool) {
    if !flush(ui) {
        return;
    }
    with_state(|s| {
        let Some(st) = s.sheet.as_mut() else { return };
        st.pick_object(None);
        let on = along(st, cols, at);
        if let Some(edge) = st.head_edge(cols, on) {
            let size = if cols {
                st.grid.col_span(edge as usize).1
            } else {
                st.grid.row_span(edge as usize).1
            };
            let from = if cols && st.grid.rtl { -at } else { at };
            st.held = Held::Edge {
                cols,
                at: edge,
                size,
                from,
                now: from,
            };
            return;
        }
        let (row, col) = st.cell_at(on, on);
        let i = if cols { col } else { row };
        let b = st.book.block();
        let first = match (shift, cols) {
            (false, _) => i,
            (true, true) => b.left,
            (true, false) => b.top,
        };
        st.held = Held::Heads { cols, first };
        if cols {
            st.book.pick_cols(first, i);
        } else {
            st.book.pick_rows(first, i);
        }
    });
    show_selection(ui);
    paint_heads(ui);
    focus(ui);
}

/// The painter works on whole rows and columns too.
fn paint_heads(ui: &AppWindow) {
    if with_state(|s| {
        s.sheet
            .as_ref()
            .is_some_and(|st| matches!(st.held, Held::Heads { .. }))
    }) {
        paint(ui);
    }
}

fn head_drag(ui: &AppWindow, at: f32) {
    let sizing = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let rtl = st.grid.rtl;
        let on = match st.held {
            Held::Heads { cols, .. } => along(st, cols, at),
            _ => 0.0,
        };
        let (row, col) = st.cell_at(on, on);
        match &mut st.held {
            Held::Edge { cols, now, .. } => {
                *now = if *cols && rtl { -at } else { at };
                Some(true)
            }
            Held::Heads { cols: true, first } => {
                let first = *first;
                st.book.pick_cols(first, col);
                Some(false)
            }
            Held::Heads { first, .. } => {
                let first = *first;
                st.book.pick_rows(first, row);
                Some(false)
            }
            _ => None,
        }
    });
    match sizing {
        Some(true) => show_frame(ui),
        Some(false) => show_selection(ui),
        None => {}
    }
}

fn head_release(ui: &AppWindow) {
    let held = with_state(|s| {
        let st = s.sheet.as_mut()?;
        Some((std::mem::replace(&mut st.held, Held::Nothing), st.zoom))
    });
    if let Some((
        Held::Edge {
            cols,
            at,
            size,
            from,
            now,
        },
        zoom,
    )) = held
        && (now - from).abs() > 1.0
    {
        let px = (size + now - from).max(0.0) / zoom;
        let px = if px < THIN { 0.0 } else { px };
        change(ui, |b| {
            if cols {
                b.set_width(at, px)
            } else {
                b.set_height(at, px)
            }
        });
    }
    show_frame(ui);
}

/// A double press on an edge fits it to what it holds.
fn head_double(ui: &AppWindow, cols: bool, at: f32) {
    let edge = with_state(|s| {
        let st = s.sheet.as_mut()?;
        st.held = Held::Nothing;
        st.head_edge(cols, along(st, cols, at))
    });
    if let Some(i) = edge {
        change(ui, |b| {
            if cols {
                b.fit_width(i)
            } else {
                let rows = format!("{0}:{0}", i + 1);
                b.use_tool("home.autofitRowHeight", &[("rows".into(), rows)])
                    .map(|_| ())
            }
        });
    }
}

fn head_other(ui: &AppWindow, cols: bool, at: f32) {
    if !flush(ui) {
        return;
    }
    with_state(|s| {
        let Some(st) = s.sheet.as_mut() else { return };
        st.pick_object(None);
        let on = along(st, cols, at);
        let (row, col) = st.cell_at(on, on);
        let b = st.book.block();
        // A press on heads that are selected keeps them all.
        if cols && !(b.top == 0 && b.bottom > 100_000 && (b.left..=b.right).contains(&col)) {
            st.book.pick_cols(col, col);
        } else if !cols && !(b.left == 0 && b.right > 10_000 && (b.top..=b.bottom).contains(&row)) {
            st.book.pick_rows(row, row);
        }
    });
    show_selection(ui);
    let (x, y) = if cols { (at, 0.0) } else { (0.0, at) };
    menu_at(ui, "here", if cols { "columns" } else { "rows" }, x, y);
}

/// Connects what the pointer does.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    let w = ui.as_weak();
    bridge
        .on_pressed(move |x, y, shift, ctrl, finger| press(&w.unwrap(), x, y, shift, ctrl, finger));
    let w = ui.as_weak();
    bridge.on_tapped(move |x, y| tap(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_dragged(move |x, y| drag(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_released(move |x, y| release(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_pressed_other(move |x, y| press_other(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_double_pressed(move |x, y| double(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_hovered(move |x, y| hover(&w.unwrap(), x, y));
    // A foot of the block: the other end stays.
    bridge.on_hold(|first| {
        with_state(|s| {
            if let Some(st) = s.sheet.as_mut() {
                let b = st.book.block();
                let (stays, goes) = if first {
                    ((b.bottom, b.right), (b.top, b.left))
                } else {
                    ((b.top, b.left), (b.bottom, b.right))
                };
                st.book.pick(stays.0, stays.1);
                st.book.stretch(goes.0, goes.1);
                st.held = Held::Block;
            }
        });
    });
    let w = ui.as_weak();
    bridge.on_head_pressed(move |cols, at, shift| head_press(&w.unwrap(), cols, at, shift));
    let w = ui.as_weak();
    bridge.on_head_dragged(move |at| head_drag(&w.unwrap(), at));
    let w = ui.as_weak();
    bridge.on_head_released(move |_| head_release(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_head_double(move |cols, at| head_double(&w.unwrap(), cols, at));
    bridge.on_head_hovered(|cols, at| {
        with_state(|s| {
            let st = s.sheet.as_ref()?;
            st.head_edge(cols, along(st, cols, at))
        })
        .is_some()
    });
    let w = ui.as_weak();
    bridge.on_head_other(move |cols, at| head_other(&w.unwrap(), cols, at));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(rtl: bool) -> SheetState {
        let mut st = SheetState::new(Book::blank(rtl));
        st.view = (0.0, 0.0, 500.0, 300.0);
        st.lay();
        st
    }

    #[test]
    fn dots_move_their_own_sides() {
        let start = [100.0, 50.0, 200.0, 100.0];
        assert_eq!(
            dragged(start, None, 10.0, -80.0, false),
            [110.0, 0.0, 200.0, 100.0]
        );
        assert_eq!(
            dragged(start, Some((-1, 0)), 20.0, 9.0, false),
            [120.0, 50.0, 180.0, 100.0]
        );
        let even = dragged(start, Some((1, 1)), 200.0, 0.0, true);
        assert_eq!(even, [100.0, 50.0, 400.0, 200.0]);
        assert_eq!(grip_at(start, (1, 1)), (300.0, 150.0));
    }

    #[test]
    fn filling_goes_one_way_and_moving_stays_on_the_sheet() {
        let b = Area {
            top: 2,
            left: 2,
            bottom: 3,
            right: 3,
        };
        let down = filled(b, (9, 4));
        assert_eq!((down.bottom, down.right), (9, 3));
        let across = filled(b, (4, 9));
        assert_eq!((across.bottom, across.right), (3, 9));
        let up = shifted(b, (2, 2), (0, 5));
        assert_eq!((up.top, up.left, up.bottom, up.right), (0, 5, 1, 6));
        assert_eq!(shifted(b, (3, 3), (0, 3)).top, 0);
    }

    #[test]
    fn places_in_the_view_are_found_on_the_sheet() {
        for rtl in [false, true] {
            let mut st = state(rtl);
            st.book.pick(1, 1);
            st.book.act("freeze").unwrap();
            st.lay();
            st.view = (300.0, 400.0, 500.0, 300.0);
            // The first cell stays at the reading start.
            let start = if rtl { 495.0 } else { 5.0 };
            let (x, y) = st.on_sheet(start, 5.0);
            assert_eq!(st.cell_at(x, y), (0, 0));
            assert_eq!(st.in_view(x, y), (start, 5.0));
            let (x, y) = st.on_sheet(250.0, 150.0);
            assert_eq!((x, y), (550.0, 550.0));
            assert_eq!(st.in_view(x, y), (250.0, 150.0));
        }
    }

    #[test]
    fn edges_of_heads_belong_to_the_one_they_end() {
        for rtl in [false, true] {
            let st = state(rtl);
            let (x, w) = st.grid.col_span(2);
            let end = if rtl { x } else { x + w };
            for off in [-3.0, 3.0] {
                assert_eq!(st.head_edge(true, end + off), Some(2), "{rtl} {off}");
            }
            assert_eq!(st.head_edge(true, x + w / 2.0), None);
        }
    }

    #[test]
    fn formulas_take_cells_after_a_sign() {
        assert!(wants_cell("=") && wants_cell("=SUM(") && wants_cell("=A1+ "));
        assert!(!wants_cell("=A1") && !wants_cell("a+"));
    }

    #[test]
    fn a_pen_needs_a_real_colour() {
        let mut b = Book::blank(false);
        let given = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        assert!(Tool::new(&mut b, "draw.pen", &given("color", "red")).is_err());
        assert!(Tool::new(&mut b, "draw.pen", &given("width", "0")).is_err());
        let pen = Tool::new(&mut b, "draw.pen", &given("color", "FF8000")).unwrap();
        assert!(matches!(
            pen,
            Tool::Pen {
                color: [255, 128, 0],
                ..
            }
        ));
        let painter = Tool::new(&mut b, "edit.formatPainter", &[]).unwrap();
        assert_eq!(painter.id(), "edit.formatPainter");
    }
}
