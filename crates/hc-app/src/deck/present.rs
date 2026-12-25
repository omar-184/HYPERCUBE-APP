//! The slide show as its presenter works with it: what each key and button
//! does, the pen and the laser, the presenter's screen with the notes and
//! the time, and the audience's own window when there is a second screen.
//!
//! `ui/show.slint` draws all of it. [`follow`] brings it up to date after
//! every step of the show.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use hc_office::deck::{
    Go, Left, PRESENTER, RECORD, REHEARSE, Screen, Spot, Standing, Stroke, Voice,
};
use hc_ui::Language;
use slint::{Color, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use super::{change, with_state};
use crate::keys::latin;
use crate::sound::Microphone;
#[cfg(not(target_os = "android"))]
use crate::ui::AudienceWindow;
use crate::ui::{AppWindow, ShowBridge, ShowInk};
use crate::{ask, language};

/// How thick the pens draw on a slide of the usual width, in points, and
/// how far around it the eraser reaches.
const PEN: f32 = 3.0;
const MARKER: f32 = 18.0;
const RUBBER: f32 = 10.0;
const USUAL: f32 = 960.0;

const NOTES: [f32; 7] = [14.0, 16.0, 20.0, 24.0, 30.0, 38.0, 48.0];

/// How a show begins.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The slides; the presenter's screen too when there is a screen for it.
    Plain,
    Presenter,
    Rehearse,
    /// As a rehearsal, with the voice of the person who presents.
    Record,
}

impl How {
    /// One is alone with the slides, which wait.
    fn alone(self) -> bool {
        matches!(self, How::Rehearse | How::Record)
    }
}

/// The show that is on.
struct Now {
    began: Instant,
    /// The time shown when the clock was stopped last, and since when it
    /// runs again.
    held: Duration,
    paused: bool,
    rehearsing: bool,
    /// While the show is recorded: the microphone, and what it heard on
    /// each slide that was left.
    microphone: Option<Microphone>,
    heard: Vec<(usize, Voice)>,
    /// The colour of the pen and of the highlighter.
    pen: [u8; 3],
    marker: [u8; 3],
    /// What is on the presenter's screen.
    seen: Option<Standing>,
    /// The slide whose ink is shown, and the count of its changes.
    ink: Option<(usize, u64)>,
    #[cfg(not(target_os = "android"))]
    audience: Option<AudienceWindow>,
}

impl Now {
    fn elapsed(&self) -> Duration {
        self.held
            + if self.paused {
                Duration::ZERO
            } else {
                self.began.elapsed()
            }
    }

    /// What was heard until now belongs to this slide.
    fn hear(&mut self, slide: usize) {
        let Some(voice) = self.microphone.as_ref().map(Microphone::take) else {
            return;
        };
        match self.heard.iter_mut().find(|(s, _)| *s == slide) {
            Some((_, before)) => before.samples.extend(voice.samples),
            None => self.heard.push((slide, voice)),
        }
    }
}

thread_local! {
    static NOW: RefCell<Option<Now>> = const { RefCell::new(None) };
    static INK: Rc<VecModel<ShowInk>> = Rc::default();
}

fn with_now<R>(f: impl FnOnce(&mut Now) -> R) -> Option<R> {
    NOW.with_borrow_mut(|n| n.as_mut().map(f))
}

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Whether a tool begins a show here.
pub fn begins(id: &str) -> Option<How> {
    match id {
        PRESENTER => Some(How::Presenter),
        REHEARSE => Some(How::Rehearse),
        RECORD => Some(How::Record),
        _ => None,
    }
}

