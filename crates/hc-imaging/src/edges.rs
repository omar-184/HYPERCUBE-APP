//! Finding the page in a photo.
//!
//! Paper is brighter and greyer than what it lies on, and its sides are
//! long straight edges. On a small copy, guesses come from two places:
//! bright, grey regions (Otsu's threshold, and regions grown from the
//! brightest middle point), whose outline's convex hull gives four
//! corners; and four straight lines of the photo meeting as a page
//! (`lines.rs`). The guess whose sides most lie on real edges, with paper
//! inside and not outside, wins.

use image::RgbImage;

/// Long side of the copy the page is looked for in.
const SMALL: u32 = 480;
/// A page smaller than this share of the photo is not trusted.
const MIN_AREA: f32 = 0.12;
/// Hull points tried as corners (the hull is thinned to this many).
const HULL_POINTS: usize = 40;

/// Four corners of a page, in picture pixels: top-left, top-right,
/// bottom-right, bottom-left as the page lies in the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad(pub [[f32; 2]; 4]);

impl Quad {
    /// The whole picture.
    pub fn whole(w: u32, h: u32) -> Quad {
        let (w, h) = (w as f32, h as f32);
        Quad([[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]])
    }

    /// The whole of a `w` by `h` picture, give or take a pixel (corners
    /// scaled to a preview and back pick up rounding).
    pub fn is_whole(&self, w: u32, h: u32) -> bool {
        let whole = Quad::whole(w, h);
        self.0
            .iter()
            .zip(whole.0.iter())
            .all(|(a, b)| (a[0] - b[0]).abs() <= 1.5 && (a[1] - b[1]).abs() <= 1.5)
    }

    /// Reads `x,y;x,y;x,y;x,y`.
    pub fn parse(s: &str) -> Option<Quad> {
        let pts: Vec<[f32; 2]> = s
            .split(';')
            .map(|p| {
                let mut it = p.split(',').map(|v| v.trim().parse::<f32>());
                match (it.next(), it.next(), it.next()) {
                    (Some(Ok(x)), Some(Ok(y)), None) => Some([x, y]),
                    _ => None,
                }
            })
            .collect::<Option<_>>()?;
        let pts: [[f32; 2]; 4] = pts.try_into().ok()?;
        Some(Quad(order(pts)))
    }

    /// Area in square pixels.
    pub fn area(&self) -> f32 {
        let p = &self.0;
        let mut a = 0.0;
        for i in 0..4 {
            let (q, r) = (p[i], p[(i + 1) % 4]);
            a += q[0] * r[1] - r[0] * q[1];
        }
        a.abs() / 2.0
    }
}

impl std::fmt::Display for Quad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts: Vec<String> = self
            .0
            .iter()
            .map(|p| format!("{},{}", p[0].round(), p[1].round()))
            .collect();
        write!(f, "{}", parts.join(";"))
    }
}

/// Puts four points in the order top-left, top-right, bottom-right,
/// bottom-left, going round their centre.
pub fn order(pts: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
    let cx = pts.iter().map(|p| p[0]).sum::<f32>() / 4.0;
    let cy = pts.iter().map(|p| p[1]).sum::<f32>() / 4.0;
    let mut v = pts.to_vec();
    // Clockwise on screen (y grows down), starting from the top-left.
    v.sort_by(|a, b| {
        let ta = (a[1] - cy).atan2(a[0] - cx);
        let tb = (b[1] - cy).atan2(b[0] - cx);
        ta.total_cmp(&tb)
    });
    let start = (0..4)
        .min_by(|&i, &j| (v[i][0] + v[i][1]).total_cmp(&(v[j][0] + v[j][1])))
        .unwrap_or(0);
    [
        v[start],
        v[(start + 1) % 4],
        v[(start + 2) % 4],
        v[(start + 3) % 4],
    ]
}

