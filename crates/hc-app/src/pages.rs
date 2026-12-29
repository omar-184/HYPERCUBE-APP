//! The page pictures on a tool's sheet: the grid of Organize PDF and the box
//! of Crop PDF. The pictures are drawn on their own thread, only those in
//! view.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::ui::{AppWindow, PageTile, PagesBridge};
use crate::with_state;
use hc_ui::arrange::Arrangement;

type Picture = SharedPixelBuffer<Rgba8Pixel>;

/// The room for a page in the grid and in the crop box (see pages.slint).
/// Pictures are drawn at the size they show, so that they stay sharp.
const TILE: (f32, f32) = (120.0, 118.0);
const CROP: (f32, f32) = (560.0, 322.0);
/// Pictures kept; more are drawn again when they come back into view.
const KEPT: usize = 300;
const MM: f32 = 25.4 / 72.0;

/// What the sheet asks of the drawing thread.
enum Want {
    /// These pages of the grid, in this order.
    Tiles(Vec<usize>),
    /// This page whole, without its crop.
    Whole(usize),
}

/// What is known about the file on the sheet.
#[derive(Default)]
struct Sheet {
    /// Counts the sheets, so that a picture of the last one is not taken.
    turn: u64,
    ask: Option<Sender<Want>>,
    order: Arrangement,
    count: usize,
    pictures: HashMap<usize, Picture>,
    /// Pages asked for and not drawn yet.
    asked: Vec<usize>,
    /// Width and height in mm of the page in the crop box.
    size: (f32, f32),
    crop_page: usize,
}

thread_local! {
    static SHEET: std::cell::RefCell<Sheet> = std::cell::RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut Sheet) -> R) -> R {
    SHEET.with(|s| f(&mut s.borrow_mut()))
}

/// Forgets the last sheet's file and pictures; its thread ends.
pub(crate) fn close(ui: &AppWindow) {
    with(|s| {
        *s = Sheet {
            turn: s.turn + 1,
            ..Sheet::default()
        }
    });
    let b = ui.global::<PagesBridge>();
    b.set_holding(false);
    b.set_tiles(ModelRc::default());
    b.set_crop_picture(Image::default());
    b.set_crop_ready(false);
    b.set_crop_count(0);
}

/// Starts on a tool's sheet that shows pages of `file`.
pub(crate) fn open(ui: &AppWindow, tool: &str, file: Option<PathBuf>) {
    close(ui);
    let (true, Some(file)) = (matches!(tool, "organize" | "crop"), file) else {
        return;
    };
    let (ask, wants) = channel();
    let turn = with(|s| {
        s.crop_page = 1;
        if tool == "crop" {
            let _ = ask.send(Want::Whole(1));
        }
        s.ask = Some(ask);
        s.turn
    });
    if tool == "crop" {
        read_margins(ui, &ui.get_form_margins());
    }
    let scale = ui.window().scale_factor();
    let ui = ui.as_weak();
    std::thread::spawn(move || draw(&file, &wants, turn, scale, &ui));
}

