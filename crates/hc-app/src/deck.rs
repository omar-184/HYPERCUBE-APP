//! PowerPoint files in the viewer, edited on their slides: a press picks,
//! moves, sizes or turns what is there or puts the caret in its text.
//! Saving writes a .pptx copy beside the file, as for Word files.
//!
//! `hc_office::deck` knows the presentation; `hc_ui::stage` where the slide
//! sits in the view. This module draws the slide being edited, the list of
//! slides and the slide show, and turns presses, keys and toolbar buttons
//! into changes.

mod media;
mod present;
pub mod video;

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use hc_office::asks_password;
use hc_office::deck::{Deck, Go, Grip, Hand, Held, Looks, Press, SHAPES, Seen, Spot, Went};
use hc_office::word::{Align, Copied, List, Picture, Trace};
use hc_ui::bars::Edge;
use hc_ui::stage::Stage;
use hc_ui::{Language, zoom};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
    VecModel,
};

use crate::keys::latin;
use crate::ui::{AppWindow, DeckBridge, DeckDot, DeckThumb, ShowBridge, WordItem, WordTrace};
use crate::word::{SPACINGS, size_label, swatch};
use crate::{file_name, language, save_settings, sync_bars, with_state};

/// Presses this close in time and place are a double or triple press.
const AGAIN: Duration = Duration::from_millis(450);
const NEAR: f32 = 6.0;
/// How far from a point the mouse, and a finger, still take hold of it.
const REACH: f32 = 7.0;
const REACH_FINGER: f32 = 20.0;
/// Width of the pictures in the list of slides.
const THUMB: f32 = 128.0;
/// How long after a change the list of slides follows.
const CALM: Duration = Duration::from_millis(250);

thread_local! {
    /// The pictures of the list of slides, and what draws them bit by bit.
    static THUMBS: (Rc<VecModel<DeckThumb>>, Timer) = (Rc::default(), Timer::default());
}

/// Whether a path is a presentation this opens.
pub use hc_office::kinds::is_slides;

/// What the slide's picture was drawn from: the slide, its width in device
/// pixels, whether its text is being typed (which hides the prompts), and
/// which of their pictures the moving ones show.
type Key = (Seen, u32, bool, Vec<usize>);

/// The open presentation.
pub struct DeckState {
    pub(crate) deck: Deck,
    /// None shows the whole slide.
    zoom: Option<f32>,
    /// The view: its top left in the content, and its size.
    view: (f32, f32, f32, f32),
    stage: Stage,
    drawn: Option<Key>,
    /// What each picture in the list of slides was drawn from.
    thumbs: Vec<Option<Seen>>,
    /// The last press: when, where, and which in a row.
    press: Option<(Instant, f32, f32, u32)>,
    /// The shape the next drag draws.
    tool: String,
    /// The slide on screen in the slide show.
    show_at: usize,
    /// How much coarser the show draws while something moves on it, so that
    /// the pictures keep up: 1 for not at all.
    coarse: f32,
    /// The links the user agreed to open while the file is open.
    agreed: HashSet<String>,
}

impl DeckState {
    pub(crate) fn new(mut deck: Deck) -> Self {
        deck.set_sound(Some(crate::sound::speakers()));
        let stage = Stage::new(deck.size(), (0.0, 0.0), None);
        Self {
            deck,
            zoom: None,
            view: (0.0, 0.0, 0.0, 0.0),
            stage,
            drawn: None,
            thumbs: Vec::new(),
            press: None,
            tool: String::new(),
            show_at: 0,
            coarse: 1.0,
            agreed: HashSet::new(),
        }
    }

    /// Puts a tool in the hand, in place of a shape about to be drawn.
    pub(crate) fn pick_up(
        &mut self,
        id: &str,
        given: &[(String, String)],
    ) -> hc_office::Result<()> {
        self.tool.clear();
        self.deck.pick_up(id, given)
    }

    /// The slide being edited drawn anew, if it is another picture than the
    /// last one, with the words in empty boxes in Arabic if asked.
    fn draw(&mut self, ratio: f32, arabic: bool) -> Option<Image> {
        let current = self.deck.current();
        let typing = self.deck.looks().typing;
        let width = (self.stage.slide.2 * ratio).round() as u32;
        let (turned, _) = self.deck.moving();
        let key = self
            .deck
            .seen(current)
            .map(|seen| (seen, width, typing, turned));
        if self.view.2 <= 0.0 || key == self.drawn {
            return None;
        }
        let same = |words: &str| words.to_string();
        let drawn = self.deck.draw_editing(
            current,
            self.stage.scale * ratio,
            if arabic { &prompt } else { &same },
        );
        self.drawn = key;
        drawn.as_ref().map(image)
    }

    fn lay(&mut self) {
        self.stage = Stage::new(self.deck.size(), (self.view.2, self.view.3), self.zoom);
    }

    /// How far from a point still takes hold of it, on the slide.
    fn reach(&self, finger: bool) -> f32 {
        (if finger { REACH_FINGER } else { REACH }) / self.stage.scale
    }
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    let text = match language() {
        Language::English => english,
        Language::Arabic => arabic,
    };
    ui.set_page_label(crate::errors::told(text));
}

/// Whether a presentation is in view.
pub fn is_open() -> bool {
    with_state(|s| s.deck.is_some())
}

/// Opens a presentation.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let name = file_name(&path);
    let password = crate::password::take(&path);
    let mut lost = Vec::new();
    let read = crate::recovery::read(&path)
        .map_err(|e| hc_office::OfficeError(e.to_string()))
        .and_then(|(name, b)| {
            lost = hc_office::damage::find(&b);
            crate::recovery::read_with(|| Deck::open_with(&name, &b, password.as_deref()))
        });
    match read {
        Ok(deck) => {
            resume(ui, path.clone(), DeckState::new(deck));
            // An old .ppt file is never written; Save is ready to make
            // the .pptx file.
            ui.set_md_unsaved(name.to_lowercase().ends_with(".ppt"));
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

/// Shows a presentation already read: just opened, or back from its tab
/// with its edits and place.
pub fn resume(ui: &AppWindow, path: PathBuf, mut st: DeckState) {
    let name = file_name(&path);
    let (x, y) = (st.view.0, st.view.1);
    st.drawn = None;
    st.thumbs.clear();
    let (w, h) = st.deck.size();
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
        s.deck = Some(st);
    });
    save_settings();
    ui.set_file_name(name.into());
    ui.set_md_unsaved(false);
    let bridge = ui.global::<DeckBridge>();
    THUMBS.with(|(rows, _)| {
        rows.set_vec(Vec::new());
        bridge.set_thumbs(ModelRc::from(rows.clone()));
        ui.global::<ShowBridge>()
            .set_slides(ModelRc::from(rows.clone()));
    });
    bridge.set_shape(h / w.max(1.0));
    bridge.set_bar("".into());
    bridge.set_find_status("".into());
    bridge.set_open(true);
    ui.set_viewing(true);
    sync_bars(ui);
    show(ui, false);
    bridge.set_scroll_x(-x);
    bridge.set_scroll_y(-y);
    focus(ui);
}

