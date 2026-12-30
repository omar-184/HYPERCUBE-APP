//! "Edit this scan": where the ink of each read line is, what the paper
//! around it looks like, and real text in its place (see
//! [`hc_pdf::retype`]).
//!
//! What was not read well stays ink. A reading that is shown as clean type
//! looks more certain than it is, so numbers are to be checked first.

use std::collections::BTreeSet;

use hc_pdf::retype::{Cover, Retyped, paint_over, straighten};
use hc_pdf::{Document, can_write};

use crate::engine::{Line, OcrError, Recognizer};
use crate::layout::Page;
use crate::ocria::img::{Component, components4};
use crate::ocria::signs::UNREAD;
use crate::source::{Picture, own_letters, says};

/// Lines read with a lower score stay as they are.
const TOO_UNSURE: f32 = 0.6;

/// A page turned by less than this many degrees is left so.
const STRAIGHT: f32 = 0.15;

/// Dots of the scan for one dot of paper colour.
const BLOCK: usize = 8;

fn told(e: impl std::fmt::Display) -> OcrError {
    OcrError::Picture(e.to_string())
}

/// A scanned page, read and ready for real text.
#[derive(Debug, Clone)]
pub struct Reading {
    /// The page as it was drawn for reading.
    pub picture: Picture,
    /// What was read on it.
    pub page: Page,
}

/// Reads a scanned page (counted from 1). A page that lies askew or upside
/// down is straightened first, and an earlier hidden reading is taken off:
/// the bytes given back are the file to go on with.
pub fn read(
    rec: &dyn Recognizer,
    bytes: Vec<u8>,
    number: usize,
) -> Result<(Vec<u8>, Reading), OcrError> {
    let mut doc = Document::from_bytes(bytes.clone()).map_err(told)?;
    let mut bytes = bytes;
    if doc.drop_hidden_text(number).map_err(told)? > 0 {
        bytes = doc.to_bytes().map_err(told)?;
    }
    let mut picture = Picture::from_pdf(&doc, number)?;
    let mut page = picture.read(rec)?;
    // The second look measures what the first turn left over.
    for _ in 0..2 {
        if page.turn.abs() < STRAIGHT || page.is_empty() {
            break;
        }
        bytes = straighten(&bytes, number, page.turn).map_err(told)?;
        let doc = Document::from_bytes(bytes.clone()).map_err(told)?;
        picture = Picture::from_pdf(&doc, number)?;
        page = picture.read(rec)?;
    }
    Ok((bytes, Reading { picture, page }))
}

/// What a page got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Done {
    /// Lines that are real text now.
    pub typed: usize,
    /// Lines that stayed ink, because they were not read well enough or are to be checked.
    pub left: usize,
}

/// The lines with a number that was likely read wrong. They stay ink until
/// a person looked at them: clean type would hide the doubt.
pub fn doubtful(page: &Page) -> BTreeSet<usize> {
    (crate::numbers(page).iter())
        .filter(|n| !n.flags.is_empty())
        .map(|n| n.line)
        .collect()
}

