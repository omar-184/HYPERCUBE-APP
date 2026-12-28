//! Word files in the viewer, edited on their pages: typing, selecting and
//! formatting happen where the text stands. Saving writes a copy beside
//! the file, as for spreadsheets.
//!
//! `hc_office::word` knows the document; `hc_ui::pages` where its pages
//! sit in the view. This module draws the pages in view and turns presses,
//! keys and toolbar buttons into changes.

use std::cell::Cell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hc_office::word::{Align, Copied, Edit, Hold, List, Move, Trace, Word};
use hc_office::{OfficeError, asks_password};
use hc_ui::bars::Edge;
use hc_ui::pages::{GAP, PX_PER_PT, Stack};
use hc_ui::{Language, zoom};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};

use crate::keys::latin;
use crate::ui::{AppWindow, DeckDot, WordBridge, WordItem, WordMark, WordPage, WordTrace};
use crate::{file_name, language, save_settings, sync_bars, with_state};

/// Pages drawn beyond each side of the view, so small scrolls need no work.
const MARGIN: f32 = 200.0;
/// A page taller than this on screen is drawn in pieces, this tall each.
const TALL: f32 = 6000.0;
const PIECE: f32 = 1000.0;
/// Presses this close in time and place are a double or triple press.
const AGAIN: Duration = Duration::from_millis(450);
const NEAR: f32 = 6.0;
/// How far from a point the mouse, and a finger, still take hold of it.
const REACH: f32 = 7.0;
const REACH_FINGER: f32 = 20.0;

thread_local! {
    /// Moves the ink on while it is drawn again.
    static REPLAY: Timer = Timer::default();
}

/// Whether a path is a Word file this opens.
pub use hc_office::kinds::is_word;

/// A page as last drawn.
struct Drawn {
    page: usize,
    piece: usize,
    /// How the document looks and the page's width in device pixels it
    /// was drawn for.
    key: (u64, u32),
    image: Image,
}

/// The open Word file.
pub struct WordState {
    pub(crate) word: Word,
    stack: Stack,
    zoom: f32,
    /// The view: its top left in the pages, and its size.
    view: (f32, f32, f32, f32),
    /// The same for the other part of a document shown in two.
    other: (f32, f32, f32, f32),
    /// Whether the part written in is the lower one.
    low: bool,
    drawn: Vec<Drawn>,
    /// The last press: when, where, and which in a row.
    press: Option<(Instant, f32, f32, u32)>,
    /// Zotero's command under way in this file.
    pub(crate) zotero: Option<hc_office::word::zotero::Link>,
    /// Whether the person picked the zoom; until then it suits the view.
    picked: bool,
    /// Whether the text last ran as wide as the view.
    flowed: bool,
    /// When the ink began to be drawn again.
    replay: Option<Instant>,
}

impl WordState {
    pub(crate) fn new(word: Word) -> Self {
        Self {
            word,
            stack: Stack::default(),
            zoom: 1.0,
            view: (0.0, 0.0, 0.0, 0.0),
            other: (0.0, 0.0, 0.0, 0.0),
            low: false,
            drawn: Vec::new(),
            press: None,
            zotero: None,
            picked: false,
            flowed: false,
            replay: None,
        }
    }

    /// The zoom the pages show at. The reading view has its own.
    fn shown(&self) -> f32 {
        if self.word.reading() {
            self.word.read_zoom()
        } else {
            self.zoom
        }
    }

    /// Lays the pages out for the zoom and the view's size. Text that runs
    /// as wide as the view keeps its place in it; true when the view must
    /// scroll for that.
    fn lay(&mut self) -> bool {
        let (_, top, wide, high) = self.view;
        let mut mark = None;
        let flows = self.word.flows();
        if flows && wide > 0.0 {
            if !self.picked {
                self.zoom = 1.0;
            }
            if self.flowed
                && top > GAP
                && let Some((page, _, y)) = self.stack.locate(0.0, top)
            {
                mark = self.word.mark(page, 0.0, y);
            }
            let room = |all: f32| (all - 2.0 * GAP) / (self.shown() * PX_PER_PT);
            let (width, height) = (room(wide), room(high));
            if !self.word.fit_to(width, height) {
                mark = None;
            }
        }
        self.flowed = flows;
        let was = (self.stack.scale(), self.stack.width());
        let other = self.stack.locate(0.0, self.other.1);
        let sizes = self.word.pages();
        // A narrow screen shows the page's whole width.
        if !flows && !self.picked && wide > 0.0 {
            self.zoom = Stack::fit(&sizes, wide).min(1.0);
        }
        self.stack = Stack::new(&sizes, self.shown(), wide);
        if let Some(bodies) = self.word.bodies() {
            self.stack = std::mem::take(&mut self.stack).joined(&bodies);
        }
        // The other part keeps its place on the pages, whatever their size.
        if let Some((page, _, y)) = other
            && was != (self.stack.scale(), self.stack.width())
        {
            self.other.1 = self.stack.place(page, 0.0, y, 0.0, 0.0).1;
        }
        let to = self.stack.within((self.other.0, self.other.1), self.other);
        (self.other.0, self.other.1) = to;
        let Some(at) = mark.and_then(|m| self.word.find_mark(&m)) else {
            return false;
        };
        self.view.1 = self.stack.place(at.page, at.x, at.y, at.w, at.h).1;
        true
    }

    /// How near counts as on a point or an edge, in points of the page.
    fn reach(&self, finger: bool) -> f32 {
        (if finger { REACH_FINGER } else { REACH }) / self.stack.scale()
    }

    /// Runs `f` with the page and the place on it that a point of the
    /// view's content falls on.
    fn at(&mut self, x: f32, y: f32, f: impl FnOnce(&mut Word, usize, f32, f32)) {
        if let Some((page, px, py)) = self.stack.locate(x, y) {
            f(&mut self.word, page, px, py);
        }
    }
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    let text = match language() {
        Language::English => english,
        Language::Arabic => arabic,
    };
    ui.set_page_label(crate::errors::told(text));
}

/// Whether a Word file is in view.
pub fn is_open() -> bool {
    with_state(|s| s.word.is_some())
}

/// Remembers for the next files whether unknown words are underlined, and
/// the colour under the pages.
pub fn keep_choices() {
    let changed = with_state(|s| {
        let Some(st) = &s.word else { return false };
        let now = (st.word.checks_spelling(), st.word.paper());
        let changed = now != (s.settings.spelling, s.settings.paper.as_str());
        (s.settings.spelling, s.settings.paper) = (now.0, now.1.into());
        changed
    });
    if changed {
        save_settings();
    }
}

