//! What is put on the pages and can be changed later: links, headers and
//! footers, Bates numbers and backgrounds. Each has a sheet, `ui/placed.slint`.

use std::cell::RefCell;
use std::path::PathBuf;

use hc_pdf::furniture::{Back, Band, Furniture, Kind, What};
use hc_pdf::links::{Link, Links, Target};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::notes::{corners, on_page};
use super::{COLORS, changed, focus, pick, say, set_on, show_place, size_of, with, words};
use crate::ui::{AppWindow, PdfBridge, PdfHot, PlacedBridge, WordItem};
use crate::word::swatch;
use crate::{colours, errors, file_name, language, reader, with_state};

type Point = [f32; 2];

/// The sizes of letters there are to choose from.
const SIZES: [f32; 10] = [7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0];
/// Distances from the edge: up and down, and to the sides.
const MARGINS: [[f32; 2]; 3] = [[14.0, 20.0], [28.0, 40.0], [57.0, 57.0]];
const COVERS: [f32; 5] = [1.0, 0.75, 0.5, 0.25, 0.1];
/// Paper colours, soft enough to read on.
const PAPER: [&str; 10] = [
    "FFFFE0", "FFF2CC", "FCE4D6", "F8E1EC", "E8E0F5", "DDEBF7", "E2F0D9", "EDEDED", "D9D9D9",
    "FFFFFF",
];

/// A link that is drawn, moved or pulled.
struct Draft {
    page: usize,
    from: Point,
    now: Point,
    /// The link under the pointer, and which sides go along.
    on: Option<(Link, [bool; 4])>,
    far: bool,
}

/// What the open sheet is about.
#[derive(Clone)]
enum Open {
    /// New links in these boxes of pages, from 0.
    New(Vec<(usize, [f32; 4])>),
    /// The link of a page.
    Link(usize, usize),
    Kind(Kind),
}

/// The links of a version of the file.
struct Read {
    file: PathBuf,
    doc: Links,
    list: Vec<Link>,
}

#[derive(Default)]
pub struct Placed {
    /// The tool for links is out.
    out: bool,
    read: Option<Read>,
    reading: Option<PathBuf>,
    draft: Option<Draft>,
    open: Option<Open>,
    /// The picture of a background; an empty one is the one in the file.
    picture: Option<Vec<u8>>,
    /// What the file has already, for what the sheet does not show.
    was: Option<Band>,
}

impl Placed {
    /// The page on which something is drawn.
    pub fn page(&self) -> Option<usize> {
        self.draft.as_ref().map(|d| d.page)
    }

    /// The tool is laid down. False when it was not out.
    pub fn lay_down(&mut self) -> bool {
        self.draft = None;
        std::mem::take(&mut self.out)
    }
}

thread_local! {
    /// The Bates numbers that were written last, with the next one: the next
    /// file goes on with them.
    static NEXT: RefCell<Option<Band>> = const { RefCell::new(None) };
}

/// The tool of this name, if it is one of these.
pub fn tool(id: &str) -> Option<&'static str> {
    ["links", "header", "bates", "background"]
        .into_iter()
        .find(|t| *t == id)
}

pub fn is_out() -> bool {
    with(|p| p.placed.out) == Some(true)
}

/// A button of the Insert tab, or a tool from "All tools".
pub fn start(ui: &AppWindow, id: &str) {
    let Some(id) = tool(id) else { return };
    let again = id == "links" && is_out();
    // Before the text is let go of below.
    let picked = reader::picked_areas();
    super::settle(ui);
    super::notes::put_away(ui);
    if again {
        return focus(ui);
    }
    crate::marking::leave(ui);
    super::allowed(ui, move |ui| {
        if super::is_on() {
            set_on(ui, false);
        }
        match Kind::from_name(id) {
            Some(kind) => open_kind(ui, kind),
            None => {
                with(|p| p.placed.out = true);
                super::show(ui);
                if picked.is_empty() {
                    say(
                        ui,
                        &words(
                            "Drag a box where the link goes, or click a link to change it. Esc stops.",
                            "اسحب مربعًا في مكان الرابط، أو انقر رابطًا لتغييره. زر Esc للتوقف.",
                        ),
                    );
                    return focus(ui);
                }
                let boxes = (picked.into_iter())
                    .flat_map(|(page, areas)| {
                        let (w, h) = size_of(page);
                        (areas.into_iter())
                            .map(move |[l, t, r, b]| (page, [l * w, t * h, r * w, b * h]))
                    })
                    .collect();
                reader::clear(ui);
                open_link(ui, Open::New(boxes));
            }
        }
    });
}

