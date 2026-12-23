//! The rulers of a sheet shown on paper: one above it and one beside it,
//! at the side the sheet starts. A margin's end is dragged on them.

use hc_office::book::{Margin, Paper};
use hc_ui::Language;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::hands::Held;
use super::{SheetState, change, flush, focus, language, lay};
use crate::ui::{AppWindow, RulerSide, SheetBridge, SheetLine, SheetWords};
use crate::with_state;

/// How thick a ruler is, as `ui/app.slint` draws it.
pub const THICK: f32 = 18.0;
/// How near a margin's end the mouse, and a finger, take it.
const REACH: f32 = 5.0;
const REACH_FINGER: f32 = 16.0;
/// Room between two numbers.
const APART: f32 = 24.0;

/// What is drawn of one ruler near the view: along the sheet it counts as
/// the sheet does, across from the ruler's own top left.
#[derive(Default)]
pub struct Drawn {
    /// Whole pages, and in them the room for cells.
    pages: Vec<SheetLine>,
    room: Vec<SheetLine>,
    ticks: Vec<SheetLine>,
    /// Where the words at a page's head and foot are.
    marks: Vec<SheetLine>,
    numbers: Vec<SheetWords>,
}

impl From<Drawn> for RulerSide {
    fn from(d: Drawn) -> Self {
        let lines = |all: Vec<SheetLine>| ModelRc::new(VecModel::from(all));
        Self {
            pages: lines(d.pages),
            room: lines(d.room),
            ticks: lines(d.ticks),
            marks: lines(d.marks),
            numbers: ModelRc::new(VecModel::from(d.numbers)),
        }
    }
}

/// How a paper's ruler is marked.
struct Scale {
    /// The length of a unit at 100 %, and how many parts it has.
    unit: f32,
    parts: usize,
}

fn metric(paper: &Paper, lang: Language) -> bool {
    lang == Language::Arabic || !paper.in_inches()
}

fn scale(paper: &Paper, lang: Language) -> Scale {
    if metric(paper, lang) {
        Scale {
            unit: paper.inch() / 2.54,
            parts: 2,
        }
    } else {
        Scale {
            unit: paper.inch(),
            parts: 4,
        }
    }
}

impl SheetState {
    /// Where a page starts along a ruler, from the sheet's start.
    fn page_at(&self, paper: &Paper, across: bool, page: usize) -> f32 {
        let long = if across { paper.size.0 } else { paper.size.1 };
        (paper.gap + page as f32 * (long + paper.gap)) * self.zoom
    }

    /// Where on the sheet a place counted from its start is, or back.
    fn mirrored(&self, across: bool, at: f32) -> f32 {
        if across && self.grid.rtl {
            self.grid.width() - at
        } else {
            at
        }
    }

    /// Where a margin ends on the sheet, on one of its pages.
    fn margin_end(&self, paper: &Paper, m: Margin, page: usize) -> f32 {
        let at = self.page_at(paper, m.across(), page) + paper.margin_at(m) * self.zoom;
        self.mirrored(m.across(), at)
    }

    /// The margin that ends at a place along a ruler, with its page.
    fn margin_under(&self, across: bool, at: f32, reach: f32) -> Option<(Margin, usize)> {
        if !self.book.ruler() {
            return None;
        }
        let paper = self.paper.as_ref()?;
        let at = at + if across { self.view.0 } else { self.view.1 };
        let pages = if across { &paper.cols } else { &paper.rows };
        let mut best: Option<(f32, (Margin, usize))> = None;
        for page in 0..pages.len() {
            for m in Margin::ALL.into_iter().filter(|m| m.across() == across) {
                let off = (self.margin_end(paper, m, page) - at).abs();
                if off <= reach && best.is_none_or(|b| off < b.0) {
                    best = Some((off, (m, page)));
                }
            }
        }
        best.map(|b| b.1)
    }
}