/// The page's corners, or `None` when no page stands out from what it
/// lies on (then the whole picture should be used).
///
/// Three kinds of guess are made: the bright, grey region found by
/// Otsu's threshold; regions grown from the brightest middle point while
/// the colour changes only slowly (shadows change slowly, the page's edge
/// does not); and four of the photo's straight lines meeting as a page
/// (a page running out of the photo uses the photo's border). The guess
/// whose sides most lie on real edges, holding paper inside and little
/// outside, wins. A page found in 0.2 only when it stood clearly apart on
/// every side. On two sets of 37 made-up photos (light, white, wooden,
/// patterned and tiled tables, shadows, lamp light; see
/// `tools/page-finding`) 0.3 finds 36 and 37, where 0.2 found 22.
pub fn find_page(img: &RgbImage) -> Option<Quad> {
    let (w0, h0) = img.dimensions();
    if w0 < 16 || h0 < 16 {
        return None;
    }
    let scale = SMALL as f32 / w0.max(h0) as f32;
    let (w, h) = (
        ((w0 as f32 * scale).round() as u32).max(8),
        ((h0 as f32 * scale).round() as u32).max(8),
    );
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    let (w, h) = (w as usize, h as usize);
    let rgb: Vec<[f32; 3]> = small
        .pixels()
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
        .collect();
    let score: Vec<f32> = rgb
        .iter()
        .map(|&[r, g, b]| {
            let lum = 0.299 * r + 0.587 * g + 0.114 * b;
            let sat = r.max(g).max(b) - r.min(g).min(b);
            lum - 1.5 * sat
        })
        .collect();
    let mut guesses = Vec::new();
    if let Some(cut) = otsu(&score) {
        guesses.push(score.iter().map(|&s| s > cut).collect::<Vec<bool>>());
    }
    if let Some(seed) = seed(&score, w, h) {
        for step in [6.0, 10.0, 16.0] {
            guesses.push(grow(&rgb, w, h, seed, step));
        }
    }
    // Dark print on the page would give a line at every text row: close
    // it (brightest nearby, then darkest nearby) so only the page's own
    // outline stays sharp.
    let mut edges = crate::lines::Edges::new(&close_grey(&rgb, w, h, 3), w, h);
    if let Some(first) = guesses.first() {
        let mut paper = first.clone();
        close(&mut paper, w, h, 3);
        edges.paper = Some(paper);
    }
    // (weakest side, score, corners)
    let mut best: Option<(f32, f32, [[f32; 2]; 4])> = crate::lines::find(&edges, MIN_AREA);
    for mut mask in guesses {
        // Close small gaps (text lines) and drop specks.
        close(&mut mask, w, h, 3);
        open(&mut mask, w, h, 2);
        let Some(quad) = quad_of(&mask, w, h) else {
            continue;
        };
        if Quad(quad).area() < MIN_AREA * (w * h) as f32 {
            continue;
        }
        // a region's sides on the photo's border are the border exactly
        let quad = quad.map(|p| {
            let snap = |v: f32, hi: f32| {
                if v < 2.0 {
                    0.0
                } else if v > hi - 2.0 {
                    hi
                } else {
                    v
                }
            };
            [snap(p[0], (w - 1) as f32), snap(p[1], (h - 1) as f32)]
        });
        let (weakest, score) = edges.score(&quad);
        let whole = Quad(quad).is_whole((w - 1) as u32, (h - 1) as u32);
        if !whole && weakest >= crate::lines::MIN_SIDE && best.is_none_or(|(_, s, _)| score > s) {
            best = Some((weakest, score, quad));
        }
    }
    let (_, _, quad) = best?;
    let quad = crate::lines::refine(&edges, quad);
    // the copy's last pixel is the photo's edge
    let (wl, hl) = ((w - 1) as f32, (h - 1) as f32);
    Some(Quad(order(quad.map(|p| {
        let x = if p[0] >= wl { w0 as f32 } else { p[0] / scale };
        let y = if p[1] >= hl { h0 as f32 } else { p[1] / scale };
        [x.min(w0 as f32), y.min(h0 as f32)]
    }))))
}

/// `rgb` with dark details narrower than about `2r` pixels filled in
/// from around them (a grey-level closing of each colour).
fn close_grey(rgb: &[[f32; 3]], w: usize, h: usize, r: usize) -> Vec<[f32; 3]> {
    let pass = |src: &[[f32; 3]], horizontal: bool, bigger: bool| -> Vec<[f32; 3]> {
        let mut out = vec![[0.0; 3]; src.len()];
        for y in 0..h {
            for x in 0..w {
                let mut best = src[y * w + x];
                let (lo, hi) = if horizontal {
                    (x.saturating_sub(r), (x + r).min(w - 1))
                } else {
                    (y.saturating_sub(r), (y + r).min(h - 1))
                };
                for k in lo..=hi {
                    let p = if horizontal {
                        src[y * w + k]
                    } else {
                        src[k * w + x]
                    };
                    for c in 0..3 {
                        best[c] = if bigger {
                            best[c].max(p[c])
                        } else {
                            best[c].min(p[c])
                        };
                    }
                }
                out[y * w + x] = best;
            }
        }
        out
    };
    let grown = pass(&pass(rgb, true, true), false, true);
    pass(&pass(&grown, true, false), false, false)
}

