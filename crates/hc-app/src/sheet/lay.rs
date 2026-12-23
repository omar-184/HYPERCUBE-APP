//! From the workbook to what the window draws: where cells, lines, borders
//! and pictures go at the zoom in use, for the part that scrolls and for
//! the frozen ones.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use hc_office::book::{Area, Book, COLS, Line, Object, Paging, Paper, ROWS, Shown, Side, Upright};
use hc_office::word::Picture;
use hc_ui::Language;
use hc_ui::grid::{Gaps, Grid};
use slint::{Color, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use super::SheetState;
use crate::ui::{SheetCell, SheetHead, SheetLine, SheetPart, SheetPicture, SheetWords};

/// Rows and columns shown past the used ones, to type into.
const EXTRA_ROWS: u32 = 60;
const EXTRA_COLS: u32 = 8;
/// Cells drawn beyond each side of the view, so small scrolls need no work.
pub(super) const MARGIN: f32 = 300.0;
/// The grid's lines, on white paper in both themes.
const GRID: [u8; 3] = [0xD9, 0xD9, 0xDC];

pub fn color(c: [u8; 3]) -> Color {
    Color::from_rgb_u8(c[0], c[1], c[2])
}

pub fn image(p: &Picture) -> Image {
    Image::from_rgba8_premultiplied(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &p.rgba, p.width, p.height,
    ))
}

fn model<T: Clone + 'static>(all: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(all))
}

/// The grid of the sheet in view at a zoom: what is used and some more, and
/// at least enough to fill a view. With the paper it lies on, when it is
/// shown on pages.
pub fn grid(book: &Book, zoom: f32, view: (f32, f32)) -> (Grid, Option<Paper>) {
    let (rows, cols) = book.size();
    let (r, c) = book.cell();
    let mut widths = Vec::new();
    let mut heights = Vec::new();
    let mut wide = 0.0;
    let mut tall = 0.0;
    let least = (cols + EXTRA_COLS).max(26).max(c + 2);
    for col in 0..COLS {
        if col >= least && wide > view.0 + 80.0 {
            break;
        }
        let w = book.width(col) * zoom;
        wide += w;
        widths.push(w);
    }
    let least = (rows + EXTRA_ROWS).max(100).max(r + 2);
    for row in 0..ROWS {
        if row >= least && tall > view.1 + 40.0 {
            break;
        }
        let h = book.height(row) * zoom;
        tall += h;
        heights.push(h);
    }
    let rtl = book.view().rtl;
    if book.paging() == Paging::Paper {
        let (rows, cols) = (heights.len() as u32, widths.len() as u32);
        // Enough for the last page to be a whole one.
        if let Some(mut paper) = book.paper(rows + 200, cols + 40) {
            let down = fit(&mut paper.rows, rows);
            let across = fit(&mut paper.cols, cols);
            let widths: Vec<f32> = (0..across).map(|c| book.width(c) * zoom).collect();
            let heights: Vec<f32> = (0..down).map(|r| book.height(r) * zoom).collect();
            let gaps = |pages: &[(u32, u32)], size: f32, margin: f32| Gaps {
                starts: pages
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let page = paper.gap + i as f32 * (size + paper.gap);
                        (p.0 as usize, (page + margin) * zoom)
                    })
                    .collect(),
                end: (paper.gap + pages.len() as f32 * (size + paper.gap)) * zoom,
            };
            let cols = gaps(&paper.cols, paper.size.0, paper.margins[0]);
            let rows = gaps(&paper.rows, paper.size.1, paper.margins[2]);
            let grid = Grid::with_gaps(&widths, &heights, rtl, &cols, &rows);
            return (grid, Some(paper));
        }
    }
    (Grid::new(&widths, &heights, rtl), None)
}

