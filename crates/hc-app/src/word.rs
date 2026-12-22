//! Word files in the viewer, edited on their pages: typing, selecting and
//! formatting happen where the text stands. Saving writes a copy beside
//! the file, as for spreadsheets.
//!
//! `hc_office::word` knows the document; `hc_ui::pages` where its pages
//! sit in the view. This module draws the pages in view and turns presses,
//! keys and toolbar buttons into changes.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hc_office::word::{Align, Copied, Edit, Hold, List, Move, Word};
use hc_office::{OfficeError, asks_password};
use hc_ui::bars::Edge;
use hc_ui::pages::Stack;
use hc_ui::{Language, zoom};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::ui::{AppWindow, DeckDot, WordBridge, WordItem, WordMark, WordPage, WordTrace};
use crate::{file_name, language, save_settings, sync_bars, with_state};

/// Pages drawn beyond each side of the view, so small scrolls need no work.
const MARGIN: f32 = 200.0;
/// Presses this close in time and place are a double or triple press.
const AGAIN: Duration = Duration::from_millis(450);
const NEAR: f32 = 6.0;
/// How far from a point the mouse, and a finger, still take hold of it.
const REACH: f32 = 7.0;
const REACH_FINGER: f32 = 20.0;

/// Whether a path is a Word file this opens.
pub fn is_word(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "docx" | "doc"))
}

/// A page as last drawn.
struct Drawn {
    page: usize,
    /// The document's revision and the page's width in device pixels it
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
    drawn: Vec<Drawn>,
    /// The last press: when, where, and which in a row.
    press: Option<(Instant, f32, f32, u32)>,
    /// Zotero's command under way in this file.
    pub(crate) zotero: Option<hc_office::word::zotero::Link>,
    /// Whether the person picked the zoom; until then it suits the view.
    picked: bool,
}

impl WordState {
    fn new(word: Word) -> Self {
        Self {
            word,
            stack: Stack::default(),
            zoom: 1.0,
            view: (0.0, 0.0, 0.0, 0.0),
            drawn: Vec::new(),
            press: None,
            zotero: None,
            picked: false,
        }
    }

