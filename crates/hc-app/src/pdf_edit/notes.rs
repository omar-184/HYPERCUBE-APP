//! Comments on the open PDF: the tools of the Comment tab, what they draw on
//! the page, and picking a comment to move, change or delete it. The list of
//! all comments beside the pages is in [`super::note_list`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hc_pdf::comments::{Change, Comment, Comments, Kind, New, Style, stamp_ratio, text_box};
use hc_ui::Language;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::holding::{self, Frame, Grip};
use super::pick::{self, Shown};
use super::{COLORS, PdfState, changed, focus, note_list, say, show, size_of, with, words};
use crate::ui::{AppWindow, PdfBridge, PdfHot, WordItem};
use crate::word::swatch;
use crate::{colours, language, reader, ribbon, with_state};

type Point = [f32; 2];

/// Longer files are read for their comments only once someone asks for them.
const LONG: u64 = 60 << 20;
/// How long after a stroke the next one still belongs to the same drawing.
const PAUSE: Duration = Duration::from_millis(1300);
/// Height of a stamp that is put on a page, in points.
const STAMP: f32 = 42.0;
/// Nothing gets smaller than this by pulling.
const LEAST: f32 = 4.0;

/// What a stamp is made of.
#[derive(Clone, PartialEq)]
enum Stamp {
    Words(String),
    /// Typed on the page.
    Own,
    /// A picture file, and its width for its height.
    Picture(Arc<Vec<u8>>, f32),
}

/// The tool the pointer has.
#[derive(Clone, PartialEq)]
struct Tool {
    kind: Kind,
    stamp: Option<Stamp>,
}

/// What is being drawn, in points.
struct Draft {
    page: usize,
    kind: Kind,
    lines: Vec<Vec<Point>>,
    /// The button is down.
    down: bool,
    /// Counts the strokes: a later one makes an older clock void.
    turn: u64,
}

/// What of a comment is pulled.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Frame(Grip),
    /// An end of a line.
    End(usize),
}

struct Drag {
    part: Part,
    from: Point,
    now: Point,
    moved: bool,
}

/// The comment that is picked.
struct Held {
    page: usize,
    at: usize,
    drag: Option<Drag>,
    /// Moved by the arrow keys, not yet written.
    nudge: Point,
}

/// Words that are being typed on the page.
struct Writing {
    page: usize,
    kind: Kind,
    /// The comment they are in already.
    at: Option<usize>,
    /// Where the words begin: the left edge, or the right one for words that
    /// read from there.
    from: Point,
    /// How wide the box was drawn.
    wide: Option<f32>,
}

/// The comments of a version of the file.
pub(super) struct Read {
    file: PathBuf,
    /// The file itself, to change it; let go when a change failed.
    doc: Option<Comments>,
    pub list: Vec<Comment>,
}

/// The comments of the open PDF, and what is being done with them.
#[derive(Default)]
pub struct Notes {
    pub(super) read: Option<Read>,
    reading: Option<PathBuf>,
    tool: Option<Tool>,
    draft: Option<Draft>,
    held: Option<Held>,
    writing: Option<Writing>,
    turn: u64,
    /// The step that put a comment there just now: its first words belong to
    /// the same step.
    pub(super) fresh: Option<(usize, usize, usize)>,
    pub(super) panel: note_list::Panel,
}

impl Notes {
    /// The pages are shown from another version.
    pub fn forget(&mut self) {
        self.read = None;
        self.reading = None;
        self.draft = None;
        self.held = None;
        self.writing = None;
        self.panel.writing = None;
    }

    /// The page on which something is drawn over.
    pub fn page(&self) -> Option<usize> {
        (self.writing.as_ref().map(|w| w.page))
            .or(self.draft.as_ref().map(|d| d.page))
            .or(self.held.as_ref().map(|h| h.page))
    }

    pub(super) fn find(&self, page: usize, at: usize) -> Option<&Comment> {
        let list = &self.read.as_ref()?.list;
        list.iter().find(|c| c.page == page + 1 && c.at == at)
    }

    fn held_one(&self) -> Option<&Comment> {
        let h = self.held.as_ref()?;
        self.find(h.page, h.at)
    }

    /// The kind whose look the buttons change.
    fn kind(&self) -> Option<Kind> {
        (self.held_one().map(|c| c.kind)).or(self.tool.as_ref().map(|t| t.kind))
    }
}

thread_local! {
    /// The look each tool was last used with.
    static STYLES: std::cell::RefCell<Vec<(Kind, Style)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The places to press that the window has now.
    static HOTS: std::cell::RefCell<Vec<PdfHot>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn style_of(kind: Kind) -> Style {
    STYLES.with_borrow(|all| {
        let own = all.iter().find(|(k, _)| *k == kind);
        own.map_or_else(|| Style::of(kind), |(_, s)| s.clone())
    })
}

fn remember(kind: Kind, change: &Change) {
    let mut style = style_of(kind);
    match change {
        Change::Color(c) => style.color = *c,
        Change::Fill(c) => style.fill = *c,
        Change::Width(w) => style.width = *w,
        Change::Cover(c) => style.cover = *c,
        Change::TextSize(s) => style.size = *s,
        _ => return,
    }
    STYLES.with_borrow_mut(|all| {
        all.retain(|(k, _)| *k != kind);
        all.push((kind, style));
    });
}

/// Comments are worked on: their tab or their list is open.
fn at_work() -> bool {
    ribbon::tab() == "Comment" || with(|p| p.notes.panel.open) == Some(true)
}

pub fn is_held() -> bool {
    with(|p| p.notes.held.is_some()) == Some(true)
}

/// The comment that is picked: its page and place.
pub(super) fn held() -> Option<(usize, usize)> {
    with(|p| p.notes.held.as_ref().map(|h| (h.page, h.at))).flatten()
}

/// Has the comments of the file read, if they are not yet.
fn ask(ui: &AppWindow) {
    let work = at_work();
    let wanted = with(|p| {
        let file = p.file().to_path_buf();
        let there = p.notes.read.as_ref().is_some_and(|r| r.file == file);
        if there || p.notes.reading.as_ref() == Some(&file) || p.changing {
            return None;
        }
        let size = std::fs::metadata(&file).map_or(0, |m| m.len());
        if size > LONG && !work {
            return None;
        }
        p.notes.reading = Some(file.clone());
        Some(file)
    });
    let Some(Some(file)) = wanted else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let read = open(file.clone());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let ours = with(|p| {
                let ours = p.notes.reading.as_ref() == Some(&file);
                if ours {
                    p.notes.reading = None;
                    p.notes.read = Some(read);
                }
                ours
            });
            if ours == Some(true) {
                show(&ui);
            }
        });
    });
}

/// Reads a file. One that cannot be read, such as a locked one, has no
/// comments to work with.
fn open(file: PathBuf) -> Read {
    let doc = std::fs::read(&file)
        .ok()
        .and_then(|b| Comments::open(&b).ok());
    let list = (doc.as_ref()).and_then(|d| d.all().ok());
    Read {
        file,
        list: list.unwrap_or_default(),
        doc,
    }
}

/// Changes the comments of a page and shows it; what `make` gives stays
/// picked. False when it could not be done, which is then said.
pub(super) fn edit(
    ui: &AppWindow,
    page: usize,
    make: impl FnOnce(&mut Comments) -> hc_pdf::Result<Option<usize>>,
) -> bool {
    edit_with(ui, page, None, make)
}