/// Keeps the pages that hold the first lines, and says how many lines those
/// pages have.
fn fit(pages: &mut Vec<(u32, u32)>, least: u32) -> u32 {
    let n = pages.partition_point(|p| p.1 + 1 < least) + 1;
    pages.truncate(n);
    pages.last().map_or(0, |p| p.1 + 1)
}

/// A block on the grid, cut to the rows and columns there are.
pub fn area(g: &Grid, a: Area) -> (f32, f32, f32, f32) {
    let row = |r: u32| (r as usize).min(g.row_count().saturating_sub(1));
    let col = |c: u32| (c as usize).min(g.col_count().saturating_sub(1));
    g.area(row(a.top), col(a.left), row(a.bottom), col(a.right))
}

/// A box told from the sheet's start at 100 %, on the grid.
pub fn from_start(g: &Grid, zoom: f32, [x, y, w, h]: [f32; 4]) -> (f32, f32, f32, f32) {
    let (x, y) = g.shown(x * zoom, y * zoom);
    let (w, h) = (w * zoom, h * zoom);
    let x = if g.rtl { g.width() - x - w } else { x };
    (x, y, w, h)
}

fn cell(g: &Grid, zoom: f32, s: Shown) -> SheetCell {
    let (x, y, w, h) = area(g, s.at);
    let (tx, _, tw, _) = area(g, s.over);
    let side = match s.side {
        Side::Left => 0,
        Side::Center => 1,
        Side::Right => 2,
    };
    // Kept from its side.
    let indent = s.indent * zoom;
    let (tx, tw) = match s.side {
        Side::Left => (tx + indent, tw - indent),
        Side::Right => (tx, tw - indent),
        Side::Center => (tx, tw),
    };
    let stacked = s.turn == 255;
    let text = if stacked {
        s.text
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        s.text
    };
    let clear = Color::from_argb_u8(0, 0, 0, 0);
    SheetCell {
        x,
        y,
        w,
        h,
        text_x: tx,
        text_w: tw.max(0.0),
        text: text.into(),
        align: if stacked { 1 } else { side },
        upright: match s.upright {
            Upright::Top => 0,
            Upright::Middle => 1,
            Upright::Bottom => 2,
        },
        font: s.font.into(),
        size: s.size * 4.0 / 3.0 * zoom,
        bold: s.bold,
        italic: s.italic,
        under: i32::from(s.underline),
        strike: s.strike,
        wrap: s.wrap,
        turn: if stacked { 0.0 } else { -f32::from(s.turn) },
        color: color(s.color),
        fill: s.fill.map_or(clear, color),
        over: s.over != s.at,
        bar: s.bar.map_or(0.0, |b| b.0),
        bar_color: s.bar.map_or(clear, |b| color(b.1)),
        sign: s
            .sign
            .map_or(0, |(_, turn)| if turn.is_some() { 2 } else { 1 }),
        sign_color: s.sign.map_or(clear, |(c, _)| color(c)),
        sign_turn: s.sign.and_then(|(_, t)| t).map_or(0.0, f32::from),
        tick: s.tick.map_or(0, |on| if on { 2 } else { 1 }),
        filter: s.filter,
        note: s.note,
    }
}

/// Lines that follow each other, cut where a page ends.
fn runs(all: &Range<usize>, span: impl Fn(usize) -> (f32, f32)) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = all.start;
    for i in all.clone().skip(1) {
        let ((a, long), (b, wide)) = (span(i - 1), span(i));
        // After the one before, or before it from right to left.
        if (a + long - b).abs() > 0.5 && (b + wide - a).abs() > 0.5 {
            out.push(from..i);
            from = i;
        }
    }
    out.push(from..all.end);
    out
}

/// The lines between cells of a part, on each page by themselves.
fn lines(g: &Grid, rows: &Range<usize>, cols: &Range<usize>) -> Vec<SheetLine> {
    if rows.is_empty() || cols.is_empty() {
        return Vec::new();
    }
    let across = runs(cols, |c| g.col_span(c));
    runs(rows, |r| g.row_span(r))
        .iter()
        .flat_map(|r| across.iter().flat_map(move |c| page_lines(g, r, c)))
        .collect()
}

