//! The paper's own colour under the ink, estimated everywhere on the page.
//!
//! Ink is darker than paper and thin, so the brightest value near each
//! point is the paper there, shadows included. This is measured on a small
//! copy (a wide maximum, then a blur) and read back with bilinear sampling,
//! so a full-size float picture is never held in memory.

use image::{RgbImage, imageops};

/// Long side of the small copy, in pixels.
const SMALL: u32 = 256;
/// Radius of the maximum on the small copy: wider than a heading's stroke.
const REACH: usize = 4;

/// The paper colour across a page.
pub(crate) struct Background {
    w: usize,
    h: usize,
    sx: f32,
    sy: f32,
    px: Vec<[f32; 3]>,
}

impl Background {
    /// Measures the paper under `img`.
    pub(crate) fn of(img: &RgbImage) -> Background {
        let (w0, h0) = img.dimensions();
        let scale = SMALL as f32 / w0.max(h0) as f32;
        let (w, h) = (
            ((w0 as f32 * scale).round() as u32).max(2),
            ((h0 as f32 * scale).round() as u32).max(2),
        );
        let small = imageops::resize(img, w, h, imageops::FilterType::Triangle);
        let (w, h) = (w as usize, h as usize);
        let mut chans: Vec<Vec<f32>> = (0..3)
            .map(|c| small.pixels().map(|p| p[c] as f32).collect())
            .collect();
        for ch in &mut chans {
            max_filter(ch, w, h, REACH);
            blur(ch, w, h, 3);
        }
        let px = (0..w * h)
            .map(|i| [chans[0][i], chans[1][i], chans[2][i]])
            .collect();
        Background {
            w,
            h,
            sx: w as f32 / w0 as f32,
            sy: h as f32 / h0 as f32,
            px,
        }
    }

    /// The paper colour at a pixel of the full-size picture.
    pub(crate) fn at(&self, x: u32, y: u32) -> [f32; 3] {
        let fx = ((x as f32 + 0.5) * self.sx - 0.5).clamp(0.0, (self.w - 1) as f32);
        let fy = ((y as f32 + 0.5) * self.sy - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let p = |x: usize, y: usize| self.px[y * self.w + x];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        let mut out = [0.0; 3];
        for i in 0..3 {
            let top = a[i] + (b[i] - a[i]) * ax;
            let bottom = c[i] + (d[i] - c[i]) * ax;
            out[i] = (top + (bottom - top) * ay).max(1.0);
        }
        out
    }
}

/// The brightest value within `r` of each point (square window).
pub(crate) fn max_filter(v: &mut [f32], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0.0f32; v.len()];
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            tmp[y * w + x] = v[y * w + a..=y * w + b]
                .iter()
                .fold(f32::MIN, |m, &p| m.max(p));
        }
    }
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
            v[y * w + x] = (a..=b).fold(f32::MIN, |m, yy| m.max(tmp[yy * w + x]));
        }
    }
}

/// A box blur run twice, close to a gaussian.
fn blur(v: &mut [f32], w: usize, h: usize, r: usize) {
    for _ in 0..2 {
        let mean = box_mean(v, w, h, r);
        v.copy_from_slice(&mean);
    }
}

/// The mean of each `(2r+1)` square, from a summed-area table.
pub(crate) fn box_mean(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut sum = vec![0.0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0.0f64;
        for x in 0..w {
            row += v[y * w + x] as f64;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = sum[y1 * (w + 1) + x1] - sum[y0 * (w + 1) + x1] - sum[y1 * (w + 1) + x0]
                + sum[y0 * (w + 1) + x0];
            out[y * w + x] = (s / ((y1 - y0) * (x1 - x0)) as f64) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_is_not_paper() {
        // Paper fading from 240 to 160 with a black bar across it.
        let img = RgbImage::from_fn(400, 300, |x, y| {
            let paper = 240 - (x * 80 / 400) as u8;
            if (140..150).contains(&y) {
                image::Rgb([10, 10, 10])
            } else {
                image::Rgb([paper; 3])
            }
        });
        let bg = Background::of(&img);
        for x in [20u32, 200, 380] {
            let want = 240.0 - (x * 80 / 400) as f32;
            let got = bg.at(x, 145)[0];
            assert!((got - want).abs() < 12.0, "x {x}: {got} vs {want}");
        }
    }

    #[test]
    fn box_mean_of_a_flat_field_is_flat() {
        let v = vec![5.0; 30];
        assert!(box_mean(&v, 6, 5, 2).iter().all(|m| (m - 5.0).abs() < 1e-5));
    }
}