/// Opens a Word file.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let name = file_name(&path);
    let password = crate::password::take(&path);
    let mut lost = Vec::new();
    let read = crate::recovery::read(&path)
        .map_err(|e| OfficeError(e.to_string()))
        .and_then(|(name, b)| {
            lost = hc_office::damage::find(&b);
            crate::recovery::read_with(|| Word::open_with(&name, &b, password.as_deref()))
        });
    match read {
        Ok(mut word) => {
            let (spelling, paper) = with_state(|s| (s.settings.spelling, s.settings.paper.clone()));
            word.check_spelling(spelling);
            word.set_paper(&paper);
            resume(ui, path.clone(), WordState::new(word));
            // An old .doc file is never written; Save is ready to make
            // the .docx file.
            ui.set_md_unsaved(name.to_lowercase().ends_with(".doc"));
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

/// Shows a Word file already read: just opened, or back from its tab with
/// its edits and place.
pub fn resume(ui: &AppWindow, path: PathBuf, st: WordState) {
    let name = file_name(&path);
    let (x, y) = (st.view.0, st.view.1);
    let (other, low) = (st.other, st.low);
    with_state(|s| {
        s.generation += 1;
        s.file = Some(path.clone());
        s.sizes.clear();
        s.asked.clear();
        s.pages.set_vec(Vec::new());
        s.note_opened(&path);
        s.bars = hc_ui::bars::Bars::default();
        // Save and Export stay in reach while typing.
        s.bars.toggle_pin(Edge::Top);
        s.word = Some(st);
    });
    save_settings();
    ui.set_file_name(name.into());
    ui.set_md_unsaved(false);
    let bridge = ui.global::<WordBridge>();
    bridge.set_bar("".into());
    bridge.set_find_status("".into());
    bridge.set_open(true);
    ui.set_viewing(true);
    sync_bars(ui);
    bridge.set_low(low);
    show(ui, false);
    bridge.set_scroll_x(-x);
    bridge.set_scroll_y(-y);
    bridge.set_other_x(-other.0);
    bridge.set_other_y(-other.1);
    focus(ui);
    // Zotero waited while another file was in view.
    crate::zotero::go_on(ui);
}

/// Leaves the Word file.
pub fn close(ui: &AppWindow) {
    with_state(|s| s.word = None);
    crate::all_tools::close(ui);
    let bridge = ui.global::<WordBridge>();
    bridge.set_open(false);
    bridge.set_split(false);
    bridge.set_pages(ModelRc::default());
    bridge.set_other_pages(ModelRc::default());
    bridge.set_marks(ModelRc::default());
}

/// Gives the keyboard to the page.
pub(crate) fn focus(ui: &AppWindow) {
    let bridge = ui.global::<WordBridge>();
    bridge.set_focus(bridge.get_focus() + 1);
}

thread_local! {
    /// A change is made and not shown yet.
    static UNSEEN: Cell<bool> = const { Cell::new(false) };
}

/// Shows a change once the keys that have already been pressed are dealt
/// with. Laying a long file out takes longer than a quick typist's next
/// letter: shown one by one, the letters would fall behind the fingers.
fn show_soon(ui: &AppWindow) {
    if with_state(|s| s.word.as_ref().is_some_and(|st| st.word.changed())) {
        ui.set_md_unsaved(true);
    }
    if UNSEEN.replace(true) {
        return;
    }
    let w = ui.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(ui) = w.upgrade() {
            settle(&ui);
        }
    });
}

/// Shows a change that is not shown yet, before a press is matched with the
/// pages in view.
fn settle(ui: &AppWindow) {
    if UNSEEN.get() && is_open() {
        crate::recovery::guard(ui, || show(ui, true));
    }
    UNSEEN.set(false);
}

