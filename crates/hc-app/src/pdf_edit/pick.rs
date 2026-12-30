//! Pictures and shapes of the open PDF: picking them on the page, pulling at
//! their frame, and the buttons of the Picture and Shape tabs. Where the
//! pointer is and what a pull does is worked out in [`super::holding`].

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use hc_pdf::Document;
use hc_pdf::editor::{Change, Drawn, Lifted, Line, Thing, ThingKind, Things};
use hc_ui::Language;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use super::holding::{self, Frame, Grip};
use super::{COLORS, PdfState, changed, finish, focus, say, show, with, words};
use crate::ui::{AppWindow, PdfBridge, PdfGrip, PdfPiece, WordItem};
use crate::word::swatch;
use crate::{colours, file_name, language, ribbon, with_state};

type Point = [f32; 2];

/// What is picked on a page.
pub struct Held {
    pub page: usize,
    /// By their places among the page's things.
    list: Vec<usize>,
    /// Pulling at the frame cuts instead.
    crop: bool,
    drag: Option<Drag>,
    /// Moved by the arrow keys, not yet written.
    nudge: Point,
}

struct Drag {
    grip: Grip,
    from: Point,
    now: Point,
    moved: bool,
    /// It was picked before the press: without a move, the press picks anew.
    again: bool,
}

/// The box drawn around things to pick them.
pub struct Band {
    pub page: usize,
    from: Point,
    now: Point,
    /// What was picked before it began.
    had: Vec<usize>,
}

/// What was copied, and what the clipboard held then: something newer from
/// another program goes first.
struct Copied {
    lifted: Lifted,
    path: std::path::PathBuf,
    page: usize,
    times: f32,
    beside: (Option<String>, Option<Vec<u8>>),
}

thread_local! {
    static COPIED: std::cell::RefCell<Option<Copied>> = const { std::cell::RefCell::new(None) };
    /// The tab that was open before the one for what is picked.
    static BEFORE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The open file, read for its things. From where it was read last if it is
/// still the same.
fn drawn(p: &PdfState) -> Result<Arc<Drawn>, String> {
    let file = p.file();
    if let Some((of, d)) = &p.drawn_file
        && of == file
    {
        return Ok(d.clone());
    }
    read(file).map(Arc::new)
}

fn read(file: &Path) -> Result<Drawn, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    Drawn::open(&bytes).map_err(|e| e.to_string())
}

/// The things of a page, read now if they are not there yet.
fn need(page: usize) -> Option<Rc<Things>> {
    with(|p| {
        if let Some(t) = p.things.get(&page) {
            return Some(t.clone());
        }
        let d = drawn(p).ok()?;
        let things = Rc::new(d.things(page + 1).unwrap_or_default());
        p.drawn_file = Some((p.file().to_path_buf(), d));
        p.things.insert(page, things.clone());
        Some(things)
    })
    .flatten()
}

/// Has the things of `pages` read, one reading at a time.
pub fn ask(ui: &AppWindow, pages: std::ops::Range<usize>) {
    let wanted = with(|p| {
        if !p.on || p.reading.is_some() {
            return None;
        }
        let new: Vec<usize> = pages.filter(|n| !p.things.contains_key(n)).collect();
        if new.is_empty() {
            return None;
        }
        let file = p.file().to_path_buf();
        p.reading = Some(file.clone());
        let there = (p.drawn_file.as_ref()).and_then(|(of, d)| (*of == file).then(|| d.clone()));
        Some((file, there, new))
    });
    let Some(Some((file, there, new))) = wanted else {
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let d = there.or_else(|| read(&file).ok().map(Arc::new));
        // A page that cannot be read has nothing to pick.
        let found: Vec<(usize, Things)> = (new.into_iter())
            .map(|page| {
                let things = d.as_ref().and_then(|d| d.things(page + 1).ok());
                (page, things.unwrap_or_default())
            })
            .collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let ours = with(|p| {
                if p.reading.as_ref() != Some(&file) {
                    return false;
                }
                p.reading = None;
                if let Some(d) = d {
                    p.drawn_file = Some((file, d));
                }
                for (page, things) in found {
                    p.things.entry(page).or_insert_with(|| Rc::new(things));
                }
                true
            });
            if ours == Some(true) {
                // Asks again for what came into view meanwhile.
                show(&ui);
            }
        });
    });
}

/// How many points one pixel on the screen is, on this page.
pub(super) fn dot(page: usize, size: (f32, f32)) -> f32 {
    let wide = with_state(|s| s.pages.row_data(page).map(|i| i.w));
    size.0 / wide.unwrap_or(600.0).max(1.0)
}

/// How near is on it, in pixels.
pub(super) fn near(ui: &AppWindow) -> f32 {
    if ui.get_touch() { 16.0 } else { 7.0 }
}

fn things_of(p: &PdfState, held: &Held) -> Vec<Thing> {
    let Some(all) = p.things.get(&held.page) else {
        return Vec::new();
    };
    (held.list.iter())
        .filter_map(|n| all.list.get(*n).cloned())
        .collect()
}

pub fn is_held() -> bool {
    with(|p| p.held.is_some()) == Some(true)
}

/// The tab for what is picked.
pub fn tab() -> Option<&'static str> {
    with(|p| {
        let held = p.held.as_ref()?;
        let shapes = (things_of(p, held).iter()).any(|t| t.kind == ThingKind::Shape);
        Some(if shapes { "Shape" } else { "Picture" })
    })
    .flatten()
}