/// `1:05`, or `1:02:05` from an hour on.
fn time(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn paint([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// Whether text begins in Arabic or another script that runs from the right.
fn from_right(text: &str) -> bool {
    let first = text.chars().find(|c| c.is_alphabetic());
    first.is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// Opens the microphone for a show that is recorded. When it cannot be
/// used the person is told why, and there is no show.
pub(super) fn listen(ui: &AppWindow) -> Option<Microphone> {
    #[cfg(target_os = "android")]
    if !crate::android::microphone_allowed() {
        // The system asks now; the answer comes when it comes.
        super::say(
            ui,
            "Allow the microphone, then press Record Slide Show again.".into(),
            "اسمح باستخدام الميكروفون، ثم اضغط «تسجيل عرض الشرائح» مرة أخرى.".into(),
        );
        return None;
    }
    let opened = Microphone::open();
    if let Err(e) = &opened {
        super::say(
            ui,
            format!("The microphone cannot be used: {e}"),
            format!("تعذّر استخدام الميكروفون: {e}"),
        );
    }
    opened.ok()
}

/// The show was started in the presentation: its screens are set up.
pub(super) fn begin(ui: &AppWindow, how: How, microphone: Option<Microphone>) {
    let bridge = ui.global::<ShowBridge>();
    NOW.set(Some(Now {
        began: Instant::now(),
        held: Duration::ZERO,
        paused: false,
        rehearsing: how.alone(),
        microphone,
        heard: Vec::new(),
        pen: [0xE0, 0x20, 0x20],
        marker: [0xFF, 0xD6, 0x0A],
        seen: None,
        ink: None,
        #[cfg(not(target_os = "android"))]
        audience: None,
    }));
    let size = with_state(|s| {
        let d = &mut s.deck.as_mut()?.deck;
        if how.alone() {
            d.show_rehearse();
        }
        Some(d.size())
    });
    let (w, h) = size.unwrap_or((USUAL, USUAL * 0.5625));
    INK.with(|rows| rows.set_vec(Vec::new()));
    bridge.set_wide(w);
    bridge.set_shape(h / w);
    bridge.set_screen(0);
    bridge.set_tool("".into());
    bridge.set_laser(false);
    bridge.set_typed("".into());
    bridge.set_slides_open(false);
    bridge.set_paused(false);
    bridge.set_rehearsing(how.alone());
    bridge.set_recording(how == How::Record);
    // One rehearses alone, on one screen.
    #[cfg(not(target_os = "android"))]
    let two = !how.alone() && second_screen(ui);
    #[cfg(target_os = "android")]
    let two = false;
    bridge.set_two(two);
    bridge.set_presenter(two || how == How::Presenter);
    // What was heard while the screen was made ready is on no slide.
    with_now(|n| n.microphone.as_ref().map(Microphone::take));
    second(ui);
}

/// The show is over: its screens are put away. What it left can be kept.
pub(super) fn end(ui: &AppWindow, left: Left) {
    let Some(mut now) = NOW.take() else { return };
    if let Some(last) = now.seen.as_ref().map(|s| s.slide) {
        now.hear(last);
    }
    let recorded = now.microphone.take().is_some();
    let heard = std::mem::take(&mut now.heard);
    #[cfg(not(target_os = "android"))]
    if let Some(window) = now.audience {
        let _ = window.hide();
        // A key in that window may have brought us here: it goes later.
        slint::Timer::single_shot(Duration::ZERO, move || drop(window));
    }
    let bridge = ui.global::<ShowBridge>();
    bridge.set_two(false);
    bridge.set_presenter(false);
    bridge.set_slides_open(false);
    bridge.set_image(Image::default());
    bridge.set_next_image(Image::default());
    INK.with(|rows| rows.set_vec(Vec::new()));
    let Left { ink, spent } = left;
    if recorded && !spent.is_empty() {
        keep_recording(ui, spent, heard);
    } else if now.rehearsing && !spent.is_empty() {
        let all: f32 = spent.iter().map(|(_, s)| s).sum();
        let all = time(Duration::from_secs_f32(all.max(0.0)));
        let text = match language() {
            Language::English => format!(
                "The slides took {all}. If you keep the times, the show goes from slide to slide by itself."
            ),
            Language::Arabic => format!(
                "استغرقت الشرائح {all}. إذا احتفظت بالتوقيت فسينتقل العرض من شريحة إلى أخرى تلقائيًا."
            ),
        };
        ask::ask(
            ui,
            words("Keep these times?", "هل تريد الاحتفاظ بهذا التوقيت؟"),
            &text,
            &[words("Do not keep", "عدم الاحتفاظ"), words("Keep", "احتفاظ")],
            move |ui, answer| {
                if answer == 1 {
                    change(ui, |d| d.keep_timings(&spent));
                }
            },
        );
    }
    if !ink.is_empty() {
        ask::ask(
            ui,
            words("Keep your drawings?", "هل تريد الاحتفاظ برسوماتك؟"),
            words(
                "What you drew during the show can stay on the slides.",
                "يمكن أن يبقى ما رسمته أثناء العرض على الشرائح.",
            ),
            &[words("Do not keep", "عدم الاحتفاظ"), words("Keep", "احتفاظ")],
            move |ui, answer| {
                if answer == 1 {
                    change(ui, |d| d.keep_ink(&ink));
                }
            },
        );
    }
}

/// Asks whether a recording stays on the slides.
fn keep_recording(ui: &AppWindow, spent: Vec<(usize, f32)>, heard: Vec<(usize, Voice)>) {
    let all: f32 = spent.iter().map(|(_, s)| s).sum();
    let all = time(Duration::from_secs_f32(all.max(0.0)));
    let text = if heard.iter().all(|(_, v)| v.is_silent()) {
        match language() {
            Language::English => format!(
                "The slides took {all}, but the microphone heard nothing. If you keep it, only the times stay on the slides."
            ),
            Language::Arabic => format!(
                "استغرقت الشرائح {all}، لكن الميكروفون لم يلتقط أي صوت. إذا احتفظت به فسيبقى التوقيت وحده على الشرائح."
            ),
        }
    } else {
        match language() {
            Language::English => format!(
                "It took {all}. If you keep it, your voice and the times stay on the slides, in place of an earlier recording of them."
            ),
            Language::Arabic => format!(
                "استغرق {all}. إذا احتفظت به فسيبقى صوتك والتوقيت على الشرائح بدلًا من أي تسجيل سابق لها."
            ),
        }
    };
    ask::ask(
        ui,
        words("Keep this recording?", "هل تريد الاحتفاظ بهذا التسجيل؟"),
        &text,
        &[words("Do not keep", "عدم الاحتفاظ"), words("Keep", "احتفاظ")],
        move |ui, answer| {
            if answer == 1 {
                change(ui, |d| d.keep_recording(&spent, &heard));
            }
        },
    );
}

/// The file is closed in the middle of a show: nothing is asked.
pub(super) fn drop_all(ui: &AppWindow) {
    end(ui, Left::default());
}

/// The size to draw slides in, in pixels: that of the audience's screen.
pub(super) fn size(ui: &AppWindow) -> (f32, f32) {
    let own = ui.window().size();
    #[cfg(not(target_os = "android"))]
    if let Some(Some(s)) = with_now(|n| n.audience.as_ref().map(|a| a.window().size()))
        && s.width > 0
        && s.height > 0
    {
        return (s.width as f32, s.height as f32);
    }
    (own.width as f32, own.height as f32)
}

/// Shows a new picture of the show.
pub(super) fn picture(ui: &AppWindow, image: Image) {
    #[cfg(not(target_os = "android"))]
    with_now(|n| {
        if let Some(a) = &n.audience {
            a.set_image(image.clone());
        }
    });
    ui.global::<ShowBridge>().set_image(image);
}

/// One line of ink as the screen draws it.
fn line(s: &Stroke) -> ShowInk {
    use std::fmt::Write as _;
    let mut path = String::new();
    for (i, (x, y)) in s.points.iter().enumerate() {
        let to = if i == 0 { 'M' } else { 'L' };
        let _ = write!(path, "{to}{x:.2} {y:.2} ");
    }
    // A dot is drawn as a line that goes nearly nowhere.
    if let [(x, y)] = s.points[..] {
        let _ = write!(path, "L{:.2} {y:.2}", x + 0.1);
    }
    let [r, g, b] = s.color;
    ShowInk {
        path: path.into(),
        color: Color::from_argb_u8(if s.marker { 110 } else { 255 }, r, g, b),
        width: s.width,
    }
}

/// Brings the ink, the notes and the slide that comes next up to date.
pub(super) fn follow(ui: &AppWindow) {
    let bridge = ui.global::<ShowBridge>();
    let ratio = ui.window().scale_factor();
    let Some((standing, screen)) = with_state(|s| {
        let d = &s.deck.as_ref()?.deck;
        Some((d.standing()?, d.show_screen()))
    }) else {
        return;
    };
    let screen = match screen {
        Screen::Slide => 0,
        Screen::Black => 1,
        Screen::White => 2,
    };
    bridge.set_screen(screen);
    #[cfg(not(target_os = "android"))]
    with_now(|n| {
        if let Some(a) = &n.audience {
            a.set_screen(screen);
        }
    });

    let known = with_now(|n| n.ink).flatten();
    let ink = with_state(|s| {
        let (count, all) = s.deck.as_ref()?.deck.show_ink();
        let now = (standing.slide, count);
        (known != Some(now)).then(|| (now, all.iter().map(line).collect::<Vec<_>>()))
    });
    if let Some((now, lines)) = ink {
        with_now(|n| n.ink = Some(now));
        INK.with(|rows| {
            // Only the line being drawn changes, most of the time.
            let same = lines.len().saturating_sub(1);
            if rows.row_count() == lines.len()
                && same > 0
                && rows.iter().zip(&lines).take(same).all(|(a, b)| a == *b)
            {
                rows.set_row_data(same, lines[same].clone());
            } else {
                rows.set_vec(lines);
            }
        });
    }

    let before = with_now(|n| n.seen.replace(standing.clone())).flatten();
    if before.as_ref() == Some(&standing) {
        return;
    }
    if let Some(left) = before
        .as_ref()
        .map(|b| b.slide)
        .filter(|b| *b != standing.slide)
    {
        with_now(|n| n.hear(left));
    }
    bridge.set_current(standing.slide as i32);
    bridge.set_step(standing.step as i32);
    bridge.set_steps(standing.steps as i32);
    bridge.set_has_next(standing.next.is_some());
    if before.as_ref().map(|b| b.slide) != Some(standing.slide) {
        let notes = with_state(|s| s.deck.as_ref().map(|d| d.deck.notes(standing.slide)));
        let notes = notes.unwrap_or_default();
        bridge.set_notes_rtl(from_right(&notes));
        bridge.set_notes(notes.trim_end().into());
    }
    if before.as_ref().map(|b| b.next) != Some(standing.next) && bridge.get_presenter() {
        draw_next(ui, ratio, standing.next);
    }
}

fn draw_next(ui: &AppWindow, ratio: f32, next: Option<usize>) {
    let drawn = with_state(|s| {
        let d = &s.deck.as_ref()?.deck;
        d.draw(next?, 420.0 * ratio / d.size().0.max(1.0))
    });
    ui.global::<ShowBridge>()
        .set_next_image(drawn.as_ref().map(super::image).unwrap_or_default());
}

/// The clocks, once a second.
fn second(ui: &AppWindow) {
    // The app's window was closed: the other one must not keep it running.
    #[cfg(not(target_os = "android"))]
    if with_now(|n| n.audience.is_some()) == Some(true) && !ui.window().is_visible() {
        with_now(|n| n.audience.take().map(|a| a.hide()));
        return;
    }
    let bridge = ui.global::<ShowBridge>();
    let elapsed = with_now(|n| n.elapsed()).unwrap_or_default();
    bridge.set_elapsed(time(elapsed).into());
    bridge.set_clock(chrono::Local::now().format("%H:%M").to_string().into());
    if bridge.get_rehearsing() {
        let here = with_state(|s| {
            let d = &s.deck.as_ref()?.deck;
            let slide = d.show_at()?;
            d.show_spent().into_iter().find(|(i, _)| *i == slide)
        });
        let here = here.map_or(0.0, |(_, s)| s.max(0.0));
        bridge.set_here(time(Duration::from_secs_f32(here)).into());
    }
}

/// Puts a tool in the hand, or down when it is there already.
fn take(ui: &AppWindow, tool: &str) {
    let bridge = ui.global::<ShowBridge>();
    let tool = if bridge.get_tool() == tool { "" } else { tool };
    bridge.set_tool(tool.into());
    lift(ui);
    let color = with_now(|n| match tool {
        "marker" => n.marker,
        _ => n.pen,
    });
    bridge.set_color(paint(color.unwrap_or_default()));
}

/// Does what a button of the show names.
pub(super) fn act(ui: &AppWindow, what: &str) {
    let bridge = ui.global::<ShowBridge>();
    if what != "slides" && !what.starts_with("goto:") && bridge.get_slides_open() {
        // Among all slides one goes along them, hidden ones too.
        let (at, last) = (bridge.get_current(), bridge.get_slides().row_count() as i32);
        match what {
            "next" if at + 1 < last => return super::show_go(ui, Go::Slide(at as usize + 1)),
            "prev" if at > 0 => return super::show_go(ui, Go::Slide(at as usize - 1)),
            "next" | "prev" => return,
            _ => {}
        }
    }
    match what.split_once(':').unwrap_or((what, "")) {
        ("next", _) => super::show_go(ui, Go::Next),
        ("prev", _) => super::show_go(ui, Go::Back),
        ("first", _) => super::show_go(ui, Go::First),
        ("last", _) => super::show_go(ui, Go::Last),
        ("goto", n) => {
            bridge.set_slides_open(false);
            let count = with_state(|s| s.deck.as_ref().map(|d| d.deck.count())).unwrap_or(0);
            // Beyond the last slide is the last, as in PowerPoint.
            if let (Ok(n), 1..) = (n.parse::<usize>(), count) {
                super::show_go(ui, Go::Slide(n.clamp(1, count) - 1));
            }
        }
        ("end", _) => super::end_show(ui),
        (blank @ ("black" | "white"), _) => {
            with_state(|s| {
                let d = &mut s.deck.as_mut()?.deck;
                // The button shows and takes away either of them.
                let screen = match (blank, d.show_screen()) {
                    ("black", Screen::White) => Screen::White,
                    ("black", _) => Screen::Black,
                    _ => Screen::White,
                };
                d.show_blank(screen);
                Some(())
            });
            follow(ui);
        }
        ("arrow", _) => take(ui, ""),
        ("pen" | "marker" | "rubber" | "laser", _) => take(ui, what),
        ("color", code) => {
            let Ok(all) = u32::from_str_radix(code, 16) else {
                return;
            };
            let [_, r, g, b] = all.to_be_bytes();
            let marker = bridge.get_tool() == "marker";
            with_now(|n| *(if marker { &mut n.marker } else { &mut n.pen }) = [r, g, b]);
            bridge.set_color(paint([r, g, b]));
        }
        ("clear", _) => {
            with_state(|s| s.deck.as_mut().map(|d| d.deck.show_ink_clear()));
            follow(ui);
        }
        ("slides", _) => bridge.set_slides_open(!bridge.get_slides_open()),
        ("presenter", _) => {
            bridge.set_presenter(!bridge.get_presenter());
            let next = with_state(|s| s.deck.as_ref()?.deck.standing()?.next);
            draw_next(ui, ui.window().scale_factor(), next);
        }
        ("pause", _) => {
            let paused = with_now(|n| {
                n.held = n.elapsed();
                n.began = Instant::now();
                n.paused = !n.paused;
                n.paused
            });
            bridge.set_paused(paused == Some(true));
            second(ui);
        }
        ("restart", _) => {
            with_now(|n| {
                n.held = Duration::ZERO;
                n.began = Instant::now();
            });
            second(ui);
        }
        ("larger" | "smaller", _) => {
            let now = bridge.get_notes_size();
            let size = if what == "larger" {
                NOTES.into_iter().find(|s| *s > now + 0.5)
            } else {
                NOTES.into_iter().rev().find(|s| *s < now - 0.5)
            };
            bridge.set_notes_size(size.unwrap_or(now));
        }
        #[cfg(not(target_os = "android"))]
        ("swap", _) => swap(ui),
        _ => {}
    }
}

/// What a key asks for in the show, as PowerPoint has them.
fn asked(key: &str, ctrl: bool, rtl: bool) -> Option<&'static str> {
    use slint::platform::Key;
    let is = |k: Key| key == SharedString::from(k).as_str();
    if is(Key::RightArrow) {
        return Some(if rtl { "prev" } else { "next" });
    }
    if is(Key::LeftArrow) {
        return Some(if rtl { "next" } else { "prev" });
    }
    if [Key::DownArrow, Key::PageDown, Key::Space]
        .into_iter()
        .any(is)
    {
        return Some("next");
    }
    if [Key::UpArrow, Key::PageUp, Key::Backspace]
        .into_iter()
        .any(is)
    {
        return Some("prev");
    }
    if is(Key::Home) {
        return Some("first");
    }
    if is(Key::End) {
        return Some("last");
    }
    Some(match (latin(key).as_str(), ctrl) {
        ("p", true) => "pen",
        ("i", true) => "marker",
        ("e", true) => "rubber",
        ("l", true) => "laser",
        ("a", true) => "arrow",
        (_, true) => return None,
        ("n", _) => "next",
        ("p", _) => "prev",
        ("b" | ".", _) => "black",
        ("w" | ",", _) => "white",
        ("e", _) => "clear",
        ("g" | "-", _) => "slides",
        _ => return None,
    })
}

/// A digit, also one typed with an Arabic keyboard.
fn digit(key: &str) -> Option<char> {
    let mut all = key.chars();
    let (Some(c), None) = (all.next(), all.next()) else {
        return None;
    };
    let from = |zero: char| {
        let n = (c as u32).checked_sub(zero as u32)?;
        char::from_digit(n, 10)
    };
    from('0').or_else(|| from('٠')).or_else(|| from('۰'))
}

fn key(ui: &AppWindow, text: &str, ctrl: bool, alt: bool) {
    use slint::platform::Key;
    let is = |k: Key| text == SharedString::from(k).as_str();
    let bridge = ui.global::<ShowBridge>();
    let typed = bridge.get_typed();
    if let Some(d) = digit(text).filter(|_| !ctrl && !alt) {
        if typed.len() < 4 {
            bridge.set_typed(format!("{typed}{d}").into());
        }
        return;
    }
    // Shift and the like on their own change nothing.
    if [Key::Shift, Key::Control, Key::Alt, Key::Meta]
        .into_iter()
        .any(is)
    {
        return;
    }
    bridge.set_typed("".into());
    if is(Key::Return) {
        match (typed.is_empty(), bridge.get_slides_open()) {
            (false, _) => act(ui, &format!("goto:{typed}")),
            (true, true) => bridge.set_slides_open(false),
            (true, false) => act(ui, "next"),
        }
    } else if is(Key::Escape) || is(Key::Back) {
        // One thing after the other is put away, and the show last.
        if !typed.is_empty() {
        } else if bridge.get_slides_open() {
            bridge.set_slides_open(false);
        } else if bridge.get_tool() != "" {
            take(ui, "");
        } else {
            act(ui, "end");
        }
    } else if let Some(what) = asked(text, ctrl, language() == Language::Arabic) {
        act(ui, what);
    }
}

/// Uses the tool in the hand at a place told as parts of the slide.
fn draw(ui: &AppWindow, x: f32, y: f32, begins: bool) {
    let bridge = ui.global::<ShowBridge>();
    let tool = bridge.get_tool();
    if tool == "laser" {
        point(ui, Some((x, y)));
        return;
    }
    let color = with_now(|n| if tool == "marker" { n.marker } else { n.pen });
    with_state(|s| {
        let d = &mut s.deck.as_mut()?.deck;
        let (w, h) = d.size();
        let at: Spot = (x * w, y * h);
        let thick = w / USUAL;
        match (tool.as_str(), begins) {
            ("rubber", _) => d.show_ink_rub(at, RUBBER * thick),
            ("pen" | "marker", true) => d.show_ink_down(Stroke {
                points: vec![at],
                color: color.unwrap_or_default(),
                width: if tool == "marker" { MARKER } else { PEN } * thick,
                marker: tool == "marker",
            }),
            ("pen" | "marker", false) => d.show_ink_to(at),
            _ => {}
        }
        Some(())
    });
    follow(ui);
}

/// Moves the laser's spot, or puts it out.
fn point(ui: &AppWindow, at: Option<(f32, f32)>) {
    let at = at.filter(|(x, y)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y));
    let bridge = ui.global::<ShowBridge>();
    bridge.set_laser(at.is_some());
    if let Some((x, y)) = at {
        bridge.set_laser_x(x);
        bridge.set_laser_y(y);
    }
    #[cfg(not(target_os = "android"))]
    with_now(|n| {
        if let Some(a) = &n.audience {
            a.set_laser(at.is_some());
            if let Some((x, y)) = at {
                a.set_laser_x(x);
                a.set_laser_y(y);
            }
        }
    });
}

fn lift(ui: &AppWindow) {
    point(ui, None);
}

#[cfg(not(target_os = "android"))]
mod screens {
    //! The audience's window on another screen.

    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::monitor::MonitorHandle;
    use slint::winit_030::winit::window::Fullscreen;

    use super::super::media;
    use super::*;

    /// The screen the app is on, and another one.
    fn both(ui: &AppWindow) -> Option<(MonitorHandle, MonitorHandle)> {
        ui.window()
            .with_winit_window(|w| {
                let own = w.current_monitor().or_else(|| w.primary_monitor())?;
                // Two screens that show the same are one.
                let other = w
                    .available_monitors()
                    .find(|m| m.position() != own.position())?;
                Some((own, other))
            })
            .flatten()
    }

    fn fill(window: &slint::Window, screen: MonitorHandle) {
        window.with_winit_window(|w| {
            w.set_fullscreen(Some(Fullscreen::Borderless(Some(screen))));
        });
    }

    /// Opens the audience's window on another screen, if there is one.
    pub fn second_screen(ui: &AppWindow) -> bool {
        let Some((_, other)) = both(ui) else {
            return false;
        };
        let Ok(window) = audience(ui) else {
            return false;
        };
        let (at, size) = (other.position(), other.size());
        window
            .window()
            .set_position(slint::PhysicalPosition::new(at.x, at.y));
        window
            .window()
            .set_size(slint::PhysicalSize::new(size.width, size.height));
        if window.show().is_err() {
            return false;
        }
        let (weak, main) = (window.as_weak(), ui.as_weak());
        with_now(|n| n.audience = Some(window));
        let _ = slint::spawn_local(async move {
            let Some(a) = weak.upgrade() else { return };
            if a.window().winit_window().await.is_err() {
                return;
            }
            fill(a.window(), other);
            // The keys stay with the presenter.
            if let Some(ui) = main.upgrade() {
                ui.window().with_winit_window(|w| w.focus_window());
                media::draw_show(&ui, false);
            }
        });
        true
    }

    /// A window that shows what the audience sees.
    pub fn audience(ui: &AppWindow) -> Result<AudienceWindow, slint::PlatformError> {
        let window = AudienceWindow::new()?;
        let bridge = ui.global::<ShowBridge>();
        window.set_wide(bridge.get_wide());
        window.set_shape(bridge.get_shape());
        window.set_ink(bridge.get_ink());
        window.set_films(bridge.get_films());
        window.set_image(bridge.get_image());
        let w = ui.as_weak();
        window.on_key(move |text, ctrl, _, alt| {
            if let Some(ui) = w.upgrade() {
                key(&ui, &text, ctrl, alt);
            }
        });
        let w = ui.as_weak();
        window.on_click(move |x, y| {
            if let Some(ui) = w.upgrade() {
                super::super::show_click(&ui, x, y);
            }
        });
        // Closing it ends the show.
        let w = ui.as_weak();
        window.window().on_close_requested(move || {
            if let Some(ui) = w.upgrade() {
                super::super::end_show(&ui);
            }
            slint::CloseRequestResponse::HideWindow
        });
        Ok(window)
    }

    /// The two windows change places.
    pub fn swap(ui: &AppWindow) {
        let Some((own, other)) = both(ui) else {
            return;
        };
        with_now(|n| {
            if let Some(a) = &n.audience {
                fill(a.window(), own);
                fill(ui.window(), other);
            }
        });
        media::draw_show(ui, false);
    }
}
#[cfg(not(target_os = "android"))]
use screens::{second_screen, swap};

/// Connects the show's keys and buttons.
pub(super) fn wire(ui: &AppWindow) {
    let bridge = ui.global::<ShowBridge>();
    INK.with(|rows| bridge.set_ink(ModelRc::from(rows.clone())));
    let w = ui.as_weak();
    bridge.on_act(move |what| act(&w.unwrap(), &what));
    let w = ui.as_weak();
    bridge.on_key(move |text, ctrl, _, alt| key(&w.unwrap(), &text, ctrl, alt));
    let w = ui.as_weak();
    bridge.on_click(move |x, y| super::show_click(&w.unwrap(), x, y));
    let w = ui.as_weak();
    bridge.on_down(move |x, y| draw(&w.unwrap(), x, y, true));
    let w = ui.as_weak();
    bridge.on_to(move |x, y| draw(&w.unwrap(), x, y, false));
    let w = ui.as_weak();
    bridge.on_lift(move || lift(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_second(move || second(&w.unwrap()));
}

#[cfg(test)]
mod tests {
    use hc_office::deck::Deck;
    use slint::platform::Key;

    use super::super::{DeckState, How, resume, start_show};
    use super::*;
    use crate::ui::{AskBridge, DeckBridge};

    const DECK: &[u8] = include_bytes!("../../../hc-office/tests/data/deck.pptx");

    /// The app with a presentation of four slides, in a show.
    fn show(how: How) -> AppWindow {
        crate::fits::prepare();
        crate::state_for_tests();
        let ui = AppWindow::new().unwrap();
        super::super::wire(&ui);
        ask::wire(&ui);
        ui.show().unwrap();
        let deck = Deck::open("deck.pptx", DECK).unwrap();
        resume(&ui, "deck.pptx".into(), DeckState::new(deck));
        start_show(&ui, how, false);
        assert!(ui.global::<DeckBridge>().get_showing());
        ui
    }

    fn press(ui: &AppWindow, k: impl Into<SharedString>) {
        ui.global::<ShowBridge>()
            .invoke_key(k.into(), false, false, false);
    }

    fn at(ui: &AppWindow) -> i32 {
        assert_eq!(
            with_state(|s| s.deck.as_ref()?.deck.show_at()),
            Some(ui.global::<ShowBridge>().get_current() as usize)
        );
        ui.global::<ShowBridge>().get_current()
    }

    #[test]
    fn keys_do_what_they_do_in_powerpoint() {
        for (key, ctrl, does) in [
            ("b", false, Some("black")),
            ("لا", false, Some("black")),
            (".", false, Some("black")),
            ("W", false, Some("white")),
            ("p", true, Some("pen")),
            ("p", false, Some("prev")),
            ("l", true, Some("laser")),
            ("e", false, Some("clear")),
            ("e", true, Some("rubber")),
            ("g", false, Some("slides")),
            (" ", false, Some("next")),
            ("x", false, None),
            ("s", true, None),
        ] {
            assert_eq!(asked(key, ctrl, false), does, "{key}");
        }
        let right: SharedString = Key::RightArrow.into();
        assert_eq!(asked(&right, false, false), Some("next"));
        assert_eq!(asked(&right, false, true), Some("prev"));
        assert_eq!(
            ["7", "٧", "۷", "x", "77"].map(digit),
            [Some('7'), Some('7'), Some('7'), None, None]
        );
    }

    #[test]
    fn times_are_short_until_an_hour() {
        let t = |s| time(Duration::from_secs(s));
        assert_eq!([t(0), t(65), t(3725)], ["0:00", "1:05", "1:02:05"]);
    }

    #[test]
    fn a_number_and_enter_go_to_that_slide() {
        let ui = show(How::Presenter);
        let b = ui.global::<ShowBridge>();
        assert!(b.get_presenter() && b.get_has_next());
        assert!(b.get_next_image().size().width > 0);
        press(&ui, "3");
        assert_eq!(b.get_typed(), "3");
        press(&ui, Key::Return);
        assert_eq!((at(&ui), b.get_typed().as_str()), (2, ""));
        // Beyond the end is the last slide.
        press(&ui, "9");
        press(&ui, Key::Return);
        assert_eq!(at(&ui), 3);
        assert!(!b.get_has_next());
        // Esc puts away one thing after the other.
        press(&ui, "g");
        assert!(b.get_slides_open());
        press(&ui, Key::LeftArrow);
        assert_eq!(at(&ui), 2);
        press(&ui, Key::Escape);
        assert!(!b.get_slides_open());
        b.invoke_act("pen".into());
        press(&ui, Key::Escape);
        assert_eq!(b.get_tool(), "");
        assert!(ui.global::<DeckBridge>().get_showing());
        press(&ui, Key::Escape);
        assert!(!ui.global::<DeckBridge>().get_showing());
        // Nothing was drawn, so nothing is asked.
        assert_eq!(ui.global::<AskBridge>().get_text(), "");
    }

    #[test]
    fn a_show_begun_from_the_tabs_keeps_the_keys() {
        let ui = show(How::Plain);
        press(&ui, Key::Escape);
        let b = ui.global::<DeckBridge>();
        assert!(!b.get_showing());
        for id in [PRESENTER, REHEARSE] {
            // Each step of this number gives the keys to the slide's editor.
            let before = b.get_focus();
            crate::all_tools::use_tool(&ui, id);
            assert!(b.get_showing(), "{id}");
            assert_eq!(b.get_focus(), before, "{id}");
            super::super::end_show(&ui);
            assert!(b.get_focus() > before, "{id}");
        }
    }

    #[test]
    fn the_audience_sees_ink_laser_and_black_screens() {
        let ui = show(How::Plain);
        let b = ui.global::<ShowBridge>();
        let audience = screens::audience(&ui).unwrap();
        let seen = audience.as_weak();
        with_now(|n| n.audience = Some(audience));
        let seen = seen.unwrap();
        b.invoke_act("marker".into());
        b.invoke_act("color:28B446".into());
        b.invoke_down(0.25, 0.5);
        b.invoke_to(0.5, 0.5);
        b.invoke_lift();
        let ink = seen.get_ink();
        assert_eq!(ink.row_count(), 1);
        let line = ink.row_data(0).unwrap();
        let points = line.path.trim().split('L').count();
        assert_eq!((points, line.color.alpha()), (2, 110));
        assert_eq!(line.color.green(), 0xB4);
        b.invoke_act("laser".into());
        b.invoke_to(0.5, 0.25);
        assert!(seen.get_laser() && seen.get_laser_y() == 0.25);
        // Off the slide it is out.
        b.invoke_to(1.2, 0.25);
        assert!(!seen.get_laser());
        b.invoke_act("black".into());
        assert_eq!((seen.get_screen(), b.get_screen()), (1, 1));
        // Its own keys go to the show too.
        seen.invoke_key(" ".into(), false, false, false);
        assert_eq!((seen.get_screen(), at(&ui)), (0, 0));
        seen.invoke_key(" ".into(), false, false, false);
        assert_eq!(at(&ui), 1);
        assert_eq!(seen.get_ink().row_count(), 0);
        seen.invoke_key(SharedString::from(Key::Escape), false, false, false);
        seen.invoke_key(SharedString::from(Key::Escape), false, false, false);
        assert!(!ui.global::<DeckBridge>().get_showing());

        // The drawing goes on the slide when that is wanted.
        let ask = ui.global::<AskBridge>();
        assert_eq!(ask.get_title(), "Keep your drawings?");
        let strokes = || {
            with_state(|s| {
                let d = &s.deck.as_ref().unwrap().deck;
                d.things(0).len()
            })
        };
        let before = strokes();
        ask.invoke_answer(1);
        assert_eq!(strokes(), before + 1);
    }

    #[test]
    fn a_rehearsal_offers_its_times() {
        let ui = show(How::Rehearse);
        assert!(ui.global::<ShowBridge>().get_rehearsing());
        with_state(|s| s.deck.as_mut().map(|d| d.deck.show_skip(5.0)));
        press(&ui, " ");
        press(&ui, Key::Escape);
        let ask = ui.global::<AskBridge>();
        assert_eq!(ask.get_title(), "Keep these times?");
        let timing = |i| with_state(|s| s.deck.as_ref()?.deck.timing(i));
        assert_eq!(timing(0), None);
        ask.invoke_answer(1);
        assert!(timing(0).is_some_and(|t| (5.0..6.0).contains(&t)));
    }

    #[test]
    fn the_time_can_be_stopped() {
        let ui = show(How::Presenter);
        let b = ui.global::<ShowBridge>();
        b.invoke_act("pause".into());
        assert!(b.get_paused());
        let held = with_now(|n| n.elapsed()).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(with_now(|n| n.elapsed()), Some(held));
        b.invoke_act("restart".into());
        assert_eq!(with_now(|n| n.elapsed()), Some(Duration::ZERO));
        b.invoke_act("pause".into());
        assert!(!b.get_paused());
        b.invoke_act("larger".into());
        assert_eq!(b.get_notes_size(), 24.0);
        // Closing the file ends the show without a question.
        super::super::close(&ui);
        assert!(NOW.with_borrow(Option::is_none));
    }
}