/// Shows the document after a change to it, the selection or the zoom;
/// with `follow` the caret is scrolled into view.
pub(crate) fn show(ui: &AppWindow, follow: bool) {
    // A change that waits is shown with this, where the caret is.
    let follow = follow | UNSEEN.replace(false);
    let bridge = ui.global::<WordBridge>();
    split(ui);
    let Some((size, scroll, other, looks, undo, redo, changed, zoom_now)) = with_state(|s| {
        let st = s.word.as_mut()?;
        let kept = st.lay();
        let caret = st.word.caret();
        let to = match caret.filter(|_| follow && st.view.3 > 0.0) {
            Some(c) => {
                let at = st.stack.place(c.page, c.x, c.y, c.w, c.h);
                st.stack.reveal(at, st.view)
            }
            // Smaller pages than before must not leave the view empty.
            None => st.stack.within((st.view.0, st.view.1), st.view),
        };
        let scroll = (kept || to != (st.view.0, st.view.1)).then_some(to);
        if let Some((x, y)) = scroll {
            st.view.0 = x;
            st.view.1 = y;
        }
        Some((
            (st.stack.width(), st.stack.height()),
            scroll,
            (st.other.0, st.other.1),
            st.word.looks(),
            st.word.can_undo(),
            st.word.can_redo(),
            st.word.changed(),
            st.shown(),
        ))
    }) else {
        return;
    };
    bridge.set_content_w(size.0);
    bridge.set_content_h(size.1);
    if let Some((x, y)) = scroll {
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
    if bridge.get_split() {
        bridge.set_other_x(-other.0);
        bridge.set_other_y(-other.1);
    }
    bridge.set_can_undo(undo);
    bridge.set_can_redo(redo);
    bridge.set_bold(looks.bold);
    bridge.set_italic(looks.italic);
    bridge.set_underline(looks.underline);
    bridge.set_strike(looks.strike);
    bridge.set_align(match looks.align {
        Align::Left => 0,
        Align::Center => 1,
        Align::Right => 2,
        Align::Justify => 3,
    });
    bridge.set_text_rtl(looks.rtl);
    bridge.set_bullets(looks.list == List::Bullets);
    bridge.set_numbers(looks.list == List::Numbers);
    bridge.set_in_table(looks.table);
    bridge.set_style(style_label(&looks.style, language()).into());
    bridge.set_font(looks.font.unwrap_or_default().into());
    bridge.set_size(looks.size.map(size_label).unwrap_or_default().into());
    ui.set_zoom_label(zoom::label(zoom_now).into());
    if changed {
        ui.set_md_unsaved(true);
    }
    draw(ui);
    label(ui);
    crate::all_tools::refresh(ui);
}

/// Shows the document in two parts, or in one, as its Split Window says.
/// The second part begins where the first one is.
fn split(ui: &AppWindow) {
    let bridge = ui.global::<WordBridge>();
    let on = with_state(|s| {
        let st = s.word.as_mut()?;
        let on = st.word.split();
        if on && !bridge.get_split() && st.other.3 == 0.0 {
            st.other = st.view;
        }
        Some(on)
    });
    if let Some(on) = on.filter(|on| *on != bridge.get_split()) {
        bridge.set_split(on);
        if !on {
            bridge.set_other_pages(ModelRc::default());
        }
    }
}

/// The other part of the document becomes the one that is written in.
fn change_part(ui: &AppWindow) {
    settle(ui);
    let bridge = ui.global::<WordBridge>();
    let Some((view, other, low)) = with_state(|s| {
        let st = s.word.as_mut()?;
        std::mem::swap(&mut st.view, &mut st.other);
        st.low = !st.low;
        Some((st.view, st.other, st.low))
    }) else {
        return;
    };
    bridge.set_low(low);
    bridge.set_scroll_x(-view.0);
    bridge.set_scroll_y(-view.1);
    bridge.set_other_x(-other.0);
    bridge.set_other_y(-other.1);
}

/// The document whole again, where it was written in.
fn whole(ui: &AppWindow) {
    with_state(|s| {
        if let Some(st) = s.word.as_mut() {
            st.word.set_split(false);
            st.other = (0.0, 0.0, 0.0, 0.0);
            st.low = false;
        }
    });
    let bridge = ui.global::<WordBridge>();
    bridge.set_low(false);
    bridge.set_part(0.5);
    show(ui, false);
}

/// "Page 2 of 5", for the page the caret is on or the one in view.
fn label(ui: &AppWindow) {
    let text = with_state(|s| {
        let lang = s.language();
        let st = s.word.as_mut()?;
        let middle = st.view.1 + st.view.3 / 2.0;
        let page = st.stack.locate(0.0, middle).map_or(0, |(p, ..)| p) + 1;
        let count = st.word.pages().len();
        Some(match lang {
            Language::English => format!("Page {page} of {count}"),
            Language::Arabic => format!("صفحة {page} من {count}"),
        })
    });
    if let Some(text) = text {
        ui.set_page_label(crate::errors::told(text));
    }
}

/// Draws the pages in view (those not drawn yet), the marked text and the
/// caret.
fn draw(ui: &AppWindow) {
    let ratio = ui.window().scale_factor();
    let Some(Seen {
        pages,
        others,
        marks,
        doubts,
        caret,
        ends,
        over,
        hand,
        reading,
        lines,
    }) = with_state(|s| {
        let st = s.word.as_mut()?;
        let (from, to) = (st.view.1 - MARGIN, st.view.1 + st.view.3 + MARGIN);
        let seen = st.stack.visible(from, to - from);
        // On one long page most of it is out of view.
        let near = |m: &WordMark| m.y < to && m.y + m.h > from;
        // Before the pages: when it ends, they show the ink again.
        let ink = replay(st);
        let look = st.word.look();
        let mut kept = std::mem::take(&mut st.drawn);
        let pages = pages_in(st, ratio, st.view, look, &mut kept);
        let mut others = (Vec::new(), Vec::new());
        if st.word.split() {
            others.0 = pages_in(st, ratio, st.other, look, &mut kept);
            let (from, to) = (st.other.1, st.other.1 + st.other.3);
            others.1 = marked(st);
            others.1.retain(|m| m.y < to && m.y + m.h > from);
        }
        let mut marks = marked(st);
        marks.retain(near);
        let mut doubts = (Vec::new(), Vec::new());
        for page in seen.clone() {
            for d in st.word.doubts(page) {
                let r = d.area;
                let (x, y, w, h) = st.stack.place(r.page, r.x, r.y, r.w, r.h);
                let list = if d.grammar {
                    &mut doubts.1
                } else {
                    &mut doubts.0
                };
                list.extend(Some(WordMark { x, y, w, h }).filter(near));
            }
        }
        let caret = st
            .word
            .caret()
            .map(|c| st.stack.place(c.page, c.x, c.y, c.w, c.h));
        // Where a finger takes the selection's ends: at their feet.
        let ends = st.word.ends().map(|(a, b)| {
            let foot = |r: hc_office::word::Rect| {
                let (x, y, _, h) = st.stack.place(r.page, r.x, r.y, r.w, r.h);
                (x, y + h)
            };
            (foot(a), foot(b))
        });
        let mut lines = lines(st, &seen);
        lines.0.retain(near);
        lines.1.retain(near);
        let mut over = over(st, &seen);
        let mut hand = st.word.hand().map(|h| h.id());
        if let Some(ink) = ink {
            over.traces = ink;
            hand = Some("draw.replay");
        } else if st.word.reading() {
            hand = Some("view.readMode");
        }
        Some(Seen {
            pages,
            others,
            marks,
            doubts,
            caret,
            ends,
            over,
            hand,
            reading: st.word.reading(),
            lines,
        })
    })
    else {
        return;
    };
    if hand == Some("draw.replay") {
        replay_on(ui);
    }
    let bridge = ui.global::<WordBridge>();
    bridge.set_pages(ModelRc::new(VecModel::from(pages)));
    if bridge.get_split() {
        bridge.set_other_pages(ModelRc::new(VecModel::from(others.0)));
        let marks = if over.picked { Vec::new() } else { others.1 };
        bridge.set_other_marks(ModelRc::new(VecModel::from(marks)));
    }
    let thing = over.picked;
    // A picked thing has its frame; the marks are for text.
    let marks = if thing { Vec::new() } else { marks };
    bridge.set_thing(thing);
    bridge.set_over(over.area);
    bridge.set_frame(over.frame.into());
    bridge.set_frame_soft(over.soft);
    bridge.set_dots(ModelRc::new(VecModel::from(over.dots)));
    bridge.set_traces(ModelRc::new(VecModel::from(over.traces)));
    bridge.set_reading(reading);
    bridge.set_grid(ModelRc::new(VecModel::from(lines.0)));
    bridge.set_cells(ModelRc::new(VecModel::from(lines.1)));
    bridge.set_hand(hand.map(crate::all_tools::label).unwrap_or_default().into());
    bridge.set_guides(ModelRc::new(VecModel::from(over.guides)));
    bridge.set_doubts(ModelRc::new(VecModel::from(doubts.0)));
    bridge.set_slips(ModelRc::new(VecModel::from(doubts.1)));
    bridge.set_selected(!marks.is_empty());
    bridge.set_marks(ModelRc::new(VecModel::from(marks)));
    if let Some((start, end)) = ends {
        bridge.set_start_x(start.0);
        bridge.set_start_y(start.1);
        bridge.set_end_x(end.0);
        bridge.set_end_y(end.1);
    }
    if let Some((x, y, _, h)) = caret {
        bridge.set_caret_x(x);
        bridge.set_caret_y(y);
        bridge.set_caret_h(h);
        // The caret shows at once wherever it went, then blinks.
        bridge.set_blink(bridge.get_blink() + 1);
    }
}

/// The pages of a part of the document in view, drawn unless they are among
/// those already drawn.
fn pages_in(
    st: &mut WordState,
    ratio: f32,
    view: (f32, f32, f32, f32),
    look: u64,
    kept: &mut Vec<Drawn>,
) -> Vec<WordPage> {
    let (from, to) = (view.1 - MARGIN, view.1 + view.3 + MARGIN);
    let mut pages = Vec::new();
    for page in st.stack.visible(from, to - from) {
        let Some((x, y, w, h)) = st.stack.page(page) else {
            continue;
        };
        let key = (look, (w * ratio).round() as u32);
        let (top, end) = st.stack.band(page);
        let cut = h > TALL;
        let pieces = if cut {
            let at = |y: f32| ((y / PIECE).max(0.0)) as usize;
            at(from - y)..at((to - y).min(h - 1.0)) + 1
        } else {
            0..1
        };
        for piece in pieces {
            let above = piece as f32 * PIECE;
            let tall = if cut { PIECE.min(h - above) } else { h };
            let had = |d: &Drawn| (d.page, d.piece, d.key) == (page, piece, key);
            // Both parts of a document may show the same page.
            let again = st.drawn.iter().find(|d| had(d)).map(|d| d.image.clone());
            let new = again.is_none();
            let had = kept.iter().position(had);
            let image = match (again, had) {
                (Some(image), _) => image,
                (_, Some(i)) => kept.swap_remove(i).image,
                _ => {
                    let scale = st.stack.scale();
                    let drawn = if cut {
                        let (top, tall) = (above / scale, tall / scale);
                        st.word.draw_part(page, top, tall, scale * ratio)
                    } else {
                        st.word.draw(page, scale * ratio)
                    };
                    let Some(p) = drawn else { continue };
                    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        &p.rgba, p.width, p.height,
                    );
                    Image::from_rgba8_premultiplied(pixels)
                }
            };
            if new {
                st.drawn.push(Drawn {
                    page,
                    piece,
                    key,
                    image: image.clone(),
                });
            }
            let (top, end) = if cut { (0.0, tall) } else { (top, end) };
            pages.push(WordPage {
                x,
                y: y + above + top,
                w,
                h: end - top,
                above: top,
                whole: tall,
                piece: cut,
                image,
            });
        }
    }
    pages
}

/// The selected text, on all pages.
fn marked(st: &mut WordState) -> Vec<WordMark> {
    let all = st.word.selection().into_iter();
    all.map(|r| {
        let (x, y, w, h) = st.stack.place(r.page, r.x, r.y, r.w, r.h);
        WordMark { x, y, w, h }
    })
    .collect()
}

/// All that is in view.
struct Seen {
    pages: Vec<WordPage>,
    /// The pages of the other part of the document, and its marks.
    others: (Vec<WordPage>, Vec<WordMark>),
    marks: Vec<WordMark>,
    /// Unknown words, and slips of grammar.
    doubts: (Vec<WordMark>, Vec<WordMark>),
    caret: Option<(f32, f32, f32, f32)>,
    ends: Option<((f32, f32), (f32, f32))>,
    over: Over,
    /// The tool in use until it is put down.
    hand: Option<&'static str>,
    reading: bool,
    /// The drawing grid, and the edges of table cells.
    lines: (Vec<WordMark>, Vec<WordMark>),
}

/// The lines that only the screen has, a pixel thick.
fn lines(st: &mut WordState, seen: &std::ops::Range<usize>) -> (Vec<WordMark>, Vec<WordMark>) {
    let mut all = (Vec::new(), Vec::new());
    for page in seen.clone() {
        let own = st.word.screen_lines(page, st.stack.scale());
        let mark = |r: hc_office::word::Rect| {
            let (x, y, w, h) = st.stack.place(r.page, r.x, r.y, r.w, r.h);
            WordMark {
                x: x.round(),
                y: y.round(),
                w: w.max(1.0),
                h: h.max(1.0),
            }
        };
        all.0.extend(own.grid.into_iter().map(mark));
        all.1.extend(own.cells.into_iter().map(mark));
    }
    all
}

