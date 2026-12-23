//! Flattening, straightening, turning.

use image::{Rgb, RgbImage, imageops};

use crate::edges::Quad;

/// A paper size a page's shape can match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    /// Its name, for people.
    pub name: &'static str,
    /// Width in millimetres.
    pub width_mm: f32,
    /// Height in millimetres.
    pub height_mm: f32,
}

impl Paper {
    /// A4 upright.
    pub const A4: Paper = Paper {
        name: "A4",
        width_mm: 210.0,
        height_mm: 297.0,
    };
    /// US Letter upright.
    pub const LETTER: Paper = Paper {
        name: "Letter",
        width_mm: 215.9,
        height_mm: 279.4,
    };
    /// A bank or ID card (ID-1), wide.
    pub const ID_CARD: Paper = Paper {
        name: "ID card",
        width_mm: 85.6,
        height_mm: 53.98,
    };

    /// The same paper the other way round.
    pub fn turned(self) -> Paper {
        Paper {
            width_mm: self.height_mm,
            height_mm: self.width_mm,
            ..self
        }
    }

    /// Width and height in PDF points.
    pub fn points(&self) -> (f32, f32) {
        (self.width_mm * 72.0 / 25.4, self.height_mm * 72.0 / 25.4)
    }
}

/// How close (as a share) a page's shape must be to snap to a paper size.
const SNAP: f32 = 0.04;

/// Picks the paper whose shape matches `w` by `h`, either way round. An ID
/// card only matches wide: a tall page of that shape is far more often a
/// sheet of paper (US Legal is within a few percent of it), and snapping
/// it to a card would print it the size of a bank card.
pub fn match_paper(w: f32, h: f32) -> Option<Paper> {
    let ratio = h / w;
    for paper in [Paper::A4, Paper::LETTER, Paper::ID_CARD] {
        let turns: &[Paper] = if paper.name == Paper::ID_CARD.name {
            &[paper]
        } else {
            &[paper, paper.turned()]
        };
        for &p in turns {
            let want = p.height_mm / p.width_mm;
            if (ratio / want - 1.0).abs() < SNAP {
                return Some(p);
            }
        }
    }
    None
}

