//! Keeps print out of the handwriting mask. The model sometimes takes a
//! printed sign it seldom met in training (≤, ×, an arrow) or the corner
//! of a printed letter for pen. Losing "≤" from a dose is worse than
//! leaving a pen dot, so marked ink stays when it is no bigger than a
//! printed sign or two, stands in a line of print and has the print's colour.

use image::{GrayImage, RgbImage};

/// Side of the squares the paper's brightness is measured in.
const SQUARE: u32 = 64;
/// Ink is darker than this share of the paper around it.
const DARK: f32 = 0.72;
/// How much taller than the print beside it a sign may be.
const TALL: f32 = 1.2;
/// How wide it may be, in heights of the print beside it: two digits.
const WIDE: f32 = 1.8;
/// How far from print a sign may stand, in heights of that print.
const NEAR: f32 = 1.5;
/// How far along the line is looked, in heights of the print.
const LINE: f32 = 15.0;
/// A line of print has at least this many letters. What the finder missed
/// of a short pen note has fewer.
const LETTERS: usize = 5;
/// There is this many times more print than marked ink in a line of print.
/// A pen note is the other way round, even when parts of it were missed.
const MOSTLY: usize = 3;
/// Colours further apart than this are another pen's.
const COLOUR: f32 = 45.0;

/// Ink that hangs together.
struct Piece {
    /// Left, top, right, bottom (the last two just outside).
    area: [u32; 4],
    pixels: Vec<(u32, u32)>,
    /// The area of the marked strokes that touch it.
    marked: Option<[u32; 4]>,
    marks: usize,
    colour: [f32; 3],
}