/// The ink drawn again, as far as it got. None when none is, or when it
/// just ended.
fn replay(st: &mut WordState) -> Option<Vec<WordTrace>> {
    if !st.word.replaying() {
        st.replay = None;
        return None;
    }
    let began = *st.replay.get_or_insert_with(Instant::now);
    match st.word.replay(began.elapsed().as_secs_f32()) {
        Some(ink) => Some(ink.iter().map(|t| path(&st.stack, t)).collect()),
        None => {
            st.word.stop_replay();
            st.replay = None;
            None
        }
    }
}

/// Draws the next bit of the ink soon, with the pen's point in view.
fn replay_on(ui: &AppWindow) {
    let w = ui.as_weak();
    let next = move || {
        let Some(ui) = w.upgrade() else { return };
        let to = with_state(|s| {
            let st = s.word.as_mut()?;
            let ink = st.word.replay(st.replay?.elapsed().as_secs_f32())?;
            let last = ink.last()?;
            let (x, y) = *last.lines.last()?.last()?;
            let at = st.stack.place(last.page, x, y, 1.0, 1.0);
            let to = st.stack.reveal(at, st.view);
            let moved = to != (st.view.0, st.view.1);
            (st.view.0, st.view.1) = to;
            moved.then_some(to)
        });
        if let Some((x, y)) = to {
            let bridge = ui.global::<WordBridge>();
            bridge.set_scroll_x(-x);
            bridge.set_scroll_y(-y);
        }
        draw(&ui);
    };
    REPLAY.with(|t| t.start(TimerMode::SingleShot, Duration::from_millis(30), next));
}

/// What lies over the pages for a picked picture, shape or text box.
#[derive(Default)]
struct Over {
    /// A thing is picked, not text.
    picked: bool,
    /// The part of the pages that `frame` is drawn in.
    area: WordMark,
    /// The frame, as path commands.
    frame: String,
    /// The frame is only a hint: the text in the box is being written.
    soft: bool,
    dots: Vec<DeckDot>,
    /// Lines it falls in with, and where in the text it will land.
    guides: Vec<WordMark>,
    /// What a tool in the hand has drawn since the press.
    traces: Vec<WordTrace>,
}

fn over(st: &mut WordState, seen: &std::ops::Range<usize>) -> Over {
    let picked = st.word.has_thing();
    let traces = st.word.trace().map(|t| path(&st.stack, &t));
    let traces = traces.into_iter().collect();
    let Some(f) = st.word.frame().filter(|f| seen.contains(&f.page)) else {
        return Over {
            picked,
            traces,
            ..Over::default()
        };
    };
    let stack = &st.stack;
    let spot = |(x, y): (f32, f32)| {
        let (x, y, ..) = stack.place(f.page, x, y, 0.0, 0.0);
        (x, y)
    };
    let corners: Vec<(f32, f32)> = f.corners.iter().map(|c| spot(*c)).collect();
    let least = |v: fn(&(f32, f32)) -> f32| corners.iter().map(v).fold(f32::MAX, f32::min);
    let most = |v: fn(&(f32, f32)) -> f32| corners.iter().map(v).fold(f32::MIN, f32::max);
    // Room for the line's own thickness.
    let (x, y) = (least(|c| c.0) - 2.0, least(|c| c.1) - 2.0);
    let (w, h) = (most(|c| c.0) + 2.0 - x, most(|c| c.1) + 2.0 - y);
    let mut frame = String::new();
    for (i, c) in corners.iter().enumerate() {
        let to = if i == 0 { 'M' } else { 'L' };
        let _ = write!(frame, "{to}{:.2} {:.2} ", c.0 - x, c.1 - y);
    }
    if corners.len() > 2 {
        frame.push('Z');
    }
    let dot = |c: (f32, f32), kind: i32| {
        let (x, y) = spot(c);
        DeckDot { x, y, kind }
    };
    let dots = f
        .dots
        .iter()
        .map(|d| dot(*d, 0))
        .chain(f.turn.iter().map(|t| dot(*t, 1)))
        .collect();
    let mut guides: Vec<WordMark> = f
        .guides
        .iter()
        .map(|(a, b)| {
            let ((x, y), (x2, y2)) = (spot(*a), spot(*b));
            WordMark {
                x,
                y,
                w: (x2 - x).max(1.0),
                h: (y2 - y).max(1.0),
            }
        })
        .collect();
    guides.extend(f.lands.map(|r| {
        let (x, y, _, h) = stack.place(r.page, r.x, r.y, r.w, r.h);
        WordMark { x, y, w: 2.0, h }
    }));
    Over {
        picked,
        area: WordMark { x, y, w, h },
        frame,
        soft: f.writing,
        dots,
        guides,
        traces,
    }
}

/// A stroke being drawn, as a path over the pages.
fn path(stack: &Stack, t: &Trace) -> WordTrace {
    let mut path = String::new();
    for line in &t.lines {
        for (i, (x, y)) in line.iter().enumerate() {
            let (x, y, ..) = stack.place(t.page, *x, *y, 0.0, 0.0);
            let to = if i == 0 { 'M' } else { 'L' };
            let _ = write!(path, "{to}{x:.2} {y:.2} ");
        }
    }
    let [r, g, b] = t.color.unwrap_or_default();
    WordTrace {
        path: path.into(),
        ink: t.color.is_some(),
        color: slint::Color::from_argb_u8(if t.clear { 110 } else { 255 }, r, g, b),
        width: match t.color {
            Some(_) => (t.width * stack.scale()).max(1.0),
            None => 1.5,
        },
    }
}

/// Whether the file is only being read; says so where a change is asked.
fn only_read(ui: &AppWindow) -> bool {
    let reading = with_state(|s| s.word.as_ref().is_some_and(|st| st.word.reading()));
    if reading {
        say(
            ui,
            "Press Done to leave Read Mode, then write.".into(),
            "اضغط «تم» للخروج من وضع القراءة، ثم اكتب.".into(),
        );
    }
    reading
}

/// Puts a picture, told by its file's bytes, where the text is written.
pub fn add_picture(ui: &AppWindow, data: Vec<u8>) {
    change(ui, &Edit::Picture(data));
}

/// Makes a change and shows it, or says why it could not be made.
fn change(ui: &AppWindow, edit: &Edit) -> bool {
    // Changes that are marked say who made them.
    if with_state(|s| s.word.as_ref().is_some_and(|st| st.word.tracks()))
        && !crate::choices::settled()
    {
        let edit = edit.clone();
        crate::choices::signed(ui, move |ui| {
            change(ui, &edit);
        });
        return true;
    }
    if only_read(ui) {
        return false;
    }
    let done = with_state(|s| s.word.as_mut().map(|st| st.word.edit(edit)));
    match done {
        Some(Ok(())) => {
            show_soon(ui);
            true
        }
        Some(Err(e)) => {
            show(ui, true);
            say(
                ui,
                format!("That could not be done: {e}"),
                format!("تعذّر ذلك: {e}"),
            );
            false
        }
        None => false,
    }
}

/// Runs `f` on the document and shows the result.
fn with_word(ui: &AppWindow, follow: bool, f: impl FnOnce(&mut Word)) {
    crate::recovery::guard(ui, || {
        with_state(|s| {
            if let Some(st) = s.word.as_mut() {
                f(&mut st.word);
            }
        });
        show(ui, follow);
    });
}