/// Puts real text in place of the ink. `page` is the reading, with numbers
/// put right where the person did so, and `stay` are lines that stay ink.
pub fn write(
    bytes: &[u8],
    number: usize,
    picture: &Picture,
    page: &Page,
    stay: &BTreeSet<usize>,
) -> Result<(Vec<u8>, Done), OcrError> {
    let mut doc = Document::from_bytes(bytes.to_vec()).map_err(told)?;
    // A stamp or a page number the PDF says itself is text already.
    let own = own_letters(&doc, number);
    let (w, h) = (picture.width as f32, picture.height as f32);
    let mut done = Done::default();
    let mut found = Vec::new();
    for (i, line) in page.lines.iter().enumerate() {
        let text = line.text.trim();
        let quad = line.quad.map(|[x, y]| [x / w, y / h]);
        if text.is_empty() || says(&own, text, quad) {
            continue;
        }
        let sure = !stay.contains(&i)
            && line.score >= TOO_UNSURE
            && !text.contains(UNREAD)
            && text.chars().any(char::is_alphanumeric)
            && can_write(text);
        match sure.then(|| Ink::find(picture, line)).flatten() {
            Some(ink) => found.push((ink, text)),
            None => done.left += 1,
        }
    }
    let high = doc.page_size(number).map_err(told)?.height;
    let bases = in_rows(&found.iter().map(|(i, _)| i).collect::<Vec<_>>());
    let colors = one_black(&found.iter().map(|(i, _)| i.color).collect::<Vec<_>>());
    let typed: Vec<Retyped> = (found.iter().zip(bases).zip(colors))
        .map(|(((ink, text), base), color)| Retyped {
            text: (*text).into(),
            from: ink.from / w,
            to: ink.to / w,
            base: base / h,
            color,
            stroke: ink.stroke / h * high,
        })
        .collect();
    let sizes = doc.sizes_needed(number, &typed).map_err(told)?;
    // The size a line needs for its width, in what its height tells. The two
    // kinds of heights are not to be mixed.
    let shares: Vec<f32> = (sizes.iter().zip(&found))
        .map(|(s, (i, _))| s / (i.size.unwrap_or(i.tall) / h * high))
        .collect();
    let usual = [true, false].map(|known| {
        let of = shares.iter().zip(&found);
        let of = of.filter(|(_, (i, _))| i.size.is_some() == known);
        let (least, most) = if known { (0.8, 1.25) } else { (0.55, 0.95) };
        middle(of.map(|(s, _)| *s).collect()).clamp(least, most)
    });
    // From here on, 1 is as usual.
    let shares: Vec<f32> = (shares.iter().zip(&found))
        .map(|(s, (i, _))| s / usual[usize::from(i.size.is_none())])
        .collect();
    let whole = whole_lines(&typed, &shares);
    let (mut covers, mut lines) = (Vec::new(), Vec::new());
    let lines_found = found.iter().zip(typed).zip(whole).zip(shares);
    for ((((ink, _), mut line), whole), share) in lines_found {
        if whole {
            // The ink of a letter or two says little about their size: a "1"
            // is far narrower than the room it takes.
            if letters(&line.text) <= 2 {
                let more = (line.to - line.from) * (1.0 / share - 1.0) / 2.0;
                (line.from, line.to) = (line.from - more, line.to + more);
            }
            covers.push(ink.cover(picture));
            lines.push(line);
        } else {
            done.left += 1;
        }
    }
    done.typed = lines.len();
    if lines.is_empty() {
        return Ok((bytes.to_vec(), done));
    }
    let bytes = paint_over(bytes, number, &covers).map_err(told)?;
    let mut doc = Document::from_bytes(bytes).map_err(told)?;
    doc.type_lines(number, &lines).map_err(told)?;
    Ok((doc.to_bytes().map_err(told)?, done))
}

/// Whether each line has as many letters as its ink has room for. `shares`
/// are the sizes the text needs for the width of the ink, in the size its
/// height tells. Where words were lost, painting the ink over would lose them
/// for good.
fn whole_lines(lines: &[Retyped], shares: &[f32]) -> Vec<bool> {
    (lines.iter().zip(shares))
        .map(|(l, share)| {
            let (least, most) = match letters(&l.text) {
                // The ink of a "1" is far narrower than the room it takes.
                ..=2 => (0.45, 1.6),
                3..=5 => (0.65, 1.5),
                _ => (0.74, 1.35),
            };
            (least..most).contains(share)
        })
        .collect()
}