/// Leaves the presentation.
pub fn close(ui: &AppWindow) {
    with_state(|s| s.deck = None);
    crate::all_tools::close(ui);
    let bridge = ui.global::<DeckBridge>();
    if bridge.get_showing() {
        bridge.set_showing(false);
        present::drop_all(ui);
        ui.window().set_fullscreen(false);
    }
    bridge.set_open(false);
    bridge.set_slide(Image::default());
    media::clear(ui);
    THUMBS.with(|(rows, timer)| {
        timer.stop();
        rows.set_vec(Vec::new());
    });
}

/// Gives the keyboard to the slide.
pub(crate) fn focus(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    // A tool of the tabs may have begun the show, which has the keys now.
    if bridge.get_showing() {
        return;
    }
    bridge.set_focus(bridge.get_focus() + 1);
}

fn image(p: &Picture) -> Image {
    Image::from_rgba8_premultiplied(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &p.rgba, p.width, p.height,
    ))
}

/// The words in empty boxes, for the engine's English ones.
fn prompt(english: &str) -> String {
    match english {
        "Click to add title" => "انقر لإضافة عنوان",
        "Click to add subtitle" => "انقر لإضافة عنوان فرعي",
        "Click to add text" => "انقر لإضافة نص",
        "Click icon to add picture" => "صورة",
        "Click icon to add chart" => "مخطط",
        "Click icon to add table" => "جدول",
        "Click icon to add SmartArt graphic" => "رسم تخطيطي",
        "Click icon to add media" => "وسائط",
        "Date" => "التاريخ",
        "Footer" => "التذييل",
        "Header" => "الرأس",
        other => return other.to_string(),
    }
    .to_string()
}