/// The name a style goes by in the menu.
fn style_label(name: &str, lang: Language) -> String {
    let arabic = match name.to_lowercase().as_str() {
        "normal" => "عادي",
        "title" => "العنوان",
        "subtitle" => "العنوان الفرعي",
        "heading 1" => "عنوان 1",
        "heading 2" => "عنوان 2",
        "heading 3" => "عنوان 3",
        "quote" => "اقتباس",
        _ => "",
    };
    match lang {
        Language::Arabic if !arabic.is_empty() => arabic.into(),
        // Files name Word's own styles in small letters.
        _ => {
            let mut letters = name.chars();
            letters
                .next()
                .map(|c| c.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
    }
}

pub(crate) fn size_label(size: f32) -> String {
    format!("{}", (size * 10.0).round() / 10.0)
}

/// Text colours offered: Word's own first, then plain strong ones.
const COLORS: [&str; 12] = [
    "auto", "44546A", "7F7F7F", "C00000", "FF0000", "ED7D31", "FFC000", "00B050", "70AD47",
    "00B0F0", "0070C0", "7030A0",
];

/// Highlights offered: Word's names, with how they look.
const HIGHLIGHTS: [(&str, u32); 10] = [
    ("none", 0xFFFFFF),
    ("yellow", 0xFFFF00),
    ("green", 0x00FF00),
    ("cyan", 0x00FFFF),
    ("magenta", 0xFF00FF),
    ("red", 0xFF0000),
    ("blue", 0x0000FF),
    ("darkYellow", 0x808000),
    ("lightGray", 0xC0C0C0),
    ("darkGray", 0x808080),
];

const SIZES: [f32; 16] = [
    8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0, 36.0, 48.0, 60.0, 72.0,
];

pub(crate) const SPACINGS: [f32; 6] = [1.0, 1.15, 1.5, 2.0, 2.5, 3.0];

pub(crate) fn swatch(rgb: u32) -> slint::Brush {
    slint::Color::from_argb_encoded(0xFF00_0000 | rgb).into()
}

/// What a toolbar menu offers.
fn menu_items(kind: &str) -> Vec<WordItem> {
    let lang = language();
    let item = |id: String, label: String, on: bool| WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    };
    let looks = with_state(|s| s.word.as_mut().map(|st| st.word.looks())).unwrap_or_default();
    match kind {
        "style" => with_state(|s| s.word.as_mut().map(|st| st.word.styles()))
            .unwrap_or_default()
            .into_iter()
            .map(|name| {
                let on = name.eq_ignore_ascii_case(&looks.style);
                item(format!("style:{name}"), style_label(&name, lang), on)
            })
            .collect(),
        "font" => hc_office::word::font_names()
            .into_iter()
            .map(|name| {
                let on = looks.font.as_ref() == Some(&name);
                item(format!("font:{name}"), name, on)
            })
            .collect(),
        "size" => SIZES
            .iter()
            .map(|n| item(format!("size:{n}"), size_label(*n), looks.size == Some(*n)))
            .collect(),
        "spacing" => SPACINGS
            .iter()
            .map(|n| item(format!("spacing:{n}"), format!("{n}"), false))
            .collect(),
        "color" => COLORS
            .iter()
            .map(|c| WordItem {
                color: swatch(u32::from_str_radix(c, 16).unwrap_or(0)),
                ..item(format!("color:{c}"), crate::colours::name(c, lang), false)
            })
            .collect(),
        "highlight" => HIGHLIGHTS
            .iter()
            .map(|(name, rgb)| WordItem {
                color: swatch(*rgb),
                ..item(
                    format!("highlight:{name}"),
                    crate::colours::name(name, lang),
                    false,
                )
            })
            .collect(),
        "table" if looks.table => [
            ("row-above", "Row above", "صف في الأعلى"),
            ("row-below", "Row below", "صف في الأسفل"),
            ("column-left", "Column to the left", "عمود إلى اليسار"),
            ("column-right", "Column to the right", "عمود إلى اليمين"),
            ("delete-row", "Delete row", "حذف الصف"),
            ("delete-column", "Delete column", "حذف العمود"),
            ("delete-table", "Delete table", "حذف الجدول"),
        ]
        .iter()
        .map(|(id, english, arabic)| {
            let label = match lang {
                Language::English => english,
                Language::Arabic => arabic,
            };
            item(id.to_string(), label.to_string(), false)
        })
        .collect(),
        _ => Vec::new(),
    }
}

/// A toolbar button, menu item or shortcut.
fn act(ui: &AppWindow, id: &str) {
    let bridge = ui.global::<WordBridge>();
    if matches!(
        id,
        "undo" | "redo" | "cut" | "paste" | "picture" | "screenshot" | "draw"
    ) && only_read(ui)
    {
        return;
    }
    match id {
        "undo" => with_word(ui, true, |w| {
            w.undo();
        }),
        "redo" => with_word(ui, true, |w| {
            w.redo();
        }),
        "copy" => copy(ui, false),
        "cut" => copy(ui, true),
        "paste" => paste(ui),
        "select-all" => with_word(ui, false, Word::select_all),
        "picture" => {
            let w = ui.as_weak();
            crate::dialog::FileDialog::new()
                .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "svg"])
                .pick_file(move |file| {
                    let Some(ui) = w.upgrade() else { return };
                    match std::fs::read(&file) {
                        Ok(data) => {
                            change(&ui, &Edit::Picture(data));
                        }
                        Err(e) => say(
                            &ui,
                            format!("Could not read the picture: {e}"),
                            format!("تعذّرت قراءة الصورة: {e}"),
                        ),
                    }
                    focus(&ui);
                });
        }
        "find" | "link-bar" => {
            let bar = if id == "find" { "find" } else { "link" };
            // Finding starts with the selected word.
            let picked = with_state(|s| {
                s.word
                    .as_ref()
                    .map(|st| st.word.selected_text())
                    .unwrap_or_default()
            });
            let picked = picked.trim();
            if bar == "find" && !picked.is_empty() && !picked.contains('\n') {
                bridge.set_find_text(picked.into());
            }
            bridge.set_find_status("".into());
            bridge.set_bar(bar.into());
            bridge.set_focus_bar(bridge.get_focus_bar() + 1);
            return;
        }
        "screenshot" => {
            crate::capture::start(ui);
            return;
        }
        "draw" => {
            crate::all_tools::open_at(ui, "draw.stroke");
            return;
        }
        "close-bar" => bridge.set_bar("".into()),
        "whole" => whole(ui),
        "print" => {
            print(ui);
            return;
        }
        _ => {
            if let Some(edit) = Edit::named(id) {
                change(ui, &edit);
            }
        }
    }
    focus(ui);
}

fn copy(ui: &AppWindow, cut: bool) {
    let copied = with_state(|s| s.word.as_mut().and_then(|st| st.word.copy(cut)));
    if let Some(c) = copied {
        if cut {
            show(ui, true);
        }
        if !crate::clip::copy_rich(&c.text, &c.html) {
            say(
                ui,
                "Copied inside Hypercube only: the clipboard could not be reached.".into(),
                "نُسخ داخل Hypercube فقط: تعذّر الوصول إلى الحافظة.".into(),
            );
        }
    }
}

/// What the system clipboard holds.
pub(crate) fn copied() -> Copied {
    Copied {
        text: crate::clip::text().unwrap_or_default(),
        html: crate::clip::html().unwrap_or_default(),
    }
}

fn paste(ui: &AppWindow) {
    let from = copied();
    if from.text.is_empty()
        && let Some(picture) = crate::clip::picture()
    {
        change(ui, &Edit::Picture(picture));
        return;
    }
    let done = with_state(|s| s.word.as_mut().map(|st| st.word.paste(&from)));
    show(ui, true);
    if let Some(Err(_)) = done {
        say(
            ui,
            "There is nothing to paste.".into(),
            "لا شيء للصق.".into(),
        );
    }
}

/// What Ctrl and a key do. None when the window should see the key.
fn shortcut(key: &str, shift: bool) -> Option<&'static str> {
    Some(match (latin(key).as_str(), shift) {
        ("z", false) => "undo",
        ("z", true) | ("y", _) => "redo",
        ("c", _) => "copy",
        ("x", false) => "cut",
        ("x", true) => "strike",
        ("v", _) => "paste",
        ("a", _) => "select-all",
        ("b", _) => "bold",
        ("i", _) => "italic",
        ("u", _) => "underline",
        ("e", _) => "center",
        ("l", true) => "bullets",
        ("l", false) => "left",
        ("r", _) => "right",
        ("j", _) => "justify",
        ("m", false) => "indent",
        ("m", true) => "outdent",
        ("f" | "h", _) => "find",
        ("k", _) => "link-bar",
        ("p", _) => "print",
        (">" | "." | "]", _) => "larger",
        ("<" | "," | "[", _) => "smaller",
        ("1", false) => "spacing:1",
        ("2", false) => "spacing:2",
        ("5", false) => "spacing:1.5",
        (" ", _) => "clear-format",
        _ => return None,
    })
}