pub fn let_go(ui: &AppWindow) {
    if with(|p| (p.held.take().is_some(), p.band = None).0) == Some(true) {
        show(ui);
    }
}

fn hold(page: usize, list: Vec<usize>, drag: Option<Drag>) {
    with(|p| {
        p.held = (!list.is_empty()).then_some(Held {
            page,
            list,
            crop: false,
            drag,
            nudge: [0.0; 2],
        });
    });
}

/// A press while something is picked on this page. False when it is not for
/// that. `more` picks one more, or one less.
pub fn press_held(ui: &AppWindow, page: usize, x: f32, y: f32, more: bool) -> bool {
    if with(|p| p.held.as_ref().is_some_and(|h| h.page == page)) != Some(true) {
        return false;
    }
    if !write_nudge(ui) {
        return true;
    }
    let Some(things) = need(page) else {
        return false;
    };
    let at = [x * things.size.0, y * things.size.1];
    let dot = dot(page, things.size);
    let near = near(ui) * dot;
    if more {
        let hit = holding::thing_at(&things, at, near / 2.0);
        with(|p| {
            let had = p.held.as_ref().map(|h| h.list.clone()).unwrap_or_default();
            match hit {
                Some(n) => {
                    let mut list = had;
                    match list.iter().position(|m| *m == n) {
                        Some(i) => drop(list.remove(i)),
                        None => list.push(n),
                    }
                    list.sort_unstable();
                    p.held = (!list.is_empty()).then_some(Held {
                        page,
                        list,
                        crop: false,
                        drag: None,
                        nudge: [0.0; 2],
                    });
                }
                None => {
                    p.band = Some(Band {
                        page,
                        from: at,
                        now: at,
                        had,
                    });
                }
            }
        });
        show(ui);
        return true;
    }
    let taken = with(|p| {
        let held = p.held.as_ref()?;
        let frame = holding::frame_of(&things_of(p, held));
        let grips = holding::grips(&frame, held.crop, dot, things.size);
        let grip = holding::grip_at(&frame, &grips, at, near)?;
        let held = p.held.as_mut()?;
        held.drag = Some(Drag {
            grip,
            from: at,
            now: at,
            moved: false,
            again: true,
        });
        Some(())
    });
    taken.flatten().is_some()
}

/// A press where there is no text.
pub fn press(ui: &AppWindow, page: usize, x: f32, y: f32) {
    let Some(things) = need(page) else {
        return let_go(ui);
    };
    let at = [x * things.size.0, y * things.size.1];
    let near = near(ui) * dot(page, things.size) / 2.0;
    match holding::thing_at(&things, at, near) {
        Some(n) => {
            let drag = (!holding::fills_page(&things.list[n], things.size)).then_some(Drag {
                grip: Grip::Inside,
                from: at,
                now: at,
                moved: false,
                again: false,
            });
            hold(page, vec![n], drag);
        }
        None => {
            with(|p| {
                p.held = None;
                p.band = Some(Band {
                    page,
                    from: at,
                    now: at,
                    had: Vec::new(),
                });
            });
        }
    }
    show(ui);
}

/// The pointer goes on with the button down. False when nothing is pulled.
pub fn drag(ui: &AppWindow, page: usize, x: f32, y: f32) -> bool {
    let size = with(|p| p.things.get(&page).map(|t| t.size)).flatten();
    let Some(size) = size else { return false };
    let at = [x * size.0, y * size.1];
    let least = 3.0 * dot(page, size);
    let done = with(|p| {
        if let Some(b) = p.band.as_mut().filter(|b| b.page == page) {
            b.now = at;
            return true;
        }
        let Some(d) = (p.held.as_mut())
            .filter(|h| h.page == page)
            .and_then(|h| h.drag.as_mut())
        else {
            return false;
        };
        d.now = at;
        d.moved |= (at[0] - d.from[0]).hypot(at[1] - d.from[1]) > least;
        true
    }) == Some(true);
    if done {
        show_held(ui);
    }
    done
}

/// The button is let go.
pub fn release(ui: &AppWindow) {
    let band = with(|p| p.band.take()).flatten();
    if let Some(b) = band {
        let found = with(|p| {
            let things = p.things.get(&b.page)?;
            let mut list = b.had.clone();
            list.extend(holding::within(things, b.from, b.now));
            list.sort_unstable();
            list.dedup();
            Some(list)
        });
        hold(b.page, found.flatten().unwrap_or_default(), None);
        show(ui);
        focus(ui);
        return;
    }
    let ended = with(|p| {
        let crop = p.held.as_ref()?.crop;
        let page = p.held.as_ref()?.page;
        let frame = holding::frame_of(&things_of(p, p.held.as_ref()?));
        let size = p.things.get(&page)?.size;
        let h = p.held.as_mut()?;
        Some((page, h.list.clone(), h.drag.take()?, crop, frame, size))
    });
    let Some(Some((page, list, d, crop, frame, size))) = ended else {
        return;
    };
    if !d.moved {
        if d.again && d.grip == Grip::Inside {
            // Pressed, not pulled: what is there is picked by itself.
            with(|p| p.held = None);
            super::press(
                ui,
                page as i32 + 1,
                d.from[0] / size.0,
                d.from[1] / size.1,
                false,
            );
            with(|p| p.held.as_mut().map(|h| h.drag = None));
        }
        show(ui);
        focus(ui);
        return;
    }
    if crop {
        let cut = holding::cropped(&frame, d.grip, d.from, d.now);
        if cut != [0.0; 4] {
            let done = apply(ui, page, &each(&list, &Change::Crop(cut)));
            with(|p| p.held.as_mut().map(|h| h.crop = done));
        }
    } else {
        let m = holding::pulled(&frame, d.grip, d.from, d.now);
        apply(ui, page, &each(&list, &Change::Place(m)));
    }
    show(ui);
    focus(ui);
}