    /// Lays the pages out for the zoom and the view's width.
    fn lay(&mut self) {
        let sizes = self.word.pages();
        // A narrow screen shows the page's whole width.
        if !self.picked && self.view.2 > 0.0 {
            self.zoom = Stack::fit(&sizes, self.view.2).min(1.0);
        }
        self.stack = Stack::new(&sizes, self.zoom, self.view.2);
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
    ui.set_page_label(text.into());
}

/// Whether a Word file is in view.
pub fn is_open() -> bool {
    with_state(|s| s.word.is_some())
}

/// Remembers for the next files whether unknown words are underlined.
pub fn keep_spelling() {
    let changed = with_state(|s| {
        let now = s.word.as_ref().is_some_and(|st| st.word.checks_spelling());
        std::mem::replace(&mut s.settings.spelling, now) != now
    });
    if changed {
        save_settings();
    }
}

/// Opens a Word file.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let name = file_name(&path);
    let password = crate::password::take(&path);
    let read = std::fs::read(&path)
        .map_err(|e| OfficeError(e.to_string()))
        .and_then(|b| Word::open_with(&name, &b, password.as_deref()));
    match read {
        Ok(mut word) => {
            word.check_spelling(with_state(|s| s.settings.spelling));
            resume(ui, path, WordState::new(word));
            // An old .doc file is never written; Save is ready to make
            // the .docx copy.
            ui.set_md_unsaved(name.to_lowercase().ends_with(".doc"));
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
            ui.set_message(text.into());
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
    show(ui, false);
    bridge.set_scroll_x(-x);
    bridge.set_scroll_y(-y);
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
    bridge.set_pages(ModelRc::default());
    bridge.set_marks(ModelRc::default());
}

/// Gives the keyboard to the page.
pub(crate) fn focus(ui: &AppWindow) {
    let bridge = ui.global::<WordBridge>();
    bridge.set_focus(bridge.get_focus() + 1);
}

/// Shows the document after a change to it, the selection or the zoom;
/// with `follow` the caret is scrolled into view.
pub(crate) fn show(ui: &AppWindow, follow: bool) {
    let bridge = ui.global::<WordBridge>();
    let Some((size, scroll, looks, undo, redo, changed, zoom_now)) = with_state(|s| {
        let st = s.word.as_mut()?;
        st.lay();
        let caret = st.word.caret();
        let to = match caret.filter(|_| follow && st.view.3 > 0.0) {
            Some(c) => {
                let at = st.stack.place(c.page, c.x, c.y, c.w, c.h);
                st.stack.reveal(at, st.view)
            }
            // Smaller pages than before must not leave the view empty.
            None => st.stack.within((st.view.0, st.view.1), st.view),
        };
        let scroll = (to != (st.view.0, st.view.1)).then_some(to);
        if let Some((x, y)) = scroll {
            st.view.0 = x;
            st.view.1 = y;
        }
        Some((
            (st.stack.width(), st.stack.height()),
            scroll,
            st.word.looks(),
            st.word.can_undo(),
            st.word.can_redo(),
            st.word.changed(),
            st.zoom,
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

/// "Page 2 of 5", for the page the caret is on or the one in view.
fn label(ui: &AppWindow) {
    let text = with_state(|s| {
        let lang = s.settings.language;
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
        ui.set_page_label(text.into());
    }
}

/// Draws the pages in view (those not drawn yet), the marked text and the
/// caret.
fn draw(ui: &AppWindow) {
    let ratio = ui.window().scale_factor();
    let Some((pages, marks, doubts, caret, ends, over, hand)) = with_state(|s| {
        let st = s.word.as_mut()?;
        let seen = st
            .stack
            .visible(st.view.1 - MARGIN, st.view.3 + 2.0 * MARGIN);
        let revision = st.word.revision();
        let mut kept = std::mem::take(&mut st.drawn);
        let mut pages = Vec::new();
        for page in seen.clone() {
            let Some((x, y, w, h)) = st.stack.page(page) else {
                continue;
            };
            let key = (revision, (w * ratio).round() as u32);
            let image = match kept.iter().position(|d| d.page == page && d.key == key) {
                Some(i) => kept.swap_remove(i).image,
                None => {
                    let Some(p) = st.word.draw(page, st.stack.scale() * ratio) else {
                        continue;
                    };
                    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                        &p.rgba, p.width, p.height,
                    );
                    Image::from_rgba8_premultiplied(pixels)
                }
            };
            st.drawn.push(Drawn {
                page,
                key,
                image: image.clone(),
            });
            pages.push(WordPage { x, y, w, h, image });
        }
        let marks: Vec<WordMark> = st
            .word
            .selection()
            .into_iter()
            .filter(|r| seen.contains(&r.page))
            .map(|r| {
                let (x, y, w, h) = st.stack.place(r.page, r.x, r.y, r.w, r.h);
                WordMark { x, y, w, h }
            })
            .collect();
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
                list.push(WordMark { x, y, w, h });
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
        let over = over(st, &seen);
        let hand = st.word.hand().map(|h| h.id());
        Some((pages, marks, doubts, caret, ends, over, hand))
    }) else {
        return;
    };
    let bridge = ui.global::<WordBridge>();
    bridge.set_pages(ModelRc::new(VecModel::from(pages)));
    let thing = over.picked;
    // A picked thing has its frame; the marks are for text.
    let marks = if thing { Vec::new() } else { marks };
    bridge.set_thing(thing);
    bridge.set_over(over.area);
    bridge.set_frame(over.frame.into());
    bridge.set_frame_soft(over.soft);
    bridge.set_dots(ModelRc::new(VecModel::from(over.dots)));
    bridge.set_trace(over.trace);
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
    trace: WordTrace,
}

fn over(st: &mut WordState, seen: &std::ops::Range<usize>) -> Over {
    let picked = st.word.has_thing();
    let trace = trace(st);
    let Some(f) = st.word.frame().filter(|f| seen.contains(&f.page)) else {
        return Over {
            picked,
            trace,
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
        trace,
    }
}

/// The stroke being drawn, as a path over the pages.
fn trace(st: &mut WordState) -> WordTrace {
    let Some(t) = st.word.trace() else {
        return WordTrace::default();
    };
    let mut path = String::new();
    for line in &t.lines {
        for (i, (x, y)) in line.iter().enumerate() {
            let (x, y, ..) = st.stack.place(t.page, *x, *y, 0.0, 0.0);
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
            Some(_) => (t.width * st.stack.scale()).max(1.0),
            None => 1.5,
        },
    }
}

/// Makes a change and shows it, or says why it could not be made.
fn change(ui: &AppWindow, edit: &Edit) -> bool {
    let done = with_state(|s| s.word.as_mut().map(|st| st.word.edit(edit)));
    show(ui, true);
    match done {
        Some(Ok(())) => true,
        Some(Err(e)) => {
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
    with_state(|s| {
        if let Some(st) = s.word.as_mut() {
            f(&mut st.word);
        }
    });
    show(ui, follow);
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
                ..item(format!("color:{c}"), c.to_string(), false)
            })
            .collect(),
        "highlight" => HIGHLIGHTS
            .iter()
            .map(|(name, rgb)| WordItem {
                color: swatch(*rgb),
                ..item(format!("highlight:{name}"), name.to_string(), false)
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
                .add_filter("Pictures", &["png", "jpg", "jpeg", "gif"])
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
        "draw" => {
            crate::all_tools::open_at(ui, "draw.stroke");
            return;
        }
        "close-bar" => bridge.set_bar("".into()),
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

/// The Latin letter on the same key as an Arabic one, so shortcuts work
/// with the Arabic keyboard on.
pub(crate) fn latin(key: &str) -> String {
    let on = match key {
        "ض" => "q",
        "ص" => "w",
        "ث" => "e",
        "ق" => "r",
        "ف" => "t",
        "غ" => "y",
        "ع" => "u",
        "ه" => "i",
        "خ" => "o",
        "ح" => "p",
        "ش" => "a",
        "س" => "s",
        "ي" => "d",
        "ب" => "f",
        "ل" => "g",
        "ا" => "h",
        "ت" => "j",
        "ن" => "k",
        "م" => "l",
        "ئ" => "z",
        "ء" => "x",
        "ؤ" => "c",
        "ر" => "v",
        "لا" | "ﻻ" => "b",
        "ى" => "n",
        "ة" => "m",
        other => return other.to_lowercase(),
    };
    on.into()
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
    press(ui, x, y, (false, false), false);
    with_state(|s| {
        if let Some(st) = s.word.as_mut() {
            st.word.forget();
        }
    });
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
    if text.is_empty() {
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

/// Saves a copy beside the file (later saves go to the same copy; a new
/// file where the person picks). False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    let Some(file) = with_state(|s| s.word.as_ref().and(s.file.clone())) else {
        return false;
    };
    let usual = if file == crate::markdown::copy_path_of(&file) {
        file.clone()
    } else {
        crate::markdown::copy_path(&file)
    };
    let Some(out) = crate::tabs::save_target(&file, usual) else {
        return false;
    };
    let written = with_state(|s| s.word.as_ref().map(|st| st.word.to_docx()))
        .unwrap_or_else(|| Ok(Vec::new()))
        .map_err(|e| e.0)
        .and_then(|b| std::fs::write(&out, b).map_err(|e| e.to_string()));
    match written {
        Ok(()) => {
            with_state(|s| {
                if let Some(st) = s.word.as_mut() {
                    st.word.mark_saved();
                }
                s.file = Some(out.clone());
                s.settings.opened(&out);
            });
            save_settings();
            crate::tabs::saved_as(ui, &file, &out);
            let name = file_name(&out);
            ui.set_file_name(name.clone().into());
            ui.set_md_unsaved(false);
            say(ui, format!("Saved {name}"), format!("حُفظ {name}"));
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
    std::fs::write(out, pdf).map_err(|e| e.to_string())
}

/// Prints the pages, through a PDF in the temporary folder.
pub fn print(ui: &AppWindow) {
    let name = ui.get_file_name().to_string();
    let dir = std::env::temp_dir().join(format!("Hypercube new {}", std::process::id()));
    let out = dir.join(format!("{name}.pdf"));
    let made = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| write_pdf(&out));
    match made {
        Ok(()) => crate::files::print(ui, Some(out)),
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
    with_word(ui, false, Word::put_down);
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
    use super::*;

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
    fn word_files_are_known_by_their_ending() {
        assert!(is_word(Path::new("a.DOCX")) && is_word(Path::new("a.doc")));
        assert!(!is_word(Path::new("a.md")) && !is_word(Path::new("a.pdf")));
    }
}