/// How high the ink of a text is, from its lowest letter to its highest, in
/// its size. `None` for scripts whose letters have no such steps.
fn ink_height(text: &str) -> Option<f32> {
    if text.chars().any(|c| !can_step(c)) {
        return None;
    }
    let high = |c: char| c.is_uppercase() || c.is_numeric() || "bdfhijklt()[]/|!?\"'".contains(c);
    let low = |c: char| "gjpqyуфрцщ()[]/|,;Q".contains(c);
    let up = if text.chars().any(high) { 0.73 } else { 0.54 };
    let down = if text.chars().any(low) { 0.21 } else { 0.01 };
    Some(up + down)
}

/// Whether a letter is of a script with small and large letters.
fn can_step(c: char) -> bool {
    !c.is_alphabetic() || c.is_lowercase() || c.is_uppercase()
}

/// Black ink is a little lighter in one line than in another: on a page of
/// clean type it gets one shade. Coloured and clearly lighter ink stays.
fn one_black(colors: &[[u8; 3]]) -> Vec<[u8; 3]> {
    let shade = |c: &[u8; 3]| {
        let (low, high) = (*c.iter().min()?, *c.iter().max()?);
        (high - low < 40 && high < 150).then_some(high)
    };
    let mut blacks: Vec<_> = (colors.iter())
        .filter_map(|c| shade(c).map(|s| (s, *c)))
        .collect();
    blacks.sort_unstable();
    let Some(&(usual, black)) = blacks.get(blacks.len() / 3) else {
        return colors.to_vec();
    };
    (colors.iter())
        .map(|c| match shade(c) {
            Some(s) if s.abs_diff(usual) < 70 => black,
            _ => *c,
        })
        .collect()
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

fn middle(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Lines beside one another stand on one height.
fn in_rows(lines: &[&Ink]) -> Vec<f32> {
    (lines.iter())
        .map(|a| {
            let row = (lines.iter())
                .filter(|b| (a.middle - b.middle).abs() < 0.25 * a.tall.min(b.tall))
                .filter(|b| (a.base - b.base).abs() < 0.45 * a.tall.min(b.tall))
                .map(|b| b.base);
            middle(row.collect())
        })
        .collect()
}

/// The ink of one line.
struct Ink {
    /// The part of the picture looked at: left, top, width, height in dots.
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// The dots that are letters.
    dots: Vec<bool>,
    /// The dots that are neither letters nor a drawn line.
    paper: Vec<bool>,
    /// The dots of drawn lines, which stay.
    rules: Vec<bool>,
    from: f32,
    to: f32,
    base: f32,
    middle: f32,
    tall: f32,
    /// The size of the text that its height tells.
    size: Option<f32>,
    /// How thick the strokes are, in dots.
    stroke: f32,
    color: [u8; 3],
}

impl Ink {
    fn find(pic: &Picture, line: &Line) -> Option<Ink> {
        let [l, t, r, b] = line.bbox;
        let tall = b - t;
        if tall < 6.0 || r - l < 3.0 {
            return None;
        }
        // Text along the edge or askew is not put upright.
        let [from, to, ..] = line.quad;
        if (to[1] - from[1]).abs() > 0.06 * (to[0] - from[0]).abs() + 0.3 * tall {
            return None;
        }
        let (side, up) = (0.35 * tall, 0.2 * tall);
        let x = (l - side).max(0.0) as usize;
        let y = (t - up).max(0.0) as usize;
        let w = ((r + side) as usize)
            .min(pic.width as usize)
            .checked_sub(x)?;
        let h = ((b + up) as usize)
            .min(pic.height as usize)
            .checked_sub(y)?;
        if w < 4 || h < 4 {
            return None;
        }
        let color = |i: usize, j: usize| {
            let at = ((y + j) * pic.width as usize + x + i) * 3;
            [pic.rgb[at], pic.rgb[at + 1], pic.rgb[at + 2]]
        };
        let grey: Vec<i32> = (0..w * h)
            .map(|p| {
                let [r, g, b] = color(p % w, p / w).map(i32::from);
                (r * 299 + g * 587 + b * 114) / 1000
            })
            .collect();
        // The paper's shade under each piece of the line: letters cover
        // less than half of it.
        let step = (tall as usize).max(8);
        let shades: Vec<i32> = (0..w.div_ceil(step))
            .map(|k| {
                let (from, to) = (
                    (k * step).saturating_sub(step / 2),
                    (k + 1) * step + step / 2,
                );
                let mut v: Vec<i32> = (0..h)
                    .flat_map(|j| (from..to.min(w)).map(move |i| j * w + i))
                    .step_by(3)
                    .map(|p| grey[p])
                    .collect();
                v.sort_unstable();
                v[v.len() / 2]
            })
            .collect();
        let far: Vec<i32> = (0..w * h)
            .map(|p| (grey[p] - shades[p % w / step]).abs())
            .collect();
        let mut sorted = far.clone();
        sorted.sort_unstable();
        let strong = sorted[sorted.len() * 97 / 100];
        if strong < 30 {
            return None;
        }
        let ink: Vec<bool> = far.iter().map(|d| *d * 100 > strong * 38).collect();
        let drawn = drawn_lines(&ink, w, h, (tall * 4.0) as usize);
        let mut rules = drawn.clone();
        let edge = 0.1 * tall;
        let mut dots = vec![false; w * h];
        // What runs out of the line's area is a line of a table or belongs
        // to another line. Letters that touch it are found once the drawn
        // lines are out; other scraps of it stay.
        let mut passing = vec![false; w * h];
        for c in components4(&ink, w, h) {
            if c.x0 == 0 || c.y0 == 0 || c.x1 + 1 == w || c.y1 + 1 == h {
                c.pixels.iter().for_each(|(i, j)| passing[j * w + i] = true);
            }
        }
        let (mut lows, mut sides) = (Vec::new(), Vec::new());
        let plain: Vec<bool> = (0..w * h).map(|p| ink[p] && !rules[p]).collect();
        for c in components4(&plain, w, h) {
            let mx = x as f32 + (c.x0 + c.x1) as f32 / 2.0;
            let my = y as f32 + (c.y0 + c.y1) as f32 / 2.0;
            let inside = mx > l - edge && mx < r + edge && my > t - edge && my < b + edge;
            let high = (c.y1 + 1 - c.y0) as f32;
            let scrap = c.pixels.first().is_some_and(|(i, j)| passing[j * w + i])
                && (high < 0.3 * tall || c.y0 == 0 || c.y1 + 1 == h);
            // The side of a box: it goes from one drawn line to the next.
            if inside && high > 0.5 * tall && between(&drawn, w, h, &c) {
                sides.push(c.x0);
                c.pixels.iter().for_each(|(i, j)| rules[j * w + i] = true);
                continue;
            }
            if inside && !scrap {
                // A sign or a stamp among the words is not in the text.
                let wide = (c.x1 + 1 - c.x0) as f32;
                let filled = c.pixels.len() as f32 / (wide * high);
                if wide > 0.8 * tall && high > 0.5 * tall && filled > 0.7 {
                    return None;
                }
                if high > 0.3 * tall {
                    lows.push(c.y1 as f32 + 1.0);
                }
                for (i, j) in c.pixels {
                    dots[j * w + i] = true;
                }
            }
        }
        for p in (0..w * h).filter(|&p| passing[p] && !dots[p]) {
            rules[p] = true;
        }
        let count = dots.iter().filter(|d| **d).count();
        // Ink inside the line that hangs together with something outside it,
        // as handwriting on squared paper does, could not be painted over.
        let middle_part = (t as usize).saturating_sub(y)..(b as usize).saturating_sub(y).min(h);
        let left = middle_part
            .flat_map(|j| (0..w).map(move |i| j * w + i))
            .filter(|&p| ink[p] && !dots[p] && !drawn[p])
            .count();
        if left * 6 > count {
            return None;
        }
        if count < 8 {
            return None;
        }
        // Most Latin letters and all digits stand on the line one by one.
        let joined = line.text.chars().any(crate::layout::is_rtl_char);
        let feet = (!joined && !lows.is_empty()).then(|| middle(lows));
        let paper: Vec<bool> = (0..w * h).map(|p| !ink[p]).collect();
        // From the first to the last column that has more than dust.
        let column = |i: usize| (0..h).filter(|j| dots[j * w + i]).count();
        let first = (0..w).find(|&i| column(i) >= 2)?;
        let last = (0..w).rev().find(|&i| column(i) >= 2)?;
        let rows: Vec<f32> = (0..h)
            .map(|j| (0..w).filter(|i| dots[j * w + i]).count() as f32)
            .collect();
        let inked = |row: &f32| *row >= 2.0;
        let (top, bottom) = (rows.iter().position(inked)?, rows.iter().rposition(inked)?);
        let size = ink_height(&line.text).map(|part| (bottom + 1 - top) as f32 / part);
        // A line of a table between two words: they are two texts.
        let across = |i: usize| (0..h).filter(|j| drawn[j * w + i]).count() * 10 > h * 9;
        let slack = (0.15 * tall) as usize;
        let mut within = first + slack..last.saturating_sub(slack);
        if sides.iter().any(|x| within.contains(x)) || within.any(across) {
            return None;
        }
        let mut dark: Vec<(i32, [u8; 3])> = (0..w * h)
            .filter(|&p| dots[p] && far[p] * 100 > strong * 80)
            .map(|p| (grey[p], color(p % w, p / w)))
            .collect();
        dark.sort_unstable();
        let edges = (0..w * h)
            .filter(|&p| dots[p])
            .map(|p| {
                let (i, j) = (p % w, p / w);
                usize::from(i == 0 || !dots[p - 1])
                    + usize::from(i + 1 == w || !dots[p + 1])
                    + usize::from(j == 0 || !dots[p - w])
                    + usize::from(j + 1 == h || !dots[p + w])
            })
            .sum::<usize>();
        Some(Ink {
            x,
            y,
            w,
            h,
            from: (x + first) as f32,
            to: (x + last + 1) as f32,
            base: y as f32 + feet.unwrap_or_else(|| stands_on(&rows)),
            middle: (t + b) / 2.0,
            tall,
            size,
            stroke: 2.0 * count as f32 / edges.max(1) as f32,
            color: dark.get(dark.len() / 2).map_or([0; 3], |(_, c)| *c),
            dots,
            paper,
            rules,
        })
    }

    /// The paper to paint over it.
    fn cover(&self, pic: &Picture) -> Cover {
        let (w, h) = (self.w, self.h);
        // The soft edge of the letters goes too.
        let reach = ((self.tall * 0.14) as usize).max(2);
        let mut dots = self.dots.clone();
        for _ in 0..reach {
            let had = dots.clone();
            for p in 0..w * h {
                let (i, j) = (p % w, p / w);
                dots[p] = had[p]
                    || i > 0 && had[p - 1]
                    || i + 1 < w && had[p + 1]
                    || j > 0 && had[p - w]
                    || j + 1 < h && had[p + w];
            }
        }
        for (dot, rule) in dots.iter_mut().zip(&self.rules) {
            *dot &= !rule;
        }
        let (pw, ph) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
        let mut sums = vec![[0.0_f32; 4]; pw * ph];
        for p in (0..w * h).filter(|&p| self.paper[p] && !dots[p]) {
            let (i, j) = (p % w, p / w);
            let at = ((self.y + j) * pic.width as usize + self.x + i) * 3;
            let sum = &mut sums[j / BLOCK * pw + i / BLOCK];
            for (s, dot) in sum.iter_mut().zip(&pic.rgb[at..at + 3]) {
                *s += f32::from(*dot);
            }
            sum[3] += 1.0;
        }
        // Where the letters hide all of it, the paper is as around them.
        let mut paper = Vec::with_capacity(pw * ph * 3);
        for k in 0..pw * ph {
            let (i, j) = (k % pw, k / pw);
            let mut sum = [0.0; 4];
            for reach in 1..pw.max(ph).max(2) {
                sum = [0.0; 4];
                for jj in j.saturating_sub(reach)..(j + reach + 1).min(ph) {
                    for ii in i.saturating_sub(reach)..(i + reach + 1).min(pw) {
                        for (a, b) in sum.iter_mut().zip(sums[jj * pw + ii]) {
                            *a += b;
                        }
                    }
                }
                if sum[3] >= (BLOCK * BLOCK) as f32 {
                    break;
                }
            }
            paper.extend((0..3).map(|c| (sum[c] / sum[3].max(1.0)).round() as u8));
        }
        let (tw, th) = (pic.width as f32, pic.height as f32);
        Cover {
            area: [
                self.x as f32 / tw,
                self.y as f32 / th,
                (self.x + w) as f32 / tw,
                (self.y + h) as f32 / th,
            ],
            size: (w as u32, h as u32),
            dots,
            paper_size: (pw as u32, ph as u32),
            paper,
        }
    }
}

/// The dots of drawn lines: longer than any letter, or from the top of the
/// line to its bottom.
fn drawn_lines(ink: &[bool], w: usize, h: usize, long: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let mut run = |at: &dyn Fn(usize) -> usize, count: usize, least: usize| {
        let mut from = 0;
        for i in 0..=count {
            if i < count && ink[at(i)] {
                continue;
            }
            if i - from >= least {
                (from..i).for_each(|k| out[at(k)] = true);
            }
            from = i + 1;
        }
    };
    for j in 0..h {
        run(&|i| j * w + i, w, long.min(w));
    }
    for i in 0..w {
        run(&|j| j * w + i, h, h * 19 / 20);
    }
    // Their soft edges are part of them.
    for _ in 0..2 {
        let had = out.clone();
        for p in (0..w * h).filter(|&p| had[p]) {
            let (i, j) = (p % w, p / w);
            let beside = [
                (i > 0).then(|| p - 1),
                (i + 1 < w).then(|| p + 1),
                (j > 0).then(|| p - w),
                (j + 1 < h).then(|| p + w),
            ];
            beside.into_iter().flatten().for_each(|q| out[q] = true);
        }
    }
    out
}

/// Whether drawn lines run right above and right below a part.
fn between(drawn: &[bool], w: usize, h: usize, c: &Component) -> bool {
    let near =
        |mut rows: std::ops::Range<usize>| rows.any(|j| (c.x0..=c.x1).any(|i| drawn[j * w + i]));
    near(c.y0.saturating_sub(3)..c.y0) && near((c.y1 + 1).min(h)..(c.y1 + 4).min(h))
}

/// The height the letters stand on: where the most ink ends, in the lower
/// part of the line.
fn stands_on(rows: &[f32]) -> f32 {
    let smooth: Vec<f32> = (0..rows.len())
        .map(|j| {
            let part = &rows[j.saturating_sub(1)..(j + 2).min(rows.len())];
            part.iter().sum::<f32>() / part.len() as f32
        })
        .collect();
    let step = (rows.len() / 16).max(1);
    let best = (rows.len() * 2 / 5..rows.len().saturating_sub(step))
        .max_by(|a, b| {
            let drop = |j: usize| smooth[j] - smooth[j + step];
            drop(*a).total_cmp(&drop(*b))
        })
        .unwrap_or(rows.len() * 4 / 5);
    best as f32 + step as f32 / 2.0 + 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with a line of upright strokes, as letters are, and what
    /// `more` draws.
    fn picture(more: impl Fn(usize, usize) -> bool) -> (Picture, Line) {
        let (w, h) = (400usize, 80usize);
        let mut rgb = vec![240u8; w * h * 3];
        for j in 0..h {
            for i in 0..w {
                let stroke = (100..300).contains(&i) && (30..50).contains(&j) && i % 10 < 3;
                if stroke || more(i, j) {
                    rgb[(j * w + i) * 3..][..3].fill(20);
                }
            }
        }
        let pic = Picture {
            rgb,
            width: w as u32,
            height: h as u32,
        };
        let line = Line {
            text: "llllllllllllllllllll".into(),
            quad: [[98., 28.], [302., 28.], [302., 52.], [98., 52.]],
            bbox: [98., 28., 302., 52.],
            score: 0.99,
            words: Vec::new(),
        };
        (pic, line)
    }

    #[test]
    fn the_ink_of_a_line_is_found_and_covered() {
        let (pic, line) = picture(|_, _| false);
        let ink = Ink::find(&pic, &line).unwrap();
        assert_eq!((ink.from, ink.to), (100.0, 293.0));
        assert_eq!(ink.base, 50.0);
        assert_eq!(ink.color, [20; 3]);
        assert!((ink.stroke - 3.0).abs() < 1.0, "{}", ink.stroke);
        let cover = ink.cover(&pic);
        assert!(cover.paper.iter().all(|c| *c == 240));
        let painted = cover.dots.iter().filter(|d| **d).count();
        assert!(painted > 20 * 20 * 3, "{painted}");
    }

    #[test]
    fn a_drawn_line_stays_and_one_across_the_text_keeps_it_as_ink() {
        // Under the text: the line stays unpainted.
        let (pic, line) = picture(|_, j| (53..55).contains(&j));
        let ink = Ink::find(&pic, &line).unwrap();
        let cover = ink.cover(&pic);
        let row = 53 - ink.y;
        assert!(!cover.dots[row * ink.w..][..ink.w].iter().any(|d| *d));
        // Through the text, from top to bottom: two cells read as one.
        let (pic, line) = picture(|i, _| (205..208).contains(&i));
        assert!(Ink::find(&pic, &line).is_none());
        // Digits in a row of boxes.
        let (pic, line) = picture(|i, j| {
            let boxed = (60..340).contains(&i) && (26..54).contains(&j);
            boxed && (!(28..52).contains(&j) || i % 40 < 2)
        });
        assert!(Ink::find(&pic, &line).is_none());
        // Ink that runs on out of the line, as handwriting on squares does.
        let (pic, line) = picture(|i, j| (100..300).contains(&i) && i.abs_diff(j * 5) < 25);
        assert!(Ink::find(&pic, &line).is_none());
        // A filled sign among the words.
        let (pic, line) = picture(|i, j| (270..298).contains(&i) && (30..50).contains(&j));
        assert!(Ink::find(&pic, &line).is_none());
    }

    #[test]
    fn lines_with_lost_words_are_not_whole() {
        let line = |text: &str| Retyped {
            text: text.into(),
            from: 0.1,
            to: 0.5,
            base: 0.5,
            color: [0; 3],
            stroke: 1.0,
        };
        let lines = [
            line("a whole line"),
            line("half"),
            line("two words"),
            line("1"),
        ];
        let whole = whole_lines(&lines, &[1.05, 1.7, 1.5, 0.55]);
        assert_eq!(whole, [true, false, false, true]);
    }

    #[test]
    fn the_height_of_ink_depends_on_the_letters() {
        assert!(ink_height("nose") < ink_height("nosy"));
        assert!(ink_height("nosy") < ink_height("Gypsy"));
        assert_eq!(ink_height("250"), ink_height("Test"));
        assert_eq!(ink_height("Dose جرعة"), None);
    }

    #[test]
    fn black_ink_gets_one_shade_and_colours_stay() {
        let got = one_black(&[[30; 3], [34; 3], [80; 3], [200, 20, 20], [170; 3]]);
        assert_eq!(got, [[34; 3], [34; 3], [34; 3], [200, 20, 20], [170; 3]]);
        assert!(one_black(&[]).is_empty());
    }
}