fn each(list: &[usize], change: &Change) -> Vec<(usize, Change)> {
    list.iter().map(|n| (*n, change.clone())).collect()
}

/// Changes things of a page and shows it; they stay picked. False when it
/// could not be done, which is then said.
fn apply(ui: &AppWindow, page: usize, changes: &[(usize, Change)]) -> bool {
    edit(ui, page, |d| d.change(page + 1, changes))
}

fn edit(
    ui: &AppWindow,
    page: usize,
    make: impl FnOnce(&mut Drawn) -> hc_pdf::Result<Vec<usize>>,
) -> bool {
    let done = (|| {
        let had = with(|p| {
            let d = drawn(p);
            // Not kept beside it, or it would have to be copied to change it.
            p.drawn_file = None;
            p.reading = None;
            d
        });
        let mut d = had.ok_or("no PDF is open")??;
        let own = Arc::make_mut(&mut d);
        let told = |e: hc_pdf::PdfError| e.to_string();
        let now = make(own).map_err(told)?;
        let bytes = own.to_bytes().map_err(told)?;
        let things = own.things(page + 1).map_err(told)?;
        with(|p| p.changing = true);
        let kept = changed(ui, &bytes, page);
        with(|p| p.changing = false);
        kept?;
        with(|p| {
            p.on = true;
            p.drawn_file = Some((p.file().to_path_buf(), d));
            p.things.insert(page, Rc::new(things));
        });
        hold(page, now, None);
        Ok(())
    })();
    show(ui);
    if let Err(e) = &done {
        let e: &String = e;
        say(ui, e);
    }
    done.is_ok()
}

/// Writes what the arrow keys moved. False when it could not be done.
pub fn write_nudge(ui: &AppWindow) -> bool {
    let wanted = with(|p| {
        let h = p.held.as_mut()?;
        let by = std::mem::take(&mut h.nudge);
        (by != [0.0; 2]).then(|| (h.page, h.list.clone(), by))
    });
    match wanted.flatten() {
        Some((page, list, [x, y])) => {
            let place = Change::Place(hc_pdf::editor::moved(x, y));
            apply(ui, page, &each(&list, &place))
        }
        None => true,
    }
}

/// Forgets a move by the arrow keys that is not written. True if there was
/// one.
pub fn drop_nudge(ui: &AppWindow) -> bool {
    let had = with(|p| {
        let h = p.held.as_mut()?;
        Some(std::mem::take(&mut h.nudge) != [0.0; 2])
    });
    let had = had.flatten() == Some(true);
    if had {
        show(ui);
    }
    had
}

fn nudge(ui: &AppWindow, x: f32, y: f32) {
    let to = with(|p| {
        let h = p.held.as_mut()?;
        h.nudge = [h.nudge[0] + x, h.nudge[1] + y];
        Some(h.nudge)
    });
    show_held(ui);
    // Written once the keys rest, so that a walk is one step to undo.
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(600), move || {
        let same = with(|p| p.held.as_ref().map(|h| h.nudge)).flatten() == to.flatten();
        if same && let Some(ui) = weak.upgrade() {
            write_nudge(&ui);
        }
    });
}

/// A key while something is picked. False when it is not for that.
pub fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    use slint::platform::Key;
    if !is_held() {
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
        act(ui, "delete-thing");
    } else if is(Key::Return) {
        act(ui, "unpick");
    } else if ctrl {
        let id = match (crate::keys::latin(text).as_str(), shift) {
            ("c", _) => "copy",
            ("x", _) => "cut",
            ("v", _) => "paste",
            ("d", _) => "double",
            ("a", _) => "select-all",
            ("]", true) => "to-front",
            ("]", false) => "forward",
            ("[", true) => "to-back",
            ("[", false) => "backward",
            _ => return false,
        };
        act(ui, id);
    } else {
        return false;
    }
    true
}

/// What the pointer is over, as the number of its shape in `pdf.slint`
/// (0 nothing, 3 a thing, 4 to 7 a side or corner to pull at, 8 the knob),
/// and the thing under it.
pub fn hover(ui: &AppWindow, page: usize, x: f32, y: f32) -> (i32, Option<usize>) {
    let near = near(ui);
    let Some(Some(things)) = with(|p| p.things.get(&page).cloned()) else {
        return (0, None);
    };
    let dot = dot(page, things.size);
    let at = [x * things.size.0, y * things.size.1];
    let thing = holding::thing_at(&things, at, near * dot / 2.0);
    let grip = with(|p| {
        let held = p.held.as_ref().filter(|h| h.page == page)?;
        let frame = holding::frame_of(&things_of(p, held));
        let grips = holding::grips(&frame, held.crop, dot, things.size);
        let grip = holding::grip_at(&frame, &grips, at, near * dot)?;
        let place = grips.iter().find(|(g, _)| *g == grip).map(|(_, p)| *p);
        Some((grip, place, frame))
    });
    let shape = match grip.flatten() {
        Some((Grip::Turn, ..)) => 8,
        Some((Grip::Side(..), Some(p), frame)) => {
            let [l, t, r, b] = holding::around(&frame);
            let from = [(l + r) / 2.0, (t + b) / 2.0];
            let angle = (p[1] - from[1]).atan2(p[0] - from[0]).to_degrees();
            4 + ((angle / 45.0).round() as i32).rem_euclid(4)
        }
        Some(_) => 3,
        None => i32::from(thing.is_some()) * 3,
    };
    (shape, thing)
}