/// The projective map taking `from[i]` to `to[i]`, as a 3×3 matrix in rows.
pub fn homography(from: [[f32; 2]; 4], to: [[f32; 2]; 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = (from[i][0] as f64, from[i][1] as f64);
        let (u, v) = (to[i][0] as f64, to[i][1] as f64);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gaussian elimination with partial pivoting.
    for col in 0..8 {
        let pivot = (col..8).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        for row in 0..8 {
            if row != col {
                let f = a[row][col] / a[col][col];
                let pivot_row = a[col];
                for (cell, p) in a[row].iter_mut().zip(pivot_row).skip(col) {
                    *cell -= f * p;
                }
            }
        }
    }
    let mut h = [0.0f64; 9];
    for i in 0..8 {
        h[i] = a[i][8] / a[i][i];
    }
    h[8] = 1.0;
    Some(h)
}

pub(crate) fn apply(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let d = h[6] * x + h[7] * y + h[8];
    (
        (h[0] * x + h[1] * y + h[2]) / d,
        (h[3] * x + h[4] * y + h[5]) / d,
    )
}

/// Bilinear sample; white outside the picture.
fn sample(img: &RgbImage, x: f64, y: f64) -> Rgb<u8> {
    let (w, h) = img.dimensions();
    let (x, y) = (x - 0.5, y - 0.5);
    if x < -0.5 || y < -0.5 || x > w as f64 - 0.5 || y > h as f64 - 0.5 {
        return Rgb([255, 255, 255]);
    }
    let x = x.clamp(0.0, (w - 1) as f64);
    let y = y.clamp(0.0, (h - 1) as f64);
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (ax, ay) = (x - x0 as f64, y - y0 as f64);
    let (p, q, r, s) = (
        img.get_pixel(x0, y0),
        img.get_pixel(x1, y0),
        img.get_pixel(x0, y1),
        img.get_pixel(x1, y1),
    );
    let mut out = [0u8; 3];
    for i in 0..3 {
        let top = p[i] as f64 + (q[i] as f64 - p[i] as f64) * ax;
        let bottom = r[i] as f64 + (s[i] as f64 - r[i] as f64) * ax;
        out[i] = (top + (bottom - top) * ay).round().clamp(0.0, 255.0) as u8;
    }
    Rgb(out)
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Width over height of the flat rectangle seen as `q`, for a camera
/// looking through the picture's centre (Zhang and He, "Whiteboard
/// scanning and image enhancement", 2007). `None` when the photo shows too
/// little perspective to tell; then the side lengths are used.
pub fn shape(q: &Quad, u0: f32, v0: f32) -> Option<f32> {
    let [tl, tr, br, bl] = q.0.map(|p| [p[0] as f64, p[1] as f64, 1.0]);
    let (u0, v0) = (u0 as f64, v0 as f64);
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // m1 top-left, m2 top-right, m3 bottom-left, m4 bottom-right.
    let (m1, m2, m3, m4) = (tl, tr, bl, br);
    let k2 = dot(cross(m1, m4), m3) / dot(cross(m2, m4), m3);
    let k3 = dot(cross(m1, m4), m2) / dot(cross(m3, m4), m2);
    let n2 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 * m2[2] - m1[2]];
    let n3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 * m3[2] - m1[2]];
    if !(k2.is_finite() && k3.is_finite()) {
        return None;
    }
    let flat = n2[2].abs() < 1e-6 && n3[2].abs() < 1e-6;
    let ratio = if flat {
        ((n2[0].powi(2) + n2[1].powi(2)) / (n3[0].powi(2) + n3[1].powi(2))).sqrt()
    } else {
        let f2 = -((n2[0] * n3[0] - (n2[0] * n3[2] + n2[2] * n3[0]) * u0
            + n2[2] * n3[2] * u0 * u0)
            + (n2[1] * n3[1] - (n2[1] * n3[2] + n2[2] * n3[1]) * v0 + n2[2] * n3[2] * v0 * v0))
            / (n2[2] * n3[2]);
        if !(f2.is_finite() && f2 > 0.0) {
            return None;
        }
        let norm = |n: [f64; 3]| {
            ((n[0] - u0 * n[2]).powi(2) + (n[1] - v0 * n[2]).powi(2)) / f2 + n[2] * n[2]
        };
        (norm(n2) / norm(n3)).sqrt()
    };
    let ratio = ratio as f32;
    (ratio.is_finite() && (0.2..5.0).contains(&ratio)).then_some(ratio)
}

/// Pulls the page inside `q` flat. Its size comes from its edges, and its
/// shape snaps to A4, Letter or an ID card when it is close to one.
pub fn flatten(img: &RgbImage, q: &Quad) -> (RgbImage, Option<Paper>) {
    let (page, paper, _) = flatten_placed(img, q);
    (page, paper)
}

/// Page to photo and photo to page.
pub(crate) type BothWays = ([f64; 9], [f64; 9]);