/// The same. If the step before put the comment `first` there, this change
/// becomes part of that step.
pub(super) fn edit_with(
    ui: &AppWindow,
    page: usize,
    first: Option<usize>,
    make: impl FnOnce(&mut Comments) -> hc_pdf::Result<Option<usize>>,
) -> bool {
    let mut held = None;
    let done = (|| {
        let had = with(|p| {
            let file = p.file().to_path_buf();
            let read = p.notes.read.take().filter(|r| r.file == file);
            (file, read.and_then(|r| r.doc))
        });
        let (file, doc) = had.ok_or("no PDF is open")?;
        let told = |e: hc_pdf::PdfError| e.to_string();
        let mut doc = match doc {
            Some(doc) => doc,
            None => {
                let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
                Comments::open(&bytes).map_err(told)?
            }
        };
        held = make(&mut doc).map_err(told)?;
        let bytes = doc.to_bytes().map_err(told)?;
        let list = doc.all().map_err(told)?;
        with(|p| {
            p.changing = true;
            let last = p.at + 1 == p.steps.len() && p.saved != Some(p.at);
            if first.is_some_and(|at| p.notes.fresh == Some((p.at, page, at))) && last {
                p.at -= 1;
            }
        });
        let kept = changed(ui, &bytes, page);
        with(|p| p.changing = false);
        kept?;
        with(|p| {
            p.notes.read = Some(Read {
                file: p.file().to_path_buf(),
                doc: Some(doc),
                list,
            });
            p.notes.held = held.map(|at| Held {
                page,
                at,
                drag: None,
                nudge: [0.0; 2],
            });
        });
        Ok(())
    })();
    show(ui);
    if let Err(e) = &done {
        let e: &String = e;
        say(ui, e);
    }
    done.is_ok()
}

/// Who makes the comments.
pub(super) fn author() -> String {
    with_state(|s| s.settings.name.clone())
}

/// Puts comments on their pages, as one step. One alone stays picked if it
/// is to.
fn add(ui: &AppWindow, new: Vec<(usize, New)>, hold: bool) -> bool {
    let Some(page) = new.first().map(|n| n.0) else {
        return false;
    };
    let name = author();
    let done = edit(ui, page, move |d| {
        let mut last = None;
        for (page, mut n) in new {
            n.author.clone_from(&name);
            last = Some(d.add(page + 1, &n)?);
        }
        Ok(last.filter(|_| hold))
    });
    if done && let Some((page, at)) = held() {
        with(|p| p.notes.fresh = Some((p.at, page, at)));
    }
    done
}

/// Changes the picked comment.
fn change(ui: &AppWindow, changes: Vec<Change>) {
    let Some((page, at)) = held() else { return };
    super::allowed(ui, move |ui| {
        edit(ui, page, |d| {
            d.change(page + 1, at, &changes)?;
            Ok(Some(at))
        });
    });
}

/// Lets go of the picked comment.
pub fn let_go(ui: &AppWindow) {
    if is_held() {
        write_nudge(ui);
        with(|p| p.notes.held = None);
        show(ui);
    }
}

pub(super) fn hold(ui: &AppWindow, page: usize, at: usize) {
    with(|p| {
        p.notes.panel.answer = None;
        p.notes.held = Some(Held {
            page,
            at,
            drag: None,
            nudge: [0.0; 2],
        });
    });
    show(ui);
}

/// Before the file is used or its text is changed: what is being drawn or
/// typed is written. False when it could not be.
pub fn finish(ui: &AppWindow) -> bool {
    write_nudge(ui) && write_draft(ui) && write_words(ui) && note_list::finish(ui)
}

/// Lays the tool down.
pub fn put_away(ui: &AppWindow) {
    finish(ui);
    let had = with(|p| {
        let had = p.notes.tool.take().is_some() || p.notes.held.take().is_some();
        p.notes.draft = None;
        p.placed.lay_down() || had
    });
    if had == Some(true) {
        show(ui);
    }
}

/// A tab was pressed. The text and pictures of the page are not changed
/// while comments are.
pub fn tab_pressed(ui: &AppWindow, tab: &str) {
    if tab != "Comment" {
        put_away(ui);
    } else if super::is_on() {
        super::set_on(ui, false);
    }
}

/// Takes a tool, or lays it down when it is the one that is out.
fn take(ui: &AppWindow, tool: Tool) {
    let same = with(|p| p.notes.tool.as_ref() == Some(&tool)) == Some(true);
    put_away(ui);
    if same {
        return focus(ui);
    }
    crate::marking::leave(ui);
    super::allowed(ui, move |ui| {
        if super::is_on() {
            super::set_on(ui, false);
        }
        // Asked once, before the first comment.
        crate::choices::signed(ui, move |ui| {
            if tool.kind.on_words() && mark_picked(ui, tool.kind) {
                return focus(ui);
            }
            say(ui, &how(&tool));
            with(|p| p.notes.tool = Some(tool));
            show(ui);
            focus(ui);
        });
    });
}

/// What to do with a tool.
fn how(tool: &Tool) -> String {
    match tool.kind {
        k if k.on_words() => words(
            "Drag over the words. Esc or the same button stops.",
            "اسحب فوق الكلمات. زر Esc أو الزر نفسه للتوقف.",
        ),
        Kind::Note => words("Click where the note goes.", "انقر حيث تريد وضع الملاحظة."),
        Kind::Text => words(
            "Click where the text begins, then type.",
            "انقر حيث يبدأ النص، ثم اكتب.",
        ),
        Kind::Stamp => words("Click where the stamp goes.", "انقر حيث تريد وضع الختم."),
        Kind::Pen | Kind::Marker => words(
            "Draw on the page. Esc or the same button stops.",
            "ارسم على الصفحة. زر Esc أو الزر نفسه للتوقف.",
        ),
        _ => words("Drag on the page to draw it.", "اسحب على الصفحة لرسمه."),
    }
}

/// Marks the text that is picked. False when there is none.
fn mark_picked(ui: &AppWindow, kind: Kind) -> bool {
    let areas = reader::picked_areas();
    if areas.is_empty() {
        return false;
    }
    let style = style_of(kind);
    let new = (areas.into_iter())
        .map(|(page, areas)| {
            let size = size_of(page);
            let lines = (areas.iter())
                .map(|a| {
                    let [l, r] = [a[0], a[2]].map(|v| v * size.0);
                    let [t, b] = [a[1], a[3]].map(|v| v * size.1);
                    corners([l, t, r, b]).to_vec()
                })
                .collect();
            let new = New {
                style: style.clone(),
                ..New::of(kind, lines)
            };
            (page, new)
        })
        .collect();
    reader::clear(ui);
    add(ui, new, false);
    true
}

pub(super) fn corners([l, t, r, b]: [f32; 4]) -> Frame {
    [[l, t], [r, t], [r, b], [l, b]]
}

/// A point of the page the drawing began on, for one from the top left of
/// all pages.
pub(super) fn on_page(ui: &AppWindow, page: usize, x: f32, y: f32) -> Option<Point> {
    let view = ui.get_view_width();
    let [left, top, w, h] = with_state(|s| reader::page_place(s, page, view))?;
    let size = size_of(page);
    Some([
        ((x - left) / w.max(1.0)).clamp(0.0, 1.0) * size.0,
        ((y - top) / h.max(1.0)).clamp(0.0, 1.0) * size.1,
    ])
}