/// The frames of the things: pictures always, a shape when the pointer is
/// on it.
pub fn pieces(p: &PdfState) -> Vec<PdfPiece> {
    let mut out = Vec::new();
    for (page, things) in &p.things {
        for (n, t) in things.list.iter().enumerate() {
            let over = p.over == Some((*page, n));
            let held = (p.held.as_ref()).is_some_and(|h| h.page == *page && h.list.contains(&n));
            if held || (t.kind == ThingKind::Shape && !over) {
                continue;
            }
            // A page can be a mosaic of a thousand pictures.
            if !over && things.list.len() > 400 {
                continue;
            }
            let [l, top, r, b] = t.bounds;
            out.push(PdfPiece {
                page: *page as i32 + 1,
                x: l / things.size.0,
                y: top / things.size.1,
                w: (r - l) / things.size.0,
                h: (b - top) / things.size.1,
                over,
            });
        }
    }
    out
}

/// Lines through the corners, on a drawing 1000 wide.
pub(super) fn outline(f: &Frame, size: (f32, f32)) -> String {
    let points: Vec<f32> = (f.iter())
        .flat_map(|p| [p[0] / size.0, p[1] / size.1])
        .collect();
    super::path(&points, 1000.0 * size.1 / size.0, true)
}

/// Hands what is picked to the window.
pub fn show_held(ui: &AppWindow) {
    if with(|p| p.changing) == Some(true) {
        return;
    }
    let b = ui.global::<PdfBridge>();
    let band = with(|p| {
        let band = p.band.as_ref()?;
        let size = p.things.get(&band.page)?.size;
        let [l, t, r, d] = holding::around(&[band.from, band.now]);
        Some((outline(&[[l, t], [r, t], [r, d], [l, d]], size), size))
    });
    let band = band.flatten();
    b.set_band(band.is_some());
    let was = b.get_held();
    let page = with(|p| p.held.as_ref().map(|h| h.page)).flatten();
    let size = page.and_then(|n| with(|p| p.things.get(&n).map(|t| t.size)).flatten());
    let (Some(page), Some(size)) = (page, size) else {
        b.set_held(0);
        b.set_ghost_on(false);
        b.set_grips(ModelRc::default());
        let (lines, tall) = band
            .map(|(lines, s)| (lines, 1000.0 * s.1 / s.0))
            .unwrap_or_default();
        b.set_hold_lines(lines.into());
        if tall > 0.0 {
            b.set_hold_tall(tall);
        }
        if was > 0 {
            let before = BEFORE.with_borrow_mut(std::mem::take);
            ribbon::refresh(ui);
            ribbon::go(ui, &before);
        }
        super::notes::show_held(ui);
        return;
    };
    let dot = dot(page, size);
    let Some(Some((things, crop, m, cut, pulling))) = with(|p| {
        let h = p.held.as_ref()?;
        let things = things_of(p, h);
        let frame = holding::frame_of(&things);
        let mut m = hc_pdf::editor::moved(h.nudge[0], h.nudge[1]);
        let mut cut = [0.0; 4];
        let mut pulling = h.nudge != [0.0; 2];
        if let Some(d) = h.drag.as_ref().filter(|d| d.moved) {
            pulling = true;
            if h.crop {
                cut = holding::cropped(&frame, d.grip, d.from, d.now);
            } else {
                m = holding::pulled(&frame, d.grip, d.from, d.now);
            }
        }
        Some((things, h.crop, m, cut, pulling))
    }) else {
        return;
    };
    let still = holding::frame_of(&things);
    let now = holding::placed(&still, &m);
    let frame = holding::without(&now, cut);
    let mut lines = outline(&holding::wider(&frame, 3.0 * dot), size);
    if things.len() > 1 {
        for t in &things {
            lines.push_str(&outline(&holding::placed(&t.frame, &m), size));
        }
    }
    if let Some((band, _)) = band {
        lines.push_str(&band);
    }
    let knobs: Vec<(Point, bool)> = (holding::grips(&frame, crop, dot, size).into_iter())
        .map(|(g, at)| (at, g == Grip::Turn))
        .collect();
    // What is turned does not go along.
    let level = m[1].abs() + m[2].abs() < 1e-6;
    b.set_crop(crop);
    show_frame(
        ui,
        &Shown {
            page,
            size,
            still,
            now: frame,
            ghost: (pulling && !crop && level).then_some(now),
            lines,
            knobs,
            pulling,
        },
    );
    b.set_held(things.len() as i32);
    b.set_held_kind(match &things[..] {
        [one] => match one.kind {
            ThingKind::Picture => 1,
            ThingKind::Shape => 2,
            ThingKind::Group => 3,
        },
        _ => 0,
    });
    b.set_held_cut(things.iter().any(|t| t.cut));
    if was == 0 {
        BEFORE.set(ribbon::tab());
    }
    ribbon::refresh(ui);
    if was == 0
        && let Some(tab) = tab()
    {
        ribbon::go(ui, tab);
    }
}

/// A frame around something of a page, to be seen and pulled at.
pub(super) struct Shown {
    pub page: usize,
    /// Of the page, in points.
    pub size: (f32, f32),
    /// Where it is in the file, and where it is pulled to.
    pub still: Frame,
    pub now: Frame,
    /// Where its picture goes along.
    pub ghost: Option<Frame>,
    /// See [`outline`].
    pub lines: String,
    /// Where it can be pulled; the round one turns it.
    pub knobs: Vec<(Point, bool)>,
    pub pulling: bool,
}

