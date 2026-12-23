//! Curled pages (an open book, a page that will not lie flat): the text
//! lines are found, one smooth surface is fitted to how they bend, and the
//! page is pulled so every line comes out straight.
//!
//! The model: a point that belongs at height `t` on the flat page shows at
//! `t + g(x, t)`, where `g` is a polynomial with terms `x^j t^k` (`j` 1 to
//! 3, `k` 0 to 2) in coordinates scaled to −1..1. Each line's own height
//! is fitted at the same time, so lines that do not cross the middle of the
//! page (columns, short lines) count too. Classic least squares, no model
//! files, a few hundred milliseconds a page.
//!
//! Only the bend of the lines is taken out: letters near a book's spine,
//! which the curl makes narrower, stay a little narrow.

use image::{GrayImage, Luma, RgbImage, imageops};

/// Long side of the picture the lines are measured on.
const WORK: f32 = 1200.0;
/// Terms of `g`: powers of x and of t.
const TERMS: [(i32, i32); 9] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (1, 1),
    (2, 1),
    (3, 1),
    (1, 2),
    (2, 2),
    (3, 2),
];

/// How the text lines of a page bend.
#[derive(Debug, Clone, PartialEq)]
pub struct Bend {
    /// Coefficients of `g`, for [`TERMS`], in units of half the page height.
    coef: [f64; 9],
    /// How far the lines bend from straight, at most, in pixels of the
    /// picture (a tilt does not count).
    pub amount: f32,
    /// The usual height of a text line, in pixels of the picture.
    pub line: f32,
    /// How many text lines it was measured on.
    pub lines: usize,
}

impl Bend {
    /// Whether the bend is worth taking out: more than about half a line.
    pub fn is_curved(&self) -> bool {
        self.lines >= 4 && self.amount > (self.line * 0.5).max(3.0)
    }

    /// How far below `(x, y)` its pixel came from, on a page of `size`.
    pub(crate) fn shift(&self, x: f32, y: f32, size: (u32, u32)) -> f32 {
        let (cx, half) = (size.0 as f64 / 2.0, size.1 as f64 / 2.0);
        (self.g((x as f64 - cx) / cx, (y as f64 - half) / half) * half) as f32
    }

    fn g(&self, x: f64, t: f64) -> f64 {
        TERMS
            .iter()
            .zip(self.coef)
            .map(|(&(j, k), a)| a * x.powi(j) * t.powi(k))
            .sum()
    }
}

/// Ink: pixels clearly darker than the paper around them.
fn ink_mask(grey: &GrayImage) -> Vec<bool> {
    let (w, h) = (grey.width() as usize, grey.height() as usize);
    // Integral image for local means.
    let mut sum = vec![0u64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0u64;
        for x in 0..w {
            row += grey.get_pixel(x as u32, y as u32)[0] as u64;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
        }
    }
    let r = (w.max(h) / 40).max(8);
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let n = ((y1 - y0) * (x1 - x0)) as f64;
            let s = sum[y1 * (w + 1) + x1] + sum[y0 * (w + 1) + x0]
                - sum[y0 * (w + 1) + x1]
                - sum[y1 * (w + 1) + x0];
            let mean = s as f64 / n;
            let g = grey.get_pixel(x as u32, y as u32)[0] as f64;
            out[y * w + x] = g < mean - 18.0 && g < mean * 0.85;
        }
    }
    out
}

/// Joins letters into line pieces: gaps shorter than `gap` along a row
/// are filled.
fn smear(mask: &[bool], w: usize, gap: usize) -> Vec<bool> {
    let mut out = mask.to_vec();
    for y in 0..mask.len() / w {
        let mut last: Option<usize> = None;
        for x in 0..w {
            if mask[y * w + x] {
                if let Some(l) = last
                    && x - l <= gap
                {
                    for v in &mut out[y * w + l..y * w + x] {
                        *v = true;
                    }
                }
                last = Some(x);
            }
        }
    }
    out
}

/// A line piece: its ink's centre height at sampled columns.
struct Piece {
    points: Vec<(f32, f32)>,
    height: f32,
}