fn page_lines(g: &Grid, rows: &Range<usize>, cols: &Range<usize>) -> Vec<SheetLine> {
    if rows.is_empty() || cols.is_empty() {
        return Vec::new();
    }
    let (left, top, wide, tall) = g.area(rows.start, cols.start, rows.end - 1, cols.end - 1);
    let mut out = Vec::new();
    for c in cols.clone() {
        let (x, w) = g.col_span(c);
        if w > 0.0 {
            out.push(SheetLine {
                x: (if g.rtl { x } else { x + w - 1.0 }).round(),
                y: top,
                w: 1.0,
                h: tall,
                color: color(GRID),
            });
        }
    }
    for r in rows.clone() {
        let (y, h) = g.row_span(r);
        if h > 0.0 {
            out.push(SheetLine {
                x: left,
                y: (y + h - 1.0).round(),
                w: wide,
                h: 1.0,
                color: color(GRID),
            });
        }
    }
    out
}

/// A line drawn in short pieces.
fn broken(l: SheetLine, out: &mut Vec<SheetLine>) {
    let across = l.w > l.h;
    let long = if across { l.w } else { l.h };
    let mut at = 0.0;
    while at < long {
        let piece = 4.0f32.min(long - at);
        out.push(if across {
            SheetLine {
                x: l.x + at,
                w: piece,
                ..l.clone()
            }
        } else {
            SheetLine {
                y: l.y + at,
                h: piece,
                ..l.clone()
            }
        });
        at += 6.0;
    }
}

fn borders(book: &Book, g: &Grid, zoom: f32, block: Area) -> Vec<SheetLine> {
    let mut out = Vec::new();
    for b in book.borders(block) {
        let one = Area {
            top: b.row,
            left: b.col,
            bottom: b.row,
            right: b.col,
        };
        let (x, y, w, h) = area(g, one);
        let thick = (b.width * zoom.max(1.0)).round().max(1.0);
        // The line lies on the grid's own line between the two cells.
        let before = (thick / 2.0).floor();
        let across = |y: f32| SheetLine {
            x: x - 1.0,
            y: (y - 1.0 - before).round(),
            w: w + 1.0,
            h: thick,
            color: color(b.color),
        };
        // In a right-to-left sheet the line between two columns is the
        // left side of the first.
        let edge = if g.rtl { 0.0 } else { 1.0 };
        let upright = |x: f32| SheetLine {
            x: (x - edge - before).round(),
            y: y - 1.0,
            w: thick,
            h: h + 1.0,
            color: color(b.color),
        };
        let line = match (b.side, g.rtl) {
            (0, _) => across(y),
            (2, _) => across(y + h),
            (1, false) | (3, true) => upright(x),
            _ => upright(x + w),
        };
        match b.line {
            Line::Whole => out.push(line),
            Line::Broken => broken(line, &mut out),
            Line::Double => {
                let mut two = line.clone();
                if b.side % 2 == 0 {
                    (two.y, two.h) = (line.y + 2.0, 1.0);
                    out.push(SheetLine { h: 1.0, ..line });
                } else {
                    (two.x, two.w) = (line.x + 2.0, 1.0);
                    out.push(SheetLine { w: 1.0, ..line });
                }
                out.push(two);
            }
        }
    }
    out
}

/// The colours of pages: the lines between them, and what is not printed.
const PAGE_LINE: [u8; 3] = [0x2E, 0x6F, 0xD8];
const FAINT_LINE: [u8; 3] = [0x8E, 0x8E, 0x93];