/// The pointer goes down with a tool, at a point from the top left of all
/// pages.
fn down(ui: &AppWindow, x: f32, y: f32) {
    if with(|p| p.notes.writing.is_some()) == Some(true) {
        write_words(ui);
        return;
    }
    let view = ui.get_view_width();
    let Some((page, fx, fy)) = with_state(|s| reader::page_at(s, x, y, view)) else {
        return;
    };
    let Some(Some(tool)) = with(|p| p.notes.tool.clone()) else {
        return;
    };
    if tool.kind.on_words() && reader::has_letters(page) {
        reader::press(ui, (page as i32 + 1, fx, fy), false, false);
        return;
    }
    if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
        return;
    }
    if with(|p| p.notes.draft.as_ref().is_some_and(|d| d.page != page)) == Some(true) {
        write_draft(ui);
    }
    let Some(at) = on_page(ui, page, x, y) else {
        return;
    };
    with(|p| {
        let n = &mut p.notes;
        n.turn += 1;
        let hand = matches!(tool.kind, Kind::Pen | Kind::Marker);
        let first = if hand { vec![at] } else { vec![at, at] };
        match n.draft.as_mut().filter(|d| hand && d.kind == tool.kind) {
            Some(d) => {
                d.lines.push(first);
                d.down = true;
                d.turn = n.turn;
            }
            None => {
                n.draft = Some(Draft {
                    page,
                    kind: tool.kind,
                    lines: vec![first],
                    down: true,
                    turn: n.turn,
                });
            }
        }
    });
    show_draft(ui);
}

fn moved(ui: &AppWindow, x: f32, y: f32) {
    let drawn = with(|p| p.notes.draft.as_ref().filter(|d| d.down).map(|d| d.page)).flatten();
    let Some(page) = drawn else {
        // Words, or nothing.
        let marks = with(|p| {
            let tool = p.notes.tool.as_ref();
            tool.is_some_and(|t| t.kind.on_words()) && p.notes.draft.is_none()
        });
        let view = ui.get_view_width();
        if marks == Some(true)
            && let Some((page, fx, fy)) = with_state(|s| reader::page_at(s, x, y, view))
        {
            reader::drag(ui, page as i32 + 1, fx, fy);
        }
        return;
    };
    let Some(at) = on_page(ui, page, x, y) else {
        return;
    };
    with(|p| {
        let Some(d) = p.notes.draft.as_mut() else {
            return;
        };
        let hand = matches!(d.kind, Kind::Pen | Kind::Marker);
        let Some(line) = d.lines.last_mut() else {
            return;
        };
        if !hand {
            line[1] = at;
        } else if line.last().is_none_or(|l| far(*l, at) > 0.8) {
            line.push(at);
        }
    });
    show_draft(ui);
}