/// Has the links of the file read while their tool is out.
fn ask(ui: &AppWindow) {
    let wanted = with(|p| {
        let file = p.file().to_path_buf();
        let there = p.placed.read.as_ref().is_some_and(|r| r.file == file);
        let new = p.placed.out && !there && p.placed.reading.as_ref() != Some(&file);
        new.then(|| {
            p.placed.reading = Some(file.clone());
            file
        })
    });
    let Some(Some(file)) = wanted else { return };
    aside(
        ui,
        move || (read(&file).ok(), file),
        |ui, (read, file)| {
            with(|p| {
                if p.placed.reading.as_ref() == Some(&file) {
                    p.placed.reading = None;
                    p.placed.read = read;
                }
            });
            show(ui);
        },
    );
}

/// Does `work` beside the window, and `then` with what it gives.
fn aside<T: Send + 'static>(
    ui: &AppWindow,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&AppWindow, T) + Send + 'static,
) {
    if cfg!(test) {
        return then(ui, work());
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let done = work();
        let _ = weak.upgrade_in_event_loop(move |ui| then(&ui, done));
    });
}

fn read(file: &PathBuf) -> Result<Read, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let doc = Links::open(&bytes).map_err(|e| e.to_string())?;
    let list = doc.all().map_err(|e| e.to_string())?;
    let file = file.clone();
    Ok(Read { file, doc, list })
}

/// Changes the links and shows the page (from 0).
fn edit(
    ui: &AppWindow,
    page: usize,
    make: impl FnOnce(&mut Links) -> hc_pdf::Result<()>,
) -> Result<(), String> {
    let (file, had) = with(|p| {
        let file = p.file().to_path_buf();
        let had = p.placed.read.as_ref().filter(|r| r.file == file);
        // A copy: a change that fails half way leaves the links as they are.
        (file, had.map(|r| r.doc.clone()))
    })
    .ok_or("no PDF is open")?;
    let mut doc = match had {
        Some(doc) => doc,
        None => read(&file)?.doc,
    };
    let told = |e: hc_pdf::PdfError| e.to_string();
    make(&mut doc).map_err(told)?;
    let bytes = doc.to_bytes().map_err(told)?;
    let list = doc.all().map_err(told)?;
    changed(ui, &bytes, page)?;
    with(|p| {
        let file = p.file().to_path_buf();
        p.placed.read = Some(Read { file, doc, list });
    });
    show(ui);
    Ok(())
}

/// The link at a point, and which of its sides are pulled there.
fn link_at(list: &[Link], page: usize, p: Point, near: f32) -> Option<(Link, [bool; 4])> {
    let on = (list.iter().rev()).find(|l| {
        let [x0, y0, x1, y1] = l.bounds;
        let edge = near / 2.0;
        l.page == page + 1
            && (x0 - edge..=x1 + edge).contains(&p[0])
            && (y0 - edge..=y1 + edge).contains(&p[1])
    })?;
    let b = on.bounds;
    // A small link can still be held in its middle.
    let near = [0, 1].map(|i| near.min((b[i + 2] - b[i]) / 4.0));
    let mut sides = [0, 1, 2, 3].map(|i| (p[i % 2] - b[i]).abs() <= near[i % 2]);
    if sides == [false; 4] {
        sides = [true; 4];
    }
    Some((on.clone(), sides))
}

impl Draft {
    /// The box as it is now.
    fn bounds(&self) -> [f32; 4] {
        let (a, b) = (self.from, self.now);
        let Some((link, sides)) = &self.on else {
            return [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            ];
        };
        let mut out = link.bounds;
        let size = size_of(self.page);
        for i in 0..2 {
            let mut by = b[i] - a[i];
            if sides[i] && sides[i + 2] {
                // Moved as a whole, it stays on the page.
                let room = [size.0, size.1][i];
                by = by.max(-out[i]).min((room - out[i + 2]).max(0.0));
            }
            if sides[i] {
                out[i] += by;
            }
            if sides[i + 2] {
                out[i + 2] += by;
            }
            if out[i + 2] - out[i] < 4.0 {
                match sides[i] {
                    true => out[i] = out[i + 2] - 4.0,
                    false => out[i + 2] = out[i] + 4.0,
                }
            }
        }
        out
    }
}

