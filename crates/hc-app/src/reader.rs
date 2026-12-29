//! Reading a PDF in the window: finding words, picking and copying text,
//! links, the contents list and the keys that move through the pages.
//!
//! The PDF thread reads each page's letters once, when the page is first
//! drawn; picking then works on those without asking the thread again.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use hc_pdf::extract::Letter;
use hc_pdf::look::{self, Found, Link, Target};
use hc_ui::Language;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, ContentsItem, ReadBox, ReadBridge};
use crate::{GAP, Job, KEEP, State, go_to, language, refresh_view, with_state};

/// Space left of a page that is wider than the window (matches `app.slint`).
const SIDE: f32 = 16.0;
/// How far an arrow key moves, in logical pixels.
const LINE: f32 = 56.0;

fn words(lang: Language, english: &'static str, arabic: &'static str) -> &'static str {
    match lang {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// What the PDF thread read of a page.
pub struct PageRead {
    pub letters: Vec<Letter>,
    pub links: Vec<Link>,
    /// The page is a scan.
    pub scan: bool,
}

/// A letter of the file: its page (from 0) and its place among the page's
/// letters.
type Spot = (usize, usize);

/// The reader's part of the window's state.
#[derive(Default)]
pub struct Reading {
    /// Pages read, and pages asked for.
    read: HashMap<usize, Rc<PageRead>>,
    asked: HashSet<usize>,
    /// The text searched for, where it was found, and which one is in view.
    what: String,
    /// Counts searches, so answers to an earlier one are dropped.
    search: u64,
    found: Vec<Found>,
    at: Option<usize>,
    searching: bool,
    /// Picked text: where the picking began and where it is now.
    picked: Option<(Spot, Spot)>,
    /// Where the pointer went down.
    down: Option<Spot>,
    moved: bool,
}

impl Reading {
    /// Pages still to be read, out of `wanted`; they count as asked for.
    pub fn missing(&mut self, wanted: &[usize]) -> Vec<usize> {
        (wanted.iter().copied())
            .filter(|p| self.asked.insert(*p))
            .collect()
    }

    /// Forgets the letters of pages far from `current`.
    pub fn keep_near(&mut self, current: usize) {
        self.read.retain(|p, _| p.abs_diff(current) <= KEEP);
        self.asked.retain(|p| p.abs_diff(current) <= KEEP);
    }

    /// The picked letters, first to last.
    fn ends(&self) -> Option<(Spot, Spot)> {
        self.picked.map(|(a, b)| (a.min(b), a.max(b)))
    }

    /// The picked part of a page with `count` letters.
    fn part(&self, page: usize, count: usize) -> Option<Range<usize>> {
        let (from, to) = self.ends()?;
        if page < from.0 || page > to.0 {
            return None;
        }
        let start = if page == from.0 { from.1 } else { 0 };
        let end = if page == to.0 {
            (to.1.saturating_add(1)).min(count)
        } else {
            count
        };
        (start < end).then_some(start..end)
    }
}

/// How the pages lie: left edge, top, width and height of a page, in
/// logical pixels from the top left of all pages.
pub fn page_place(s: &State, page: usize, view: f32) -> Option<[f32; 4]> {
    let item = s.pages.row_data(page)?;
    let top: f32 = (0..page)
        .filter_map(|p| s.pages.row_data(p))
        .map(|p| p.h + GAP)
        .sum();
    let across = view.max(item.w + 2.0 * SIDE);
    let left = ((across - item.w) / 2.0).max(SIDE);
    Some([left, top + GAP / 2.0, item.w, item.h])
}

/// The page at a point (from the top left of all pages) and the point on
/// it, in fractions of the page.
pub fn page_at(s: &State, x: f32, y: f32, view: f32) -> Option<(usize, f32, f32)> {
    let mut top = 0.0;
    let count = s.pages.row_count();
    for page in 0..count {
        let item = s.pages.row_data(page)?;
        if y < top + item.h + GAP || page + 1 == count {
            let left = ((view.max(item.w + 2.0 * SIDE) - item.w) / 2.0).max(SIDE);
            return Some((
                page,
                (x - left) / item.w.max(1.0),
                (y - top - GAP / 2.0) / item.h.max(1.0),
            ));
        }
        top += item.h + GAP;
    }
    None
}

/// Moves the pages so that the point `(x, y)` from the top left of all
/// pages is at `(vx, vy)` in the view, as far as the pages reach.
fn show_at(ui: &AppWindow, x: f32, y: f32, vx: f32, vy: f32) {
    let (vw, vh) = (ui.get_view_width(), ui.get_view_height());
    let (across, down) = with_state(|s| {
        let widest = s.pages.iter().map(|p| p.w).fold(0.0, f32::max);
        let tall: f32 = s.pages.iter().map(|p| p.h + GAP).sum();
        (vw.max(widest + 2.0 * SIDE), tall)
    });
    let left = (x - vx).clamp(0.0, (across - vw).max(0.0));
    let top = (y - vy).clamp(0.0, (down - vh).max(0.0));
    ui.set_scroll_x(-left);
    ui.set_scroll_y(-top);
    with_state(|s| s.scroll = top);
    refresh_view(ui);
}

/// Runs `change` (a new zoom, a new window width) and keeps the point of
/// the page at `(vx, vy)` in the view where it is.
pub fn hold_place(ui: &AppWindow, vx: f32, vy: f32, change: impl FnOnce(&AppWindow)) {
    let view = ui.get_view_width();
    let (x, y) = (vx - ui.get_scroll_x(), vy - ui.get_scroll_y());
    let point = with_state(|s| page_at(s, x, y, view));
    change(ui);
    let place = point.and_then(|(page, fx, fy)| {
        let [left, top, w, h] = with_state(|s| page_place(s, page, ui.get_view_width()))?;
        Some((left + fx * w, top + fy * h))
    });
    if let Some((x, y)) = place {
        show_at(ui, x, y, vx, vy);
    }
}

/// A file was closed or another opened.
pub fn reset(ui: &AppWindow, on: bool) {
    with_state(|s| {
        s.reading = Reading {
            search: s.reading.search + 1,
            ..Reading::default()
        };
    });
    let b = ui.global::<ReadBridge>();
    b.set_on(on);
    b.set_bar(0);
    b.set_contents(ModelRc::default());
    b.set_pages(with_state(|s| s.sizes.len()) as i32);
    ui.set_scroll_x(0.0);
    show(ui);
}

/// The same file changed: what was found and picked is let go, the search
/// bar stays.
pub fn refreshed(ui: &AppWindow) {
    let what = with_state(|s| s.reading.what.clone());
    let bar = ui.global::<ReadBridge>().get_bar();
    let (x, y) = (ui.get_scroll_x(), ui.get_scroll_y());
    reset(ui, true);
    ui.set_scroll_x(x);
    ui.set_scroll_y(y);
    ui.global::<ReadBridge>().set_bar(bar);
    if !what.is_empty() {
        search(ui, &what);
    }
}

/// The PDF thread read a page.
pub fn page_read(ui: &AppWindow, generation: u64, page: usize, read: PageRead) {
    let ours = with_state(|s| {
        if s.generation != generation {
            return false;
        }
        if s.picture.len() <= page {
            s.picture.resize(page + 1, false);
        }
        s.picture[page] = read.scan;
        s.reading.read.insert(page, Rc::new(read));
        true
    });
    if ours {
        crate::update_page_label(ui);
        show(ui);
    }
}

/// Reads the file's bookmarks on a thread of their own: long files take a
/// moment, and the pages show without them.
pub fn read_contents(ui: &AppWindow, generation: u64, path: std::path::PathBuf) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let list = std::fs::read(&path)
            .ok()
            .and_then(|bytes| hc_pdf::structure::bookmarks(&bytes).ok())
            .unwrap_or_default();
        if list.is_empty() {
            return;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if with_state(|s| s.generation) != generation {
                return;
            }
            let items: Vec<ContentsItem> = list
                .into_iter()
                .map(|b| ContentsItem {
                    title: b.title.into(),
                    level: b.level as i32,
                    page: b.page as i32 - 1,
                })
                .collect();
            ui.global::<ReadBridge>()
                .set_contents(ModelRc::new(VecModel::from(items)));
        });
    });
}