/// Draws what is wanted until the sheet closes. A file that does not open
/// shows no pictures; running the tool says why.
fn draw(
    file: &std::path::Path,
    wants: &Receiver<Want>,
    turn: u64,
    scale: f32,
    ui: &slint::Weak<AppWindow>,
) {
    let Ok(mut doc) = hc_pdf::Document::open(&crate::pdf_edit::now(file)) else {
        return;
    };
    let count = doc.page_count();
    let _ = ui.upgrade_in_event_loop(move |ui| counted(&ui, turn, count));
    let mut queue: Vec<usize> = Vec::new();
    loop {
        // Only the last wish counts: the list may have been pulled on.
        let mut want = if queue.is_empty() {
            match wants.recv() {
                Ok(w) => Some(w),
                Err(_) => return,
            }
        } else {
            None
        };
        loop {
            match wants.try_recv() {
                Ok(w) => want = Some(w),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }
        match want {
            Some(Want::Tiles(pages)) => {
                queue = pages;
                queue.reverse();
            }
            Some(Want::Whole(page)) => {
                let _ = doc.uncrop(page);
                let size = doc
                    .page_size(page)
                    .map_or((0.0, 0.0), |s| (s.width * MM, s.height * MM));
                if let Some(picture) = picture(&doc, page, CROP, scale) {
                    let _ =
                        ui.upgrade_in_event_loop(move |ui| whole(&ui, turn, page, size, picture));
                }
                continue;
            }
            None => {}
        }
        if let Some(page) = queue.pop()
            && let Some(picture) = picture(&doc, page, TILE, scale)
        {
            let _ = ui.upgrade_in_event_loop(move |ui| drawn(&ui, turn, page, picture));
        }
    }
}

fn picture(doc: &hc_pdf::Document, page: usize, (w, h): (f32, f32), scale: f32) -> Option<Picture> {
    let size = doc.page_size(page).ok()?;
    let width = w.min(h * size.width / size.height.max(1.0)) * scale;
    let b = doc.render(page, width.ceil() as u32).ok()?;
    Some(Picture::clone_from_slice(&b.rgba, b.width, b.height))
}

fn counted(ui: &AppWindow, turn: u64, count: usize) {
    if with(|s| s.turn != turn) {
        return;
    }
    let b = ui.global::<PagesBridge>();
    if with_state(|s| s.form_tool) == "crop" {
        b.set_crop_count(count as i32);
        return;
    }
    with(|s| {
        s.count = count;
        s.order = Arrangement::new(count);
    });
    // A list typed before the pages were counted.
    let typed = ui.get_form_pages();
    if typed.is_empty() {
        show(ui, true);
    } else {
        read_order(ui, &typed);
        show(ui, false);
    }
}

/// Puts the order on the sheet, and in the list under the grid with `write`.
fn show(ui: &AppWindow, write: bool) {
    let b = ui.global::<PagesBridge>();
    let (tiles, at, undo, text) = with(|s| {
        let tiles: Vec<PageTile> = s
            .order
            .pages()
            .iter()
            .map(|&(page, turn)| tile(&s.pictures, page, turn))
            .collect();
        let text = hc_pdf::ranges::write_turned(s.order.pages());
        (tiles, s.order.at(), s.order.can_undo(), text)
    });
    // The same number of tiles: the grid keeps its place and only changes
    // what they show.
    let model = b.get_tiles();
    match model.as_any().downcast_ref::<VecModel<PageTile>>() {
        Some(old) if old.row_count() == tiles.len() => {
            for (i, t) in tiles.into_iter().enumerate() {
                old.set_row_data(i, t);
            }
        }
        _ => b.set_tiles(ModelRc::new(VecModel::from(tiles))),
    }
    b.set_at(at as i32);
    b.set_can_undo(undo);
    if write {
        ui.set_form_pages(text.into());
    }
}

fn tile(pictures: &HashMap<usize, Picture>, page: usize, turn: i32) -> PageTile {
    let picture = pictures.get(&page);
    PageTile {
        page: page as i32,
        ready: picture.is_some(),
        picture: picture
            .map(|p| Image::from_rgba8(turned(p, turn)))
            .unwrap_or_default(),
    }
}

/// The picture turned clockwise by a multiple of 90 degrees.
fn turned(p: &Picture, turn: i32) -> Picture {
    let turn = turn.rem_euclid(360);
    if turn == 0 {
        return p.clone();
    }
    let (w, h) = (p.width() as usize, p.height() as usize);
    let (nw, nh) = if turn == 180 { (w, h) } else { (h, w) };
    let mut out = Picture::new(nw as u32, nh as u32);
    let from = p.as_slice();
    for (i, to) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % nw, i / nw);
        let (sx, sy) = match turn {
            90 => (y, h - 1 - x),
            180 => (w - 1 - x, h - 1 - y),
            _ => (w - 1 - y, x),
        };
        *to = from[sy * w + sx];
    }
    out
}

fn drawn(ui: &AppWindow, turn: u64, page: usize, picture: Picture) {
    let b = ui.global::<PagesBridge>();
    let changed = with(|s| {
        if s.turn != turn {
            return Vec::new();
        }
        s.asked.retain(|&p| p != page);
        s.pictures.insert(page, picture);
        s.order
            .pages()
            .iter()
            .enumerate()
            .filter(|(_, p)| p.0 == page)
            .map(|(i, &(page, turn))| (i, tile(&s.pictures, page, turn)))
            .collect()
    });
    let tiles = b.get_tiles();
    for (i, t) in changed {
        tiles.set_row_data(i, t);
    }
}

/// Asks for the pictures at the places `first` to `last`, and lets go of
/// others when there are many.
fn seen(ui: &AppWindow, first: i32, last: i32) {
    let dropped = with(|s| {
        let (first, last) = (first.max(0) as usize, last.max(0) as usize);
        let order = s.order.pages();
        // One screen on, too, for a list that is being pulled.
        let ahead = (last + last.saturating_sub(first)).min(order.len());
        let mut near: Vec<usize> = Vec::new();
        for &(page, _) in order.get(first..ahead).unwrap_or_default() {
            if !near.contains(&page) {
                near.push(page);
            }
        }
        let dropped = s.pictures.len() > KEPT;
        if dropped {
            s.pictures.retain(|page, _| near.contains(page));
        }
        near.retain(|page| !s.pictures.contains_key(page));
        if !near.is_empty() && near != s.asked {
            s.asked.clone_from(&near);
            if let Some(ask) = &s.ask {
                let _ = ask.send(Want::Tiles(near));
            }
        }
        dropped
    });
    if dropped {
        show(ui, false);
    }
}