/// Finds the line pieces: wide, thin blobs of smeared ink.
fn pieces(mask: &[bool], ink: &[bool], w: usize, h: usize) -> Vec<Piece> {
    let mut label = vec![u32::MAX; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !mask[start] || label[start] != u32::MAX {
            continue;
        }
        let id = out.len() as u32;
        let mut cells = Vec::new();
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            cells.push(i);
            let (x, y) = (i % w, i / w);
            let mut near = |j: usize| {
                if mask[j] && label[j] == u32::MAX {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                near(i - 1);
            }
            if x + 1 < w {
                near(i + 1);
            }
            if y > 0 {
                near(i - w);
            }
            if y + 1 < h {
                near(i + w);
            }
        }
        let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
        for &i in &cells {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        let wide = bw >= w as f32 * 0.06 && bw >= bh * 5.0;
        let thin = bh >= 3.0 && bh <= h as f32 * 0.04;
        if !(wide && thin) {
            out.push(Piece {
                points: Vec::new(),
                height: 0.0,
            });
            continue;
        }
        // Centre of the real ink in each column band.
        let band = 4usize;
        let mut acc: Vec<(f64, u32)> = vec![(0.0, 0); (x1 - x0) / band + 1];
        for &i in &cells {
            if ink[i] {
                let (x, y) = (i % w, i / w);
                let b = (x - x0) / band;
                acc[b].0 += y as f64;
                acc[b].1 += 1;
            }
        }
        let points = acc
            .iter()
            .enumerate()
            .filter(|(_, (_, n))| *n >= 2)
            .map(|(b, (s, n))| ((x0 + b * band + band / 2) as f32, (*s / *n as f64) as f32))
            .collect::<Vec<_>>();
        out.push(Piece { points, height: bh });
    }
    out.into_iter().filter(|p| p.points.len() >= 6).collect()
}

/// Solves `a x = b` (a square, row major) by Gaussian elimination.
fn solve(mut a: Vec<f64>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))?;
        if a[p * n + c].abs() < 1e-12 {
            return None;
        }
        if p != c {
            for k in 0..n {
                a.swap(p * n + k, c * n + k);
            }
            b.swap(p, c);
        }
        for r in c + 1..n {
            let f = a[r * n + c] / a[c * n + c];
            if f != 0.0 {
                for k in c..n {
                    a[r * n + k] -= f * a[c * n + k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r * n + k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r * n + r];
    }
    Some(x)
}

/// Measures how the text lines of a (flattened) page bend. `None` when
/// too few lines are found to tell.
pub fn measure(img: &RgbImage) -> Option<Bend> {
    let (w0, h0) = img.dimensions();
    let scale = (WORK / w0.max(h0) as f32).min(1.0);
    let (w, h) = (
        ((w0 as f32 * scale) as u32).max(16),
        ((h0 as f32 * scale) as u32).max(16),
    );
    let small = imageops::resize(img, w, h, imageops::FilterType::Triangle);
    let grey = GrayImage::from_fn(w, h, |x, y| {
        let p = small.get_pixel(x, y);
        Luma([(0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8])
    });
    let (wu, hu) = (w as usize, h as usize);
    let ink = ink_mask(&grey);
    let gap = ((w as f32) * 0.015).max(4.0) as usize;
    let mask = smear(&ink, wu, gap);
    let found = pieces(&mask, &ink, wu, hu);
    if found.len() < 4 {
        return None;
    }
    let mut heights: Vec<f32> = found.iter().map(|p| p.height).collect();
    heights.sort_by(f32::total_cmp);
    let line = heights[heights.len() / 2];
    // Normalised coordinates: x and y in −1..1 (y by half the height).
    let (cx, cy, half) = (w as f64 / 2.0, h as f64 / 2.0, h as f64 / 2.0);
    let nx = |x: f32| (x as f64 - cx) / cx;
    let ny = |y: f32| (y as f64 - cy) / half;
    // Unknowns: the 9 coefficients, then one height per line.
    let n_lines = found.len();
    let n = TERMS.len() + n_lines;
    let mut ata = vec![0.0; n * n];
    let mut atb = vec![0.0; n];
    let mut rows = Vec::new();
    for (l, p) in found.iter().enumerate() {
        let t = p.points.iter().map(|q| ny(q.1)).sum::<f64>() / p.points.len() as f64;
        for &(x, y) in &p.points {
            let mut row = vec![0.0; n];
            for (k, &(pj, pk)) in TERMS.iter().enumerate() {
                row[k] = nx(x).powi(pj) * t.powi(pk);
            }
            row[TERMS.len() + l] = 1.0;
            rows.push((row, ny(y), l));
        }
    }
    // A touch of damping keeps lines with few points from swinging the fit.
    for i in 0..TERMS.len() {
        ata[i * n + i] += 1e-3;
    }
    for (row, y, _) in &rows {
        for i in 0..n {
            if row[i] == 0.0 {
                continue;
            }
            atb[i] += row[i] * y;
            for j in 0..n {
                ata[i * n + j] += row[i] * row[j];
            }
        }
    }
    let x = solve(ata, atb)?;
    let mut coef = [0.0; 9];
    coef.copy_from_slice(&x[..9]);
    // How well it fits: lines that do not follow one surface (a table, a
    // picture) make it unsure.
    let resid: f64 = rows
        .iter()
        .map(|(row, y, _)| {
            let f: f64 = row.iter().zip(&x).map(|(a, b)| a * b).sum();
            (f - y).powi(2)
        })
        .sum::<f64>()
        / rows.len() as f64;
    let resid_px = resid.sqrt() * half;
    let mut bend = Bend {
        coef,
        amount: 0.0,
        line: line / scale,
        lines: n_lines,
    };
    if resid_px > line as f64 * 0.6 {
        return Some(bend);
    }
    // The bend left after a straight tilt, over the lines' heights.
    let (tmin, tmax) = x[9..]
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &t| (a.min(t), b.max(t)));
    let mut amount: f64 = 0.0;
    for ti in 0..=10 {
        let t = tmin + (tmax - tmin) * ti as f64 / 10.0;
        let g = |x: f64| bend.g(x, t);
        let slope = (g(1.0) - g(-1.0)) / 2.0;
        let vals: Vec<f64> = (0..=20)
            .map(|xi| {
                let x = -1.0 + xi as f64 / 10.0;
                g(x) - slope * x
            })
            .collect();
        let (lo, hi) = vals
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        amount = amount.max(hi - lo);
    }
    bend.amount = (amount * half / scale as f64) as f32;
    Some(bend)
}

/// Pulls the page so the measured lines come out straight. Places that
/// would come from outside the picture take its nearest edge.
pub fn unbend(img: &RgbImage, bend: &Bend) -> RgbImage {
    let (w, h) = img.dimensions();
    let (cx, half) = (w as f64 / 2.0, h as f64 / 2.0);
    let mut out = RgbImage::new(w, h);
    // g changes slowly: work it out on a coarse grid and blend.
    let step = 8u32;
    let gw = w / step + 2;
    let gh = h / step + 2;
    let mut grid = vec![0f32; (gw * gh) as usize];
    for gy in 0..gh {
        for gx in 0..gw {
            let x = ((gx * step) as f64 - cx) / cx;
            let t = ((gy * step) as f64 - half) / half;
            grid[(gy * gw + gx) as usize] = (bend.g(x, t) * half) as f32;
        }
    }
    let at = |x: f32, y: f32| -> f32 {
        let (fx, fy) = (x / step as f32, y / step as f32);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x0, y0) = (x0.min(gw - 2), y0.min(gh - 2));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let v = |gx: u32, gy: u32| grid[(gy * gw + gx) as usize];
        let top = v(x0, y0) * (1.0 - ax) + v(x0 + 1, y0) * ax;
        let bottom = v(x0, y0 + 1) * (1.0 - ax) + v(x0 + 1, y0 + 1) * ax;
        top * (1.0 - ay) + bottom * ay
    };
    for y in 0..h {
        for x in 0..w {
            let sy = (y as f32 + at(x as f32, y as f32)).clamp(0.0, (h - 1) as f32);
            let y0 = sy.floor() as u32;
            let y1 = (y0 + 1).min(h - 1);
            let a = sy - y0 as f32;
            let p0 = img.get_pixel(x, y0);
            let p1 = img.get_pixel(x, y1);
            let mix = |c: usize| (p0[c] as f32 * (1.0 - a) + p1[c] as f32 * a).round() as u8;
            out.put_pixel(x, y, image::Rgb([mix(0), mix(1), mix(2)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of made-up text: rows of black "words", then bent by `curl`
    /// pixels (a book's curl: strongest at the edges, more at the top).
    fn page(curl: f32) -> RgbImage {
        let (w, h) = (1000u32, 1400u32);
        let mut flat = RgbImage::from_pixel(w, h, image::Rgb([250, 248, 240]));
        let mut seed = 7u32;
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) % n
        };
        let mut y = 120;
        while y < h - 140 {
            let mut x = 90 + rnd(20);
            while x < w - 140 {
                let ww = 30 + rnd(90);
                for yy in y..y + 16 {
                    for xx in x..(x + ww).min(w - 90) {
                        // letters: thin gaps inside a word
                        if (xx - x) % 11 < 8 {
                            flat.put_pixel(xx, yy, image::Rgb([20, 20, 25]));
                        }
                    }
                }
                x += ww + 14 + rnd(10);
            }
            y += 40;
        }
        if curl == 0.0 {
            return flat;
        }
        let mut out = RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / w as f32 * 2.0 - 1.0;
                let v = y as f32 / h as f32;
                let dy = curl * u * u * (1.2 - 0.6 * v);
                let sy = (y as f32 - dy).clamp(0.0, (h - 1) as f32) as u32;
                out.put_pixel(x, y, *flat.get_pixel(x, sy));
            }
        }
        out
    }

    #[test]
    fn flat_pages_are_left_alone() {
        let b = measure(&page(0.0)).unwrap();
        assert!(b.lines >= 20, "{b:?}");
        assert!(!b.is_curved(), "{b:?}");
        assert!(b.amount < 4.0, "{b:?}");
    }

    #[test]
    fn curled_lines_come_out_straight() {
        let bent = page(45.0);
        let b = measure(&bent).unwrap();
        assert!(b.is_curved(), "{b:?}");
        assert!(b.amount > 30.0, "{b:?}");
        let fixed = unbend(&bent, &b);
        let after = measure(&fixed).unwrap();
        assert!(after.amount < b.amount * 0.2, "{after:?} from {b:?}");
        assert!(!after.is_curved(), "{after:?}");
    }

    #[test]
    fn blank_pages_have_no_lines() {
        assert!(measure(&RgbImage::from_pixel(300, 400, image::Rgb([255, 255, 255]))).is_none());
    }
}