/// Brings a place on a page (its share of the page's height) to the top of
/// the view.
pub fn go_to_place(ui: &AppWindow, page: usize, y: f32) {
    let view = ui.get_view_width();
    let place = with_state(|s| {
        let last = page_place(s, s.pages.row_count().checked_sub(1)?, view)?;
        Some((page_place(s, page, view)?, last[1] + last[3] + GAP / 2.0))
    });
    if let Some(([_, top, _, h], all)) = place {
        let most = (all - ui.get_view_height()).max(0.0);
        let to = (top + y * h - GAP).clamp(0.0, most);
        ui.set_scroll_y(-to);
        with_state(|s| s.scroll = to);
        crate::refresh_view(ui);
    }
}

/// Shows what is found and picked on the pages near the view.
fn show(ui: &AppWindow) {
    let view = ui.get_view_width();
    let mut boxes = Vec::new();
    let mut ends: Option<([f32; 2], [f32; 2])> = None;
    let picked = with_state(|s| {
        let r = &s.reading;
        let mut add = |page: usize, areas: &[[f32; 4]], kind: i32| {
            boxes.extend(areas.iter().map(|a| ReadBox {
                page: page as i32 + 1,
                x: a[0],
                y: a[1],
                w: a[2] - a[0],
                h: a[3] - a[1],
                kind,
            }));
        };
        let near = |page: usize| page.abs_diff(s.current) <= KEEP;
        for (i, f) in r.found.iter().enumerate() {
            if near(f.page - 1) {
                add(f.page - 1, &f.areas, i32::from(r.at == Some(i)));
            }
        }
        let place = |page: usize, x: f32, y: f32| {
            let [left, top, w, h] = page_place(s, page, view)?;
            Some([left + x * w, top + y * h])
        };
        for (&page, read) in &r.read {
            let Some(part) = r.part(page, read.letters.len()) else {
                continue;
            };
            add(page, &look::areas(&read.letters, part), 2);
        }
        // The feet of the first and last picked letters. Arabic begins at
        // its letter's right side and ends at the left.
        let foot = |spot: Spot, start: bool| {
            let letters = &r.read.get(&spot.0)?.letters;
            let at = spot.1.min(letters.len().checked_sub(1)?);
            let near = |i: &usize| letters[*i].area.is_some();
            let i = if start {
                (at..letters.len()).find(near)?
            } else {
                (0..=at).rev().find(near)?
            };
            let a = letters[i].area?;
            let side = if look::rtl(letters[i].c) == start {
                a[2]
            } else {
                a[0]
            };
            place(spot.0, side, a[3])
        };
        if let Some((from, to)) = r.ends() {
            ends = foot(from, true).zip(foot(to, false));
        }
        r.picked.is_some()
    });
    let b = ui.global::<ReadBridge>();
    b.set_boxes(ModelRc::new(VecModel::from(boxes)));
    b.set_picked(picked);
    if let Some((from, to)) = ends {
        b.set_start_x(from[0]);
        b.set_start_y(from[1]);
        b.set_end_x(to[0]);
        b.set_end_y(to[1]);
    }
    b.set_count(count_text().into());
}