/// What is drawn of the pages near the view.
#[derive(Default)]
pub struct Pages {
    /// The sheets of paper, under the cells.
    pub papers: Vec<SheetLine>,
    /// Lines and shades over the cells.
    pub marks: Vec<SheetLine>,
    /// Numbers over the cells, and the words at a page's head and foot.
    pub words: Vec<SheetWords>,
}

fn boxed((x, y, w, h): (f32, f32, f32, f32), color: Color) -> SheetLine {
    SheetLine { x, y, w, h, color }
}

/// The part of a box that is in another.
fn cut(
    (x, y, w, h): (f32, f32, f32, f32),
    (l, t, wide, tall): (f32, f32, f32, f32),
) -> Option<(f32, f32, f32, f32)> {
    let (r, b) = ((x + w).min(l + wide), (y + h).min(t + tall));
    let (x, y) = (x.max(l), y.max(t));
    (r > x && b > y).then_some((x, y, r - x, b - y))
}

/// The pages near the view.
pub fn pages(st: &SheetState, lang: Language) -> Pages {
    let g = &st.grid;
    let zoom = st.zoom;
    let mut out = Pages::default();
    let (x, y, w, h) = st.view;
    // Lines in pieces start at the same places however far it is scrolled.
    let step = |v: f32| ((v - MARGIN) / 60.0).floor() * 60.0;
    let (left, top) = (step(x), step(y));
    let near = (left, top, w + 2.0 * MARGIN + 60.0, h + 2.0 * MARGIN + 60.0);
    if let Some(paper) = &st.paper {
        for down in 0..paper.rows.len() {
            for across in 0..paper.cols.len() {
                let at = |i: usize, size: f32| (paper.gap + i as f32 * (size + paper.gap)) * zoom;
                let (px, py) = (at(across, paper.size.0), at(down, paper.size.1));
                let (pw, ph) = (paper.size.0 * zoom, paper.size.1 * zoom);
                let px = if g.rtl { g.width() - px - pw } else { px };
                let page = (px, py, pw, ph);
                if cut(page, near).is_none() {
                    continue;
                }
                let shade = if paper.printed(down, across) {
                    0xFF
                } else {
                    0xF4
                };
                out.papers.push(boxed(page, color([shade; 3])));
                for one in st.book.page_words(paper, down, across) {
                    let [x, y, w, h] = one.rect.map(|v| v * zoom);
                    out.words.push(SheetWords {
                        x: px + if g.rtl { pw - x - w } else { x },
                        y: py + y,
                        w,
                        h,
                        text: one.text.into(),
                        side: one.side,
                        foot: one.foot,
                        size: one.size * zoom,
                        bold: one.bold,
                        color: color([0; 3]),
                    });
                }
            }
        }
        return out;
    }
    if let Some((rows, cols, along)) = &st.ends {
        let whole = area(g, *along);
        let mut line = |at: (f32, f32, f32, f32)| {
            if let Some(at) = cut(cut(at, whole).unwrap_or_default(), near) {
                broken(boxed(at, color(FAINT_LINE)), &mut out.marks);
            }
        };
        for r in rows.iter().filter(|r| (**r as usize) < g.row_count()) {
            let (y, h) = g.row_span(*r as usize);
            line((whole.0, (y + h - 1.0).round(), whole.2, 1.0));
        }
        for c in cols.iter().filter(|c| (**c as usize) < g.col_count()) {
            let (x, w) = g.col_span(*c as usize);
            let x = if g.rtl { x } else { x + w - 1.0 };
            line((x.round(), whole.1, 1.0, whole.3));
        }
    }
    if st.marked.is_empty() {
        return out;
    }
    let shade = Color::from_argb_u8(0x38, 0, 0, 0);
    let mut printed: Option<(f32, f32, f32, f32)> = None;
    for page in &st.marked {
        let at = area(g, page.cells);
        printed = Some(printed.map_or(at, |(x, y, w, h)| {
            let (r, b) = ((x + w).max(at.0 + at.2), (y + h).max(at.1 + at.3));
            let (x, y) = (x.min(at.0), y.min(at.1));
            (x, y, r - x, b - y)
        }));
        if cut(at, near).is_none() {
            continue;
        }
        let (x, y, w, h) = at;
        for side in [
            (x - 1.0, y - 1.0, w + 1.0, 2.0),
            (x - 1.0, y + h - 2.0, w + 1.0, 2.0),
            (x - 1.0, y - 1.0, 2.0, h + 1.0),
            (x + w - 2.0, y - 1.0, 2.0, h + 1.0),
        ] {
            if let Some(at) = cut(side, near) {
                out.marks.push(boxed(at, color(PAGE_LINE)));
            }
        }
        let size = (w.min(h) / 8.0).clamp(12.0, 64.0);
        out.words.push(SheetWords {
            x,
            y: y + (h - size * 1.4) / 2.0,
            w,
            h: size * 1.4,
            text: match lang {
                Language::English => format!("Page {}", page.number),
                Language::Arabic => format!("صفحة {}", page.number),
            }
            .into(),
            side: 1,
            foot: false,
            size,
            bold: true,
            color: Color::from_argb_u8(0x50, 0x48, 0x48, 0x4A),
        });
    }
    if let Some((x, y, w, h)) = printed {
        let (l, t, wide, tall) = near;
        for rest in [
            (l, t, wide, y - t),
            (l, y + h, wide, t + tall - y - h),
            (l, y, x - l, h),
            (x + w, y, l + wide - x - w, h),
        ] {
            if let Some(at) = cut(rest, near) {
                out.marks.push(boxed(at, shade));
            }
        }
    }
    out
}