fn far(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The button is let go: what was drawn becomes a comment.
fn up(ui: &AppWindow) {
    let Some(Some(tool)) = with(|p| p.notes.tool.clone()) else {
        return;
    };
    let drawn = with(|p| {
        let d = p.notes.draft.as_mut().filter(|d| d.down)?;
        d.down = false;
        Some((d.page, d.lines.last()?.clone(), d.turn))
    });
    let Some(Some((page, line, turn))) = drawn else {
        if tool.kind.on_words() {
            mark_picked(ui, tool.kind);
        }
        return;
    };
    if matches!(tool.kind, Kind::Pen | Kind::Marker) {
        let weak = ui.as_weak();
        slint::Timer::single_shot(PAUSE, move || {
            let same =
                with(|p| (p.notes.draft.as_ref()).is_some_and(|d| !d.down && d.turn == turn));
            if same == Some(true)
                && let Some(ui) = weak.upgrade()
            {
                write_draft(&ui);
            }
        });
        return;
    }
    with(|p| p.notes.draft = None);
    show_draft(ui);
    let (a, b) = (line[0], line[line.len() - 1]);
    let dragged = far(a, b) > 5.0 * pick::dot(page, size_of(page));
    let mut new = New {
        style: style_of(tool.kind),
        ..New::of(tool.kind, vec![vec![a, b]])
    };
    match (tool.kind, tool.stamp) {
        (Kind::Note, _) => {
            // The point of the sign is where was pressed.
            new.lines = vec![vec![a.map(|v| (v - 9.0).max(0.0))]];
            lay_down(ui);
            if add(ui, vec![(page, new)], true)
                && let Some((page, at)) = held()
            {
                note_list::write(ui, page, at, false);
            }
        }
        (Kind::Text, _) => {
            lay_down(ui);
            let wide = (b[0] - a[0]).abs();
            let drawn = dragged && wide > 20.0;
            let rtl = language().is_rtl();
            let x = match (drawn, rtl) {
                (true, true) => a[0].max(b[0]),
                (true, false) => a[0].min(b[0]),
                _ => a[0],
            };
            write_on(
                ui,
                Writing {
                    page,
                    kind: Kind::Text,
                    at: None,
                    from: [x, a[1].min(b[1])],
                    wide: drawn.then_some(wide),
                },
            );
        }
        (Kind::Stamp, Some(Stamp::Own)) => {
            lay_down(ui);
            write_on(
                ui,
                Writing {
                    page,
                    kind: Kind::Stamp,
                    at: None,
                    from: a,
                    wide: None,
                },
            );
        }
        (Kind::Stamp, stamp) => {
            let ratio = match stamp {
                Some(Stamp::Picture(data, ratio)) => {
                    new.picture = Some(data.as_ref().clone());
                    ratio
                }
                Some(Stamp::Words(text)) => {
                    new.text = text;
                    stamp_ratio(&new.text)
                }
                _ => return,
            };
            let place = match dragged {
                true => [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[0].max(b[0]),
                    a[1].max(b[1]),
                ],
                false => stamp_at(a, ratio, size_of(page), new.picture.is_some()),
            };
            new.lines = vec![vec![[place[0], place[1]], [place[2], place[3]]]];
            lay_down(ui);
            add(ui, vec![(page, new)], true);
        }
        _ if !dragged => {
            say(
                ui,
                &words("Drag on the page to draw it.", "اسحب على الصفحة لرسمه."),
            );
        }
        (kind, _) if kind.on_words() => {
            // A scan has no words to mark: the box itself is marked.
            let place = [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            ];
            new.lines = vec![corners(place).to_vec()];
            add(ui, vec![(page, new)], false);
        }
        _ => {
            lay_down(ui);
            add(ui, vec![(page, new)], true);
        }
    }
    focus(ui);
}

/// Where a stamp goes that is put at a point: around it, and on the page.
fn stamp_at(at: Point, ratio: f32, page: (f32, f32), picture: bool) -> [f32; 4] {
    // A picture is larger than words are.
    let mut tall = if picture { 3.0 * STAMP } else { STAMP };
    tall = tall.min(0.9 * page.0 / ratio).min(0.9 * page.1);
    let wide = tall * ratio;
    let x = (at[0] - wide / 2.0).clamp(0.0, (page.0 - wide).max(0.0));
    let y = (at[1] - tall / 2.0).clamp(0.0, (page.1 - tall).max(0.0));
    [x, y, x + wide, y + tall]
}

/// These tools are used once, so that what they made can be changed next.
fn lay_down(ui: &AppWindow) {
    with(|p| p.notes.tool = None);
    show(ui);
}

/// The strokes of the pen become a comment.
fn write_draft(ui: &AppWindow) -> bool {
    let drawn = with(|p| {
        let d = p.notes.draft.take()?;
        matches!(d.kind, Kind::Pen | Kind::Marker).then_some(d)
    });
    let Some(Some(d)) = drawn else { return true };
    let new = New {
        style: style_of(d.kind),
        ..New::of(d.kind, d.lines)
    };
    add(ui, vec![(d.page, new)], false)
}

/// Begins typing on the page.
fn write_on(ui: &AppWindow, w: Writing) {
    let text = with(|p| {
        let own = w.at.and_then(|at| p.notes.find(w.page, at));
        own.map(|c| (c.text.clone(), c.style.clone()))
    });
    let (text, style) = text
        .flatten()
        .unwrap_or_else(|| (String::new(), style_of(w.kind)));
    let size = size_of(w.page);
    // As large as the letters of the stamp will be.
    let letters = match w.kind {
        Kind::Stamp => STAMP * 0.62,
        _ => style.size,
    };
    let b = ui.global::<PdfBridge>();
    b.set_write_x(w.from[0] / size.0);
    b.set_write_y(w.from[1] / size.1);
    b.set_write_w(w.wide.unwrap_or(0.0) / size.0);
    b.set_write_size(letters / size.1);
    b.set_write_color(tint(style.color));
    b.set_write_text(text.into());
    b.set_write_end(language().is_rtl() && w.at.is_none());
    with(|p| {
        p.notes.held = None;
        p.notes.writing = Some(w);
    });
    show(ui);
    b.set_write_on(true);
    crate::window::raise_keyboard();
}

fn tint([r, g, b]: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

/// What was typed on the page goes into the file.
fn write_words(ui: &AppWindow) -> bool {
    let Some(Some(w)) = with(|p| p.notes.writing.take()) else {
        return true;
    };
    let b = ui.global::<PdfBridge>();
    b.set_write_on(false);
    let text = b.get_write_text().replace("\r\n", "\n");
    let text = text.trim_end().to_string();
    let done = if let Some(at) = w.at {
        let same = with(|p| p.notes.find(w.page, at).is_some_and(|c| c.text == text));
        if text.is_empty() || same == Some(true) {
            hold(ui, w.page, at);
            true
        } else {
            edit(ui, w.page, |d| {
                d.change(w.page + 1, at, &[Change::Text(text)])?;
                Ok(Some(at))
            })
        }
    } else if text.is_empty() {
        show(ui);
        true
    } else {
        let size = size_of(w.page);
        let style = style_of(w.kind);
        let place = if w.kind == Kind::Stamp {
            let from = w.from;
            stamp_at(from, stamp_ratio(&text), size, false)
        } else {
            let end = b.get_write_end();
            let (auto, tall) = text_box(&text, &style);
            // It breaks at the edge of the page.
            let room = if end { w.from[0] } else { size.0 - w.from[0] } - 6.0;
            let wide = w.wide.unwrap_or(auto).min(room).max(20.0);
            let tall = if wide < auto {
                hc_pdf::comments::text_height(&text, wide, &style)
            } else {
                tall
            };
            let l = if end { w.from[0] - wide } else { w.from[0] };
            [l, w.from[1], l + wide, w.from[1] + tall]
        };
        let new = New {
            text,
            style,
            ..New::of(
                w.kind,
                vec![vec![[place[0], place[1]], [place[2], place[3]]]],
            )
        };
        add(ui, vec![(w.page, new)], true)
    };
    focus(ui);
    done
}

/// Words of a comment are changed where they stand, or in the list.
fn write_held(ui: &AppWindow) {
    let found = with(|p| {
        let h = p.notes.held.as_ref()?;
        let c = p.notes.held_one()?;
        Some((h.page, h.at, c.kind, c.bounds, c.looks && !c.locked))
    });
    let Some(Some((page, at, kind, bounds, open))) = found else {
        return;
    };
    if kind != Kind::Text || !open {
        return note_list::write(ui, page, at, false);
    }
    super::allowed(ui, move |ui| {
        write_on(
            ui,
            Writing {
                page,
                kind,
                at: Some(at),
                from: [bounds[0], bounds[1]],
                wide: Some(bounds[2] - bounds[0]),
            },
        );
    });
}

/// A comment was pressed on its page (from 1).
fn press_one(ui: &AppWindow, page: i32, at: i32, x: f32, y: f32) {
    let (page, at) = (page.max(1) as usize - 1, at.max(0) as usize);
    if !finish(ui) || with(|p| p.notes.find(page, at).is_some()) != Some(true) {
        return;
    }
    reader::clear(ui);
    hold(ui, page, at);
    let size = size_of(page);
    let from = [x * size.0, y * size.1];
    with(|p| {
        if let Some(h) = p.notes.held.as_mut() {
            h.drag = Some(Drag {
                part: Part::Frame(Grip::Inside),
                from,
                now: from,
                moved: false,
            });
        }
    });
}

/// Where a comment can be pulled at besides its inside.
fn parts(c: &Comment, dot: f32, size: (f32, f32)) -> Vec<(Part, Point)> {
    if c.locked || c.kind.on_words() || c.kind == Kind::Note {
        return Vec::new();
    }
    if matches!(c.kind, Kind::Line | Kind::Arrow) && c.looks {
        let ends = c.lines.first().map(|l| l.iter().take(2).enumerate());
        return (ends.into_iter().flatten())
            .map(|(i, p)| (Part::End(i), *p))
            .collect();
    }
    (holding::grips(&corners(c.bounds), false, dot, size).into_iter())
        .filter(|(g, _)| *g != Grip::Turn)
        .map(|(g, p)| (Part::Frame(g), p))
        .collect()
}

/// What of a comment is under a point.
fn part_at(c: &Comment, p: Point, dot: f32, size: (f32, f32), near: f32) -> Option<Part> {
    let on = (parts(c, dot, size).into_iter())
        .map(|(part, at)| (part, far(at, p)))
        .filter(|(_, d)| *d <= near)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((part, _)) = on {
        return Some(part);
    }
    let inside = if c.kind.on_words() || matches!(c.kind, Kind::Line | Kind::Arrow) {
        (c.lines.iter()).any(|l| match c.kind.on_words() {
            true => holding::grip_at(&[l[0], l[1], l[2], l[3]], &[], p, near).is_some(),
            false => l
                .windows(2)
                .any(|w| holding::far(p, w[0], w[1]) <= near + c.style.width / 2.0),
        })
    } else {
        holding::grip_at(&corners(c.bounds), &[], p, near).is_some()
    };
    inside.then_some(Part::Frame(Grip::Inside))
}

/// What pulling a part of a comment does to it.
fn pulled(c: &Comment, part: Part, from: Point, to: Point) -> Option<Change> {
    if c.locked || c.kind.on_words() {
        return None;
    }
    let by = [to[0] - from[0], to[1] - from[1]];
    Some(match part {
        Part::End(i) => {
            let mut lines = c.lines.clone();
            let p = lines.first_mut()?.get_mut(i)?;
            *p = [p[0] + by[0], p[1] + by[1]];
            Change::Points(lines)
        }
        Part::Frame(Grip::Side(x, y)) => {
            let b = c.bounds;
            let free = matches!(c.kind, Kind::Box | Kind::Ellipse | Kind::Text);
            if x != 0 && y != 0 && !free {
                let frame = corners(b);
                let m = holding::pulled(&frame, Grip::Side(x, y), from, to);
                Change::Size(holding::around(&holding::placed(&frame, &m)))
            } else {
                let mut now = b;
                for (n, i) in [(x, 0), (y, 1)] {
                    match n {
                        -1 => now[i] = (b[i] + by[i]).min(b[i + 2] - LEAST),
                        1 => now[i + 2] = (b[i + 2] + by[i]).max(b[i] + LEAST),
                        _ => {}
                    }
                }
                Change::Size(now)
            }
        }
        Part::Frame(_) => Change::Move(by),
    })
}

/// A press on the frame of the picked comment, or in the room around it.
pub fn press_held(ui: &AppWindow, page: usize, x: f32, y: f32) {
    if !write_nudge(ui) {
        return;
    }
    let size = size_of(page);
    let at = [x * size.0, y * size.1];
    let dot = pick::dot(page, size);
    let near = pick::near(ui) * dot;
    let taken = with(|p| {
        let part = part_at(p.notes.held_one()?, at, dot, size, near)?;
        p.notes.held.as_mut()?.drag = Some(Drag {
            part,
            from: at,
            now: at,
            moved: false,
        });
        Some(())
    });
    if taken.flatten().is_none() {
        let_go(ui);
    }
}

/// The pointer goes on with the button down.
pub fn drag(ui: &AppWindow, page: usize, x: f32, y: f32) {
    let size = size_of(page);
    let least = 3.0 * pick::dot(page, size);
    with(|p| {
        let d = p.notes.held.as_mut()?.drag.as_mut()?;
        d.now = [x * size.0, y * size.1];
        d.moved |= far(d.from, d.now) > least;
        Some(())
    });
    show_held(ui);
}

/// The button is let go.
pub fn release(ui: &AppWindow) {
    let ended = with(|p| {
        let d = p.notes.held.as_mut()?.drag.take()?;
        let c = p.notes.held_one()?;
        let change = d.moved.then(|| pulled(c, d.part, d.from, d.now)).flatten();
        Some((change, d.moved, c.kind))
    });
    match ended.flatten() {
        Some((Some(by), ..)) => change(ui, vec![by]),
        // A note is there to be read.
        Some((None, false, Kind::Note)) => note_list::open(ui, true),
        _ => {}
    }
    show(ui);
    focus(ui);
}

/// See [`pick::hover`].
pub fn hover(ui: &AppWindow, page: usize, x: f32, y: f32) -> i32 {
    let size = size_of(page);
    let dot = pick::dot(page, size);
    let at = [x * size.0, y * size.1];
    let near = pick::near(ui) * dot;
    let part = with(|p| {
        let c = p.notes.held_one()?;
        let part = part_at(c, at, dot, size, near)?;
        Some((part, c.locked || c.kind.on_words()))
    });
    match part.flatten() {
        None | Some((_, true)) => 0,
        Some((Part::End(_), _)) => 8,
        Some((Part::Frame(Grip::Side(x, y)), _)) => match (x, y) {
            (_, 0) => 4,
            (0, _) => 6,
            _ if x == y => 5,
            _ => 7,
        },
        Some(_) => 3,
    }
}

fn nudge(ui: &AppWindow, x: f32, y: f32) {
    let to = with(|p| {
        let c = p.notes.held_one()?;
        if c.locked || c.kind.on_words() {
            return None;
        }
        let h = p.notes.held.as_mut()?;
        h.nudge = [h.nudge[0] + x, h.nudge[1] + y];
        Some(h.nudge)
    });
    show_held(ui);
    // Written once the keys rest, as for pictures.
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(600), move || {
        let same = with(|p| p.notes.held.as_ref().map(|h| h.nudge)).flatten() == to.flatten();
        if same && let Some(ui) = weak.upgrade() {
            write_nudge(&ui);
        }
    });
}

fn write_nudge(ui: &AppWindow) -> bool {
    let wanted = with(|p| {
        let h = p.notes.held.as_mut()?;
        let by = std::mem::take(&mut h.nudge);
        (by != [0.0; 2]).then_some((h.page, h.at, by))
    });
    let Some(Some((page, at, by))) = wanted else {
        return true;
    };
    if with(|p| p.may == super::May::Yes) != Some(true) {
        change(ui, vec![Change::Move(by)]);
        return true;
    }
    edit(ui, page, |d| {
        d.change(page + 1, at, &[Change::Move(by)])?;
        Ok(Some(at))
    })
}

/// Undo while something is not in the file yet. False when all is.
pub fn undo(ui: &AppWindow) -> bool {
    let had = with(|p| {
        let n = &mut p.notes;
        if let Some(h) = n.held.as_mut().filter(|h| h.nudge != [0.0; 2]) {
            h.nudge = [0.0; 2];
            return true;
        }
        if n.writing.take().is_some() {
            return true;
        }
        if let Some(d) = n.draft.as_mut() {
            d.lines.pop();
            if d.lines.is_empty() {
                n.draft = None;
            }
            return true;
        }
        false
    });
    let had = had == Some(true);
    if had {
        ui.global::<PdfBridge>()
            .set_write_on(with(|p| p.notes.writing.is_some()) == Some(true));
        show(ui);
    }
    had
}

/// A key while a comment is picked or a tool is out.
pub fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    use slint::platform::Key;
    if ctrl || !is_held() {
        return false;
    }
    let is = |k: Key| text == SharedString::from(k).as_str();
    let step = if shift { 10.0 } else { 1.0 };
    if is(Key::LeftArrow) {
        nudge(ui, -step, 0.0);
    } else if is(Key::RightArrow) {
        nudge(ui, step, 0.0);
    } else if is(Key::UpArrow) {
        nudge(ui, 0.0, -step);
    } else if is(Key::DownArrow) {
        nudge(ui, 0.0, step);
    } else if is(Key::Delete) || is(Key::Backspace) {
        act(ui, "note-delete");
    } else if is(Key::Return) {
        write_held(ui);
    } else {
        return false;
    }
    true
}