/// The brightest grey point in the middle half of the picture.
fn seed(score: &[f32], w: usize, h: usize) -> Option<usize> {
    let smooth = crate::background::box_mean(score, w, h, 3);
    let mut best: Option<(usize, f32)> = None;
    for y in h / 4..h - h / 4 {
        for x in w / 4..w - w / 4 {
            let i = y * w + x;
            if best.is_none_or(|(_, s)| smooth[i] > s) {
                best = Some((i, smooth[i]));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// The region reached from `seed` through neighbours whose colours differ
/// by less than `step`.
fn grow(rgb: &[[f32; 3]], w: usize, h: usize, seed: usize, step: f32) -> Vec<bool> {
    let near = |a: [f32; 3], b: [f32; 3]| {
        (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs() < step * 3.0
    };
    let mut mask = vec![false; w * h];
    let mut stack = vec![seed];
    mask[seed] = true;
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        let mut go = |j: usize| {
            if !mask[j] && near(rgb[i], rgb[j]) {
                mask[j] = true;
                stack.push(j);
            }
        };
        if x > 0 {
            go(i - 1);
        }
        if x + 1 < w {
            go(i + 1);
        }
        if y > 0 {
            go(i - w);
        }
        if y + 1 < h {
            go(i + w);
        }
    }
    mask
}

/// Four corners of the largest region in `mask`.
fn quad_of(mask: &[bool], w: usize, h: usize) -> Option<[[f32; 2]; 4]> {
    let region = largest_region(mask, w, h)?;
    let mut outline = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if !region[y * w + x] {
                continue;
            }
            let rim = x == 0
                || y == 0
                || x == w - 1
                || y == h - 1
                || !region[y * w + x - 1]
                || !region[y * w + x + 1]
                || !region[(y - 1) * w + x]
                || !region[(y + 1) * w + x];
            if rim {
                outline.push([x as f32 + 0.5, y as f32 + 0.5]);
            }
        }
    }
    biggest_quad(&thin(convex_hull(outline), HULL_POINTS))
}

/// Otsu's threshold over 256 bins.
fn otsu(v: &[f32]) -> Option<f32> {
    let (lo, hi) = v
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
    if hi - lo < 20.0 {
        return None;
    }
    let bin = |x: f32| (((x - lo) / (hi - lo)) * 255.0).round() as usize;
    let mut hist = [0usize; 256];
    for &x in v {
        hist[bin(x)] += 1;
    }
    let total = v.len() as f64;
    let sum_all: f64 = hist
        .iter()
        .enumerate()
        .map(|(i, &c)| i as f64 * c as f64)
        .sum();
    let (mut w0, mut sum0, mut best, mut cut) = (0.0f64, 0.0f64, -1.0f64, 0usize);
    for (i, &c) in hist.iter().enumerate() {
        w0 += c as f64;
        sum0 += i as f64 * c as f64;
        let w1 = total - w0;
        if w0 == 0.0 || w1 == 0.0 {
            continue;
        }
        let (m0, m1) = (sum0 / w0, (sum_all - sum0) / w1);
        let between = w0 * w1 * (m0 - m1) * (m0 - m1);
        if between > best {
            best = between;
            cut = i;
        }
    }
    Some(lo + (cut as f32 + 0.5) / 255.0 * (hi - lo))
}

fn dilate(m: &[bool], w: usize, h: usize, r: usize, value: bool) -> Vec<bool> {
    // Separable: any `value` within r turns the pixel to `value`.
    let mut tmp = m.to_vec();
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            if (a..=b).any(|xx| m[y * w + xx] == value) {
                tmp[y * w + x] = value;
            }
        }
    }
    let mut out = tmp.clone();
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
            if (a..=b).any(|yy| tmp[yy * w + x] == value) {
                out[y * w + x] = value;
            }
        }
    }
    out
}