/// "3 of 17" beside the search box.
fn count_text() -> String {
    with_state(|s| {
        let lang = s.language();
        let r = &s.reading;
        if r.what.trim().is_empty() {
            return String::new();
        }
        match (r.found.len(), r.at, r.searching) {
            (0, _, true) => "…".into(),
            // Letters that are only a picture cannot be found.
            (0, _, false) if s.picture.contains(&true) => words(
                lang,
                "Not found (scan: use Read text)",
                "غير موجود (صفحات مصوّرة: استخدم قراءة النص)",
            )
            .into(),
            (0, _, false) => words(lang, "Not found", "غير موجود").into(),
            (n, at, more) => {
                let more = if more { "+" } else { "" };
                let at = at.map_or(0, |a| a + 1);
                match lang {
                    Language::English => format!("{at} of {n}{more}"),
                    Language::Arabic => format!("{at} من {n}{more}"),
                }
            }
        }
    })
}

/// Starts a search; every key in the search box starts a new one.
fn search(ui: &AppWindow, what: &str) {
    with_state(|s| {
        let r = &mut s.reading;
        r.search += 1;
        r.what = what.to_string();
        r.found.clear();
        r.at = None;
        r.searching = !what.trim().is_empty();
        let _ = s.jobs.send(Job::Find {
            generation: s.generation,
            search: r.search,
            what: what.to_string(),
        });
    });
    show(ui);
}