/// [`flatten`], also saying where each point went.
pub(crate) fn flatten_placed(
    img: &RgbImage,
    q: &Quad,
) -> (RgbImage, Option<Paper>, Option<BothWays>) {
    let [tl, tr, br, bl] = q.0;
    let across = ((dist(tl, tr) + dist(bl, br)) / 2.0).max(8.0);
    let down = ((dist(tl, bl) + dist(tr, br)) / 2.0).max(8.0);
    let (iw, ih) = img.dimensions();
    // The page's real shape (width over height), undoing the perspective.
    let ratio = shape(q, iw as f32 / 2.0, ih as f32 / 2.0).unwrap_or(across / down);
    let (mut w, mut h) = if across / ratio >= down {
        (across, across / ratio)
    } else {
        (down * ratio, down)
    };
    let paper = match_paper(w, h);
    if let Some(p) = paper {
        // Keep the longer measured side; fit the other to the paper.
        let ratio = p.height_mm / p.width_mm;
        if w >= h {
            h = w * ratio;
        } else {
            w = h / ratio;
        }
    }
    let (ow, oh) = (w.round() as u32, h.round() as u32);
    // The corners sit on the page's very edge, where a line of table or
    // shadow often shows; reach a hair past them so it is left out.
    let m = (0.003 * ow.min(oh) as f32).max(1.5);
    let (fw, fh) = (ow as f32, oh as f32);
    let to = [[-m, -m], [fw + m, -m], [fw + m, fh + m], [-m, fh + m]];
    let (Some(back), Some(there)) = (homography(to, q.0), homography(q.0, to)) else {
        return (img.clone(), None, None);
    };
    let out = RgbImage::from_fn(ow, oh, |x, y| {
        let (sx, sy) = apply(&back, x as f64 + 0.5, y as f64 + 0.5);
        sample(img, sx, sy)
    });
    (out, paper, Some((back, there)))
}

/// Turns by quarter turns clockwise.
pub fn turn(img: &RgbImage, quarters: u8) -> RgbImage {
    match quarters % 4 {
        1 => imageops::rotate90(img),
        2 => imageops::rotate180(img),
        3 => imageops::rotate270(img),
        _ => img.clone(),
    }
}

/// The point [`rotate`] by `deg` takes to `p`, on a page of `size`.
pub(crate) fn spin(p: [f32; 2], deg: f32, size: (u32, u32)) -> [f32; 2] {
    if deg == 0.0 {
        return p;
    }
    let (cx, cy) = (size.0 as f64 / 2.0, size.1 as f64 / 2.0);
    let (s, c) = (deg as f64).to_radians().sin_cos();
    let (dx, dy) = (p[0] as f64 - cx, p[1] as f64 - cy);
    [
        (c * dx + s * dy + cx) as f32,
        (-s * dx + c * dy + cy) as f32,
    ]
}

/// Rotates clockwise by `deg` degrees about the centre, keeping the size;
/// corners brought in from outside are white.
pub fn rotate(img: &RgbImage, deg: f32) -> RgbImage {
    let (w, h) = img.dimensions();
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let t = (deg as f64).to_radians();
    let (s, c) = t.sin_cos();
    RgbImage::from_fn(w, h, |x, y| {
        let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
        // Inverse rotation: where this output pixel came from.
        let sx = c * dx + s * dy + cx;
        let sy = -s * dx + c * dy + cy;
        sample(img, sx, sy)
    })
}