/// The pointer goes down on the pages. False when the tool is not out.
pub fn down(ui: &AppWindow, x: f32, y: f32) -> bool {
    if !is_out() {
        return false;
    }
    let view = ui.get_view_width();
    let Some((page, fx, fy)) = with_state(|s| reader::page_at(s, x, y, view)) else {
        return true;
    };
    let inside = |v: f32| (0.0..=1.0).contains(&v);
    if !inside(fx) || !inside(fy) {
        return true;
    }
    let size = size_of(page);
    let at = [fx * size.0, fy * size.1];
    let near = pick::near(ui) * pick::dot(page, size);
    with(|p| {
        let list = p.placed.read.as_ref().map(|r| &r.list[..]);
        let on = link_at(list.unwrap_or_default(), page, at, near);
        p.placed.draft = Some(Draft {
            page,
            from: at,
            now: at,
            on,
            far: false,
        });
    });
    true
}

pub fn moved(ui: &AppWindow, x: f32, y: f32) -> bool {
    if !is_out() {
        return false;
    }
    let Some(page) = with(|p| p.placed.page()).flatten() else {
        return true;
    };
    let Some(at) = on_page(ui, page, x, y) else {
        return true;
    };
    let least = 4.0 * pick::dot(page, size_of(page));
    with(|p| {
        if let Some(d) = &mut p.placed.draft {
            d.now = at;
            d.far |= (at[0] - d.from[0]).hypot(at[1] - d.from[1]) > least;
        }
    });
    show_draft(ui);
    true
}

pub fn up(ui: &AppWindow) -> bool {
    if !is_out() {
        return false;
    }
    let Some(Some(d)) = with(|p| p.placed.draft.take()) else {
        return true;
    };
    show_draft(ui);
    match &d.on {
        Some((link, _)) if !d.far => open_link(ui, Open::Link(d.page, link.at)),
        Some((link, _)) => {
            let to = d.bounds();
            if let Err(e) = edit(ui, d.page, |l| l.place(d.page + 1, link.at, to)) {
                say(ui, &e);
            }
        }
        None if d.far => {
            let [l, t, r, b] = d.bounds();
            // A line along a word is meant as a box around it.
            let b = b.max(t + 6.0);
            open_link(ui, Open::New(vec![(d.page, [l, t, r.max(l + 6.0), b])]));
        }
        None => say(
            ui,
            &words(
                "Drag a box where the link goes.",
                "اسحب مربعًا في مكان الرابط.",
            ),
        ),
    }
    true
}

/// The box that is drawn or pulled, on a drawing 1000 wide.
fn show_draft(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    let drawn = with(|p| {
        let d = p.placed.draft.as_ref().filter(|d| d.far)?;
        Some((d.page, d.on.is_some(), d.from, d.now))
    });
    let Some(Some((page, ..))) = drawn else {
        if is_out() {
            b.set_draft("".into());
        }
        return;
    };
    // `bounds` asks for the size of the page, so not inside `with`.
    let Some(Some(draft)) = with(|p| p.placed.draft.take()) else {
        return;
    };
    let bounds = draft.bounds();
    with(|p| p.placed.draft = Some(draft));
    let size = size_of(page);
    let blue = slint::Color::from_rgb_u8(0, 0x71, 0xe3);
    b.set_draft(pick::outline(&corners(bounds), size).into());
    b.set_draft_wide(1.5);
    b.set_draft_color(blue);
    b.set_draft_fill(blue.with_alpha(0.15));
    b.set_draft_cover(1.0);
    b.set_draft_tall(1000.0 * size.1 / size.0);
    show_place(ui);
}

/// Hands the links to the window.
pub(super) fn show(ui: &AppWindow) {
    ask(ui);
    let list = with(|p| {
        let out = p.placed.out;
        let read = p.placed.read.as_ref().filter(|r| out && r.file == p.file());
        read.map(|r| r.list.clone())
    });
    let frames: Vec<PdfHot> = (list.flatten().unwrap_or_default().iter())
        .map(|l| {
            let size = size_of(l.page - 1);
            let [x0, y0, x1, y1] = l.bounds;
            PdfHot {
                page: l.page as i32,
                at: l.at as i32,
                x: x0 / size.0,
                y: y0 / size.1,
                w: (x1 - x0) / size.0,
                h: (y1 - y0) / size.1,
            }
        })
        .collect();
    ui.global::<PlacedBridge>()
        .set_frames(ModelRc::new(VecModel::from(frames)));
    if is_out() {
        show_draft(ui);
    }
}