fn read_order(ui: &AppWindow, text: &str) {
    let done = with(|s| {
        hc_pdf::ranges::parse_turned(text, s.count)
            .map(|pages| s.order.typed(pages))
            .is_ok()
    });
    if done {
        show(ui, false);
    }
}

// ---- The crop box ----

fn whole(ui: &AppWindow, turn: u64, page: usize, size: (f32, f32), picture: Picture) {
    if with(|s| s.turn != turn || s.crop_page != page) {
        return;
    }
    let b = ui.global::<PagesBridge>();
    with(|s| s.size = size);
    b.set_crop_ratio(size.0 / size.1.max(1.0));
    b.set_crop_picture(Image::from_rgba8(picture));
    b.set_crop_ready(true);
    // The margins are in mm: on a page of another size the box differs.
    read_margins(ui, &ui.get_form_margins());
}

/// Puts the box where the margins say.
fn read_margins(ui: &AppWindow, text: &str) {
    let (w, h) = with(|s| s.size);
    let Ok(m) = crate::run_tool::margins(text) else {
        return;
    };
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let b = ui.global::<PagesBridge>();
    let share = |points: f32, of: f32| (points * MM / of).clamp(0.0, 0.95);
    let (left, top) = (share(m.left, w), share(m.top, h));
    b.set_cut_left(left);
    b.set_cut_top(top);
    b.set_cut_right(share(m.right, w).min(0.95 - left).max(0.0));
    b.set_cut_bottom(share(m.bottom, h).min(0.95 - top).max(0.0));
}

/// Writes the box as margins: top, right, bottom, left in mm.
fn write_margins(ui: &AppWindow) {
    let (w, h) = with(|s| s.size);
    let b = ui.global::<PagesBridge>();
    let sides = [
        b.get_cut_top() * h,
        b.get_cut_right() * w,
        b.get_cut_bottom() * h,
        b.get_cut_left() * w,
    ];
    let text = sides.map(|mm| format!("{}", (mm.max(0.0) * 2.0).round() / 2.0));
    ui.set_form_margins(text.join(", ").into());
}

pub(crate) fn wire(ui: &AppWindow) {
    let b = ui.global::<PagesBridge>();
    let w = ui.as_weak();
    b.on_action(move |what| {
        let ui = w.unwrap();
        if ui.get_form_busy() {
            return;
        }
        with(|s| match what.as_str() {
            "earlier" => s.order.step(false),
            "later" => s.order.step(true),
            "left" => s.order.turn(-90),
            "right" => s.order.turn(90),
            "delete" => s.order.remove(),
            _ => s.order.undo(),
        });
        show(&ui, true);
    });
    let w = ui.as_weak();
    b.on_pick(move |i| {
        let at = with(|s| {
            if let Ok(i) = usize::try_from(i) {
                s.order.pick(i);
            }
            s.order.at()
        });
        w.unwrap().global::<PagesBridge>().set_at(at as i32);
    });
    let w = ui.as_weak();
    b.on_move(move |from, gap| {
        with(|s| s.order.move_to(from.max(0) as usize, gap.max(0) as usize));
        show(&w.unwrap(), true);
    });
    let w = ui.as_weak();
    b.on_seen(move |first, last| seen(&w.unwrap(), first, last));
    let w = ui.as_weak();
    b.on_typed(move |text| {
        let ui = w.unwrap();
        if with_state(|s| s.form_tool) == "crop" {
            read_margins(&ui, &text);
        } else {
            read_order(&ui, &text);
        }
    });
    let w = ui.as_weak();
    b.on_cut(move || write_margins(&w.unwrap()));
    let w = ui.as_weak();
    b.on_crop_step(move |step| {
        let ui = w.unwrap();
        let count = ui.global::<PagesBridge>().get_crop_count().max(1) as usize;
        let page = with(|s| {
            s.crop_page = s.crop_page.saturating_add_signed(step as isize);
            s.crop_page = s.crop_page.clamp(1, count);
            if let Some(ask) = &s.ask {
                let _ = ask.send(Want::Whole(s.crop_page));
            }
            s.crop_page
        });
        ui.global::<PagesBridge>().set_crop_page(page as i32);
    });
    let w = ui.as_weak();
    b.on_close(move || close(&w.unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_turn_clockwise() {
        // 1 2 3
        // 4 5 6
        let p = Picture::clone_from_slice(&[1u8, 2, 3, 4, 5, 6].map(|v| [v; 4]).concat(), 3, 2);
        let seen = |turn| {
            let t = turned(&p, turn);
            let v: Vec<u8> = t.as_slice().iter().map(|c| c.r).collect();
            (t.width(), v)
        };
        assert_eq!(seen(0), (3, vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(seen(90), (2, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(seen(180), (3, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(seen(270), (2, vec![3, 6, 2, 5, 1, 4]));
    }
}