pub(super) fn delete(ui: &AppWindow, page: usize, at: usize) {
    super::allowed(ui, move |ui| {
        if edit(ui, page, |d| d.delete(page + 1, &[at]).map(|()| None)) {
            focus(ui);
        }
    });
}

/// The stamps that are there to choose from.
fn stamps() -> Vec<&'static str> {
    let mut all = vec!["APPROVED", "DRAFT", "CONFIDENTIAL"];
    if language() == Language::Arabic {
        all.splice(0..0, ["معتمد", "مسودة", "سري"]);
    }
    all
}

/// A button or a menu's line for comments. False when it is not for them.
pub fn act(ui: &AppWindow, id: &str) -> bool {
    if let Some(kind) = id.strip_prefix("note:").and_then(Kind::from_name) {
        take(ui, Tool { kind, stamp: None });
        return true;
    }
    let stamp = |stamp: Stamp| Tool {
        kind: Kind::Stamp,
        stamp: Some(stamp),
    };
    let Some((name, value)) = id.split_once(':') else {
        match id {
            "note-delete" => {
                if let Some((page, at)) = held() {
                    write_nudge(ui);
                    delete(ui, page, at);
                }
            }
            "note-write" => write_held(ui),
            "write-done" => {
                write_words(ui);
            }
            "note-done" => {
                put_away(ui);
                focus(ui);
            }
            "note-list" => note_list::toggle(ui),
            _ => return false,
        }
        return true;
    };
    let look = match (name, value) {
        ("stamp", "own") => {
            take(ui, stamp(Stamp::Own));
            return true;
        }
        ("stamp", "picture") => {
            pick::pick_picture(ui, move |ui, data| match picture_size(&data) {
                Some((w, h)) => take(ui, stamp(Stamp::Picture(Arc::new(data), w / h))),
                None => say(
                    ui,
                    &words("This picture cannot be read.", "تتعذّر قراءة هذه الصورة."),
                ),
            });
            return true;
        }
        ("stamp", words) => {
            take(ui, stamp(Stamp::Words(words.into())));
            return true;
        }
        ("note-color", c) => pick::color(c).map(Change::Color),
        ("note-fill", c) => Some(Change::Fill(pick::color(c))),
        ("note-thick", n) => n.parse().ok().map(Change::Width),
        ("note-size", n) => n.parse().ok().map(Change::TextSize),
        ("note-cover", n) => (n.parse::<f32>().ok()).map(|n| Change::Cover(n / 100.0)),
        _ => return false,
    };
    let kind = with(|p| p.notes.kind()).flatten();
    if let (Some(look), Some(kind)) = (look, kind) {
        // Strokes that are drawn already keep the look they had.
        if !write_draft(ui) || !write_nudge(ui) {
            return true;
        }
        remember(kind, &look);
        if is_held() {
            change(ui, vec![look]);
        } else {
            show(ui);
        }
        focus(ui);
    }
    true
}