/// Shows the presentation after a change to it, the selection, the slide
/// or the zoom; with `follow` the caret is scrolled into view.
pub(crate) fn show(ui: &AppWindow, follow: bool) {
    let bridge = ui.global::<DeckBridge>();
    let ratio = ui.window().scale_factor();
    let arabic = language() == Language::Arabic;
    struct Now {
        stage: Stage,
        scroll: Option<(f32, f32)>,
        looks: Looks,
        slide: Option<Image>,
        current: usize,
        notes: String,
        can: (bool, bool, bool),
        selected: bool,
        tool: String,
        hand: Option<&'static str>,
    }
    let Some(now) = with_state(|s| {
        let st = s.deck.as_mut()?;
        st.lay();
        let caret = st.deck.marks().caret.filter(|_| follow);
        let to = match caret.filter(|_| st.view.3 > 0.0) {
            Some((top, foot)) => {
                let (x, y) = st.stage.on_screen(top.0.min(foot.0), top.1.min(foot.1));
                let (w, h) = ((top.0 - foot.0).abs(), (top.1 - foot.1).abs());
                let at = (x, y, w * st.stage.scale, h * st.stage.scale);
                st.stage.reveal(at, st.view)
            }
            None => st.stage.within(st.view),
        };
        let scroll = (to != (st.view.0, st.view.1)).then_some(to);
        (st.view.0, st.view.1) = to;
        let looks = st.deck.full_looks();
        let current = st.deck.current();
        let slide = st.draw(ratio, arabic);
        Some(Now {
            stage: st.stage,
            scroll,
            slide,
            current,
            notes: st.deck.notes(current),
            can: (st.deck.can_undo(), st.deck.can_redo(), st.deck.changed()),
            selected: looks.picked > 0 && !looks.typing || !st.deck.selected_text().is_empty(),
            tool: st.tool.clone(),
            hand: st.deck.hand().map(Hand::id),
            looks,
        })
    }) else {
        return;
    };
    let (x, y, w, h) = now.stage.slide;
    bridge.set_slide_x(x);
    bridge.set_slide_y(y);
    bridge.set_slide_w(w);
    bridge.set_slide_h(h);
    bridge.set_content_w(now.stage.content.0);
    bridge.set_content_h(now.stage.content.1);
    if let Some((x, y)) = now.scroll {
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
    if let Some(slide) = now.slide {
        bridge.set_slide(slide);
    }
    bridge.set_current(now.current as i32);
    if bridge.get_notes() != now.notes.as_str() {
        bridge.set_notes(now.notes.into());
    }
    bridge.set_can_undo(now.can.0);
    bridge.set_can_redo(now.can.1);
    bridge.set_selected(now.selected);
    bridge.set_tool(now.tool.into());
    let hand = now.hand.map(crate::all_tools::label);
    bridge.set_hand(hand.unwrap_or_default().into());
    let looks = now.looks;
    bridge.set_typing(looks.typing);
    bridge.set_picked(looks.typing || looks.picked > 0);
    bridge.set_bold(looks.bold);
    bridge.set_italic(looks.italic);
    bridge.set_underline(looks.underline);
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
    bridge.set_font(looks.font.unwrap_or_default().into());
    bridge.set_size(looks.size.map(size_label).unwrap_or_default().into());
    ui.set_zoom_label(zoom::label(now.stage.zoom()).into());
    if now.can.2 {
        ui.set_md_unsaved(true);
    }
    over(ui);
    label(ui);
    thumbs_later(ui);
    crate::all_tools::refresh(ui);
    media::beat(ui);
}

/// Path commands of closed shapes with these corners.
fn boxes(all: &[[Spot; 4]], scale: f32) -> String {
    let mut out = String::new();
    for corners in all {
        for (i, (x, y)) in corners.iter().enumerate() {
            let to = if i == 0 { 'M' } else { 'L' };
            let _ = write!(out, "{to}{:.2} {:.2} ", x * scale, y * scale);
        }
        out.push_str("Z ");
    }
    out
}

/// Path commands of lines.
fn lines(all: &[(Spot, Spot)], scale: f32) -> String {
    let mut out = String::new();
    for (a, b) in all {
        let [ax, ay, bx, by] = [a.0, a.1, b.0, b.1].map(|v| v * scale);
        let _ = write!(out, "M{ax:.2} {ay:.2} L{bx:.2} {by:.2} ");
    }
    out
}

/// What a tool in the hand has drawn since the press.
fn traced(t: &Trace, scale: f32) -> WordTrace {
    let mut path = String::new();
    for line in &t.lines {
        for (i, (x, y)) in line.iter().enumerate() {
            let to = if i == 0 { 'M' } else { 'L' };
            let _ = write!(path, "{to}{:.2} {:.2} ", x * scale, y * scale);
        }
    }
    let [r, g, b] = t.color.unwrap_or_default();
    WordTrace {
        path: path.into(),
        ink: t.color.is_some(),
        color: slint::Color::from_argb_u8(if t.clear { 110 } else { 255 }, r, g, b),
        width: match t.color {
            Some(_) => (t.width * scale).max(1.0),
            None => t.width,
        },
    }
}

/// Shows what lies over the slide: frames, points, guides, marked text and
/// the caret.
fn over(ui: &AppWindow) {
    let Some((marks, stage)) =
        with_state(|s| s.deck.as_ref().map(|st| (st.deck.marks(), st.stage)))
    else {
        return;
    };
    let bridge = ui.global::<DeckBridge>();
    let scale = stage.scale;
    bridge.set_frames(boxes(&marks.frames, scale).into());
    bridge.set_drawing(boxes(marks.drawing.as_slice(), scale).into());
    bridge.set_guides(lines(&marks.guides, scale).into());
    bridge.set_marked(boxes(&marks.text, scale).into());
    bridge.set_rulers(lines(&marks.rulers, scale).into());
    let form = marks.points.unwrap_or_default();
    let arms: Vec<Spot> = form.arms.iter().map(|(_, end)| *end).collect();
    let trace = with_state(|s| s.deck.as_ref().and_then(|st| st.deck.trace()));
    bridge.set_trace(match trace {
        Some(t) => traced(&t, scale),
        // A pressed side of a shape, and the arms of a pressed point.
        None => WordTrace {
            path: lines(
                &[form.arms, form.side.into_iter().collect()].concat(),
                scale,
            )
            .into(),
            width: 2.0,
            ..WordTrace::default()
        },
    });
    let dot = |(x, y): Spot, kind: i32| DeckDot {
        x: x * scale,
        y: y * scale,
        kind,
    };
    let dots: Vec<DeckDot> = marks
        .handles
        .iter()
        .map(|p| dot(*p, 0))
        .chain(marks.turn.iter().map(|p| dot(*p, 1)))
        .chain(marks.forms.iter().map(|p| dot(*p, 2)))
        .chain(
            form.all
                .iter()
                .map(|(p, on)| dot(*p, if *on { 4 } else { 3 })),
        )
        .chain(arms.iter().map(|p| dot(*p, 2)))
        .collect();
    bridge.set_dots(ModelRc::new(VecModel::from(dots)));
    if let Some((top, foot)) = marks.caret {
        // The caret has a small picture of its own, so that its blinking
        // draws nothing else again.
        let corner = (top.0.min(foot.0), top.1.min(foot.1));
        let inside = |p: Spot| (p.0 - corner.0, p.1 - corner.1);
        bridge.set_caret(lines(&[(inside(top), inside(foot))], scale).into());
        let (x, y) = stage.on_screen(corner.0, corner.1);
        bridge.set_caret_x(x);
        bridge.set_caret_y(y);
        bridge.set_caret_w((foot.0 - top.0).abs() * scale);
        bridge.set_caret_h((foot.1 - top.1).abs() * scale);
        // The caret shows at once wherever it went, then blinks.
        bridge.set_blink(bridge.get_blink() + 1);
    } else {
        bridge.set_caret("".into());
        bridge.set_caret_h(1.0);
    }
}

/// "Slide 2 of 5" in the top bar.
fn label(ui: &AppWindow) {
    let Some((at, count, hidden)) = with_state(|s| {
        let d = &s.deck.as_ref()?.deck;
        Some((d.current() + 1, d.count(), d.hidden(d.current())))
    }) else {
        return;
    };
    let text = match (language(), hidden) {
        (Language::English, false) => format!("Slide {at} of {count}"),
        (Language::English, true) => format!("Slide {at} of {count} (hidden)"),
        (Language::Arabic, false) => format!("شريحة {at} من {count}"),
        (Language::Arabic, true) => format!("شريحة {at} من {count} (مخفية)"),
    };
    ui.set_page_label(crate::errors::told(text));
}

/// Sees to it that the list of slides follows, once typing pauses; new,
/// moved and deleted slides show at once.
fn thumbs_later(ui: &AppWindow) {
    let ratio = ui.window().scale_factor();
    let stale = with_state(|s| {
        let Some(st) = s.deck.as_mut() else {
            return false;
        };
        let now: Vec<Option<Seen>> = (0..st.deck.count()).map(|i| st.deck.seen(i)).collect();
        THUMBS.with(|(rows, _)| {
            // Slides keep their pictures when others come, go or move.
            if rows.row_count() != now.len() {
                let old: Vec<DeckThumb> = rows.iter().collect();
                let same = |n: &Option<Seen>, o: &Option<Seen>| match (n, o) {
                    (Some(n), Some(o)) => n.same_slide(o),
                    _ => false,
                };
                let from: Vec<Option<usize>> = now
                    .iter()
                    .map(|n| st.thumbs.iter().position(|o| same(n, o)))
                    .collect();
                rows.set_vec(
                    from.iter()
                        .map(|f| f.and_then(|f| old.get(f).cloned()).unwrap_or_default())
                        .collect::<Vec<_>>(),
                );
                st.thumbs = from
                    .iter()
                    .map(|f| f.and_then(|f| st.thumbs[f].clone()))
                    .collect();
            }
            for i in 0..now.len() {
                let Some(mut row) = rows.row_data(i) else {
                    continue;
                };
                let hidden = st.deck.hidden(i);
                if row.hidden != hidden {
                    row.hidden = hidden;
                    rows.set_row_data(i, row);
                }
            }
        });
        now != st.thumbs
    });
    THUMBS.with(|(_, timer)| {
        if stale {
            timer.start(TimerMode::SingleShot, CALM, move || draw_thumb(ratio));
        } else {
            timer.stop();
        }
    });
}

/// Draws one picture of the list that is out of date, then comes back for
/// the next, so that typing never waits for the list.
fn draw_thumb(ratio: f32) {
    let more = with_state(|s| {
        let st = s.deck.as_mut()?;
        let count = st.deck.count();
        // The slide in view first, then the ones after it.
        let at = (0..count)
            .map(|i| (st.deck.current() + i) % count)
            .find(|i| st.thumbs.get(*i).is_some_and(|t| *t != st.deck.seen(*i)))?;
        let scale = THUMB * ratio / st.deck.size().0.max(1.0);
        let row = DeckThumb {
            image: st
                .deck
                .draw(at, scale)
                .as_ref()
                .map(image)
                .unwrap_or_default(),
            title: st.deck.title(at).into(),
            hidden: st.deck.hidden(at),
        };
        st.thumbs[at] = st.deck.seen(at);
        Some((at, row))
    });
    if let Some((at, row)) = more {
        THUMBS.with(|(rows, timer)| {
            if at < rows.row_count() {
                rows.set_row_data(at, row);
            }
            timer.start(TimerMode::SingleShot, Duration::from_millis(1), move || {
                draw_thumb(ratio);
            });
        });
    }
}

/// Runs `f` on the presentation and shows the result.
fn with_deck<T>(ui: &AppWindow, follow: bool, f: impl FnOnce(&mut Deck) -> T) -> Option<T> {
    crate::recovery::guard(ui, || {
        let done = with_state(|s| s.deck.as_mut().map(|st| f(&mut st.deck)));
        show(ui, follow);
        done
    })
    .flatten()
}

/// Makes a change and shows it, or says why it could not be made.
fn change(ui: &AppWindow, f: impl FnOnce(&mut Deck) -> hc_office::Result<()>) {
    if let Some(Err(e)) = with_deck(ui, true, f) {
        say(
            ui,
            format!("That could not be done: {e}"),
            format!("تعذّر ذلك: {e}"),
        );
    }
}

// ----------------------------------------------------------------------
// Menus

/// Plain strong colours offered beside the theme's own.
const COLORS: [&str; 10] = [
    "C00000", "FF0000", "FFC000", "FFFF00", "92D050", "00B050", "00B0F0", "0070C0", "002060",
    "7030A0",
];

/// The theme colours offered, in the order `Deck::theme_colors` gives them.
const THEME: [&str; 10] = [
    "tx1", "bg1", "tx2", "bg2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
];

const SIZES: [f32; 17] = [
    10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 54.0, 60.0, 66.0, 80.0,
    96.0,
];

const WIDTHS: [f32; 6] = [0.5, 1.0, 1.5, 2.25, 3.0, 6.0];

const ARRANGE: &[(&str, &str, &str)] = &[
    ("front", "Bring to front", "إحضار إلى المقدمة"),
    ("forward", "Bring forward", "إحضار إلى الأمام"),
    ("backward", "Send backward", "إرسال إلى الخلف"),
    ("back", "Send to back", "إرسال إلى الخلفية"),
    ("group", "Group", "تجميع"),
    ("ungroup", "Ungroup", "فك التجميع"),
    (
        "line-up:left",
        "Line up left sides",
        "محاذاة الجوانب اليسرى",
    ),
    ("line-up:center", "Line up centers", "محاذاة المراكز"),
    (
        "line-up:right",
        "Line up right sides",
        "محاذاة الجوانب اليمنى",
    ),
    ("line-up:top", "Line up tops", "محاذاة الأعلى"),
    ("line-up:middle", "Line up middles", "محاذاة المنتصف"),
    ("line-up:bottom", "Line up bottoms", "محاذاة الأسفل"),
    ("spread:across", "Spread evenly across", "توزيع أفقي متساوٍ"),
    ("spread:down", "Spread evenly down", "توزيع عمودي متساوٍ"),
    ("turn-left", "Turn left", "تدوير إلى اليسار"),
    ("turn-right", "Turn right", "تدوير إلى اليمين"),
    ("flip-across", "Flip across", "قلب أفقي"),
    ("flip-down", "Flip down", "قلب عمودي"),
    ("duplicate", "Duplicate", "تكرار"),
    ("delete", "Delete", "حذف"),
];

const PARAGRAPH: &[(&str, &str, &str)] = &[
    ("justify", "Align both sides", "محاذاة الجانبين"),
    ("rtl", "Right to left", "من اليمين إلى اليسار"),
    ("ltr", "Left to right", "من اليسار إلى اليمين"),
    ("indent", "More indent", "زيادة المسافة البادئة"),
    ("outdent", "Less indent", "تقليل المسافة البادئة"),
    ("top", "Text at the top", "النص في الأعلى"),
    ("middle", "Text in the middle", "النص في الوسط"),
    ("bottom", "Text at the bottom", "النص في الأسفل"),
    ("strike", "Strikethrough", "يتوسطه خط"),
    ("superscript", "Superscript", "مرتفع"),
    ("subscript", "Subscript", "منخفض"),
    ("clear-format", "Clear formatting", "مسح التنسيق"),
];

const TABLE: &[(&str, &str, &str)] = &[
    ("row-above", "Row above", "صف في الأعلى"),
    ("row-below", "Row below", "صف في الأسفل"),
    ("column-left", "Column to the left", "عمود إلى اليسار"),
    ("column-right", "Column to the right", "عمود إلى اليمين"),
    ("delete-row", "Delete row", "حذف الصف"),
    ("delete-column", "Delete column", "حذف العمود"),
];

/// Right clicks: with something picked, and on the bare slide.
const HERE: &[(&str, &str, &str)] = &[
    ("cut", "Cut", "قص"),
    ("copy", "Copy", "نسخ"),
    ("paste", "Paste", "لصق"),
    ("duplicate", "Duplicate", "تكرار"),
    ("delete", "Delete", "حذف"),
    ("front", "Bring to front", "إحضار إلى المقدمة"),
    ("back", "Send to back", "إرسال إلى الخلفية"),
];
const NOWHERE: &[(&str, &str, &str)] = &[
    ("paste", "Paste", "لصق"),
    ("select-all", "Select all", "تحديد الكل"),
    ("add", "New slide", "شريحة جديدة"),
    (
        "reset",
        "Put boxes back in place",
        "إعادة المربعات إلى أماكنها",
    ),
];

const SLIDE: &[(&str, &str, &str)] = &[
    ("add", "New slide", "شريحة جديدة"),
    ("copy-slide", "Duplicate slide", "تكرار الشريحة"),
    ("up", "Move earlier", "نقل إلى موضع سابق"),
    ("down", "Move later", "نقل إلى موضع لاحق"),
    (
        "reset",
        "Put boxes back in place",
        "إعادة المربعات إلى أماكنها",
    ),
    ("delete-slide", "Delete slide", "حذف الشريحة"),
];

/// Arabic names of the shapes, in the order of [`SHAPES`].
const SHAPES_ARABIC: [&str; SHAPES.len()] = [
    "مستطيل",
    "مستطيل بزوايا دائرية",
    "شكل بيضاوي",
    "مثلث",
    "معيّن",
    "سداسي",
    "خط",
    "سهم",
    "سهم إلى اليمين",
    "سهم إلى اليسار",
    "سهم إلى الأعلى",
    "سهم إلى الأسفل",
    "نجمة",
    "قلب",
    "فقاعة كلام",
    "علامة زائد",
];

/// The name a layout goes by in the menu.
fn layout_label(name: &str, lang: Language) -> String {
    let arabic = match name {
        "Title Slide" => "شريحة عنوان",
        "Title and Content" => "عنوان ومحتوى",
        "Section Header" => "عنوان قسم",
        "Two Content" => "محتويان",
        "Comparison" => "مقارنة",
        "Title Only" => "عنوان فقط",
        "Blank" => "فارغة",
        "Content with Caption" => "محتوى مع تسمية",
        "Picture with Caption" => "صورة مع تسمية",
        "Title and Vertical Text" => "عنوان ونص عمودي",
        "Vertical Title and Text" => "عنوان عمودي ونص",
        other => other,
    };
    match lang {
        Language::English => format!("Layout: {name}"),
        Language::Arabic => format!("التخطيط: {arabic}"),
    }
}

/// What a menu offers: its items, and names under a grid of colours.
fn menu_items(kind: &str) -> (Vec<WordItem>, Vec<WordItem>) {
    let lang = language();
    let item = |id: String, label: String, on: bool| WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    };
    let named = |all: &[(&str, &str, &str)]| -> Vec<WordItem> {
        all.iter()
            .map(|(id, english, arabic)| {
                let label = match lang {
                    Language::English => english,
                    Language::Arabic => arabic,
                };
                item(id.to_string(), label.to_string(), false)
            })
            .collect()
    };
    let ask = |f: &dyn Fn(&mut Deck) -> Vec<String>| {
        with_state(|s| s.deck.as_mut().map(|st| f(&mut st.deck))).unwrap_or_default()
    };
    let looks = with_state(|s| s.deck.as_mut().map(|st| st.deck.full_looks())).unwrap_or_default();
    let colors = |what: &str| -> Vec<WordItem> {
        let rgb = |hex: &str| swatch(u32::from_str_radix(hex, 16).unwrap_or(0));
        ask(&|d| d.theme_colors())
            .iter()
            .zip(THEME)
            .map(|(hex, name)| WordItem {
                color: rgb(hex),
                ..item(format!("{what}:{name}"), name.to_string(), false)
            })
            .chain(COLORS.iter().map(|hex| WordItem {
                color: rgb(hex),
                ..item(
                    format!("{what}:{hex}"),
                    crate::colours::name(hex, lang),
                    false,
                )
            }))
            .collect()
    };
    let none = |what: &str, english: &str, arabic: &str| {
        let label = match lang {
            Language::English => english,
            Language::Arabic => arabic,
        };
        vec![item(format!("{what}:none"), label.to_string(), false)]
    };
    let mut more = Vec::new();
    let items = match kind {
        "slide" => {
            let (hidden, now) = with_state(|s| {
                let d = &s.deck.as_ref()?.deck;
                Some((d.hidden(d.current()), d.layout()))
            })
            .unwrap_or_default();
            let mut all = named(SLIDE);
            let hide = match (lang, hidden) {
                (Language::English, false) => ("hide", "Leave out of the show"),
                (Language::English, true) => ("unhide", "Show in the show again"),
                (Language::Arabic, false) => ("hide", "إخفاء من العرض"),
                (Language::Arabic, true) => ("unhide", "إظهار في العرض"),
            };
            all.insert(2, item(hide.0.into(), hide.1.into(), false));
            all.extend(ask(&|d| d.layouts()).into_iter().map(|name| {
                let on = name == now;
                item(format!("layout:{name}"), layout_label(&name, lang), on)
            }));
            all
        }
        "shape" => SHAPES
            .iter()
            .zip(SHAPES_ARABIC)
            .map(|((id, english), arabic)| {
                let label = match lang {
                    Language::English => english,
                    Language::Arabic => arabic,
                };
                item(format!("draw:{id}"), label.to_string(), false)
            })
            .collect(),
        "font" => hc_office::deck::font_names()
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
        "theme" => ask(&|d| d.themes())
            .into_iter()
            .map(|name| item(format!("theme:{name}"), name, false))
            .collect(),
        "paragraph" => {
            let mut all = named(PARAGRAPH);
            for one in &mut all {
                one.on = match one.id.as_str() {
                    "justify" => looks.align == Align::Justify,
                    "rtl" => looks.rtl,
                    "ltr" => !looks.rtl,
                    "strike" => looks.strike,
                    _ => false,
                };
            }
            all.extend(SPACINGS.iter().map(|n| {
                let label = match lang {
                    Language::English => format!("Line spacing {n}"),
                    Language::Arabic => format!("تباعد الأسطر {n}"),
                };
                item(format!("spacing:{n}"), label, false)
            }));
            all
        }
        "arrange" => named(ARRANGE),
        "table" if looks.table => named(TABLE),
        "here" if looks.typing || looks.picked > 0 => named(HERE),
        "here" => named(NOWHERE),
        "color" => colors("color"),
        "fill" => {
            more = none("fill", "No fill", "بلا تعبئة");
            colors("fill")
        }
        "background" => {
            more = none("background", "As in the theme", "كما في السمة");
            colors("background")
        }
        "line" => {
            more = none("line", "No outline", "بلا مخطط");
            more.extend(WIDTHS.iter().map(|n| {
                let label = match lang {
                    Language::English => format!("{n} pt thick"),
                    Language::Arabic => format!("السماكة {n} نقطة"),
                };
                item(format!("line-width:{n}"), label, false)
            }));
            colors("line")
        }
        _ => Vec::new(),
    };
    (items, more)
}