/// The PDF thread searched some more pages.
pub fn found(ui: &AppWindow, search: u64, more: Vec<Found>, done: bool) {
    let first = with_state(|s| {
        let r = &mut s.reading;
        if r.search != search {
            return None;
        }
        r.found.extend(more);
        r.searching = !done;
        let mut first = None;
        if r.at.is_none() {
            // The first one from the page in view on, else the first of all.
            let from = s.current + 1;
            first = r.found.iter().position(|f| f.page >= from);
            if first.is_none() && done && !r.found.is_empty() {
                first = Some(0);
            }
        }
        Some(first)
    });
    match first {
        None => {}
        Some(Some(i)) => show_found(ui, i),
        Some(None) => show(ui),
    }
}

/// Next (or, with `back`, earlier) place of `what`, which is searched for
/// first if it is new.
pub fn find(ui: &AppWindow, what: &str, back: bool) {
    if with_state(|s| s.reading.what == what && !s.reading.found.is_empty()) {
        step(ui, if back { -1 } else { 1 });
    } else {
        search(ui, what);
    }
}

/// Searches again, from the page in view: the file has changed.
pub fn find_again(ui: &AppWindow, what: &str) {
    search(ui, what);
}

/// The place of `what` that is in view: its page from 0, and where it begins
/// in parts of the page.
pub fn found_now(what: &str) -> Option<(usize, f32, f32)> {
    with_state(|s| {
        let r = &s.reading;
        let f = r.found.get(r.at.filter(|_| r.what == what)?)?;
        let a = f.areas.first()?;
        let x = if s.pdf.as_ref().is_some_and(|p| p.reads_rtl(f.page - 1, a)) {
            a[2]
        } else {
            a[0]
        };
        Some((f.page - 1, x, (a[1] + a[3]) / 2.0))
    })
}

/// Goes to the next (`1`) or earlier (`-1`) place found.
fn step(ui: &AppWindow, by: i32) {
    let next = with_state(|s| {
        let r = &s.reading;
        let n = r.found.len() as i64;
        (n > 0).then(|| {
            let at = r.at.map_or(if by > 0 { -1 } else { 0 }, |a| a as i64);
            (at + i64::from(by)).rem_euclid(n) as usize
        })
    });
    if let Some(i) = next {
        show_found(ui, i);
    }
}

fn show_found(ui: &AppWindow, i: usize) {
    let (vw, vh) = (ui.get_view_width(), ui.get_view_height());
    let place = with_state(|s| {
        s.reading.at = Some(i);
        let f = &s.reading.found[i];
        let a = *f.areas.first()?;
        let [left, top, w, h] = page_place(s, f.page - 1, vw)?;
        Some([
            left + a[0] * w,
            top + a[1] * h,
            left + a[2] * w,
            top + a[3] * h,
        ])
    });
    if let Some([x0, y0, x1, y1]) = place {
        let (sx, sy) = (-ui.get_scroll_x(), -ui.get_scroll_y());
        // Clear of the search bar at the top.
        let seen = x0 >= sx && x1 <= sx + vw && y0 >= sy + 130.0 && y1 <= sy + vh - 40.0;
        if !seen {
            show_at(ui, (x0 + x1) / 2.0, y0, vw / 2.0, vh / 3.0);
        }
    }
    show(ui);
}

/// The letter nearest to a point on a page (from 1), which may lie outside
/// that page while the pointer is held down.
fn spot(s: &State, page: i32, x: f32, y: f32, view: f32) -> Option<Spot> {
    let [left, top, w, h] = page_place(s, page.max(1) as usize - 1, view)?;
    let (page, x, y) = page_at(s, left + x * w, top + y * h, view)?;
    let read = s.reading.read.get(&page)?;
    Some((page, look::nearest(&read.letters, x, y)?))
}