/// Opens the sheet for a link.
fn open_link(ui: &AppWindow, what: Open) {
    let b = ui.global::<PlacedBridge>();
    let target = with(|p| match &what {
        Open::Link(page, at) => {
            let list = &p.placed.read.as_ref()?.list;
            let link = list.iter().find(|l| (l.page, l.at) == (page + 1, *at))?;
            Some(link.target.clone())
        }
        _ => None,
    })
    .flatten();
    b.set_old(matches!(what, Open::Link(..)));
    b.set_link_kind(i32::from(matches!(target, Some(Target::Page(_)))));
    let (address, page) = match target {
        Some(Target::Web(to)) => (to, String::new()),
        Some(Target::Page(n)) => (String::new(), n.to_string()),
        _ => Default::default(),
    };
    b.set_link_address(address.into());
    b.set_link_page(page.into());
    b.set_page_count(with_state(|s| s.sizes.len()) as i32);
    open(ui, what, "links");
}

fn open(ui: &AppWindow, what: Open, sheet: &str) {
    with(|p| p.placed.open = Some(what));
    let b = ui.global::<PlacedBridge>();
    b.set_error("".into());
    b.set_busy(false);
    b.set_sheet(sheet.into());
    crate::window::raise_keyboard();
}

/// Opens the sheet for a header, for Bates numbers or for a background, with
/// what the file has of it.
fn open_kind(ui: &AppWindow, kind: Kind) {
    let Some(file) = with(|p| p.file().to_path_buf()) else {
        return;
    };
    aside(
        ui,
        move || {
            let found = (std::fs::read(&file).map_err(|e| e.to_string()))
                .and_then(|b| Furniture::open(&b).map_err(|e| e.to_string()))
                .map(|f| f.list().into_iter().find(|f| f.what.kind() == kind));
            (found, file)
        },
        move |ui, (found, file)| {
            if with(|p| p.file() == file) != Some(true) {
                return;
            }
            match found {
                Ok(found) => {
                    let pages = found.as_ref().map(|f| f.pages.clone());
                    let what = found.map(|f| f.what);
                    fill(ui, kind, what, &pages.unwrap_or_default());
                    open(ui, Open::Kind(kind), kind.name());
                }
                Err(e) => say(ui, &e),
            }
        },
    );
}

fn strings(all: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    let all: Vec<SharedString> = all.into_iter().map(SharedString::from).collect();
    ModelRc::new(VecModel::from(all))
}

/// The sizes to choose from, with the one that is used now.
fn sizes(now: f32) -> (Vec<f32>, usize) {
    let mut all = SIZES.to_vec();
    if !all.contains(&now) {
        all.push(now);
        all.sort_by(f32::total_cmp);
    }
    let at = all.iter().position(|s| *s == now).unwrap_or(0);
    (all, at)
}

fn margins(now: [f32; 2]) -> (Vec<[f32; 2]>, usize) {
    let mut all = MARGINS.to_vec();
    if !all.contains(&now) {
        all.push(now);
    }
    let at = all.iter().position(|m| *m == now).unwrap_or(1);
    (all, at)
}

/// The colours to choose from, and which it is.
fn colors(now: Option<[u8; 3]>, paper: bool) -> (Vec<Option<[u8; 3]>>, usize) {
    let list: &[&str] = if paper { &PAPER } else { &COLORS };
    let mut all: Vec<Option<[u8; 3]>> = paper.then_some(None).into_iter().collect();
    all.extend(list.iter().map(|c| pick::color(c)));
    if !all.contains(&now) {
        all.push(now);
    }
    let at = all.iter().position(|c| *c == now).unwrap_or(0);
    (all, at)
}