fn close(m: &mut Vec<bool>, w: usize, h: usize, r: usize) {
    let grown = dilate(m, w, h, r, true);
    *m = dilate(&grown, w, h, r, false);
}

fn open(m: &mut Vec<bool>, w: usize, h: usize, r: usize) {
    let shrunk = dilate(m, w, h, r, false);
    *m = dilate(&shrunk, w, h, r, true);
}

/// The largest 4-connected true region, as its own mask.
fn largest_region(m: &[bool], w: usize, h: usize) -> Option<Vec<bool>> {
    let mut label = vec![0u32; m.len()];
    let (mut best, mut best_size, mut next) = (0u32, 0usize, 0u32);
    let mut stack = Vec::new();
    for start in 0..m.len() {
        if !m[start] || label[start] != 0 {
            continue;
        }
        next += 1;
        let mut size = 0;
        label[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            size += 1;
            let (x, y) = (i % w, i / w);
            let mut visit = |j: usize| {
                if m[j] && label[j] == 0 {
                    label[j] = next;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        if size > best_size {
            best_size = size;
            best = next;
        }
    }
    (best != 0).then(|| label.iter().map(|&l| l == best).collect())
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Andrew's monotone chain.
fn convex_hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let mut lower: Vec<[f32; 2]> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<[f32; 2]> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Keeps at most `n` hull points, dropping the ones that bend least.
fn thin(mut hull: Vec<[f32; 2]>, n: usize) -> Vec<[f32; 2]> {
    while hull.len() > n {
        let k = hull.len();
        let (drop, _) = (0..k)
            .map(|i| {
                let (a, b, c) = (hull[(i + k - 1) % k], hull[i], hull[(i + 1) % k]);
                (i, cross(a, b, c).abs())
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .unwrap_or((0, 0.0));
        hull.remove(drop);
    }
    hull
}

/// The four hull points with the largest area between them.
fn biggest_quad(hull: &[[f32; 2]]) -> Option<[[f32; 2]; 4]> {
    let n = hull.len();
    if n < 4 {
        return None;
    }
    let area = |q: [[f32; 2]; 4]| Quad(q).area();
    let mut best = (0.0f32, [hull[0]; 4]);
    for a in 0..n {
        for b in a + 1..n {
            for c in b + 1..n {
                for d in c + 1..n {
                    let q = [hull[a], hull[b], hull[c], hull[d]];
                    let s = area(q);
                    if s > best.0 {
                        best = (s, q);
                    }
                }
            }
        }
    }
    Some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_put_in_order() {
        let q = order([[90.0, 95.0], [10.0, 5.0], [8.0, 99.0], [100.0, 0.0]]);
        assert_eq!(q, [[10.0, 5.0], [100.0, 0.0], [90.0, 95.0], [8.0, 99.0]]);
    }

    #[test]
    fn quad_text_round_trips() {
        let q = Quad::parse("10,20; 300,25;290,400;5,390").unwrap();
        assert_eq!(q.to_string(), "10,20;300,25;290,400;5,390");
        assert!(Quad::parse("1,2;3,4").is_none());
    }

    #[test]
    fn corners_off_by_rounding_are_the_whole_picture() {
        let q = Quad([
            [0.0, 0.0],
            [1130.9999, 0.0],
            [1130.9999, 1600.1622],
            [0.0, 1600.1622],
        ]);
        assert!(q.is_whole(1131, 1600));
        assert!(
            !Quad([[12.0, 0.0], [1131.0, 0.0], [1131.0, 1600.0], [0.0, 1600.0]])
                .is_whole(1131, 1600)
        );
    }

    #[test]
    fn a_plain_picture_has_no_page() {
        let img = RgbImage::from_pixel(300, 200, image::Rgb([200, 200, 200]));
        assert!(find_page(&img).is_none());
    }

    #[test]
    fn a_page_filling_the_photo_is_the_whole_picture() {
        let img = RgbImage::from_fn(300, 400, |x, y| {
            if y % 20 < 3 && (20..280).contains(&x) {
                image::Rgb([20, 20, 20])
            } else {
                image::Rgb([240, 240, 235])
            }
        });
        assert!(find_page(&img).is_none());
    }
}