/// Width and height of a picture file.
fn picture_size(data: &[u8]) -> Option<(f32, f32)> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    (w > 0 && h > 0).then_some((w as f32, h as f32))
}

/// Which of the looks a kind has: color, fill, thickness, transparency and
/// size of the words.
fn has(kind: Kind) -> [bool; 5] {
    use Kind::*;
    match kind {
        Highlight | Underline | StrikeOut | Squiggly | Note => [true, false, false, true, false],
        Stamp => [true, false, false, true, false],
        Text => [true, true, true, true, true],
        Pen | Marker | Line | Arrow | Polyline => [true, false, true, true, false],
        Box | Ellipse | Polygon => [true, true, true, true, false],
        Other => [false; 5],
    }
}

/// The colours of highlighters come first where something is marked.
const BRIGHT: [&str; 4] = ["FFDC00", "92D050", "00B0F0", "FF8AC4"];

/// What a menu of the Comment tab offers; empty for other buttons.
pub fn menu(kind: &str) -> Vec<WordItem> {
    let lang = language();
    let item = |id: String, label: String, on: bool| WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    };
    if kind == "stamp" {
        let own = [
            ("own", words("Your own words", "كلماتك")),
            ("picture", words("A picture", "صورة")),
        ];
        return (stamps().into_iter())
            .map(|s| (s, s.to_string()))
            .chain(own)
            .map(|(id, label)| item(format!("stamp:{id}"), label, false))
            .collect();
    }
    if !kind.starts_with("note-") {
        return Vec::new();
    }
    let found = with(|p| {
        let held = p.notes.held_one().map(|c| c.style.clone());
        Some((p.notes.kind()?, held))
    });
    let Some(Some((of, style))) = found else {
        return Vec::new();
    };
    let style = style.unwrap_or_else(|| style_of(of));
    let same = |a: f32, b: f32| (a - b).abs() < 0.05;
    match kind {
        "note-color" | "note-fill" => {
            let none = (kind == "note-fill").then_some("none");
            let bright =
                matches!(of, Kind::Highlight | Kind::Marker | Kind::Note) || kind == "note-fill";
            let rest = COLORS.iter().chain(&["FFFFFF"]).copied();
            (none.into_iter())
                .chain(bright.then_some(BRIGHT).into_iter().flatten())
                .chain(rest.filter(|c| !bright || !BRIGHT.contains(c)))
                .take(16)
                .map(|c| WordItem {
                    color: match c {
                        "none" => swatch(0xFF_FFFF),
                        c => swatch(u32::from_str_radix(c, 16).unwrap_or(0)),
                    },
                    ..item(format!("{kind}:{c}"), colours::name(c, lang), false)
                })
                .collect()
        }
        "note-thick" => {
            let all: &[f32] = match of {
                Kind::Marker => &[4.0, 8.0, 11.0, 14.0, 18.0, 24.0, 32.0],
                Kind::Text => &[0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0],
                _ => &[0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0],
            };
            (all.iter())
                .map(|n| {
                    let label = match *n {
                        0.0 => words("No line", "بلا خط"),
                        n => format!("{n}"),
                    };
                    item(format!("note-thick:{n}"), label, same(style.width, *n))
                })
                .collect()
        }
        "note-cover" => [100, 75, 50, 25, 10]
            .into_iter()
            .map(|n| {
                let on = (style.cover * 100.0 - n as f32).abs() < 1.0;
                item(format!("note-cover:{n}"), format!("{}%", 100 - n), on)
            })
            .collect(),
        "note-size" => [
            8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0, 36.0, 48.0,
        ]
        .into_iter()
        .map(|n: f32| {
            item(
                format!("note-size:{n}"),
                format!("{n}"),
                same(style.size, n),
            )
        })
        .collect(),
        _ => Vec::new(),
    }
}

/// The boxes along a line on which it can be pressed.
fn along(points: &[Point], near: f32, out: &mut Vec<[f32; 4]>) {
    let long: f32 = points.windows(2).map(|w| far(w[0], w[1])).sum();
    // Not thousands of them for a long scribble.
    let step = (1.5 * near).max(long / 150.0);
    let mut left = 0.0;
    let mut put = |p: Point| out.push([p[0] - near, p[1] - near, p[0] + near, p[1] + near]);
    for w in points.windows(2) {
        let d = far(w[0], w[1]);
        while left < d {
            let t = left / d;
            put([
                w[0][0] + t * (w[1][0] - w[0][0]),
                w[0][1] + t * (w[1][1] - w[0][1]),
            ]);
            left += step;
        }
        left -= d;
    }
    if let Some(p) = points.last() {
        put(*p);
    }
}

/// Where a comment can be pressed on its page: only on what is seen of it,
/// so that text inside a drawn box can still be picked.
fn places(c: &Comment, near: f32) -> Vec<[f32; 4]> {
    let b = c.bounds;
    let near = near + c.style.width / 2.0;
    let mut out = Vec::new();
    match c.kind {
        k if k.on_words() => out.extend(c.lines.iter().map(|l| holding::around(l))),
        Kind::Box if c.style.fill.is_none() => {
            let f = corners(b);
            along(&[f[0], f[1], f[2], f[3], f[0]], near, &mut out);
        }
        Kind::Ellipse if c.style.fill.is_none() => {
            let round: Vec<Point> = (0..=36)
                .map(|i| {
                    let (s, k) = (i as f32 * 10.0).to_radians().sin_cos();
                    let (x, y) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                    [x + k * (b[2] - b[0]) / 2.0, y + s * (b[3] - b[1]) / 2.0]
                })
                .collect();
            along(&round, near, &mut out);
        }
        Kind::Pen | Kind::Marker | Kind::Line | Kind::Arrow | Kind::Polyline => {
            (c.lines.iter()).for_each(|l| along(l, near, &mut out));
        }
        Kind::Polygon if c.style.fill.is_none() => {
            for l in &c.lines {
                let mut l = l.clone();
                l.extend(l.first().copied());
                along(&l, near, &mut out);
            }
        }
        _ => out.push(b),
    }
    out
}

/// The places to press for the comments near the view.
fn hots(ui: &AppWindow) -> Vec<PdfHot> {
    let work = at_work();
    let current = with_state(|s| s.current);
    let room = pick::near(ui) / 2.0;
    let found = with(|p| {
        if p.on {
            return Vec::new();
        }
        let list = p.notes.read.as_ref().map(|r| &r.list[..]);
        (list.unwrap_or_default().iter())
            .filter(|c| c.page.abs_diff(current + 1) <= 3 && !c.hidden)
            .filter(|c| c.answers.is_none() && (work || c.kind == Kind::Note))
            .cloned()
            .collect::<Vec<_>>()
    });
    let mut out = Vec::new();
    for c in found.unwrap_or_default() {
        let size = size_of(c.page - 1);
        // Pressing a sign that goes with another comment picks that one.
        let at = c.part_of.unwrap_or(c.at);
        let places = places(&c, room * pick::dot(c.page - 1, size));
        out.extend(places.into_iter().map(|[l, t, r, b]| PdfHot {
            page: c.page as i32,
            at: at as i32,
            x: l / size.0,
            y: t / size.1,
            w: (r - l) / size.0,
            h: (b - t) / size.1,
        }));
    }
    out
}