/// One of the two rulers.
pub fn side(st: &SheetState, across: bool, lang: Language) -> Drawn {
    let mut out = Drawn::default();
    let Some(paper) = st.paper.as_ref().filter(|_| st.book.ruler()) else {
        return out;
    };
    let Scale { unit, parts } = scale(paper, lang);
    let (unit, zoom) = (unit * st.zoom, st.zoom);
    // Numbers at every unit, or every few where they would not fit.
    let every = ((APART / unit).ceil() as usize).max(1);
    let small = unit / parts as f32 >= 3.5;
    let (from, seen) = if across {
        (st.view.0, st.view.2)
    } else {
        (st.view.1, st.view.3)
    };
    let near = from - lay::MARGIN - 60.0..from + seen + lay::MARGIN + 60.0;
    let rtl = st.grid.rtl;
    let line = |at: f32, long: f32, low: f32, tall: f32| {
        let (x, y, w, h) = if across {
            (at, low, long, tall)
        } else if rtl {
            // It stands at the right, and its marks grow from the sheet.
            (THICK - low - tall, at, tall, long)
        } else {
            (low, at, tall, long)
        };
        SheetLine {
            x,
            y,
            w,
            h,
            ..SheetLine::default()
        }
    };
    // From one place to another, counted from the sheet's start.
    let band = |a: f32, b: f32| {
        let (a, b) = (st.mirrored(across, a), st.mirrored(across, b));
        line(a.min(b), (b - a).abs(), 2.0, THICK - 4.0)
    };
    let (pages, long, ends) = if across {
        let ends = (Margin::Left, Margin::Right);
        (paper.cols.len(), paper.size.0, ends)
    } else {
        let ends = (Margin::Top, Margin::Bottom);
        (paper.rows.len(), paper.size.1, ends)
    };
    for page in 0..pages {
        let start = st.page_at(paper, across, page);
        let end = start + long * zoom;
        let (a, b) = (st.mirrored(across, start), st.mirrored(across, end));
        if a.max(b) < near.start || a.min(b) > near.end {
            continue;
        }
        let first = start + paper.margin_at(ends.0) * zoom;
        let last = start + paper.margin_at(ends.1) * zoom;
        out.pages.push(band(start, end));
        out.room.push(band(first, last));
        if !across {
            for m in [Margin::Header, Margin::Footer] {
                let at = st.margin_end(paper, m, page);
                out.marks.push(line(at - 1.0, 2.0, 2.0, 7.0));
            }
        }
        let count = ((last - first) / unit * parts as f32) as usize;
        for i in 0..=count {
            let at = st.mirrored(across, first + i as f32 * unit / parts as f32);
            if !near.contains(&at) {
                continue;
            }
            let whole = i % parts == 0;
            let n = i / parts;
            if whole && n > 0 && n.is_multiple_of(every) {
                let (x, y) = if across {
                    (at - 12.0, 0.0)
                } else {
                    (0.0, at - 7.0)
                };
                let (w, h) = if across { (24.0, THICK) } else { (THICK, 14.0) };
                out.numbers.push(SheetWords {
                    x,
                    y,
                    w,
                    h,
                    text: n.to_string().into(),
                    side: 1,
                    ..SheetWords::default()
                });
            } else if whole || small {
                let tall = match (whole, 2 * i % parts == 0) {
                    (true, _) => 6.0,
                    (_, true) => 4.0,
                    _ => 2.5,
                };
                out.ticks
                    .push(line(at - 0.5, 1.0, THICK - 2.0 - tall, tall));
            }
        }
    }
    out
}

/// A margin by its name and size.
fn told(st: &SheetState, m: Margin, inches: f32, lang: Language) -> String {
    // Named by where it is seen: a right-to-left page is mirrored.
    let m = match m {
        Margin::Left if st.grid.rtl => Margin::Right,
        Margin::Right if st.grid.rtl => Margin::Left,
        m => m,
    };
    let name = crate::all_tools::name(m.name(), lang);
    let cm = st.paper.as_ref().is_none_or(|p| metric(p, lang));
    match (cm, lang) {
        (true, Language::English) => format!("{name}: {:.2} cm", inches * 2.54),
        (true, Language::Arabic) => format!("{name}: {:.2} سم", inches * 2.54),
        _ => format!("{name}: {inches:.2} in"),
    }
}

/// Shows the margin being dragged: a line over the sheet, and its size.
fn guide(ui: &AppWindow) {
    let lang = language();
    let now = with_state(|s| {
        let st = s.sheet.as_ref()?;
        let Held::Margin { which, page, now } = st.held else {
            return None;
        };
        let paper = st.paper.as_ref()?;
        let wide = now * paper.inch();
        let long = if which.across() {
            paper.size.0
        } else {
            paper.size.1
        };
        let far = matches!(which, Margin::Right | Margin::Bottom | Margin::Footer);
        let at = if far { long - wide } else { wide };
        let at = st.page_at(paper, which.across(), page) + at * st.zoom;
        let at = st.mirrored(which.across(), at);
        let line = if which.across() {
            (at - 0.5, 0.0, 1.0, st.grid.height())
        } else {
            (0.0, at - 0.5, st.grid.width(), 1.0)
        };
        Some((line, told(st, which, now, lang)))
    });
    let bridge = ui.global::<SheetBridge>();
    let (line, text) = now.unwrap_or_default();
    bridge.set_guide(super::boxed(line));
    bridge.set_ruler_tip(text.into());
}

/// The margin under the pointer, told; empty when there is none.
fn hovered(across: bool, at: f32) -> String {
    let lang = language();
    with_state(|s| {
        let st = s.sheet.as_ref()?;
        let (m, _) = st.margin_under(across, at, REACH)?;
        Some(told(st, m, st.book.margin(m), lang))
    })
    .unwrap_or_default()
}