pub(super) fn show_frame(ui: &AppWindow, f: &Shown) {
    let b = ui.global::<PdfBridge>();
    let size = f.size;
    b.set_hold_lines(f.lines.as_str().into());
    b.set_hold_tall(1000.0 * size.1 / size.0);
    let knobs: Vec<PdfGrip> = (f.knobs.iter())
        .map(|(at, round)| PdfGrip {
            x: at[0] / size.0,
            y: at[1] / size.1,
            round: *round,
        })
        .collect();
    b.set_grips(ModelRc::new(VecModel::from(knobs)));
    // Where a press is for the frame: it stays there while it is pulled.
    if !f.pulling {
        let mut all: Vec<Point> = f.knobs.iter().map(|(p, _)| *p).collect();
        all.extend(f.now);
        let room = near(ui) * dot(f.page, size);
        let [l, t, r, d] = holding::around(&all);
        b.set_hold_x((l - room) / size.0);
        b.set_hold_y((t - room) / size.1);
        b.set_hold_w((r - l + 2.0 * room) / size.0);
        b.set_hold_h((d - t + 2.0 * room) / size.1);
        b.set_hold_page(f.page as i32 + 1);
    }
    show_ghost(&b, f);
}

/// What is pulled goes along half seen, cut from the page's picture.
fn show_ghost(b: &PdfBridge, f: &Shown) {
    let image = (f.ghost).and_then(|to| {
        Some((
            to,
            with_state(|s| s.pages.row_data(f.page).map(|i| i.image))?,
        ))
    });
    let Some((to, image)): Option<(Frame, Image)> = image else {
        b.set_ghost_on(false);
        return;
    };
    let whole = image.size();
    let cut = |frame: &Frame| {
        let [l, t, r, d] = holding::around(frame);
        let (w, h) = f.size;
        [l / w, t / h, (r - l) / w, (d - t) / h]
    };
    let [x, y, w, h] = cut(&f.still);
    let (wide, high) = (whole.width as f32, whole.height as f32);
    b.set_ghost_from_x((x * wide) as i32);
    b.set_ghost_from_y((y * high) as i32);
    b.set_ghost_from_w((w * wide).max(1.0) as i32);
    b.set_ghost_from_h((h * high).max(1.0) as i32);
    let [x, y, w, h] = cut(&to);
    b.set_ghost_x(x);
    b.set_ghost_y(y);
    b.set_ghost_w(w);
    b.set_ghost_h(h);
    b.set_ghost(image);
    b.set_ghost_on(true);
}

const PICTURES: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "PNG", "JPG", "JPEG"];

pub(super) fn pick_picture(ui: &AppWindow, then: impl FnOnce(&AppWindow, Vec<u8>) + 'static) {
    pick_picture_named(ui, |ui, _, data| then(ui, data));
}

/// The same, with the file it came from.
pub(super) fn pick_picture_named(
    ui: &AppWindow,
    then: impl FnOnce(&AppWindow, std::path::PathBuf, Vec<u8>) + 'static,
) {
    let weak = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("Pictures", &PICTURES)
        .pick_file(move |file| {
            let Some(ui) = weak.upgrade() else { return };
            match std::fs::read(&file) {
                Ok(data) => then(&ui, file, data),
                Err(e) => say(&ui, &e.to_string()),
            }
        });
}

/// A picture from a file, in the middle of the page in view.
pub fn add(ui: &AppWindow) {
    crate::marking::leave(ui);
    super::allowed(ui, |ui| {
        if finish(ui) {
            pick_picture(ui, |ui, data| add_these(ui, &[data]));
        }
    });
}

/// Puts pictures in the middle of the page in view.
pub fn add_these(ui: &AppWindow, pictures: &[Vec<u8>]) {
    let page = with_state(|s| s.current);
    for (i, data) in pictures.iter().enumerate() {
        let done = edit(ui, page, |d| {
            let n = d.add_picture(page + 1, data, None)?;
            // Several lie like cards, each to be seen.
            let by = 14.0 * i as f32;
            let place = Change::Place(hc_pdf::editor::moved(by, by));
            d.change(page + 1, &[(n, place)])
        });
        if !done {
            return;
        }
    }
    focus(ui);
}

/// Pictures dropped on the window while the PDF is being changed. False when
/// they are for something else.
pub fn dropped(ui: &AppWindow, files: &[std::path::PathBuf]) -> bool {
    let ours = files.iter().all(|f| {
        let end = f.extension().and_then(|e| e.to_str()).unwrap_or_default();
        PICTURES.contains(&end.to_lowercase().as_str())
    });
    if files.is_empty() || !ours || !super::is_on() || !finish(ui) {
        return false;
    }
    let read: Result<Vec<_>, _> = files.iter().map(std::fs::read).collect();
    match read {
        Ok(data) => add_these(ui, &data),
        Err(e) => say(ui, &e.to_string()),
    }
    true
}

fn copy(ui: &AppWindow) -> bool {
    let taken = with(|p| {
        let h = p.held.as_ref()?;
        let d = drawn(p);
        Some((p.path.clone(), h.page, h.list.clone(), d))
    });
    let Some(Some((path, page, list, d))) = taken else {
        return false;
    };
    let lifted = d.and_then(|d| d.lift(page + 1, &list).map_err(|e| e.to_string()));
    match lifted {
        Ok(lifted) => {
            // For other programs too, when it is one picture.
            if let [one] = list[..]
                && let Ok((data, _)) = picture_of(page, one)
            {
                crate::clip::copy_picture(&data);
            }
            let beside = (crate::clip::text(), crate::clip::picture());
            COPIED.set(Some(Copied {
                lifted,
                path,
                page,
                times: 0.0,
                beside,
            }));
            true
        }
        Err(e) => {
            say(ui, &e);
            false
        }
    }
}