fn color_items(all: &[Option<[u8; 3]>]) -> ModelRc<WordItem> {
    let lang = language();
    let items: Vec<WordItem> = (all.iter())
        .map(|c| {
            let (rgb, label) = match c {
                Some([r, g, b]) => {
                    let hex = format!("{r:02X}{g:02X}{b:02X}");
                    let name = colours::name(&hex, lang);
                    (u32::from_be_bytes([0, *r, *g, *b]), name)
                }
                None => (0xFF_FFFF, words("No color", "بلا لون")),
            };
            WordItem {
                id: SharedString::new(),
                label: label.into(),
                on: false,
                color: swatch(rgb),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// Page numbers as they are typed: "1-3, 5".
fn list_of(pages: &[usize]) -> String {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for page in pages {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == *page => *end = *page,
            _ => out.push((*page, *page)),
        }
    }
    let parts: Vec<String> = (out.iter())
        .map(|(a, b)| match a == b {
            true => a.to_string(),
            false => format!("{a}-{b}"),
        })
        .collect();
    parts.join(", ")
}

/// Shows a sheet as with a file open, one that is there already.
#[cfg(test)]
pub fn sheet_example(ui: &AppWindow, id: &str) {
    crate::state_for_tests();
    let b = ui.global::<PlacedBridge>();
    if let Some(kind) = Kind::from_name(id) {
        fill(ui, kind, None, &[]);
    }
    b.set_old(true);
    b.set_picture("logo.png".into());
    b.set_error("This is not a number: x".into());
    b.set_sheet(id.into());
}

/// Fills the sheet with what the file has, or with what is usual.
fn fill(ui: &AppWindow, kind: Kind, had: Option<What>, pages: &[usize]) {
    let b = ui.global::<PlacedBridge>();
    let count = with_state(|s| s.sizes.len());
    b.set_old(had.is_some());
    let all = pages.is_empty() || pages.len() == count;
    b.set_pages(if all { String::new() } else { list_of(pages) }.into());
    let mut picture = None;
    let mut was = None;
    match had {
        Some(What::Background(_)) | None if kind == Kind::Background => {
            let back = match had {
                Some(What::Background(back)) => back,
                _ => Back {
                    color: pick::color(PAPER[0]),
                    ..Back::default()
                },
            };
            let (all, at) = colors(back.color, true);
            b.set_colors(color_items(&all));
            b.set_color(at as i32);
            let near = |c: &f32| ((*c - back.cover).abs() * 1000.0) as i32;
            let cover = COVERS.iter().enumerate().min_by_key(|(_, c)| near(c));
            b.set_cover(cover.map_or(0, |(i, _)| i as i32));
            let name = match back.picture {
                Some(_) => words("The picture in the file", "الصورة الموجودة في الملف"),
                None => String::new(),
            };
            b.set_picture(name.into());
            picture = back.picture;
        }
        had => {
            let band = match had {
                Some(What::Header(band) | What::Bates(band)) => band,
                _ => match NEXT.with_borrow(Clone::clone) {
                    Some(band) if kind == Kind::Bates => band,
                    _ => usual(kind),
                },
            };
            let [t0, t1, t2, t3, t4, t5] = band.texts.clone().map(SharedString::from);
            b.set_t0(t0);
            b.set_t1(t1);
            b.set_t2(t2);
            b.set_t3(t3);
            b.set_t4(t4);
            b.set_t5(t5);
            let place = band.texts.iter().position(|t| !t.is_empty());
            b.set_place(place.unwrap_or(5) as i32);
            let (all, at) = sizes(band.size);
            b.set_sizes(strings(all.iter().map(f32::to_string)));
            b.set_size(at as i32);
            let (all, at) = margins(band.margins);
            let names = [
                words("Small", "صغيرة"),
                words("Normal", "عادية"),
                words("Large", "كبيرة"),
                words("As it is now", "كما هي الآن"),
            ];
            b.set_margins(strings(names.into_iter().take(all.len())));
            b.set_margin(at as i32);
            let (all, at) = colors(Some(band.color), false);
            b.set_colors(color_items(&all));
            b.set_color(at as i32);
            b.set_start(band.start.to_string().into());
            b.set_before(band.before.clone().into());
            b.set_after(band.after.clone().into());
            b.set_digits(band.digits.to_string().into());
            was = Some(band);
        }
    }
    with(|p| {
        p.placed.picture = picture;
        p.placed.was = was;
    });
    example(ui);
}

/// A header or a Bates number before anything is chosen.
fn usual(kind: Kind) -> Band {
    let mut band = Band::default();
    if kind == Kind::Bates {
        band.texts[5] = "{bates}".into();
    }
    band
}

/// A number that was typed, in the digits of either language.
fn number(text: &str, what: &str) -> Result<usize, String> {
    let text = hc_core::digits::western(text.trim());
    text.parse()
        .map_err(|_| format!("{what}: \u{2068}{text}\u{2069}"))
}

/// The header or the Bates numbers as the sheet has them.
fn band(b: &PlacedBridge, kind: Kind) -> Result<Band, String> {
    let was = with(|p| p.placed.was.clone()).flatten();
    let was = was.unwrap_or_else(|| usual(kind));
    let texts = match kind {
        Kind::Bates => {
            let mut texts = <[String; 6]>::default();
            texts[b.get_place().clamp(0, 5) as usize] = "{bates}".into();
            texts
        }
        _ => [
            b.get_t0(),
            b.get_t1(),
            b.get_t2(),
            b.get_t3(),
            b.get_t4(),
            b.get_t5(),
        ]
        .map(|t| t.trim().to_string()),
    };
    let not = words("This is not a number", "هذا ليس رقمًا");
    let at = |n: i32| n.max(0) as usize;
    let day = if super::note_list::month_first() {
        "%-m/%-d/%Y"
    } else {
        "%-d/%-m/%Y"
    };
    let name = with(|p| p.path.file_stem().map(|n| n.to_string_lossy().into_owned()));
    let color = colors(Some(was.color), false).0;
    Ok(Band {
        texts,
        size: sizes(was.size)
            .0
            .get(at(b.get_size()))
            .copied()
            .unwrap_or(was.size),
        color: (color.get(at(b.get_color())).copied().flatten()).unwrap_or(was.color),
        margins: (margins(was.margins).0.get(at(b.get_margin())).copied()).unwrap_or(was.margins),
        start: number(&b.get_start(), &not)?,
        digits: match kind {
            Kind::Bates => number(&b.get_digits(), &not)?.clamp(1, 15),
            _ => was.digits,
        },
        date: chrono::Local::now().format(day).to_string(),
        file: name.flatten().unwrap_or_default(),
        before: b.get_before().into(),
        after: b.get_after().into(),
    })
}

/// How the first Bates number looks.
fn example(ui: &AppWindow) {
    let b = ui.global::<PlacedBridge>();
    let shown = (band(&b, Kind::Bates).ok())
        .map(|b| format!("{}{:0w$}{}", b.before, b.start, b.after, w = b.digits));
    b.set_example(shown.unwrap_or_default().into());
}

/// Said in the sheet, which stays open.
fn failed(ui: &AppWindow, why: &str) {
    let b = ui.global::<PlacedBridge>();
    b.set_busy(false);
    b.set_error(errors::told(why));
}

/// Puts on the pages what the sheet says.
fn apply(ui: &AppWindow) {
    let b = ui.global::<PlacedBridge>();
    if b.get_busy() {
        return;
    }
    let Some(Some(open)) = with(|p| p.placed.open.clone()) else {
        return;
    };
    let done = match open {
        Open::Kind(kind) => apply_kind(ui, kind),
        Open::New(boxes) => target(&b).and_then(|to| {
            let first = boxes.first().map_or(0, |b| b.0);
            edit(ui, first, |l| {
                for (page, at) in boxes {
                    l.add(page + 1, at, &to)?;
                }
                Ok(())
            })?;
            close(ui);
            Ok(())
        }),
        Open::Link(page, at) => target(&b).and_then(|to| {
            edit(ui, page, |l| l.aim(page + 1, at, &to))?;
            close(ui);
            Ok(())
        }),
    };
    if let Err(e) = done {
        failed(ui, &e);
    }
}

/// Where the link is to go.
fn target(b: &PlacedBridge) -> Result<Target, String> {
    if b.get_link_kind() == 1 {
        let not = words("This is not a page number", "هذا ليس رقم صفحة");
        let page = number(&b.get_link_page(), &not)?;
        let count = with_state(|s| s.sizes.len());
        if page == 0 || page > count {
            return Err(words(
                &format!("The file has pages 1 to {count}."),
                &format!("صفحات الملف من 1 إلى {count}."),
            ));
        }
        return Ok(Target::Page(page));
    }
    let to = hc_pdf::links::address(&b.get_link_address());
    to.map(Target::Web).map_err(|e| e.to_string())
}

fn apply_kind(ui: &AppWindow, kind: Kind) -> Result<(), String> {
    let b = ui.global::<PlacedBridge>();
    let what = match kind {
        Kind::Header => What::Header(band(&b, kind)?),
        Kind::Bates => What::Bates(band(&b, kind)?),
        Kind::Background => {
            let at = b.get_color().max(0) as usize;
            // One that is not in the list came last.
            let color = b.get_colors();
            let color = slint::Model::row_data(&color, at).filter(|_| at > 0);
            let color = color.map(|c| {
                let c = c.color.color();
                [c.red(), c.green(), c.blue()]
            });
            let cover = COVERS.get(b.get_cover().max(0) as usize);
            What::Background(Back {
                color,
                picture: with(|p| p.placed.picture.clone()).flatten(),
                cover: cover.copied().unwrap_or(1.0),
            })
        }
    };
    let count = with_state(|s| s.sizes.len());
    let typed = b.get_pages();
    let mut pages: Vec<usize> = match typed.trim() {
        "" => (1..=count).collect(),
        list => hc_pdf::ranges::parse(list, count)?,
    };
    pages.sort_unstable();
    pages.dedup();
    let first = pages.first().map_or(0, |p| p - 1);
    let next = match &what {
        What::Bates(band) => Some(Band {
            start: band.start + pages.len(),
            ..band.clone()
        }),
        _ => None,
    };
    run(
        ui,
        first,
        move |f| f.put(&what, &pages),
        move |ui| {
            if let Some(next) = next {
                let n = format!(
                    "{}{:0w$}{}",
                    next.before,
                    next.start,
                    next.after,
                    w = next.digits
                );
                say(
                    ui,
                    &words(
                        &format!("The next file goes on with \u{2068}{n}\u{2069}."),
                        &format!("يستمر الملف التالي من \u{2068}{n}\u{2069}."),
                    ),
                );
                NEXT.set(Some(next));
            }
        },
    );
    Ok(())
}

/// Changes the file beside the window, which stays shut for it, and shows
/// the pages.
fn run(
    ui: &AppWindow,
    page: usize,
    make: impl FnOnce(&mut Furniture) -> hc_pdf::Result<()> + Send + 'static,
    then: impl FnOnce(&AppWindow) + Send + 'static,
) {
    let Some(file) = with(|p| p.file().to_path_buf()) else {
        return;
    };
    let b = ui.global::<PlacedBridge>();
    b.set_error("".into());
    b.set_busy(true);
    aside(
        ui,
        move || {
            let done = (|| {
                let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
                let mut f = Furniture::open(&bytes).map_err(|e| e.to_string())?;
                make(&mut f).map_err(|e| e.to_string())?;
                f.to_bytes().map_err(|e| e.to_string())
            })();
            (done, file)
        },
        move |ui, (done, file)| {
            if with(|p| p.file() == file) != Some(true) {
                return close(ui);
            }
            match done.and_then(|bytes| changed(ui, &bytes, page)) {
                Ok(()) => {
                    close(ui);
                    then(ui);
                }
                Err(e) => failed(ui, &e),
            }
        },
    );
}

fn remove(ui: &AppWindow) {
    match with(|p| p.placed.open.clone()).flatten() {
        Some(Open::Link(page, at)) => match edit(ui, page, |l| l.remove(page + 1, &[at])) {
            Ok(()) => close(ui),
            Err(e) => failed(ui, &e),
        },
        Some(Open::Kind(kind)) => {
            let page = with_state(|s| s.current);
            run(ui, page, move |f| f.remove(kind).map(|_| ()), |_| {});
        }
        _ => {}
    }
}

fn close(ui: &AppWindow) {
    let b = ui.global::<PlacedBridge>();
    b.set_busy(false);
    b.set_sheet("".into());
    with(|p| {
        p.placed.open = None;
        p.placed.picture = None;
        p.placed.was = None;
    });
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<PlacedBridge>();
    let w = ui.as_weak();
    b.on_apply(move || apply(&w.unwrap()));
    let w = ui.as_weak();
    b.on_remove(move || remove(&w.unwrap()));
    let w = ui.as_weak();
    b.on_close(move || close(&w.unwrap()));
    let w = ui.as_weak();
    b.on_typed(move || example(&w.unwrap()));
    let w = ui.as_weak();
    b.on_drop_picture(move || {
        with(|p| p.placed.picture = None);
        w.unwrap().global::<PlacedBridge>().set_picture("".into());
    });
    let w = ui.as_weak();
    b.on_pick_picture(move || {
        pick::pick_picture_named(&w.unwrap(), |ui, file, data| {
            with(|p| p.placed.picture = Some(data));
            ui.global::<PlacedBridge>()
                .set_picture(file_name(&file).into());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    /// The app with a page of 200 by 100 points that is as large on the
    /// screen.
    fn app(name: &str) -> AppWindow {
        let ui = pick::tests::open(name);
        wire(&ui);
        with(|p| p.on = false);
        ui
    }

    fn draw(ui: &AppWindow, from: Point, to: Point) {
        let view = ui.get_view_width();
        let [left, top, w, _] = with_state(|s| reader::page_place(s, 0, view)).unwrap();
        let times = w / 200.0;
        assert!(down(ui, left + from[0] * times, top + from[1] * times));
        moved(ui, left + to[0] * times, top + to[1] * times);
        up(ui);
    }

    fn links() -> Vec<Link> {
        let file = with(|p| p.file().to_path_buf()).unwrap();
        read(&file).unwrap().list
    }

    fn found() -> Vec<hc_pdf::furniture::Found> {
        let file = with(|p| p.file().to_path_buf()).unwrap();
        let bytes = std::fs::read(file).unwrap();
        Furniture::open(&bytes).unwrap().list()
    }

    #[test]
    fn a_link_is_drawn_changed_moved_and_removed() {
        let ui = app("linked.pdf");
        let b = ui.global::<PlacedBridge>();
        start(&ui, "links");
        assert_eq!(ui.global::<PdfBridge>().get_note_tool(), "pdf:links");
        // A press alone makes nothing.
        draw(&ui, [20.0, 20.0], [20.0, 20.0]);
        assert_eq!(b.get_sheet(), "");
        draw(&ui, [20.0, 20.0], [80.0, 50.0]);
        assert!(b.get_sheet() == "links" && !b.get_old());
        // What is no address is said, and the sheet stays.
        b.set_link_address("javascript:x".into());
        b.invoke_apply();
        assert!(!b.get_error().is_empty() && b.get_sheet() == "links");
        b.set_link_address("example.org".into());
        b.invoke_apply();
        assert_eq!(b.get_sheet(), "");
        let made = links();
        assert_eq!(made[0].target, Target::Web("https://example.org".into()));
        assert!((made[0].bounds[2] - 80.0).abs() < 1.0, "{made:?}");
        assert_eq!(b.get_frames().row_count(), 1);

        // Pulled at its middle it moves, at a corner it gets larger.
        draw(&ui, [50.0, 35.0], [70.0, 45.0]);
        draw(&ui, [100.0, 60.0], [120.0, 70.0]);
        let now = links()[0].bounds;
        for (is, wanted) in now.iter().zip([40.0, 30.0, 120.0, 70.0]) {
            assert!((is - wanted).abs() < 1.5, "{now:?}");
        }
        draw(&ui, [70.0, 50.0], [70.0, 50.0]);
        assert!(b.get_old() && b.get_link_address() == "https://example.org");
        b.set_link_kind(1);
        b.set_link_page("7".into());
        b.invoke_apply();
        assert!(!b.get_error().is_empty());
        b.set_link_page("\u{661}".into());
        b.invoke_apply();
        assert_eq!(links()[0].target, Target::Page(1));
        draw(&ui, [70.0, 50.0], [70.0, 50.0]);
        b.invoke_remove();
        assert!(links().is_empty() && b.get_sheet() == "");
        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(links().len(), 1);
        // The button lays its tool down again.
        start(&ui, "links");
        assert!(!is_out() && b.get_frames().row_count() == 0);
    }

    #[test]
    fn a_header_numbers_and_a_background_are_put_changed_and_removed() {
        let ui = app("headed.pdf");
        let b = ui.global::<PlacedBridge>();
        start(&ui, "header");
        assert!(b.get_sheet() == "header" && !b.get_old());
        b.invoke_apply();
        assert!(!b.get_error().is_empty());
        b.set_t4("{page} / {pages}".into());
        b.set_start("3".into());
        b.set_size(0);
        b.invoke_apply();
        assert_eq!(b.get_sheet(), "");
        start(&ui, "header");
        assert!(b.get_old() && b.get_t4() == "{page} / {pages}");
        assert_eq!((b.get_start().as_str(), b.get_size()), ("3", 0));
        b.set_t4("".into());
        b.set_t0("Draft".into());
        b.invoke_apply();
        let What::Header(band) = &found()[0].what else {
            panic!("no header");
        };
        assert_eq!((band.texts[0].as_str(), band.size), ("Draft", 7.0));

        start(&ui, "bates");
        b.set_before("HC-".into());
        b.set_digits("4".into());
        b.invoke_typed();
        assert_eq!(b.get_example(), "HC-0001");
        b.set_place(2);
        b.invoke_apply();
        assert_eq!(found().len(), 2);
        // The next file goes on from there.
        assert_eq!(NEXT.with_borrow(|n| n.as_ref().map(|n| n.start)), Some(2));

        start(&ui, "background");
        b.invoke_apply();
        start(&ui, "background");
        assert!(b.get_old() && b.get_color() == 1);
        b.set_color(0);
        b.invoke_apply();
        assert!(!b.get_error().is_empty());
        b.invoke_remove();
        assert_eq!(found().len(), 2);
        b.invoke_close();
        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(found().len(), 3);
    }

    #[test]
    fn pages_are_written_as_people_type_them() {
        assert_eq!(list_of(&[1, 2, 3, 5, 8, 9]), "1-3, 5, 8-9");
        assert_eq!(list_of(&[]), "");
    }
}