fn press(ui: &AppWindow, across: bool, at: f32, finger: bool) -> bool {
    if !flush(ui) {
        return false;
    }
    let held = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let reach = if finger { REACH_FINGER } else { REACH };
        let (which, page) = st.margin_under(across, at, reach)?;
        let now = st.book.margin(which);
        st.held = Held::Margin { which, page, now };
        Some(())
    });
    focus(ui);
    guide(ui);
    held.is_some()
}

fn drag(ui: &AppWindow, at: f32) {
    with_state(|s| {
        let st = s.sheet.as_mut()?;
        let Held::Margin { which, page, .. } = st.held else {
            return None;
        };
        let paper = st.paper.as_ref()?;
        let across = which.across();
        let on = at + if across { st.view.0 } else { st.view.1 };
        let from = st.page_at(paper, across, page);
        let on = (st.mirrored(across, on) - from) / st.zoom;
        let now = st.book.margin_for(paper, which, on);
        st.held = Held::Margin { which, page, now };
        Some(())
    });
    guide(ui);
}

/// Lets the margin go: where it is, or as it was.
pub fn release(ui: &AppWindow, keep: bool) {
    let held = with_state(|s| {
        let st = s.sheet.as_mut()?;
        let Held::Margin { which, now, .. } = st.held else {
            return None;
        };
        st.held = Held::Nothing;
        let moved = (st.book.margin(which) - now).abs() > 0.004;
        (keep && moved).then_some((which, now))
    });
    guide(ui);
    if let Some((which, now)) = held {
        change(ui, |b| b.set_margin(which, now));
    }
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<SheetBridge>();
    bridge.on_ruler_hovered(|across, at| hovered(across, at).into());
    let w = ui.as_weak();
    bridge.on_ruler_pressed(move |across, at, finger| press(&w.unwrap(), across, at, finger));
    let w = ui.as_weak();
    bridge.on_ruler_dragged(move |at| drag(&w.unwrap(), at));
    let w = ui.as_weak();
    bridge.on_ruler_released(move |keep| release(&w.unwrap(), keep));
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_office::book::Book;

    fn on_paper(rtl: bool) -> SheetState {
        let mut b = Book::blank(rtl);
        b.use_tool("view.pageLayout", &[]).unwrap();
        b.use_tool("pageLayout.pageSetup", &[("paper".into(), "A4".into())])
            .unwrap();
        let mut st = SheetState::new(b);
        st.view = (0.0, 0.0, 900.0, 700.0);
        st.lay();
        if rtl {
            // Its first page is at the right end.
            st.view.0 = st.grid.width() - 900.0;
        }
        st
    }

    #[test]
    fn rulers_count_from_the_margin() {
        for rtl in [false, true] {
            let st = on_paper(rtl);
            for across in [true, false] {
                let d = side(&st, across, Language::English);
                assert!(!d.pages.is_empty() && d.pages.len() == d.room.len());
                let one = d.numbers.iter().find(|n| n.text == "1").unwrap();
                // The first page's room starts at its first cell.
                let room = &d.room[0];
                let cm = st.paper.as_ref().unwrap().inch() / 2.54;
                let gone = match (across, rtl) {
                    (true, true) => room.x + room.w - (one.x + 12.0),
                    (true, false) => one.x + 12.0 - room.x,
                    _ => one.y + 7.0 - room.y,
                };
                assert!((gone - cm).abs() < 0.6, "{across} {rtl} {gone} {cm}");
                if across {
                    let (x, w) = st.grid.col_span(0);
                    let cell = if rtl { x + w } else { x };
                    let edge = if rtl { room.x + room.w } else { room.x };
                    assert!((cell - edge).abs() < 1.0);
                }
                assert!(d.ticks.iter().all(|t| if across {
                    t.y >= 0.0 && t.y + t.h <= THICK
                } else {
                    t.x >= 0.0 && t.x + t.w <= THICK
                }));
            }
        }
    }

    #[test]
    fn margins_are_found_where_they_are_seen() {
        for rtl in [false, true] {
            let st = on_paper(rtl);
            let (x, w) = st.grid.col_span(0);
            let edge = if rtl { x + w } else { x } - st.view.0;
            assert_eq!(
                st.margin_under(true, edge, REACH),
                Some((Margin::Left, 0)),
                "{rtl}"
            );
            let named = told(&st, Margin::Left, 1.0, Language::English);
            let side = if rtl { "Right" } else { "Left" };
            assert_eq!(named, format!("{side} margin: 2.54 cm"));
            let (y, _) = st.grid.row_span(0);
            assert_eq!(
                st.margin_under(false, y - st.view.1, REACH),
                Some((Margin::Top, 0))
            );
            assert_eq!(st.margin_under(true, edge + 40.0, REACH), None);
        }
    }

    #[test]
    fn without_paper_there_is_none() {
        let mut st = SheetState::new(Book::blank(false));
        st.lay();
        assert!(side(&st, true, Language::English).pages.is_empty());
        assert_eq!(st.margin_under(true, 0.0, 1000.0), None);
    }
}