/// What is being drawn, on a drawing 1000 wide.
fn show_draft(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    let drawn = with(|p| {
        let d = p.notes.draft.as_ref()?;
        Some((d.page, d.kind, d.lines.clone()))
    });
    let Some(Some((page, kind, lines))) = drawn else {
        b.set_draft("".into());
        return;
    };
    let size = size_of(page);
    let k = 1000.0 / size.0;
    let style = style_of(kind);
    let to = |p: Point| format!("{:.1} {:.1} ", p[0] * k, p[1] * k);
    let line = |points: &[Point], closed: bool| {
        let mut out = String::new();
        for (i, p) in points.iter().enumerate() {
            out.push(if i == 0 { 'M' } else { 'L' });
            out.push_str(&to(*p));
        }
        if let [one] = points {
            out.push_str(&format!("L{}", to([one[0] + 0.1, one[1]])));
        }
        if closed {
            out.push_str("Z ");
        }
        out
    };
    let mut out = String::new();
    let (mut wide, mut cover) = (style.width.max(0.5), style.cover);
    let mut fill = style.fill;
    for l in &lines {
        let (a, z) = (l[0], l[l.len() - 1]);
        let [x0, y0, x1, y1] = holding::around(&[a, z]);
        match kind {
            Kind::Pen => out.push_str(&line(l, false)),
            Kind::Marker => {
                out.push_str(&line(l, false));
                cover *= 0.5;
            }
            Kind::Line => out.push_str(&line(l, false)),
            Kind::Arrow => {
                out.push_str(&line(l, false));
                let long = (4.0 * style.width + 4.0).min(far(a, z));
                let turn = (a[1] - z[1]).atan2(a[0] - z[0]);
                let side = |by: f32| {
                    let (s, c) = (turn + by).sin_cos();
                    [z[0] + long * c, z[1] + long * s]
                };
                out.push_str(&line(&[side(0.5), z, side(-0.5)], false));
            }
            Kind::Ellipse => {
                let (rx, ry) = ((x1 - x0) / 2.0 * k, (y1 - y0) / 2.0 * k);
                if rx > 0.1 && ry > 0.1 {
                    let y = (y0 + y1) / 2.0;
                    let half = format!("A{rx:.1} {ry:.1} 0 1 1 ");
                    out.push_str(&format!(
                        "M{}{half}{}{half}{}Z ",
                        to([x0, y]),
                        to([x1, y]),
                        to([x0, y])
                    ));
                }
            }
            Kind::Note => {}
            _ => {
                out.push_str(&line(&corners([x0, y0, x1, y1]), true));
                if kind.on_words() {
                    fill = Some(style.color);
                    cover = 0.4;
                }
                if matches!(kind, Kind::Text | Kind::Stamp) {
                    wide = 1.0;
                }
            }
        }
    }
    b.set_draft(out.into());
    b.set_draft_wide(wide * k);
    b.set_draft_color(tint(style.color));
    b.set_draft_fill(match fill {
        Some(c) if !matches!(kind, Kind::Pen | Kind::Marker | Kind::Line | Kind::Arrow) => tint(c),
        _ => slint::Color::from_argb_u8(0, 0, 0, 0),
    });
    b.set_draft_cover(cover);
    b.set_draft_tall(1000.0 * size.1 / size.0);
    super::show_place(ui);
}

/// The frame of the picked comment.
pub fn show_held(ui: &AppWindow) {
    if with(|p| p.changing) == Some(true) {
        return;
    }
    let b = ui.global::<PdfBridge>();
    let found = with(|p| {
        let h = p.notes.held.as_ref()?;
        let c = p.notes.held_one()?.clone();
        let mut change = (h.nudge != [0.0; 2]).then_some(Change::Move(h.nudge));
        let mut pulling = change.is_some();
        if let Some(d) = h.drag.as_ref().filter(|d| d.moved) {
            change = pulled(&c, d.part, d.from, d.now);
            pulling = true;
        }
        Some((h.page, c, change, pulling))
    });
    let Some((page, mut c, change, pulling)) = found.flatten() else {
        b.set_noted(false);
        return;
    };
    let size = size_of(page);
    let dot = pick::dot(page, size);
    let still = corners(c.bounds);
    let mut ghost = None;
    match change {
        Some(Change::Move([x, y])) => {
            let go = |p: &mut Point| *p = [p[0] + x, p[1] + y];
            c.lines.iter_mut().flatten().for_each(go);
            let [l, t, r, d] = c.bounds;
            c.bounds = [l + x, t + y, r + x, d + y];
            ghost = Some(corners(c.bounds));
        }
        Some(Change::Size(to)) => {
            c.bounds = to;
            // Words are set anew in their box, not stretched.
            ghost = (c.kind != Kind::Text).then(|| corners(to));
        }
        Some(Change::Points(lines)) => {
            c.bounds = holding::around(&lines.concat());
            c.lines = lines;
        }
        _ => {}
    }
    let now = corners(c.bounds);
    let mut lines = String::new();
    if c.kind.on_words() {
        for l in &c.lines {
            let around = corners(holding::around(l));
            lines.push_str(&pick::outline(&holding::wider(&around, 1.5 * dot), size));
        }
    } else if matches!(c.kind, Kind::Line | Kind::Arrow) {
        for l in &c.lines {
            let flat: Vec<f32> = (l.iter())
                .flat_map(|p| [p[0] / size.0, p[1] / size.1])
                .collect();
            lines.push_str(&super::path(&flat, 1000.0 * size.1 / size.0, false));
        }
    } else {
        lines = pick::outline(&holding::wider(&now, 3.0 * dot), size);
    }
    let knobs = (parts(&c, dot, size).into_iter())
        .map(|(part, at)| (at, matches!(part, Part::End(_))))
        .collect();
    pick::show_frame(
        ui,
        &Shown {
            page,
            size,
            still,
            now,
            ghost,
            lines,
            knobs,
            pulling,
        },
    );
    b.set_noted(true);
}

/// Hands everything about comments to the window.
pub(super) fn show_all(ui: &AppWindow) {
    if with(|p| p.changing) == Some(true) {
        return;
    }
    ask(ui);
    let b = ui.global::<PdfBridge>();
    let state = with(|p: &mut PdfState| {
        let tool = p.notes.tool.as_ref().map(|t| t.kind);
        let held = p.notes.held_one().map(|c| (c.looks && !c.locked, c.locked));
        (tool, held, p.notes.kind(), p.notes.writing.is_some())
    });
    let (tool, held, kind, writing) = state.unwrap_or_default();
    b.set_note_tool(match tool {
        Some(Kind::Stamp) => "stamp".into(),
        Some(k) => format!("note:{}", k.name()).into(),
        None if super::placed::is_out() => "pdf:links".into(),
        None => SharedString::new(),
    });
    b.set_note_words(tool.is_some_and(Kind::on_words));
    let looks = held.is_none_or(|h| h.0);
    let has = kind.map(has).unwrap_or_default().map(|h| h && looks);
    b.set_can_color(has[0]);
    b.set_can_fill(has[1]);
    b.set_can_thick(has[2]);
    b.set_can_cover(has[3]);
    b.set_can_size(has[4]);
    b.set_can_remove(held.is_some_and(|h| !h.1));
    if !writing {
        b.set_write_on(false);
    }
    show_hots(ui);
    show_draft(ui);
    note_list::show(ui);
}

/// The places to press follow the pages in view.
pub(super) fn show_hots(ui: &AppWindow) {
    let now = hots(ui);
    // One that is pressed must stay while it is.
    if HOTS.with_borrow(|had| *had == now) {
        return;
    }
    HOTS.set(now.clone());
    ui.global::<PdfBridge>()
        .set_hots(ModelRc::new(VecModel::from(now)));
}