/// The link at a point of a page (from 1).
fn link_at(s: &State, page: i32, x: f32, y: f32) -> Option<Target> {
    let read = s.reading.read.get(&(page.max(1) as usize - 1))?;
    let inside = |l: &&Link| x >= l.area[0] && x <= l.area[2] && y >= l.area[1] && y <= l.area[3];
    read.links.iter().find(inside).map(|l| l.target.clone())
}

fn follow(ui: &AppWindow, target: Target) {
    match target {
        Target::Page(n) => go_to(ui, n.saturating_sub(1)),
        Target::Web(address) => crate::links::open(ui, &address, false, |_| {}),
    }
}

/// Copies what is picked. The PDF thread reads the text, since the pages
/// between may not have been drawn.
fn copy() {
    with_state(|s| {
        if let Some((from, to)) = s.reading.ends() {
            let _ = s.jobs.send(Job::Copy {
                generation: s.generation,
                from,
                to,
            });
        }
    });
}

/// The picked text from the PDF thread.
pub fn copied(ui: &AppWindow, text: &str) {
    let lang = language();
    let done = !text.is_empty() && crate::clip::copy(text);
    let b = ui.global::<ReadBridge>();
    b.set_said(
        if done {
            words(lang, "Copied", "نُسخ")
        } else {
            words(lang, "Not copied", "لم يُنسخ")
        }
        .into(),
    );
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(1500), move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<ReadBridge>().set_said("".into());
        }
    });
}

/// The text from one letter to another, pages parted by a line end.
pub fn text_between(doc: &hc_pdf::Document, from: Spot, to: Spot) -> String {
    let last = to.0.min(doc.page_count().saturating_sub(1));
    let mut parts = Vec::new();
    for page in from.0..=last {
        let letters = doc.letters(page + 1).unwrap_or_default();
        let start = if page == from.0 { from.1 } else { 0 };
        let end = if page == to.0 {
            to.1.saturating_add(1)
        } else {
            letters.len()
        };
        let text = look::text(&letters, start..end.max(start));
        parts.push(text.trim_end_matches('\n').to_string());
    }
    parts.join("\n")
}

/// Lets go of the picked text.
pub fn clear(ui: &AppWindow) {
    with_state(|s| {
        s.reading.picked = None;
        s.reading.down = None;
    });
    show(ui);
}

fn open_bar(ui: &AppWindow, bar: i32) {
    let b = ui.global::<ReadBridge>();
    b.set_bar(bar);
    b.set_ask(b.get_ask() + 1);
}

/// Moves the view by logical pixels.
fn move_by(ui: &AppWindow, across: f32, down: f32) {
    let (x, y) = (-ui.get_scroll_x() + across, -ui.get_scroll_y() + down);
    show_at(ui, x, y, 0.0, 0.0);
}

/// A key pressed over the pages; true when it did something.
fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    let b = ui.global::<ReadBridge>();
    if crate::pdf_edit::page_key(ui, text, ctrl, shift) {
        return true;
    }
    if ctrl {
        match text.to_lowercase().as_str() {
            "f" => open_bar(ui, 1),
            "g" => open_bar(ui, 2),
            "a" => action(ui, "all"),
            "c" if b.get_picked() => copy(),
            "0" => ui.invoke_zoom_fit(),
            _ => return false,
        }
        return true;
    }
    if text == SharedString::from(slint::platform::Key::F3).as_str() {
        if b.get_bar() == 1 {
            step(ui, if shift { -1 } else { 1 });
        } else {
            open_bar(ui, 1);
        }
        return true;
    }
    let screen = (ui.get_view_height() - LINE).max(LINE);
    let wide = with_state(|s| s.pages.iter().map(|p| p.w).fold(0.0, f32::max)) + 2.0 * SIDE
        > ui.get_view_width() + 1.0;
    match crate::deck::key_name(text) {
        Some("ArrowUp") => move_by(ui, 0.0, -LINE),
        Some("ArrowDown") => move_by(ui, 0.0, LINE),
        Some("ArrowLeft") if wide => move_by(ui, -LINE, 0.0),
        Some("ArrowRight") if wide => move_by(ui, LINE, 0.0),
        Some("ArrowLeft") => ui.invoke_page_step(-1),
        Some("ArrowRight") => ui.invoke_page_step(1),
        Some("Home") => show_at(ui, 0.0, 0.0, 0.0, 0.0),
        Some("End") => move_by(ui, 0.0, f32::MAX / 4.0),
        _ if text == " " => move_by(ui, 0.0, if shift { -screen } else { screen }),
        _ => return false,
    }
    true
}