/// In the reading view the arrows scroll, and the page keys and the space
/// bar turn the page.
fn read_on(ui: &AppWindow, key: &str) -> bool {
    use slint::platform::Key;
    const LINE: f32 = 60.0;
    let is = |k: Key| key == slint::SharedString::from(k).as_str();
    let to = with_state(|s| {
        let st = s.word.as_mut().filter(|st| st.word.reading())?;
        let page = st.view.3 - GAP;
        let by = if is(Key::UpArrow) {
            -LINE
        } else if is(Key::DownArrow) {
            LINE
        } else if is(Key::PageUp) {
            -page
        } else if is(Key::PageDown) || key == " " {
            page
        } else if is(Key::Home) {
            -st.stack.height()
        } else if is(Key::End) {
            st.stack.height()
        } else {
            return None;
        };
        Some(st.stack.within((st.view.0, st.view.1 + by), st.view).1)
    });
    if let Some(y) = to {
        ui.global::<WordBridge>().set_scroll_y(-y);
    }
    to.is_some()
}

/// A key pressed on the page. False when it is not for the page (letters
/// come through `typed`).
fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    use slint::platform::Key;
    let is = |k: Key| text == slint::SharedString::from(k).as_str();
    let moves = [
        (Key::LeftArrow, Move::Left, Some(Move::WordLeft)),
        (Key::RightArrow, Move::Right, Some(Move::WordRight)),
        (Key::UpArrow, Move::Up, None),
        (Key::DownArrow, Move::Down, None),
        (Key::Home, Move::LineStart, Some(Move::Start)),
        (Key::End, Move::LineEnd, Some(Move::End)),
        (Key::PageUp, Move::PageUp, None),
        (Key::PageDown, Move::PageDown, None),
    ];
    if !shift && !ctrl && read_on(ui, text) {
        return true;
    }
    if let Some((_, plain, with_ctrl)) = moves.into_iter().find(|(k, ..)| is(*k)) {
        // A picked thing that floats is moved; Ctrl moves it finely.
        let step = if ctrl { 1.0 } else { 6.0 };
        let by = match plain {
            Move::Left => (-step, 0.0),
            Move::Right => (step, 0.0),
            Move::Up => (0.0, -step),
            Move::Down => (0.0, step),
            _ => (0.0, 0.0),
        };
        if by != (0.0, 0.0)
            && !shift
            && with_state(|s| s.word.as_mut().is_some_and(|st| st.word.nudge(by.0, by.1)))
        {
            show(ui, true);
            return true;
        }
        let to = if ctrl {
            with_ctrl.unwrap_or(plain)
        } else {
            plain
        };
        with_word(ui, true, |w| w.go(to, shift));
        return true;
    }
    let edit = if is(Key::Backspace) {
        if ctrl {
            Edit::BackspaceWord
        } else {
            Edit::Backspace
        }
    } else if is(Key::Delete) {
        if ctrl { Edit::DeleteWord } else { Edit::Delete }
    } else if is(Key::Return) {
        match (ctrl, shift) {
            (true, _) => Edit::PageBreak,
            (_, true) => Edit::Line,
            _ => Edit::Paragraph,
        }
    } else if !ctrl && is(Key::Backtab) {
        Edit::BackTab
    } else if !ctrl && is(Key::Tab) {
        if shift { Edit::BackTab } else { Edit::Tab }
    } else if ctrl {
        if latin(text) == "s" {
            crate::tabs::save_in_view(ui);
            return true;
        }
        let Some(id) = shortcut(text, shift) else {
            return false;
        };
        act(ui, id);
        return true;
    } else {
        return false;
    };
    change(ui, &edit);
    true
}

/// What a press began, for the pages to know what a drag does.
const NOTHING: i32 = 0;
const TEXT: i32 = 1;
const THING: i32 = 2;