/// One part of the sheet: these rows of these columns.
fn part(
    st: &SheetState,
    rows: Range<usize>,
    cols: Range<usize>,
    stay: (bool, bool),
    ratio: f32,
) -> SheetPart {
    let g = &st.grid;
    let mut out = SheetPart {
        rows_stay: stay.0,
        cols_stay: stay.1,
        ..SheetPart::default()
    };
    if rows.is_empty() || cols.is_empty() {
        return out;
    }
    let block = Area {
        top: rows.start as u32,
        left: cols.start as u32,
        bottom: rows.end as u32 - 1,
        right: cols.end as u32 - 1,
    };
    if st.book.view().gridlines {
        out.lines = model(lines(g, &rows, &cols));
    }
    let cells = st.book.cells(block);
    out.cells = model(cells.into_iter().map(|c| cell(g, st.zoom, c)).collect());
    out.borders = model(borders(&st.book, g, st.zoom, block));
    let mut small = Vec::new();
    let mut put = |(row, col): (u32, u32), image: Image| {
        let one = Area {
            top: row,
            left: col,
            bottom: row,
            right: col,
        };
        let (x, y, w, h) = area(g, one);
        small.push(SheetPicture { x, y, w, h, image });
    };
    for (at, p) in st.book.small_charts(block, st.zoom * ratio) {
        put(at, image(&p));
    }
    for (at, data) in st.book.cell_pictures(block) {
        if let Some(shown) = read(&data) {
            put(at, shown);
        }
    }
    out.small = model(small);
    out
}

/// The picture in a file's bytes. The last ones read are kept: cells are
/// laid out again at every scroll.
fn read(data: &[u8]) -> Option<Image> {
    const KEPT: usize = 32;
    thread_local! {
        static READ: RefCell<Vec<(u64, Option<Image>)>> = const { RefCell::new(Vec::new()) };
    }
    let mut hash = DefaultHasher::new();
    data.hash(&mut hash);
    let key = hash.finish();
    READ.with_borrow_mut(|all| {
        if let Some((_, image)) = all.iter().find(|(k, _)| *k == key) {
            return image.clone();
        }
        let image = image::load_from_memory(data).ok().map(|i| {
            let i = i.into_rgba8();
            Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                i.as_raw(),
                i.width(),
                i.height(),
            ))
        });
        if all.len() == KEPT {
            all.remove(0);
        }
        all.push((key, image.clone()));
        image
    })
}