fn action(ui: &AppWindow, what: &str) {
    match what {
        "copy" => copy(),
        "all" => {
            with_state(|s| {
                let last = s.sizes.len().saturating_sub(1);
                s.reading.picked = Some(((0, 0), (last, usize::MAX)));
            });
            show(ui);
        }
        "clear" => clear(ui),
        "close" => {
            ui.global::<ReadBridge>().set_bar(0);
            search(ui, "");
        }
        _ => {}
    }
}

/// The pointer goes down on a page (from 1). Without a letter near it,
/// picking does not begin.
pub fn press(ui: &AppWindow, (page, x, y): (i32, f32, f32), shift: bool, finger: bool) {
    let view = ui.get_view_width();
    with_state(|s| {
        let at = spot(s, page, x, y, view);
        let r = &mut s.reading;
        r.moved = false;
        match (r.picked, at) {
            (Some((from, _)), Some(at)) if shift => {
                r.picked = Some((from, at));
                r.down = Some(from);
                r.moved = true;
            }
            // A finger may only be moving the pages.
            _ if finger => {}
            _ => {
                r.picked = None;
                r.down = at;
            }
        }
    });
    show(ui);
}

/// It goes on, and picks up to where it is.
pub fn drag(ui: &AppWindow, page: i32, x: f32, y: f32) {
    let (view, height) = (ui.get_view_width(), ui.get_view_height());
    let at = with_state(|s| {
        let r = &s.reading;
        let from = r.down?;
        let at = spot(s, page, x, y, view)?;
        s.reading.picked = Some((from, at));
        s.reading.moved = true;
        let [_, top, _, h] = page_place(s, page as usize - 1, view)?;
        Some(top + y * h)
    });
    // Past the top or bottom of the view the pages follow.
    if let Some(y) = at {
        let y = y + ui.get_scroll_y();
        if y < 0.0 {
            move_by(ui, 0.0, (y / 3.0).max(-LINE));
        } else if y > height {
            move_by(ui, 0.0, ((y - height) / 3.0).min(LINE));
        }
    }
    show(ui);
}

pub fn pick_word(ui: &AppWindow, page: i32, x: f32, y: f32) {
    let view = ui.get_view_width();
    with_state(|s| {
        let Some((p, at)) = spot(s, page, x, y, view) else {
            return;
        };
        let word = look::word(&s.reading.read[&p].letters, at);
        s.reading.picked = Some(((p, word.start), (p, word.end.max(1) - 1)));
        s.reading.moved = true;
    });
    show(ui);
}

/// Whether a page (from 0) has letters to pick.
pub fn has_letters(page: usize) -> bool {
    with_state(|s| (s.reading.read.get(&page)).is_some_and(|r| !r.letters.is_empty()))
}