/// Puts what was copied on the page in view.
pub fn paste(ui: &AppWindow) {
    if !finish(ui) {
        return;
    }
    let page = with_state(|s| s.current);
    let path = with(|p| p.path.clone()).unwrap_or_default();
    let picture = crate::clip::picture();
    let own = COPIED.with_borrow_mut(|c| {
        let c = c.as_mut()?;
        if c.beside != (crate::clip::text(), picture.clone()) {
            return None;
        }
        // On its own page it goes beside itself.
        let same = c.page == page && c.path == path;
        c.times += 1.0;
        let by = if same { 12.0 * c.times } else { 0.0 };
        Some((c.lifted.clone(), by))
    });
    match (own, picture) {
        (Some((lifted, by)), _) => {
            edit(ui, page, |d| d.put(page + 1, &lifted, (by, by)));
        }
        (None, Some(picture)) => add_these(ui, &[picture]),
        (None, None) => say(
            ui,
            &words(
                "There is no picture on the clipboard. To paste text, press \"Add text\" first.",
                "لا توجد صورة في الحافظة. للصق نص، اضغط «إضافة نص» أولًا.",
            ),
        ),
    }
    focus(ui);
}

fn picture_of(page: usize, n: usize) -> Result<(Vec<u8>, &'static str), String> {
    let from = with(|p| p.file().to_path_buf()).unwrap_or_default();
    Document::open(&from)
        .and_then(|d| d.picture_file(page + 1, n))
        .map_err(|e| e.to_string())
}

/// Writes the picked picture to a file of its own.
fn save(ui: &AppWindow, page: usize, n: usize) {
    let (data, end) = match picture_of(page, n) {
        Ok(found) => found,
        Err(e) => return say(ui, &e),
    };
    let path = with(|p| p.path.clone()).unwrap_or_default();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{stem} {}.{end}", words("picture", "صورة"));
    let mut dialog = crate::dialog::FileDialog::new()
        .add_filter("Pictures", &[end])
        .set_file_name(name);
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.save_file() else {
        return;
    };
    let name = file_name(&out);
    match hc_core::files::write(&out, data) {
        Ok(()) => {
            crate::dialog::written(&out, true);
            say(ui, &words(&format!("Saved {name}"), &format!("حُفظ {name}")));
        }
        Err(e) => say(
            ui,
            &words(&format!("Could not save: {e}"), &format!("تعذّر الحفظ: {e}")),
        ),
    }
}