fn join(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn wide(a: [u32; 4]) -> f32 {
    (a[2] - a[0]) as f32
}

fn tall(a: [u32; 4]) -> f32 {
    (a[3] - a[1]) as f32
}

/// The empty space between two areas, across and down (0 when they overlap
/// that way).
fn apart(a: [u32; 4], b: [u32; 4]) -> (f32, f32) {
    let gap = |a0: u32, a1: u32, b0: u32, b1: u32| b0.saturating_sub(a1).max(a0.saturating_sub(b1));
    (
        gap(a[0], a[2], b[0], b[2]) as f32,
        gap(a[1], a[3], b[1], b[3]) as f32,
    )
}

/// Which pixels are ink: darker than the paper of their square.
fn ink(page: &RgbImage) -> Vec<bool> {
    let (w, h) = page.dimensions();
    let light = |x: u32, y: u32| {
        let p = page.get_pixel(x, y);
        // The darkest colour counts, so blue and red pens are ink too.
        p[0].min(p[1]).min(p[2])
    };
    let mut out = vec![false; (w * h) as usize];
    for y0 in (0..h).step_by(SQUARE as usize) {
        for x0 in (0..w).step_by(SQUARE as usize) {
            let (x1, y1) = ((x0 + SQUARE).min(w), (y0 + SQUARE).min(h));
            let mut counts = [0u32; 256];
            for y in y0..y1 {
                for x in x0..x1 {
                    counts[light(x, y) as usize] += 1;
                }
            }
            let mut left = (x1 - x0) * (y1 - y0) / 10;
            let mut paper = 255usize;
            while paper > 0 && counts[paper] <= left {
                left -= counts[paper];
                paper -= 1;
            }
            let limit = paper as f32 * DARK;
            for y in y0..y1 {
                for x in x0..x1 {
                    out[(y * w + x) as usize] = f32::from(light(x, y)) < limit;
                }
            }
        }
    }
    out
}

/// The area of the marked stroke each pixel belongs to.
fn strokes(mask: &GrayImage) -> Vec<Option<[u32; 4]>> {
    let (w, h) = mask.dimensions();
    let mut left: Vec<bool> = mask.pixels().map(|p| p[0] > 0).collect();
    let mut out = vec![None; left.len()];
    for start in 0..left.len() {
        if left[start] {
            let (pixels, area) = together(&mut left, start, w, h);
            for (x, y) in pixels {
                out[(y * w + x) as usize] = Some(area);
            }
        }
    }
    out
}

/// The pixels that hang together with `start` and the area they take;
/// they are taken out of `left`.
fn together(left: &mut [bool], start: usize, w: u32, h: u32) -> (Vec<(u32, u32)>, [u32; 4]) {
    let at = (start as u32 % w, start as u32 / w);
    left[start] = false;
    let mut pixels = vec![at];
    let mut area = [at.0, at.1, at.0 + 1, at.1 + 1];
    let mut next = 0;
    while let Some(&(x, y)) = pixels.get(next) {
        next += 1;
        area = join(area, [x, y, x + 1, y + 1]);
        for ny in y.saturating_sub(1)..(y + 2).min(h) {
            for nx in x.saturating_sub(1)..(x + 2).min(w) {
                if std::mem::take(&mut left[(ny * w + nx) as usize]) {
                    pixels.push((nx, ny));
                }
            }
        }
    }
    (pixels, area)
}

/// The pieces of ink on the page.
fn pieces(page: &RgbImage, mask: &GrayImage) -> Vec<Piece> {
    let (w, h) = page.dimensions();
    let mut left = ink(page);
    let strokes = strokes(mask);
    let mut out = Vec::new();
    for start in 0..left.len() {
        if !left[start] {
            continue;
        }
        let (pixels, area) = together(&mut left, start, w, h);
        let mut piece = Piece {
            area,
            pixels: Vec::new(),
            marked: None,
            marks: 0,
            colour: [0.0; 3],
        };
        for &(x, y) in &pixels {
            if let Some(stroke) = strokes[(y * w + x) as usize] {
                piece.marks += 1;
                piece.marked = Some(piece.marked.map_or(stroke, |m| join(m, stroke)));
            }
            for (sum, c) in piece.colour.iter_mut().zip(page.get_pixel(x, y).0) {
                *sum += f32::from(c) / pixels.len() as f32;
            }
        }
        piece.pixels = pixels;
        out.push(piece);
    }
    out
}

/// Takes print out of `mask`, the handwriting found on `page`.
pub(super) fn keep(page: &RgbImage, mask: &mut GrayImage) {
    if mask.pixels().all(|p| p[0] == 0) {
        return;
    }
    let all = pieces(page, mask);
    let (pen, print): (Vec<&Piece>, Vec<&Piece>) =
        all.iter().partition(|p| p.marks * 2 >= p.pixels.len());
    // Specks say nothing about how tall the print is, and the frame of a
    // table or a picture is no letter.
    let mut letters: Vec<&Piece> = (print.iter().copied())
        .filter(|p| tall(p.area) >= 6.0 && p.marks * 10 < p.pixels.len())
        .collect();
    letters.sort_by(|a, b| tall(a.area).total_cmp(&tall(b.area)));
    let Some(usual) = letters.get(letters.len() / 2).map(|p| tall(p.area)) else {
        return;
    };
    letters.retain(|p| tall(p.area) <= 3.0 * usual);
    let mut kept: Vec<&Piece> = Vec::new();
    for group in groups(&pen) {
        let area = (group.iter().map(|p| p.area)).fold(group[0].area, join);
        if in_print(area, colour_of(&group), &letters, &all) {
            kept.extend(group);
        }
    }
    // A printed letter with a marked corner. A pen line through a letter
    // marks more than a letter's size.
    for p in print.iter().copied() {
        if let Some(m) = p.marked
            && in_print(m, p.colour, &letters, &all)
        {
            kept.push(p);
        }
    }
    for p in kept {
        for &(x, y) in &p.pixels {
            // The rim too: the mask is wider than the ink.
            for ny in y.saturating_sub(2)..(y + 3).min(mask.height()) {
                for nx in x.saturating_sub(2)..(x + 3).min(mask.width()) {
                    mask.put_pixel(nx, ny, image::Luma([0]));
                }
            }
        }
    }
}

fn colour_of(group: &[&Piece]) -> [f32; 3] {
    let n: usize = group.iter().map(|p| p.pixels.len()).sum();
    let mut out = [0.0; 3];
    for p in group {
        for (sum, c) in out.iter_mut().zip(p.colour) {
            *sum += c * p.pixels.len() as f32 / n as f32;
        }
    }
    out
}

/// Pen strokes that stand together, such as the letters of a written word
/// and their dots.
fn groups<'a>(pen: &[&'a Piece]) -> Vec<Vec<&'a Piece>> {
    let mut out: Vec<(Vec<&Piece>, [u32; 4])> = Vec::new();
    for &p in pen {
        let mut now = (vec![p], p.area);
        // Joining makes the group bigger, so look until nothing is near.
        while let Some(at) = out.iter().position(|(_, area)| {
            let (x, y) = apart(*area, now.1);
            let reach = 0.5 * tall(*area).max(tall(now.1));
            x <= reach && y <= reach
        }) {
            let (more, area) = out.swap_remove(at);
            now.0.extend(more);
            now.1 = join(now.1, area);
        }
        out.push(now);
    }
    out.into_iter().map(|g| g.0).collect()
}

/// Whether `area` is no bigger than two signs of the print it stands in.
fn in_print(area: [u32; 4], colour: [f32; 3], letters: &[&Piece], all: &[Piece]) -> bool {
    let middle = (area[1] + area[3]) as f32 / 2.0;
    let beside: Vec<&&Piece> = letters
        .iter()
        .filter(|l| {
            let (x, _) = apart(l.area, area);
            let slack = 0.3 * tall(l.area);
            x <= NEAR * tall(l.area)
                && middle > l.area[1] as f32 - slack
                && middle < l.area[3] as f32 + slack
        })
        .collect();
    let Some(line) = beside.iter().map(|l| tall(l.area)).max_by(f32::total_cmp) else {
        return false;
    };
    let same = beside.iter().any(|l| {
        let far = (l.colour.iter().zip(colour)).map(|(a, b)| (a - b).powi(2));
        far.sum::<f32>().sqrt() < COLOUR
    });
    if !same || tall(area) > TALL * line || wide(area) > WIDE * line {
        return false;
    }
    let along = |p: &Piece| {
        let (x, _) = apart(p.area, area);
        let at = (p.area[1] + p.area[3]) as f32 / 2.0;
        x <= LINE * line && (at - middle).abs() <= 0.6 * line
    };
    if letters.iter().filter(|p| along(p)).count() < LETTERS {
        return false;
    }
    let (marked, ink) = (all.iter().filter(|p| along(p)))
        .fold((0, 0), |(m, n), p| (m + p.marks, n + p.pixels.len()));
    ink - marked >= MOSTLY * marked
}