/// The Comment tab, from "All tools".
pub fn start(ui: &AppWindow) {
    crate::marking::leave(ui);
    if super::is_on() {
        super::set_on(ui, false);
    }
    ribbon::refresh(ui);
    ribbon::go(ui, "Comment");
    show(ui);
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    let w = ui.as_weak();
    b.on_note_pressed(move |page, at, x, y| press_one(&w.unwrap(), page, at, x, y));
    let w = ui.as_weak();
    b.on_note_opened(move || write_held(&w.unwrap()));
    let w = ui.as_weak();
    b.on_draw_down(move |x, y| {
        let ui = w.unwrap();
        if !super::placed::down(&ui, x, y) {
            down(&ui, x, y);
        }
    });
    let w = ui.as_weak();
    b.on_draw_moved(move |x, y| {
        let ui = w.unwrap();
        if !super::placed::moved(&ui, x, y) {
            moved(&ui, x, y);
        }
    });
    let w = ui.as_weak();
    b.on_draw_up(move || {
        let ui = w.unwrap();
        if !super::placed::up(&ui) {
            up(&ui);
        }
    });
    let w = ui.as_weak();
    b.on_draw_word(move |x, y| {
        let ui = w.unwrap();
        let marks = with(|p| p.notes.tool.as_ref().is_some_and(|t| t.kind.on_words()));
        let view = ui.get_view_width();
        if marks == Some(true)
            && let Some((page, fx, fy)) = with_state(|s| reader::page_at(s, x, y, view))
        {
            reader::pick_word(&ui, page as i32 + 1, fx, fy);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_edit::{note_list, pick};
    use slint::Model;

    /// The app with a page of 200 by 100 points that is as large on the
    /// screen, nothing being edited.
    fn app(name: &str) -> AppWindow {
        let ui = pick::tests::open(name);
        note_list::wire(&ui);
        with_state(|s| s.settings.name = "Sam".into());
        with(|p| p.on = false);
        ready();
        ui
    }

    /// The comments are read now, not later.
    fn ready() {
        let file = with(|p| p.file().to_path_buf()).unwrap();
        with(|p| p.notes.read = Some(open(file)));
    }

    fn all() -> Vec<Comment> {
        with(|p| p.notes.read.as_ref().unwrap().list.clone()).unwrap()
    }

    /// A drag with the tool that is out, by points of the page.
    fn draw(ui: &AppWindow, from: Point, to: Point) {
        let view = ui.get_view_width();
        let [left, top, w, _] = with_state(|s| reader::page_place(s, 0, view)).unwrap();
        let times = w / 200.0;
        down(ui, left + from[0] * times, top + from[1] * times);
        moved(ui, left + to[0] * times, top + to[1] * times);
        up(ui);
    }

    fn rows(ui: &AppWindow) -> Vec<(i32, String, String)> {
        let rows = ui.global::<PdfBridge>().get_list();
        (rows.iter())
            .map(|r| (r.kind, r.name.to_string(), r.text.to_string()))
            .collect()
    }

    #[test]
    fn a_box_is_drawn_colored_moved_and_undone() {
        let ui = app("drawn.pdf");
        let b = ui.global::<PdfBridge>();
        assert!(act(&ui, "note:box"));
        assert_eq!(b.get_note_tool(), "note:box");
        draw(&ui, [20.0, 30.0], [80.0, 70.0]);
        // The tool is laid down, and the new box is picked.
        assert_eq!(b.get_note_tool(), "");
        assert!(b.get_noted() && b.get_can_fill() && !b.get_can_size());
        let list = all();
        assert_eq!((list.len(), list[0].kind), (1, Kind::Box));
        assert_eq!(list[0].author, "Sam");

        assert!(act(&ui, "note-color:0070C0"));
        assert_eq!(all()[0].style.color, [0x00, 0x70, 0xC0]);
        let had = all()[0].bounds;
        press_held(&ui, 0, 0.25, 0.5);
        drag(&ui, 0, 0.30, 0.6);
        release(&ui);
        let now = all()[0].bounds;
        assert!((now[0] - had[0] - 10.0).abs() < 0.6, "{had:?} {now:?}");
        assert!((now[1] - had[1] - 10.0).abs() < 0.6, "{had:?} {now:?}");
        assert!(with(|p| p.unsaved()).unwrap());

        for _ in 0..3 {
            crate::pdf_edit::act(&ui, "undo");
        }
        assert!(!with(|p| p.unsaved()).unwrap());
        assert!(!is_held() && !b.get_noted());
        ready();
        assert!(all().is_empty());
        // The next one begins with the color chosen last.
        act(&ui, "note:box");
        draw(&ui, [20.0, 30.0], [80.0, 70.0]);
        assert_eq!(all()[0].style.color, [0x00, 0x70, 0xC0]);
        assert!(act(&ui, "note-delete"));
        assert!(all().is_empty() && !is_held());
    }

    #[test]
    fn a_note_is_written_answered_found_and_deleted_in_the_list() {
        let ui = app("noted.pdf");
        let b = ui.global::<PdfBridge>();
        act(&ui, "note:note");
        draw(&ui, [150.0, 60.0], [150.0, 60.0]);
        // The list opens for its words, which belong to the same step.
        assert!(b.get_list_open());
        b.set_list_text("Check this date".into());
        assert!(note_list::finish(&ui));
        assert_eq!(all()[0].text, "Check this date");
        assert_eq!(with(|p| p.at), Some(1));

        note_list::write(&ui, 0, 0, true);
        b.set_list_text("It was the 4th".into());
        b.invoke_list_act("keep".into(), 1, 0);
        let list = all();
        assert_eq!((list.len(), list[1].answers), (2, Some(0)));
        // An answer left empty adds nothing.
        note_list::write(&ui, 0, 0, true);
        b.set_list_text("".into());
        assert!(note_list::finish(&ui));
        assert_eq!(all().len(), 2);

        act(&ui, "note:line");
        draw(&ui, [10.0, 10.0], [90.0, 20.0]);
        // In the order of the page, answers under what they answer.
        let kinds: Vec<i32> = rows(&ui).iter().map(|r| r.0).collect();
        assert_eq!(kinds, [0, 1, 1, 2]);
        assert_eq!(rows(&ui)[3].2, "It was the 4th");
        b.invoke_look_for("THE 4TH".into());
        assert_eq!(rows(&ui).len(), 3);
        assert!(b.get_list_count().contains('1') && b.get_list_count().contains('2'));
        b.invoke_look_for("".into());
        b.invoke_narrow("group:drawings".into());
        assert_eq!(rows(&ui).len(), 2);
        b.invoke_narrow("all".into());

        // Deleting a comment takes its answers along.
        b.invoke_list_act("delete".into(), 1, 0);
        let left = all();
        assert_eq!((left.len(), left[0].kind), (1, Kind::Line));
    }

    #[test]
    fn a_stamp_and_a_text_box_are_put_on_the_page() {
        let ui = app("stamped.pdf");
        let b = ui.global::<PdfBridge>();
        act(&ui, "stamp:APPROVED");
        draw(&ui, [100.0, 50.0], [100.0, 50.0]);
        assert_eq!(
            (all()[0].kind, all()[0].text.as_str()),
            (Kind::Stamp, "APPROVED")
        );
        act(&ui, "note:text");
        draw(&ui, [20.0, 20.0], [20.0, 20.0]);
        assert!(b.get_write_on());
        b.set_write_text("Add a map".into());
        // Another tab, a save and the like keep what is typed.
        assert!(crate::pdf_edit::finish(&ui));
        assert!(!b.get_write_on());
        assert_eq!(
            (all()[1].kind, all()[1].text.as_str()),
            (Kind::Text, "Add a map")
        );
        // One without words is not made.
        act(&ui, "note:text");
        draw(&ui, [20.0, 60.0], [20.0, 60.0]);
        act(&ui, "write-done");
        assert_eq!(all().len(), 2);
    }
}