/// A press at a point of the pages. On a picture or shape it takes hold of
/// it. On text, once puts the caret there, twice selects the word, three
/// times the paragraph. A finger only takes what is already picked; else
/// it scrolls, and picks when it is lifted (`tap`).
fn press(ui: &AppWindow, x: f32, y: f32, held: (bool, bool), finger: bool) -> i32 {
    settle(ui);
    let (shift, ctrl) = held;
    let began = with_state(|s| {
        let st = s.word.as_mut()?;
        let reach = st.reach(finger);
        let (page, px, py) = st.stack.locate(x, y)?;
        if finger && !st.word.ready(page, px, py, reach) {
            return Some(NOTHING);
        }
        let count = match st.press {
            Some((when, px, py, n))
                if when.elapsed() < AGAIN && (px - x).abs() < NEAR && (py - y).abs() < NEAR =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        st.press = Some((Instant::now(), x, y, count));
        let w = &mut st.word;
        if count == 2 && w.fit_column(page, px, py, reach) {
            return Some(TEXT);
        }
        if w.take(page, px, py, reach, shift || ctrl) {
            if count == 2 && w.enter_box() {
                w.forget();
                return Some(TEXT);
            }
            return Some(THING);
        }
        match count {
            2 => w.press_word(page, px, py),
            3 => w.press_paragraph(page, px, py),
            _ => w.press(page, px, py, shift),
        }
        Some(TEXT)
    });
    if began != Some(NOTHING) {
        show(ui, false);
    }
    focus(ui);
    began.unwrap_or(NOTHING)
}

/// A finger's tap: picks the thing there, or puts the caret in the text.
fn tap(ui: &AppWindow, x: f32, y: f32) {
    settle(ui);
    let began = press(ui, x, y, (false, false), false);
    with_state(|s| {
        if let Some(st) = s.word.as_mut() {
            st.word.forget();
        }
    });
    if began == TEXT && writes(&ui.global::<WordBridge>()) {
        crate::window::raise_keyboard();
    }
}

/// Whether what is typed goes to the page: it is not only being read, and
/// no pen or other tool is in the hand.
fn writes(bridge: &WordBridge) -> bool {
    !bridge.get_reading() && bridge.get_hand().is_empty()
}

/// The held picture or shape follows the pointer.
fn pull(ui: &AppWindow, x: f32, y: f32, shift: bool) {
    with_state(|s| {
        let Some(st) = s.word.as_mut() else { return };
        let reach = st.reach(false);
        st.at(x, y, |w, page, px, py| w.pull(page, px, py, reach, shift));
    });
    show(ui, false);
    keep_in_view(ui, x, y);
}

/// It is let go: the file changes now. With `copy` a copy lands instead.
fn let_go(ui: &AppWindow, copy: bool) {
    let done = with_state(|s| s.word.as_mut().map(|st| st.word.let_go(copy)));
    show(ui, false);
    if let Some(Err(e)) = done {
        say(
            ui,
            format!("That could not be done: {e}"),
            format!("تعذّر ذلك: {e}"),
        );
    }
}

/// The pointer's shape for what a press would take, in the numbers
/// `DeckBridge.pointer` uses.
fn pointer(ui: &AppWindow, x: f32, y: f32) {
    let shape = with_state(|s| {
        let st = s.word.as_mut()?;
        let reach = st.reach(false);
        let (page, px, py) = st.stack.locate(x, y)?;
        let over = st.word.over(page, px, py, reach);
        let add = match over {
            Hold::Add(x, y) => {
                let (x, y, ..) = st.stack.place(page, x as f32, y as f32, 0.0, 0.0);
                Some((x, y))
            }
            _ => None,
        };
        let shape = match over {
            Hold::Text => 2,
            Hold::Move => 1,
            Hold::Turn => 4,
            Hold::End(_) => 3,
            Hold::Size(1 | 5) => 5,
            Hold::Size(3 | 7) => 6,
            Hold::Size(0 | 4) => 7,
            Hold::Size(_) => 8,
            Hold::Use => 3,
            Hold::Column => 6,
            Hold::Row => 5,
            Hold::Corner(true) => 8,
            Hold::Corner(false) => 7,
            Hold::Table => 1,
            Hold::Cells | Hold::Add(..) => 9,
        };
        Some((shape, add))
    });
    let (shape, add) = shape.unwrap_or((2, None));
    let bridge = ui.global::<WordBridge>();
    bridge.set_pointer(shape);
    bridge.set_add(add.is_some());
    if let Some((x, y)) = add {
        bridge.set_add_x(x);
        bridge.set_add_y(y);
    }
}

/// The pages scroll when the pointer leaves the view.
fn keep_in_view(ui: &AppWindow, x: f32, y: f32) {
    let scroll = with_state(|s| {
        let st = s.word.as_mut()?;
        let to = st.stack.reveal((x, y, 1.0, 1.0), st.view);
        if to == (st.view.0, st.view.1) {
            return None;
        }
        (st.view.0, st.view.1) = to;
        Some(to)
    });
    if let Some((x, y)) = scroll {
        let bridge = ui.global::<WordBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
}

/// The pointer moved while pressed: the selection follows, and the pages
/// scroll when it leaves the view.
fn drag(ui: &AppWindow, x: f32, y: f32) {
    with_state(|s| {
        if let Some(st) = s.word.as_mut() {
            st.at(x, y, |w, page, px, py| w.drag(page, px, py));
        }
    });
    show(ui, false);
    keep_in_view(ui, x, y);
}

/// Changes the zoom, keeping the middle of the view in place.
pub fn set_zoom(ui: &AppWindow, step: impl Fn(f32) -> f32) {
    let to = with_state(|s| {
        let st = s.word.as_mut()?;
        let middle = st.view.1 + st.view.3 / 2.0;
        if st.word.flows() {
            // The text runs anew; its place in the view is kept with that.
            st.picked |= !st.word.reading();
            match st.word.reading() {
                true => st.word.set_read_zoom(step(st.word.read_zoom())),
                false => st.zoom = zoom::clamp(step(st.zoom)),
            }
            return None;
        }
        let (page, _, py) = st.stack.locate(0.0, middle)?;
        st.zoom = zoom::clamp(step(st.zoom));
        st.picked = true;
        st.lay();
        let y = st.stack.place(page, 0.0, py, 0.0, 0.0).1 - st.view.3 / 2.0;
        let x = (st.stack.width() - st.view.2) / 2.0;
        st.view.0 = x.max(0.0);
        st.view.1 = y.clamp(0.0, (st.stack.height() - st.view.3).max(0.0));
        Some((st.view.0, st.view.1))
    });
    show(ui, false);
    if let Some((x, y)) = to {
        let bridge = ui.global::<WordBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
}

/// The page's whole width in view.
pub fn fit(ui: &AppWindow) {
    let zoom = with_state(|s| {
        let st = s.word.as_mut()?;
        if st.word.flows() {
            return Some(1.0);
        }
        Some(Stack::fit(&st.word.pages(), st.view.2))
    });
    if let Some(z) = zoom {
        set_zoom(ui, |_| z);
    }
}

/// Finds the next (or previous) place and says which of how many it is.
fn find(ui: &AppWindow, back: bool) {
    let bridge = ui.global::<WordBridge>();
    let text = bridge.get_find_text().to_string();
    let found = with_state(|s| s.word.as_mut().and_then(|st| st.word.find(&text, back)));
    show(ui, true);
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
    let bridge = ui.global::<WordBridge>();
    let text = bridge.get_find_text().to_string();
    let with = bridge.get_replace_text().to_string();
    if text.is_empty() || only_read(ui) {
        return;
    }
    if !all {
        with_word(ui, true, |w| {
            w.replace(&text, &with).ok();
        });
        return;
    }
    let done = with_state(|s| {
        s.word
            .as_mut()
            .and_then(|st| st.word.replace_all(&text, &with).ok())
    })
    .unwrap_or(0);
    show(ui, true);
    let status = match language() {
        Language::English => format!("{done} replaced"),
        Language::Arabic => format!("استُبدل {done}"),
    };
    bridge.set_find_status(status.into());
}

/// Saves the file ([`crate::tabs::save_office`]). False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    let Some(file) = with_state(|s| s.word.as_ref().and(s.file.clone())) else {
        return false;
    };
    let make = |_: &str| {
        with_state(|s| s.word.as_ref().map(|st| st.word.to_docx()))
            .unwrap_or_else(|| Ok(Vec::new()))
            .map_err(|e| e.0)
    };
    let done = || {
        with_state(|s| {
            if let Some(st) = s.word.as_mut() {
                st.word.mark_saved();
            }
        });
    };
    crate::tabs::save_office(ui, &file, make, done).is_some()
}

/// Writes the pages as a PDF where the person picks.
pub fn export(ui: &AppWindow) {
    let Some(path) = with_state(|s| s.file.clone()) else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    let mut dialog = crate::dialog::FileDialog::new()
        .add_filter("PDF", &["pdf"])
        .set_file_name(format!("{stem}.pdf"));
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.save_file() else {
        return;
    };
    match write_pdf(&out) {
        Ok(()) => {
            let name = file_name(&out);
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

fn write_pdf(out: &Path) -> Result<(), String> {
    let pdf = with_state(|s| s.word.as_ref().map(|st| st.word.to_pdf()))
        .ok_or("no file is open")?
        .map_err(|e| e.0)?;
    hc_core::files::write(out, pdf).map_err(|e| e.to_string())
}

/// Prints the pages, through a PDF in the temporary folder.
pub fn print(ui: &AppWindow) {
    let name = ui.get_file_name().to_string();
    let made = crate::scratch::dir("print").and_then(|dir| {
        let out = dir.join(format!("{name}.pdf"));
        write_pdf(&out).map(|()| out)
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

/// Connects the Word callbacks.
/// The tool goes back: presses select text again.
fn put_down(ui: &AppWindow) {
    with_word(ui, true, |w| {
        if w.replaying() {
            w.stop_replay();
        } else if w.reading() {
            w.stop_reading();
        } else {
            w.put_down();
        }
    });
    crate::all_tools::hush(ui);
    focus(ui);
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<WordBridge>();
    let w = ui.as_weak();
    bridge.on_put_down(move || put_down(&w.unwrap()));
    bridge.set_drag_scrolls(cfg!(target_os = "android"));

    let w = ui.as_weak();
    bridge.on_scrolled(move |x, y, width, height| {
        let ui = w.unwrap();
        let resized = with_state(|s| {
            let st = s.word.as_mut()?;
            let resized = (st.view.2, st.view.3) != (width, height);
            st.view = (x, y, width, height);
            Some(resized)
        });
        match resized {
            Some(true) => show(&ui, false),
            Some(false) => {
                draw(&ui);
                label(&ui);
            }
            None => {}
        }
    });
    let w = ui.as_weak();
    bridge.on_other_scrolled(move |x, y, width, height| {
        with_state(|s| {
            if let Some(st) = s.word.as_mut() {
                st.other = (x, y, width, height);
            }
        });
        draw(&w.unwrap());
    });
    let w = ui.as_weak();
    bridge.on_change_part(move || change_part(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_pressed(move |x, y, shift, ctrl, finger| {
        press(&w.unwrap(), x, y, (shift, ctrl), finger)
    });
    let w = ui.as_weak();
    bridge.on_tapped(move |x, y| tap(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_pulled(move |x, y, shift| pull(&w.unwrap(), x, y, shift));
    let w = ui.as_weak();
    bridge.on_let_go(move |copy| let_go(&w.unwrap(), copy));
    let w = ui.as_weak();
    bridge.on_hovered(move |x, y| pointer(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_dragged(move |x, y| drag(&w.unwrap(), x, y));
    bridge.on_hold(move |start| {
        with_state(|s| {
            if let Some(st) = s.word.as_mut() {
                st.word.hold(start);
            }
        });
    });
    let w = ui.as_weak();
    bridge.on_typed(move |text| {
        let ui = w.unwrap();
        // The field keeps an unseen mark in front, so that a soft
        // keyboard's Backspace has something to take.
        let edit = if text.is_empty() {
            Edit::Backspace
        } else {
            let text: String = text.chars().filter(|c| *c != '\u{200b}').collect();
            if text.is_empty() {
                return;
            }
            Edit::Type(text)
        };
        change(&ui, &edit);
    });
    let w = ui.as_weak();
    bridge.on_key(move |text, ctrl, shift| key(&w.unwrap(), text.as_str(), ctrl, shift));
    let w = ui.as_weak();
    bridge.on_action(move |id| act(&w.unwrap(), id.as_str()));
    let w = ui.as_weak();
    bridge.on_menu(move |kind| {
        let ui = w.unwrap();
        ui.global::<WordBridge>()
            .set_items(ModelRc::new(VecModel::from(menu_items(kind.as_str()))));
    });
    let w = ui.as_weak();
    bridge.on_find(move |back| find(&w.unwrap(), back));
    let w = ui.as_weak();
    bridge.on_replace(move |all| replace(&w.unwrap(), all));
    let w = ui.as_weak();
    bridge.on_link(move |url| {
        let ui = w.unwrap();
        ui.global::<WordBridge>().set_bar("".into());
        let url = url.trim();
        if !url.is_empty() {
            // An address typed without its kind is a web page.
            let full = if url.contains(':') {
                url.to_string()
            } else {
                format!("https://{url}")
            };
            change(&ui, &Edit::Link(full));
        }
        focus(&ui);
    });
    let w = ui.as_weak();
    bridge.on_zoomed(move |by| {
        if by.is_finite() && (by - 1.0).abs() > 0.02 {
            set_zoom(&w.unwrap(), |z| z * by);
        }
    });
    let w = ui.as_weak();
    bridge.on_save(move || {
        crate::tabs::save_in_view(&w.unwrap());
    });
    let w = ui.as_weak();
    bridge.on_export(move || export(&w.unwrap()));
}

#[cfg(test)]
mod tests {
    use slint::Model;

    use super::*;

    /// A window with a document of six pages, "Page 1" to "Page 6".
    fn six_pages() -> AppWindow {
        crate::fits::prepare();
        crate::state_for_tests();
        let ui = AppWindow::new().unwrap();
        wire(&ui);
        ui.window().set_size(slint::PhysicalSize::new(800, 1000));
        ui.show().unwrap();
        let blank = hc_office::new::blank(hc_office::new::Kind::Word, false).unwrap();
        let mut word = Word::open("a.docx", &blank).unwrap();
        for page in 1..=6 {
            if page > 1 {
                word.edit(&Edit::PageBreak).unwrap();
            }
            word.edit(&Edit::Type(format!("Page {page}"))).unwrap();
        }
        word.go(Move::Start, false);
        resume(&ui, "a.docx".into(), WordState::new(word));
        wait(&ui);
        ui
    }

    /// Lets the window lay itself out and draw.
    fn wait(ui: &AppWindow) {
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
            ui.window().take_snapshot().unwrap();
        }
    }

    fn click(ui: &AppWindow, x: f32, y: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        wait(ui);
    }

    #[test]
    fn two_parts_of_a_document_are_seen_and_written_in() {
        let ui = six_pages();
        let bridge = ui.global::<WordBridge>();
        crate::all_tools::use_tool(&ui, "view.split");
        wait(&ui);
        assert!(bridge.get_split() && !bridge.get_low());
        let view = |other: bool| {
            with_state(|s| {
                let st = s.word.as_ref().unwrap();
                if other { st.other } else { st.view }
            })
        };
        let (upper, lower) = (view(false), view(true));
        assert!(upper.3 > 200.0 && (upper.3 - lower.3).abs() < 10.0);
        // The lower part goes to the last page; the upper one stays.
        bridge.set_other_y(-(bridge.get_content_h() - lower.3));
        wait(&ui);
        assert!(bridge.get_other_pages().row_count() > 0);
        assert_eq!((view(false).1, bridge.get_scroll_y()), (upper.1, 0.0));
        let last = view(true).1;
        assert!(last > 3000.0);
        // A click there writes there.
        click(&ui, 400.0, 800.0);
        assert!(bridge.get_low());
        assert_eq!((view(false).1, view(true).1), (last, 0.0));
        let caret = with_state(|s| s.word.as_mut().unwrap().word.caret()).unwrap();
        assert_eq!(caret.page, 5);
        bridge.invoke_typed("\u{200b}!".into());
        wait(&ui);
        assert_eq!(view(true).1, 0.0, "the other part does not move");
        // A larger page leaves each part where it was.
        set_zoom(&ui, |z| z * 1.5);
        wait(&ui);
        assert!(view(false).1 > last && view(true).1 < 20.0);
        // Its tab was left and is back.
        let st = with_state(|s| s.word.take()).unwrap();
        close(&ui);
        assert!(!bridge.get_split());
        let kept = st.view.1;
        resume(&ui, "a.docx".into(), st);
        wait(&ui);
        assert!(bridge.get_split() && bridge.get_low());
        assert_eq!(view(false).1, kept);
        // One part again: the one written in.
        act(&ui, "whole");
        wait(&ui);
        assert!(!bridge.get_split() && !bridge.get_low());
        assert!(view(false).3 > 1.9 * upper.3 && view(false).1 > last);
        assert_eq!(bridge.get_other_pages().row_count(), 0);
    }

    #[test]
    fn every_button_and_menu_item_means_something() {
        for id in [
            "bold",
            "italic",
            "underline",
            "strike",
            "larger",
            "smaller",
            "left",
            "center",
            "right",
            "justify",
            "rtl",
            "ltr",
            "bullets",
            "numbers",
            "indent",
            "outdent",
            "page-break",
            "clear-format",
            "row-above",
            "delete-table",
            "table:3x4",
            "size:12",
            "spacing:1.5",
            "style:Heading 1",
            "font:Arial",
            "color:auto",
            "highlight:none",
        ] {
            assert!(Edit::named(id).is_some(), "{id}");
        }
        assert_eq!(Edit::named("table:3x4"), Some(Edit::Table(3, 4)));
        assert_eq!(Edit::named("nothing"), None);
        assert_eq!(Edit::named("size:big"), None);
    }

    /// Every colour, size and highlight in the menus is one the document
    /// takes.
    #[test]
    fn menus_offer_only_what_works() {
        let bytes = hc_office::new::blank(hc_office::new::Kind::Word, false).unwrap();
        let mut w = Word::open("a.docx", &bytes).unwrap();
        w.edit(&Edit::Type("text".into())).unwrap();
        w.select_all();
        let ids = COLORS
            .iter()
            .map(|c| format!("color:{c}"))
            .chain(HIGHLIGHTS.iter().map(|(h, _)| format!("highlight:{h}")))
            .chain(SIZES.iter().map(|n| format!("size:{n}")))
            .chain(SPACINGS.iter().map(|n| format!("spacing:{n}")));
        for id in ids {
            let edit = Edit::named(&id).unwrap();
            assert!(w.edit(&edit).is_ok(), "{id}");
        }
    }

    #[test]
    fn shortcuts_work_on_an_arabic_keyboard() {
        assert_eq!(shortcut("b", false), Some("bold"));
        assert_eq!(shortcut("لا", false), Some("bold"));
        assert_eq!(shortcut("ؤ", false), Some("copy"));
        assert_eq!(shortcut("Z", true), Some("redo"));
        // The window's own shortcuts are left to it.
        for key in ["w", "t", "o"] {
            assert_eq!(shortcut(key, false), None);
        }
    }

    #[test]
    fn styles_go_by_readable_names() {
        assert_eq!(style_label("heading 1", Language::English), "Heading 1");
        assert_eq!(style_label("heading 1", Language::Arabic), "عنوان 1");
        assert_eq!(style_label("Letterhead", Language::Arabic), "Letterhead");
        assert_eq!(size_label(10.5), "10.5");
        assert_eq!(size_label(12.0), "12");
    }

    #[test]
    fn a_tap_opens_the_keyboard_only_to_write() {
        crate::fits::prepare();
        let ui = AppWindow::new().unwrap();
        let bridge = ui.global::<WordBridge>();
        assert!(writes(&bridge));
        bridge.set_reading(true);
        assert!(!writes(&bridge));
        bridge.set_reading(false);
        bridge.set_hand("Pen".into());
        assert!(!writes(&bridge));
    }

    #[test]
    fn word_files_are_known_by_their_ending() {
        assert!(is_word(Path::new("a.DOCX")) && is_word(Path::new("a.doc")));
        assert!(!is_word(Path::new("a.md")) && !is_word(Path::new("a.pdf")));
    }
}