// ----------------------------------------------------------------------
// Buttons and keys

/// The next drag draws a shape or a text box; the same again stops it.
fn draw_next(ui: &AppWindow, name: &str) {
    with_state(|s| {
        if let Some(st) = s.deck.as_mut() {
            st.tool = if st.tool == name {
                String::new()
            } else {
                name.to_string()
            };
            let next = Some(st.tool.as_str()).filter(|t| !t.is_empty());
            st.deck.draw_next(next);
        }
    });
    show(ui, false);
}

/// A toolbar button, menu item or shortcut.
fn act(ui: &AppWindow, id: &str) {
    let bridge = ui.global::<DeckBridge>();
    match id {
        "undo" => {
            with_deck(ui, true, Deck::undo);
        }
        "redo" => {
            with_deck(ui, true, Deck::redo);
        }
        "copy" => copy(ui, false),
        "cut" => copy(ui, true),
        "paste" => paste(ui),
        "text-box" => draw_next(ui, id),
        "draw" => {
            crate::all_tools::open_at(ui, "draw.pen");
            return;
        }
        "picture" => pick_picture(ui),
        "screenshot" => {
            crate::capture::start(ui);
            return;
        }
        "up" | "down" => change(ui, |d| {
            let at = d.current();
            let to = if id == "up" {
                at.saturating_sub(1)
            } else {
                (at + 1).min(d.count() - 1)
            };
            d.move_slide(at, to)
        }),
        // To the presentation "show" is this; here it is the slide show.
        "unhide" => change(ui, |d| d.act("show")),
        "notes" => {
            bridge.set_notes_open(!bridge.get_notes_open());
        }
        "focus" => {}
        "show" => {
            start_show(ui, How::Plain, false);
            return;
        }
        "find" | "link-bar" => {
            let bar = if id == "find" { "find" } else { "link" };
            // Finding starts with the selected word.
            let picked = with_state(|s| {
                s.deck
                    .as_ref()
                    .map(|st| st.deck.selected_text())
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
        "close-bar" => bridge.set_bar("".into()),
        "print" => {
            print(ui);
            return;
        }
        _ => match id.strip_prefix("draw:") {
            Some(shape) => draw_next(ui, shape),
            None => change(ui, |d| d.act(id)),
        },
    }
    focus(ui);
}

/// Puts a screenshot on the slide in view.
pub fn add_screenshot(ui: &AppWindow, data: &[u8]) {
    change(ui, |d| d.add_picture(data, "Screenshot").map(|_| ()));
}

fn pick_picture(ui: &AppWindow) {
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "svg"])
        .pick_file(move |file| {
            let Some(ui) = w.upgrade() else { return };
            let name = file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            match std::fs::read(&file) {
                Ok(data) => change(&ui, |d| d.add_picture(&data, &name).map(|_| ())),
                Err(e) => say(
                    &ui,
                    format!("Could not read the picture: {e}"),
                    format!("تعذّرت قراءة الصورة: {e}"),
                ),
            }
            focus(&ui);
        });
}

fn copy(ui: &AppWindow, cut: bool) {
    let copied = with_state(|s| s.deck.as_mut().and_then(|st| st.deck.copy(cut)));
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

fn paste(ui: &AppWindow) {
    let from = Copied {
        text: crate::clip::text().unwrap_or_default(),
        html: crate::clip::html().unwrap_or_default(),
    };
    if from.text.is_empty()
        && let Some(picture) = crate::clip::picture()
    {
        change(ui, |d| d.add_picture(&picture, "Picture").map(|_| ()));
        return;
    }
    if let Some(Err(_)) = with_deck(ui, true, |d| d.paste(&from)) {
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
        ("x", _) => "cut",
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
        ("m", _) => "add",
        ("d", _) => "duplicate",
        ("g", false) => "group",
        ("g", true) => "ungroup",
        ("f" | "h", _) => "find",
        ("k", _) => "link-bar",
        ("p", _) => "print",
        (">" | ".", _) => "larger",
        ("<" | ",", _) => "smaller",
        ("]", false) => "forward",
        ("]", true) => "front",
        ("[", false) => "backward",
        ("[", true) => "back",
        (" ", _) => "clear-format",
        _ => return None,
    })
}

/// The engine's name of a key that does not write.
pub(crate) fn key_name(text: &str) -> Option<&'static str> {
    use slint::platform::Key;
    [
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Delete"),
        (Key::Return, "Enter"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Tab"),
        (Key::Escape, "Escape"),
        (Key::Back, "Escape"),
    ]
    .into_iter()
    .find(|(k, _)| text == slint::SharedString::from(*k).as_str())
    .map(|(_, name)| name)
}

/// The slide a key goes to when nothing on the slide is picked.
fn turn(key: &str, at: usize, count: usize) -> Option<usize> {
    let last = count.saturating_sub(1);
    match key {
        "ArrowUp" | "PageUp" => Some(at.saturating_sub(1)),
        "ArrowDown" | "PageDown" => Some((at + 1).min(last)),
        "Home" => Some(0),
        "End" => Some(last),
        _ => None,
    }
}

/// A key pressed over the slide. False when it is not for the slide
/// (letters come through `typed`).
fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    use slint::platform::Key;
    if text == slint::SharedString::from(Key::F5).as_str() {
        // As in PowerPoint: from the first slide, from this one with Shift,
        // and on the presenter's screen with Alt.
        let how = if alt { How::Presenter } else { How::Plain };
        start_show(ui, how, !shift && !alt);
        return true;
    }
    if let Some(name) = key_name(text) {
        let Some((busy, at, count)) = with_state(|s| {
            let st = s.deck.as_ref()?;
            let looks = st.deck.looks();
            let busy = looks.typing || looks.picked > 0 || st.deck.drawing();
            Some((busy, st.deck.current(), st.deck.count()))
        }) else {
            return false;
        };
        if name == "Escape" {
            let bridge = ui.global::<DeckBridge>();
            if bridge.get_bar() != "" {
                act(ui, "close-bar");
                return true;
            }
            if !busy {
                return false;
            }
            with_state(|s| {
                if let Some(st) = s.deck.as_mut() {
                    st.tool.clear();
                }
            });
        }
        if !busy && let Some(to) = turn(name, at, count) {
            go(ui, to);
            return true;
        }
        let shift = shift || text == slint::SharedString::from(Key::Backtab).as_str();
        let held = Held { shift, ctrl, alt };
        with_deck(ui, true, |d| d.key(name, held));
        return true;
    }
    if !ctrl {
        return false;
    }
    if latin(text) == "s" {
        crate::tabs::save_in_view(ui);
        return true;
    }
    let Some(id) = shortcut(text, shift) else {
        return false;
    };
    act(ui, id);
    true
}