/// Everything the window needs to draw the sheet near the view.
pub struct Seen {
    pub parts: Vec<SheetPart>,
    pub col_heads: Vec<SheetHead>,
    pub row_heads: Vec<SheetHead>,
    pub col_stay: Vec<SheetHead>,
    pub row_stay: Vec<SheetHead>,
}

/// The rows and columns near the view.
pub fn near(st: &SheetState, margin: f32) -> (Range<usize>, Range<usize>) {
    let (x, y, w, h) = st.view;
    st.grid
        .visible(x - margin, y - margin, w + 2.0 * margin, h + 2.0 * margin)
}

pub fn build(st: &mut SheetState, ratio: f32) -> Seen {
    let (rows, cols) = near(st, MARGIN);
    st.window = (rows.clone(), cols.clone());
    let (fr, fc) = st.stay();
    let mut parts = vec![part(st, rows.clone(), cols.clone(), (false, false), ratio)];
    if fr > 0 {
        parts.push(part(st, 0..fr, cols.clone(), (true, false), ratio));
    }
    if fc > 0 {
        parts.push(part(st, rows.clone(), 0..fc, (false, true), ratio));
    }
    if fr > 0 && fc > 0 {
        parts.push(part(st, 0..fr, 0..fc, (true, true), ratio));
    }
    Seen {
        parts,
        col_heads: col_heads(st, cols),
        row_heads: row_heads(st, rows),
        col_stay: col_heads(st, 0..fc),
        row_stay: row_heads(st, 0..fr),
    }
}

pub fn col_heads(st: &SheetState, cols: Range<usize>) -> Vec<SheetHead> {
    let picked = st.book.blocks();
    cols.filter(|c| st.grid.col_span(*c).1 > 0.0)
        .map(|c| {
            let (pos, size) = st.grid.col_span(c);
            let c = c as u32;
            SheetHead {
                pos,
                size,
                label: hc_office::book::col_name(c).into(),
                on: picked.iter().any(|a| (a.left..=a.right).contains(&c)),
            }
        })
        .collect()
}

pub fn row_heads(st: &SheetState, rows: Range<usize>) -> Vec<SheetHead> {
    let picked = st.book.blocks();
    rows.filter(|r| st.grid.row_span(*r).1 > 0.0)
        .map(|r| {
            let (pos, size) = st.grid.row_span(r);
            let r = r as u32;
            SheetHead {
                pos,
                size,
                label: (r + 1).to_string().into(),
                on: picked.iter().any(|a| (a.top..=a.bottom).contains(&r)),
            }
        })
        .collect()
}

/// Pictures of the objects, by number, with what each was drawn from.
pub type Drawn = HashMap<u32, (u64, u32, Image)>;