pub(super) fn color(id: &str) -> Option<[u8; 3]> {
    let n = u32::from_str_radix(id, 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes();
    Some([r, g, b])
}

/// A button or a menu's line for what is picked. False when it is not for
/// that.
pub fn act(ui: &AppWindow, id: &str) -> bool {
    if id == "add-picture" {
        add(ui);
        return true;
    }
    if !is_held() {
        return false;
    }
    if !write_nudge(ui) {
        return true;
    }
    let found = with(|p| {
        let h = p.held.as_ref()?;
        let size = p.things.get(&h.page)?.size;
        Some((h.page, h.list.clone(), things_of(p, h), size))
    });
    let Some(Some((page, list, things, size))) = found else {
        return false;
    };
    let all = |change: Change| {
        apply(ui, page, &each(&list, &change));
        focus(ui);
    };
    let shapes = |change: Change| {
        // Among several, those that have such a thing.
        let changes: Vec<_> = (list.iter().zip(&things))
            .filter(|(_, t)| t.kind == ThingKind::Shape)
            .filter(|(_, t)| !matches!(change, Change::Width(_)) || t.stroke.is_some())
            .map(|(n, _)| (*n, change.clone()))
            .collect();
        if changes.is_empty() {
            say(
                ui,
                &words("Choose a line color first.", "اختر لون الخط أولًا."),
            );
        } else if apply(ui, page, &changes) && changes.len() < list.len() {
            hold(page, list.clone(), None);
            show(ui);
        }
        focus(ui);
    };
    let bounds: Vec<[f32; 4]> = things.iter().map(|t| t.bounds).collect();
    let middle = hc_pdf::editor::middle(hc_pdf::editor::around(&bounds));
    if let Some((kind, value)) = id.split_once(':') {
        match kind {
            "cover" => all(Change::Cover(value.parse::<f32>().unwrap_or(100.0) / 100.0)),
            "thing-fill" => shapes(Change::Fill(color(value))),
            "thing-line" => shapes(Change::Stroke(color(value))),
            "thick" => shapes(Change::Width(value.parse().unwrap_or(1.0))),
            "line-up" => {
                let line = match value {
                    "left" => Line::Left,
                    "center" => Line::Center,
                    "right" => Line::Right,
                    "top" => Line::Top,
                    "middle" => Line::Middle,
                    _ => Line::Bottom,
                };
                go_by(
                    ui,
                    page,
                    &list,
                    &hc_pdf::editor::line_up(&bounds, line, size),
                );
            }
            "space" => {
                let by = hc_pdf::editor::space_out(&bounds, value == "down");
                go_by(ui, page, &list, &by);
            }
            _ => return false,
        }
        return true;
    }
    match id {
        "turn-left" => all(Change::Place(hc_pdf::editor::turned(middle, -90.0))),
        "turn-right" => all(Change::Place(hc_pdf::editor::turned(middle, 90.0))),
        "flip-across" => all(Change::Place(hc_pdf::editor::sized(middle, -1.0, 1.0))),
        "flip-down" => all(Change::Place(hc_pdf::editor::sized(middle, 1.0, -1.0))),
        "to-front" => all(Change::Front),
        "to-back" => all(Change::Back),
        "forward" => all(Change::Forward),
        "backward" => all(Change::Backward),
        "pic-whole" => all(Change::Whole),
        "pic-crop" => {
            with(|p| p.held.as_mut().map(|h| h.crop = !h.crop));
            show(ui);
            focus(ui);
        }
        "unpick" => {
            // Out of cropping first.
            let crop = with(|p| {
                let h = p.held.as_mut()?;
                Some(std::mem::take(&mut h.crop))
            });
            if crop.flatten() == Some(true) {
                show(ui);
            } else {
                let_go(ui);
            }
            focus(ui);
        }
        "pic-replace" => {
            let n = list[0];
            pick_picture(ui, move |ui, data| {
                let still =
                    with(|p| (p.held.as_ref()).is_some_and(|h| h.page == page && h.list == [n]));
                if still == Some(true) {
                    apply(ui, page, &[(n, Change::Replace(data))]);
                    focus(ui);
                }
            });
        }
        "pic-save" => save(ui, page, list[0]),
        "apart" => all(Change::Apart),
        "double" => all(Change::Copy(hc_pdf::editor::moved(12.0, 12.0))),
        "delete-thing" => all(Change::Delete),
        "copy" => {
            copy(ui);
            focus(ui);
        }
        "cut" => {
            if copy(ui) {
                all(Change::Delete);
            }
        }
        "paste" => paste(ui),
        "select-all" => {
            let count = with(|p| p.things.get(&page).map(|t| t.list.len())).flatten();
            hold(page, (0..count.unwrap_or(0)).collect(), None);
            show(ui);
        }
        _ => return false,
    }
    true
}

/// Moves each thing by its own way; those that stay are left as they are.
fn go_by(ui: &AppWindow, page: usize, list: &[usize], by: &[(f32, f32)]) {
    let changes: Vec<_> = (list.iter().zip(by))
        .filter(|(_, (x, y))| x.abs() + y.abs() > 0.001)
        .map(|(n, (x, y))| (*n, Change::Place(hc_pdf::editor::moved(*x, *y))))
        .collect();
    if !changes.is_empty() && apply(ui, page, &changes) {
        hold(page, list.to_vec(), None);
        show(ui);
    }
    focus(ui);
}

const TURNS: [(&str, &str, &str); 4] = [
    ("turn-left", "Turn left", "تدوير لليسار"),
    ("turn-right", "Turn right", "تدوير لليمين"),
    ("flip-across", "Flip across", "قلب أفقي"),
    ("flip-down", "Flip down", "قلب عمودي"),
];

const ORDER: [(&str, &str, &str); 4] = [
    ("to-front", "To the front", "إلى المقدمة"),
    ("forward", "One forward", "خطوة للأمام"),
    ("backward", "One back", "خطوة للخلف"),
    ("to-back", "To the back", "إلى الخلف"),
];

/// What a menu for the picked things offers; empty for other buttons.
pub fn menu(kind: &str) -> Vec<WordItem> {
    let lang = language();
    let Some(Some(things)) = with(|p| p.held.as_ref().map(|h| things_of(p, h))) else {
        return Vec::new();
    };
    let item = |id: String, label: String, on: bool| WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    };
    let first = things.first();
    match kind {
        "cover" => [100, 90, 75, 50, 25, 10]
            .into_iter()
            .map(|n| {
                let on = first.is_some_and(|t| (t.cover * 100.0 - n as f32).abs() < 1.0);
                // Said as how much is seen through it.
                item(format!("cover:{n}"), format!("{}%", 100 - n), on)
            })
            .collect(),
        "thick" => [0.25, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0]
            .into_iter()
            .map(|n: f32| {
                let on = first.is_some_and(|t| (t.width - n).abs() < 0.05);
                item(format!("thick:{n}"), format!("{n}"), on)
            })
            .collect(),
        "thing-fill" | "thing-line" => (["none", "FFFFFF"].into_iter().chain(COLORS))
            .chain(["FFFF00", "D9D9D9"])
            .map(|c| WordItem {
                color: match c {
                    "none" => swatch(0xFF_FFFF),
                    c => swatch(u32::from_str_radix(c, 16).unwrap_or(0)),
                },
                ..item(format!("{kind}:{c}"), colours::name(c, lang), false)
            })
            .collect(),
        "turn" | "order" => (if kind == "turn" { TURNS } else { ORDER }.iter())
            .map(|(id, english, arabic)| {
                let label = match lang {
                    Language::English => english,
                    Language::Arabic => arabic,
                };
                item((*id).into(), (*label).into(), false)
            })
            .collect(),
        "line-up" => {
            let say = |english: &str, arabic: &str| match lang {
                Language::English => english.to_string(),
                Language::Arabic => arabic.to_string(),
            };
            let mut out = vec![
                item("line-up:left".into(), say("Left", "اليسار"), false),
                item("line-up:center".into(), say("Center", "الوسط أفقيًا"), false),
                item("line-up:right".into(), say("Right", "اليمين"), false),
                item("line-up:top".into(), say("Top", "الأعلى"), false),
                item(
                    "line-up:middle".into(),
                    say("Middle", "الوسط عموديًا"),
                    false,
                ),
                item("line-up:bottom".into(), say("Bottom", "الأسفل"), false),
            ];
            if things.len() > 2 {
                out.push(item(
                    "space:across".into(),
                    say("Space evenly across", "مسافات متساوية أفقيًا"),
                    false,
                ));
                out.push(item(
                    "space:down".into(),
                    say("Space evenly down", "مسافات متساوية عموديًا"),
                    false,
                ));
            }
            out
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ui::PageItem;

    /// A PDF of one page, 200 by 100 points, with this drawing.
    fn file(drawing: &str) -> Vec<u8> {
        let parts = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<<>>>>"
                .to_string(),
            format!("<</Length {}>>stream\n{drawing}\nendstream", drawing.len()),
        ];
        let mut out = "%PDF-1.5\n".to_string();
        let mut places = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            places.push(out.len());
            out.push_str(&format!("{} 0 obj\n{part}\nendobj\n", i + 1));
        }
        let table = out.len();
        out.push_str("xref\n0 5\n0000000000 65535 f \n");
        for p in places {
            out.push_str(&format!("{p:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer<</Size 5/Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n"
        ));
        out.into_bytes()
    }

    /// The app with three boxes on a page that is as large on the screen as
    /// in the file.
    pub fn open(name: &str) -> AppWindow {
        crate::fits::prepare();
        crate::state_for_tests();
        let ui = AppWindow::new().unwrap();
        let path = crate::scratch::dir("test").unwrap().join(name);
        let boxes =
            "1 0 0 rg 10 70 20 20 re f 0 1 0 rg 50 60 20 20 re f 0 0 1 rg 120 50 20 20 re f";
        std::fs::write(&path, file(boxes)).unwrap();
        with_state(|s| {
            let mut p = PdfState::new(path);
            p.on = true;
            p.may = crate::pdf_edit::May::Yes;
            s.pdf = Some(p);
            s.sizes = vec![(200.0, 100.0)];
            s.asked = vec![200];
            s.pages.push(PageItem {
                w: 200.0,
                h: 100.0,
                ..PageItem::default()
            });
        });
        ui
    }

    fn boxes() -> Vec<[i32; 4]> {
        let things = need(0).unwrap();
        (things.list.iter())
            .map(|t| t.bounds.map(|v| v.round() as i32))
            .collect()
    }

    fn pull(ui: &AppWindow, from: (f32, f32), to: (f32, f32)) {
        crate::pdf_edit::press(ui, 1, from.0 / 200.0, from.1 / 100.0, false);
        crate::pdf_edit::drag(ui, 1, to.0 / 200.0, to.1 / 100.0);
        release(ui);
    }

    #[test]
    fn a_shape_is_pulled_and_the_pull_undone() {
        let ui = open("pulled.pdf");
        pull(&ui, (20.0, 20.0), (25.0, 40.0));
        let moved = [[15, 30, 35, 50], [50, 20, 70, 40], [120, 30, 140, 50]];
        assert_eq!(boxes(), moved);
        assert_eq!(tab(), Some("Shape"));
        let b = ui.global::<PdfBridge>();
        assert_eq!((b.get_held(), b.get_held_kind()), (1, 2));
        assert!(with(|p| p.unsaved()).unwrap());

        // Two walks of the arrow keys, written at once when the file is used.
        let right: SharedString = slint::platform::Key::RightArrow.into();
        assert!(key(&ui, &right, false, true) && key(&ui, &right, false, false));
        assert_eq!(boxes()[0], moved[0]);
        assert!(finish(&ui));
        assert_eq!(boxes()[0], [26, 30, 46, 50]);

        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(boxes(), moved);
        assert!(!is_held() && b.get_held() == 0);
        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(boxes()[0], [10, 10, 30, 30]);
        assert!(!with(|p| p.unsaved()).unwrap());
    }

    #[test]
    fn several_are_picked_lined_up_and_spaced() {
        let ui = open("several.pdf");
        // A box around the first two, and the third with Shift.
        pull(&ui, (2.0, 2.0), (80.0, 60.0));
        assert_eq!(ui.global::<PdfBridge>().get_held(), 2);
        crate::pdf_edit::press(&ui, 1, 0.65, 0.4, true);
        release(&ui);
        assert_eq!(ui.global::<PdfBridge>().get_held(), 3);
        assert!(menu("line-up").iter().any(|i| i.id == "space:across"));
        act(&ui, "line-up:top");
        act(&ui, "space:across");
        let even = [[10, 10, 30, 30], [65, 10, 85, 30], [120, 10, 140, 30]];
        assert_eq!(boxes(), even);
        act(&ui, "thing-fill:FFC000");
        let things = need(0).unwrap();
        assert!((things.list.iter()).all(|t| t.fill == Some(Some([0xFF, 0xC0, 0]))));

        // Pressed without a pull, one is picked by itself.
        pull(&ui, (75.0, 20.0), (75.0, 20.0));
        assert_eq!(ui.global::<PdfBridge>().get_held(), 1);
        act(&ui, "delete-thing");
        assert_eq!(boxes().len(), 2);
        assert!(!is_held());
    }

    #[test]
    fn what_is_copied_is_put_beside_itself() {
        let ui = open("copied.pdf");
        pull(&ui, (60.0, 30.0), (60.0, 30.0));
        act(&ui, "copy");
        paste(&ui);
        paste(&ui);
        assert_eq!(boxes()[3..], [[62, 32, 82, 52], [74, 44, 94, 64]]);
        assert_eq!(ui.global::<PdfBridge>().get_held(), 1);
    }
}