fn go(ui: &AppWindow, to: usize) {
    with_state(|s| {
        if let Some(st) = s.deck.as_mut()
            && to != st.deck.current()
        {
            st.deck.go_to(to);
            // A new slide is seen from its top.
            st.view.1 = 0.0;
        }
    });
    show(ui, false);
}

// ----------------------------------------------------------------------
// The pointer

/// The pointer's shape for what a press would do.
fn pointer_shape(grip: Grip) -> i32 {
    match grip {
        Grip::Nothing => 0,
        Grip::Move => 1,
        Grip::Text => 2,
        Grip::Draw => 3,
        Grip::Turn | Grip::Form => 4,
        // Corners and sides, clockwise from the top left corner.
        Grip::Size(1 | 5) => 5,
        Grip::Size(3 | 7) => 6,
        Grip::Size(0 | 4) => 7,
        Grip::Size(_) => 8,
    }
}

/// A press at a place in the content. False when a finger finds nothing
/// that is ready to be dragged; it scrolls, or picks when it is lifted.
fn press(ui: &AppWindow, x: f32, y: f32, held: Held, finger: bool) -> bool {
    let taken = with_state(|s| {
        let st = s.deck.as_mut()?;
        let at = st.stage.on_slide(x, y);
        let near = st.reach(finger);
        if finger {
            let looks = st.deck.looks();
            let ready = match st.deck.grip(at, near) {
                Grip::Nothing => false,
                Grip::Move | Grip::Text => looks.typing || looks.picked > 0,
                Grip::Size(_) | Grip::Turn | Grip::Form | Grip::Draw => true,
            };
            if !ready {
                return Some(false);
            }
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
        let what = match count {
            2 => Press::Double,
            3 => Press::Triple,
            _ => Press::Down,
        };
        st.deck.pointer(what, at, near, held);
        Some(true)
    });
    if taken == Some(true) {
        show(ui, false);
    }
    focus(ui);
    taken.unwrap_or(false)
}

/// The pointer goes to a place while down, or is lifted there.
fn drag(ui: &AppWindow, what: Press, x: f32, y: f32) {
    let still = with_state(|s| {
        let Some(st) = s.deck.as_mut() else {
            return false;
        };
        let at = st.stage.on_slide(x, y);
        let near = st.reach(false);
        st.deck.pointer(what, at, near, Held::default());
        if what == Press::Up && !st.deck.drawing() {
            st.tool.clear();
        }
        if what == Press::Drag && st.view.2 > 0.0 {
            // The view goes along when it shows only part of the slide.
            let to = st.stage.reveal((x, y, 1.0, 1.0), st.view);
            (st.view.0, st.view.1) = to;
        }
        st.press
            .is_some_and(|(_, px, py, _)| (px - x).abs() < NEAR && (py - y).abs() < NEAR)
    });
    show(ui, false);
    // In text that is being written a finger's tap arrives as a press, for
    // it could also begin to select.
    if what == Press::Up && still && writes(&ui.global::<DeckBridge>()) {
        crate::window::raise_keyboard();
    }
    let place = with_state(|s| s.deck.as_ref().map(|st| (st.view.0, st.view.1)));
    if let Some((x, y)) = place {
        let bridge = ui.global::<DeckBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
}

/// A finger's tap: picks what is there, or puts the caret in its text.
fn tap(ui: &AppWindow, x: f32, y: f32) {
    with_state(|s| {
        let Some(st) = s.deck.as_mut() else { return };
        let at = st.stage.on_slide(x, y);
        let near = st.reach(true);
        st.press = Some((Instant::now(), x, y, 1));
        st.deck.pointer(Press::Down, at, near, Held::default());
        st.deck.pointer(Press::Up, at, near, Held::default());
    });
    show(ui, false);
    focus(ui);
    if writes(&ui.global::<DeckBridge>()) {
        crate::window::raise_keyboard();
    }
}

/// Whether what is typed goes to a text on the slide: the caret is in one,
/// and no pen or other tool is in the hand.
fn writes(bridge: &DeckBridge) -> bool {
    bridge.get_typing() && bridge.get_hand().is_empty() && bridge.get_tool().is_empty()
}

/// Changes the zoom, keeping the middle of the view in place.
pub fn set_zoom(ui: &AppWindow, step: impl Fn(f32) -> f32) {
    with_state(|s| {
        let Some(st) = s.deck.as_mut() else { return };
        let (x, y, w, h) = st.view;
        let middle = st.stage.on_slide(x + w / 2.0, y + h / 2.0);
        st.zoom = Some(zoom::clamp(step(st.stage.zoom())));
        st.lay();
        let (x, y) = st.stage.on_screen(middle.0, middle.1);
        (st.view.0, st.view.1) = st.stage.within((x - w / 2.0, y - h / 2.0, w, h));
    });
    place_view(ui);
}

/// The whole slide in view.
pub fn fit(ui: &AppWindow) {
    with_state(|s| {
        if let Some(st) = s.deck.as_mut() {
            st.zoom = None;
        }
    });
    place_view(ui);
}

/// Shows the slide after the view was moved from here.
fn place_view(ui: &AppWindow) {
    show(ui, false);
    if let Some((x, y)) = with_state(|s| s.deck.as_ref().map(|st| (st.view.0, st.view.1))) {
        let bridge = ui.global::<DeckBridge>();
        bridge.set_scroll_x(-x);
        bridge.set_scroll_y(-y);
    }
}

// ----------------------------------------------------------------------
// Find, save, export, print

/// Finds the next (or previous) place and says which of how many it is.
fn find(ui: &AppWindow, back: bool) {
    let bridge = ui.global::<DeckBridge>();
    let text = bridge.get_find_text().to_string();
    let found = with_deck(ui, true, |d| d.find(&text, back)).flatten();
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
    let bridge = ui.global::<DeckBridge>();
    let text = bridge.get_find_text().to_string();
    let with = bridge.get_replace_text().to_string();
    if text.is_empty() {
        return;
    }
    if !all {
        with_deck(ui, true, |d| d.replace(&text, &with).ok());
        return;
    }
    let done = with_deck(ui, true, |d| d.replace_all(&text, &with).unwrap_or(0)).unwrap_or(0);
    let status = match language() {
        Language::English => format!("{done} replaced"),
        Language::Arabic => format!("استُبدل {done}"),
    };
    bridge.set_find_status(status.into());
}

/// Saves the presentation ([`crate::tabs::save_office`]). False when not
/// saved.
pub fn save(ui: &AppWindow) -> bool {
    let Some(file) = with_state(|s| s.deck.as_ref().and(s.file.clone())) else {
        return false;
    };
    let make = |_: &str| {
        with_state(|s| s.deck.as_ref().map(|st| st.deck.to_pptx()))
            .unwrap_or_else(|| Ok(Vec::new()))
            .map_err(|e| e.0)
    };
    let done = || {
        with_state(|s| {
            if let Some(st) = s.deck.as_mut() {
                st.deck.mark_saved();
            }
        });
    };
    crate::tabs::save_office(ui, &file, make, done).is_some()
}

/// Writes the slides as a PDF where the person picks.
pub fn export(ui: &AppWindow) {
    let Some(path) = with_state(|s| s.file.clone()) else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "slides".into());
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
    let pdf = with_state(|s| s.deck.as_ref().map(|st| st.deck.to_pdf()))
        .ok_or("no file is open")?
        .map_err(|e| e.0)?;
    hc_core::files::write(out, pdf).map_err(|e| e.to_string())
}

/// Prints the slides, through a PDF in the temporary folder.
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

// ----------------------------------------------------------------------
// Slide show

pub use present::{How, begins};

/// Begins the show at the slide in view, or with its first slide.
pub fn start_show(ui: &AppWindow, how: How, first: bool) {
    let record = how == How::Record;
    let microphone = if record { present::listen(ui) } else { None };
    if record && microphone.is_none() {
        return;
    }
    let begun = with_state(|s| {
        let st = s.deck.as_mut()?;
        let current = if first { 0 } else { st.deck.current() };
        let list = st.deck.show_order();
        let at = list.iter().find(|i| **i >= current).or(list.first())?;
        st.show_at = *at;
        st.deck.will_record(record);
        st.deck.show_start(*at).then_some(())
    });
    if begun.is_none() {
        return;
    }
    media::clear(ui);
    ui.window().set_fullscreen(true);
    present::begin(ui, how, microphone);
    ui.global::<DeckBridge>().set_showing(true);
    media::beat(ui);
}

/// The window changed its size: the slide on screen is drawn to fit it.
pub fn show_again(ui: &AppWindow) {
    if ui.global::<DeckBridge>().get_showing() {
        media::draw_show(ui, false);
    }
}

fn end_show(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    if !bridge.get_showing() {
        return;
    }
    let left = with_state(|s| {
        let st = s.deck.as_mut()?;
        st.deck.show_end();
        Some((st.show_at, st.deck.show_left()))
    });
    media::clear(ui);
    bridge.set_showing(false);
    ui.window().set_fullscreen(false);
    let (at, left) = left.unzip();
    if let Some(at) = at {
        go(ui, at);
    }
    show(ui, false);
    focus(ui);
    present::end(ui, left.unwrap_or_default());
}

fn show_go(ui: &AppWindow, to: Go) {
    let went = with_state(|s| s.deck.as_mut().map(|st| st.deck.show_go(to)));
    went_on(ui, went);
}

/// A click in the show, at a place told as parts of the slide.
fn show_click(ui: &AppWindow, x: f32, y: f32) {
    let went = with_state(|s| {
        let d = &mut s.deck.as_mut()?.deck;
        let (w, h) = d.size();
        Some(d.show_click((x * w, y * h)))
    });
    went_on(ui, went);
}

fn went_on(ui: &AppWindow, went: Option<Went>) {
    match went {
        Some(Went::On) => media::beat(ui),
        Some(Went::Open(url)) => {
            // The browser comes in front; the show waits behind it.
            let agreed = with_state(|s| s.deck.as_ref().is_some_and(|d| d.agreed.contains(&url)));
            crate::links::open(ui, &url, agreed, |url| {
                with_state(|s| s.deck.as_mut().map(|d| d.agreed.insert(url)));
            });
        }
        Some(Went::Over) | None => end_show(ui),
    }
}

/// Connects the presentation callbacks.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    bridge.set_drag_scrolls(cfg!(target_os = "android"));

    let w = ui.as_weak();
    bridge.on_scrolled(move |x, y, width, height| {
        let resized = with_state(|s| {
            let st = s.deck.as_mut()?;
            let resized = (st.view.2, st.view.3) != (width, height);
            st.view = (x, y, width, height);
            Some(resized)
        });
        if resized == Some(true) {
            show(&w.unwrap(), false);
        }
    });
    let w = ui.as_weak();
    bridge.on_pressed(move |x, y, shift, ctrl, finger| {
        let held = Held {
            shift,
            ctrl,
            alt: false,
        };
        press(&w.unwrap(), x, y, held, finger)
    });
    let w = ui.as_weak();
    bridge.on_tapped(move |x, y| tap(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_dragged(move |x, y| drag(&w.unwrap(), Press::Drag, x, y));
    let w = ui.as_weak();
    bridge.on_released(move |x, y| drag(&w.unwrap(), Press::Up, x, y));
    let w = ui.as_weak();
    bridge.on_pressed_other(move |x, y| drag(&w.unwrap(), Press::Other, x, y));
    let w = ui.as_weak();
    bridge.on_put_down(move || {
        let ui = w.unwrap();
        with_deck(&ui, false, Deck::put_down);
        crate::all_tools::hush(&ui);
        focus(&ui);
    });
    let w = ui.as_weak();
    bridge.on_hovered(move |x, y| {
        let shape = with_state(|s| {
            let st = s.deck.as_mut()?;
            let (at, near) = (st.stage.on_slide(x, y), st.reach(false));
            let drawn = st.deck.trace().is_some();
            st.deck.hover(at, near);
            Some((pointer_shape(st.deck.grip(at, near)), drawn))
        });
        let ui = w.unwrap();
        // A shape drawn point by point follows the pointer.
        if shape.is_some_and(|(_, drawn)| drawn) {
            over(&ui);
        }
        let shape = shape.map(|(shape, _)| shape);
        ui.global::<DeckBridge>().set_pointer(shape.unwrap_or(0));
    });
    let w = ui.as_weak();
    bridge.on_typed(move |text| {
        let ui = w.unwrap();
        // The field keeps an unseen mark in front, so that a soft
        // keyboard's Backspace has something to take.
        if text.is_empty() {
            with_deck(&ui, true, |d| d.key("Backspace", Held::default()));
            return;
        }
        let text: String = text.chars().filter(|c| *c != '\u{200b}').collect();
        if !text.is_empty() {
            with_deck(&ui, true, |d| d.type_text(&text));
        }
    });
    let w = ui.as_weak();
    bridge.on_key(move |text, ctrl, shift, alt| key(&w.unwrap(), text.as_str(), ctrl, shift, alt));
    let w = ui.as_weak();
    bridge.on_action(move |id| act(&w.unwrap(), id.as_str()));
    let w = ui.as_weak();
    bridge.on_menu(move |kind| {
        let ui = w.unwrap();
        let (items, more) = menu_items(kind.as_str());
        let bridge = ui.global::<DeckBridge>();
        bridge.set_items(ModelRc::new(VecModel::from(items)));
        bridge.set_more(ModelRc::new(VecModel::from(more)));
    });
    let w = ui.as_weak();
    bridge.on_go(move |to| {
        let ui = w.unwrap();
        let last = with_state(|s| s.deck.as_ref().map_or(1, |st| st.deck.count())) - 1;
        go(&ui, usize::try_from(to).unwrap_or(0).min(last));
        focus(&ui);
    });
    let w = ui.as_weak();
    bridge.on_move_slide(move |from, to| {
        if let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to))
            && from != to
        {
            change(&w.unwrap(), |d| d.move_slide(from, to));
        }
    });
    let w = ui.as_weak();
    bridge.on_noted(move |text| change(&w.unwrap(), |d| d.set_notes(d.current(), &text)));
    let w = ui.as_weak();
    bridge.on_find(move |back| find(&w.unwrap(), back));
    let w = ui.as_weak();
    bridge.on_replace(move |all| replace(&w.unwrap(), all));
    let w = ui.as_weak();
    bridge.on_link(move |url| {
        let ui = w.unwrap();
        ui.global::<DeckBridge>().set_bar("".into());
        let url = url.trim();
        if !url.is_empty() {
            // An address typed without its kind is a web page.
            let full = if url.contains(':') {
                url.to_string()
            } else {
                format!("https://{url}")
            };
            change(&ui, |d| d.act(&format!("link:{full}")));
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
    present::wire(ui);
    media::wire(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_opens_the_keyboard_only_to_write() {
        crate::fits::prepare();
        let ui = AppWindow::new().unwrap();
        let bridge = ui.global::<DeckBridge>();
        assert!(!writes(&bridge), "a picked shape");
        bridge.set_typing(true);
        assert!(writes(&bridge));
        bridge.set_hand("Pen".into());
        assert!(!writes(&bridge));
        bridge.set_hand("".into());
        bridge.set_tool("rect".into());
        assert!(!writes(&bridge));
    }

    #[test]
    fn presentations_are_known_by_their_ending() {
        assert!(is_slides(Path::new("/a/Talk.PPTX")));
        assert!(is_slides(Path::new("/a/talk.ppt")));
        assert!(!is_slides(Path::new("/a/notes.md")));
    }

    /// Everything in the menus is something the presentation can do.
    #[test]
    fn menus_offer_only_what_works() {
        let mut d = Deck::blank(false).unwrap();
        let ids: Vec<String> = COLORS
            .iter()
            .chain(&THEME)
            .flat_map(|c| ["color", "fill", "line", "background"].map(|k| format!("{k}:{c}")))
            .chain(["fill:none", "line:none", "background:none"].map(String::from))
            .chain(SIZES.iter().map(|n| format!("size:{n}")))
            .chain(SPACINGS.iter().map(|n| format!("spacing:{n}")))
            .chain(WIDTHS.iter().map(|n| format!("line-width:{n}")))
            .chain(PARAGRAPH.iter().map(|(id, ..)| id.to_string()))
            .collect();
        for id in ids {
            d.act("shape:rect").unwrap();
            d.type_text("text");
            assert!(d.act(&id).is_ok(), "{id}");
        }
        let known = |id: &str| {
            hc_office::deck::ACTIONS
                .iter()
                .any(|a| *a == id || a.ends_with(':') && id.starts_with(a))
        };
        for (id, ..) in ARRANGE
            .iter()
            .chain(TABLE)
            .chain(SLIDE)
            .chain(HERE)
            .chain(NOWHERE)
        {
            let here = ["cut", "copy", "paste", "up", "down"].contains(id);
            assert!(here || known(id), "{id}");
        }
    }

    #[test]
    fn shortcuts_work_on_an_arabic_keyboard() {
        assert_eq!(shortcut("b", false), Some("bold"));
        assert_eq!(shortcut("لا", false), Some("bold"));
        assert_eq!(shortcut("G", true), Some("ungroup"));
        // The window's own shortcuts are left to it.
        for key in ["w", "t", "o"] {
            assert_eq!(shortcut(key, false), None);
        }
    }

    #[test]
    fn keys_go_through_the_slides() {
        assert_eq!(turn("ArrowDown", 0, 3), Some(1));
        assert_eq!(turn("PageDown", 2, 3), Some(2));
        assert_eq!(turn("End", 0, 3), Some(2));
        assert_eq!(turn("Tab", 0, 3), None);
    }

    #[test]
    fn frames_become_paths() {
        let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        assert_eq!(
            boxes(&[square], 2.0),
            "M0.00 0.00 L2.00 0.00 L2.00 2.00 L0.00 2.00 Z "
        );
        assert_eq!(
            lines(&[((1.0, 2.0), (3.0, 4.0))], 1.0),
            "M1.00 2.00 L3.00 4.00 "
        );
        assert_eq!(boxes(&[], 1.0), "");
    }

    #[test]
    fn prompts_are_said_in_arabic() {
        assert_eq!(prompt("Click to add title"), "انقر لإضافة عنوان");
        assert_eq!(prompt("Own words"), "Own words");
        assert_eq!(layout_label("Blank", Language::Arabic), "التخطيط: فارغة");
    }
}