/// The boxes of the picked letters by page (from 0), in parts of it.
pub fn picked_areas() -> Vec<(usize, Vec<[f32; 4]>)> {
    with_state(|s| {
        let r = &s.reading;
        let mut out: Vec<(usize, Vec<[f32; 4]>)> = (r.read.iter())
            .filter_map(|(page, read)| {
                let part = r.part(*page, read.letters.len())?;
                Some((*page, look::areas(&read.letters, part)))
            })
            .filter(|(_, areas)| !areas.is_empty())
            .collect();
        out.sort_by_key(|(page, _)| *page);
        out
    })
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<ReadBridge>();
    let w = ui.as_weak();
    b.on_search(move |what| search(&w.unwrap(), &what));
    let w = ui.as_weak();
    b.on_step(move |by| step(&w.unwrap(), by));
    let w = ui.as_weak();
    b.on_go(move |page| {
        let count = with_state(|s| s.sizes.len());
        if let Ok(n) = hc_core::digits::western(&page).trim().parse::<usize>()
            && count > 0
        {
            go_to(&w.unwrap(), n.clamp(1, count) - 1);
        }
    });
    let w = ui.as_weak();
    b.on_action(move |what| action(&w.unwrap(), &what));
    let w = ui.as_weak();
    b.on_key(move |text, ctrl, shift| key(&w.unwrap(), &text, ctrl, shift));
    let w = ui.as_weak();
    b.on_pressed(move |page, x, y, shift, finger| {
        let ui = w.unwrap();
        crate::pdf_edit::notes::let_go(&ui);
        ui.global::<ReadBridge>().set_fingers(finger);
        press(&ui, (page, x, y), shift, finger);
    });
    let w = ui.as_weak();
    b.on_dragged(move |page, x, y| drag(&w.unwrap(), page, x, y));
    let w = ui.as_weak();
    b.on_released(move |page, x, y| {
        let ui = w.unwrap();
        let link = with_state(|s| {
            let link = (!s.reading.moved).then(|| link_at(s, page, x, y)).flatten();
            if link.is_none() && !s.reading.moved {
                // A tap or a click beside the picked text lets it go.
                s.reading.picked = None;
            }
            link
        });
        show(&ui);
        if let Some(target) = link {
            follow(&ui, target);
        }
    });
    let w = ui.as_weak();
    b.on_word(move |page, x, y, finger| {
        let ui = w.unwrap();
        ui.global::<ReadBridge>().set_fingers(finger);
        pick_word(&ui, page, x, y);
    });
    b.on_hovered(|page, x, y| {
        with_state(|s| {
            if link_at(s, page, x, y).is_some() {
                return 2;
            }
            let read = s.reading.read.get(&(page.max(1) as usize - 1));
            let over = |l: &Letter| {
                (l.area).is_some_and(|a| x >= a[0] && x <= a[2] && y >= a[1] && y <= a[3])
            };
            i32::from(read.is_some_and(|r| r.letters.iter().any(over)))
        })
    });
    let w = ui.as_weak();
    b.on_pulled(move |start, x, y| {
        let ui = w.unwrap();
        let view = ui.get_view_width();
        with_state(|s| {
            let Some((page, fx, fy)) = page_at(s, x, y, view) else {
                return;
            };
            let at = spot(s, page as i32 + 1, fx, fy, view);
            if let (Some((from, to)), Some(at)) = (s.reading.ends(), at) {
                // One end never crosses the other under the finger.
                s.reading.picked = Some(if start {
                    (at.min(to), to)
                } else {
                    (from, at.max(from))
                });
            }
        });
        show(&ui);
    });
    let w = ui.as_weak();
    b.on_wheel(move |x, y, nearer| {
        let ui = w.unwrap();
        let (x, y) = (x - ui.get_list_x(), y - ui.get_list_y());
        crate::zoom_at(&ui, x, y, |z| z * if nearer { 1.1 } else { 1.0 / 1.1 });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_text_is_split_over_its_pages() {
        // Picked backwards, from page 3 to page 1.
        let r = Reading {
            picked: Some(((2, 4), (0, 7))),
            ..Reading::default()
        };
        assert_eq!(r.part(0, 10), Some(7..10));
        assert_eq!(r.part(1, 10), Some(0..10));
        assert_eq!(r.part(2, 10), Some(0..5));
        assert_eq!(r.part(3, 10), None);
        let all = Reading {
            picked: Some(((0, 0), (1, usize::MAX))),
            ..Reading::default()
        };
        assert_eq!(all.part(1, 3), Some(0..3));
        assert_eq!(all.part(1, 0), None);
    }

    #[test]
    fn a_page_is_asked_for_once_and_again_after_it_was_let_go() {
        let mut r = Reading::default();
        assert_eq!(r.missing(&[0, 1]), [0, 1]);
        assert_eq!(r.missing(&[1, 2]), [2]);
        r.keep_near(100);
        assert_eq!(r.missing(&[1]), [1]);
    }
}