/// The tilt of the text lines in degrees (clockwise positive), between
/// −8 and 8. Rows of text give the sharpest row profile when level.
pub fn tilt(img: &RgbImage) -> f32 {
    let (w0, h0) = img.dimensions();
    let scale = (900.0 / w0.max(h0) as f32).min(1.0);
    let (w, h) = (
        ((w0 as f32 * scale) as u32).max(8),
        ((h0 as f32 * scale) as u32).max(8),
    );
    let small = imageops::resize(img, w, h, imageops::FilterType::Triangle);
    let grey: Vec<f32> = small
        .pixels()
        .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
        .collect();
    let mean = grey.iter().sum::<f32>() / grey.len() as f32;
    // Ink: clearly darker than the page around.
    let ink: Vec<(f32, f32)> = grey
        .iter()
        .enumerate()
        .filter(|&(_, &g)| g < mean * 0.6)
        .map(|(i, _)| ((i % w as usize) as f32, (i / w as usize) as f32))
        .collect();
    if ink.len() < 200 {
        return 0.0;
    }
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let rows = (w + h) as usize * 2;
    let sharpness = |deg: f32| {
        let t = deg.to_radians();
        let (s, c) = t.sin_cos();
        let mut hist = vec![0u32; rows];
        for &(x, y) in &ink {
            // Row of this ink pixel once the page is turned back by `deg`.
            let r = -s * (x - cx) + c * (y - cy) + rows as f32 / 2.0;
            if r >= 0.0 && (r as usize) < rows {
                hist[r as usize] += 1;
            }
        }
        hist.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>()
    };
    let mut best = (0.0f32, sharpness(0.0));
    let mut a = -8.0;
    while a <= 8.0 {
        let s = sharpness(a);
        if s > best.1 {
            best = (a, s);
        }
        a += 0.5;
    }
    let centre = best.0;
    let mut a = centre - 0.5;
    while a <= centre + 0.5 {
        let s = sharpness(a);
        if s > best.1 {
            best = (a, s);
        }
        a += 0.1;
    }
    (best.0 * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homography_maps_corners() {
        let from = [[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [0.0, 50.0]];
        let to = [[10.0, 5.0], [90.0, 12.0], [95.0, 70.0], [3.0, 60.0]];
        let h = homography(from, to).unwrap();
        for i in 0..4 {
            let (x, y) = apply(&h, from[i][0] as f64, from[i][1] as f64);
            assert!((x - to[i][0] as f64).abs() < 1e-6 && (y - to[i][1] as f64).abs() < 1e-6);
        }
    }

    #[test]
    fn perspective_is_undone_in_the_shape() {
        // An A4 sheet photographed by a pinhole camera tilted 25° and 10°.
        let (f, u0, v0) = (1400.0f64, 800.0, 1000.0);
        let (a, b) = (25f64.to_radians(), 10f64.to_radians());
        let corners = [
            [-105.0, -148.5],
            [105.0, -148.5],
            [105.0, 148.5],
            [-105.0, 148.5],
        ];
        let pts = corners.map(|[x, y]: [f64; 2]| {
            // Tilt about the x axis, then the y axis, 500 mm away.
            let (y1, z1) = (y * a.cos(), y * a.sin() + 500.0);
            let (x2, z2) = (x * b.cos() + z1 * b.sin(), -x * b.sin() + z1 * b.cos());
            [(u0 + f * x2 / z2) as f32, (v0 + f * y1 / z2) as f32]
        });
        let r = shape(&Quad(pts), u0 as f32, v0 as f32).unwrap();
        assert!((r - 210.0 / 297.0).abs() < 0.01, "{r}");
        // Straight on: plain side lengths.
        let r = shape(&Quad::whole(300, 600), 150.0, 300.0).unwrap();
        assert!((r - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a4_shapes_snap() {
        assert_eq!(match_paper(1000.0, 1420.0), Some(Paper::A4));
        assert_eq!(match_paper(1420.0, 1000.0), Some(Paper::A4.turned()));
        assert_eq!(match_paper(856.0, 540.0).map(|p| p.name), Some("ID card"));
        // A tall page of the same shape is paper, not a card.
        assert_eq!(match_paper(540.0, 856.0), None);
        assert_eq!(match_paper(1000.0, 1000.0), None);
    }

    fn lines(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            if y > 40 && y < h - 40 && y % 24 < 5 && x > 30 && x < w - 30 {
                Rgb([0, 0, 0])
            } else {
                Rgb([255, 255, 255])
            }
        })
    }

    #[test]
    fn tilt_is_measured_and_taken_out() {
        let page = lines(600, 800);
        assert_eq!(tilt(&page), 0.0);
        let tilted = rotate(&page, 3.0);
        let t = tilt(&tilted);
        assert!((t - 3.0).abs() <= 0.2, "measured {t}");
        let back = rotate(&tilted, -t);
        assert!(tilt(&back).abs() <= 0.2);
    }

    #[test]
    fn turning_four_times_is_the_same() {
        let page = lines(60, 80);
        assert_eq!(turn(&page, 1).dimensions(), (80, 60));
        assert_eq!(turn(&page, 4), page);
    }
}