/// The objects near the view as pictures, drawing again only those that
/// changed. `held` is one being dragged, with where it is now.
pub fn objects(
    st: &mut SheetState,
    ratio: f32,
    held: Option<(u32, [f32; 4])>,
) -> Vec<SheetPicture> {
    let scale = st.zoom * ratio;
    let (vx, vy, vw, vh) = st.view;
    let (fr, fc) = st.stay();
    let mut out = Vec::new();
    let all: Vec<Object> = st.objects.clone();
    st.drawn.retain(|id, _| all.iter().any(|o| o.id == *id));
    for o in all {
        let mut seen = o.seen;
        if let Some((id, now)) = held
            && id == o.id
        {
            // What sticks out of its box goes along.
            let (kx, ky) = (now[2] / o.rect[2].max(1.0), now[3] / o.rect[3].max(1.0));
            seen = [
                now[0] - (o.rect[0] - o.seen[0]) * kx,
                now[1] - (o.rect[1] - o.seen[1]) * ky,
                o.seen[2] * kx,
                o.seen[3] * ky,
            ];
        }
        let (x, y, w, h) = from_start(&st.grid, st.zoom, seen);
        // Far away; in a sheet with frozen parts it may be in one of them.
        let far = x + w < vx - MARGIN
            || x > vx + vw + MARGIN
            || y + h < vy - MARGIN
            || y > vy + vh + MARGIN;
        if far && fr == 0 && fc == 0 {
            continue;
        }
        let known = st
            .drawn
            .get(&o.id)
            .filter(|(key, s, _)| *key == o.key && *s == scale.to_bits());
        let picture = match known {
            Some((_, _, i)) => i.clone(),
            None => {
                let Some(p) = st.book.draw_object(o.id, scale) else {
                    continue;
                };
                let i = image(&p);
                st.drawn.insert(o.id, (o.key, scale.to_bits(), i.clone()));
                i
            }
        };
        out.push(SheetPicture {
            x,
            y,
            w,
            h,
            image: picture,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_right_to_left_sheet_is_mirrored() {
        let mut b = Book::blank(true);
        b.enter("مرحبا").unwrap();
        b.act("borders:all").unwrap();
        let (g, paper) = grid(&b, 1.5, (3000.0, 2000.0));
        assert!(paper.is_none());
        assert!(g.rtl && g.width() > 3000.0 && g.height() > 2000.0);
        let first = Area {
            top: 0,
            left: 0,
            bottom: 0,
            right: 0,
        };
        let shown = cell(&g, 1.5, b.cells(first).remove(0));
        // The first column ends at the sheet's right edge.
        assert_eq!(shown.x + shown.w, g.width());
        assert_eq!(shown.align, 2);
        let (x, _, w, _) = from_start(&g, 1.5, [0.0, 0.0, 10.0, 10.0]);
        assert_eq!(x + w, g.width());
        // Four sides, each on the line between two cells.
        assert!(borders(&b, &g, 1.5, first).len() >= 4);
    }

    #[test]
    fn on_paper_cells_keep_their_size_and_lie_apart() {
        for rtl in [false, true] {
            let mut b = Book::blank(rtl);
            let plain = grid(&b, 1.0, (800.0, 600.0)).0;
            b.use_tool("view.pageLayout", &[]).unwrap();
            let (g, paper) = grid(&b, 1.0, (800.0, 600.0));
            let paper = paper.unwrap();
            let ends: Vec<usize> = paper.cols.iter().map(|c| c.1 as usize).collect();
            assert_eq!(g.col_count(), ends.last().unwrap() + 1);
            assert_eq!(g.col_span(3).1, plain.col_span(3).1);
            let next = g.col_span(ends[0] + 1).0 - g.col_span(ends[0]).0;
            assert!(next.abs() > paper.gap + g.col_span(0).1);
            let all = lines(&g, &(0..g.row_count()), &(0..g.col_count()));
            // No line goes over the room between two pages.
            assert!(all.iter().all(|l| l.w < paper.size.0 && l.h < paper.size.1));
            // An object by the first cell of the second page is there.
            let at: f32 = (0..=ends[0]).map(|c| b.width(c as u32)).sum();
            let (x, _, w, _) = from_start(&g, 1.0, [at + 2.0, 0.0, 10.0, 10.0]);
            let (cx, cw) = g.col_span(ends[0] + 1);
            assert!(x >= cx && x + w <= cx + cw);
        }
    }

    #[test]
    fn broken_lines_stay_in_their_length() {
        let mut out = Vec::new();
        let l = SheetLine {
            x: 5.0,
            y: 1.0,
            w: 21.0,
            h: 1.0,
            color: color([0; 3]),
        };
        broken(l, &mut out);
        assert_eq!(out.len(), 4);
        let end = out.last().unwrap();
        assert!(end.x + end.w <= 26.0);
    }
}
