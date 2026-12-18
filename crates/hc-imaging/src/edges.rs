//! Finding the page in a photo.
//!
//! Paper is brighter and greyer than what it lies on. On a small copy each
//! pixel is scored by brightness minus colourfulness, split in two by
//! Otsu's threshold, and the largest bright region is taken as the page.
//! Its outline's convex hull gives the corners: the four hull points that
//! hold the largest area.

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
/// Two kinds of guess are made: the bright, grey region found by Otsu's
/// threshold, and regions grown from the brightest middle point while the
/// colour changes only slowly (shadows change slowly, the page's edge does
/// not). Each guess becomes four corners, and the one whose four sides lie
/// on the strongest edges in the photo wins.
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
    let mut best: Option<(f32, [[f32; 2]; 4])> = None;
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
        let support = support(&rgb, w, h, &quad);
        if best.is_none_or(|(s, _)| support > s) {
            best = Some((support, quad));
        }
    }
    let (support, quad) = best?;
    if support < MIN_SUPPORT {
        return None;
    }
    Some(Quad(order(quad.map(|p| [p[0] / scale, p[1] / scale]))))
}

/// Least colour step across each side of a trusted page edge.
const MIN_SUPPORT: f32 = 18.0;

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

/// How strongly the photo changes across the quad's weakest side: the
/// median colour step between points just inside and just outside it.
fn support(rgb: &[[f32; 3]], w: usize, h: usize, q: &[[f32; 2]; 4]) -> f32 {
    let at = |x: f32, y: f32| -> Option<[f32; 3]> {
        (x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h)
            .then(|| rgb[y as usize * w + x as usize])
    };
    let (cx, cy) = (
        q.iter().map(|p| p[0]).sum::<f32>() / 4.0,
        q.iter().map(|p| p[1]).sum::<f32>() / 4.0,
    );
    let mut weakest = f32::MAX;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2))
            .sqrt()
            .max(1.0);
        // Normal pointing away from the middle.
        let (mut nx, mut ny) = (-(b[1] - a[1]) / len, (b[0] - a[0]) / len);
        let (mx, my) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        if (mx - cx) * nx + (my - cy) * ny < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let mut steps = Vec::new();
        for k in 1..20 {
            let t = 0.1 + 0.8 * k as f32 / 20.0;
            let (px, py) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            let step = match (
                at(px - 3.0 * nx, py - 3.0 * ny),
                at(px + 3.0 * nx, py + 3.0 * ny),
            ) {
                (Some(i), Some(o)) => {
                    (i[0] - o[0]).abs() + (i[1] - o[1]).abs() + (i[2] - o[2]).abs()
                }
                _ => 0.0,
            };
            steps.push(step / 3.0);
        }
        steps.sort_by(f32::total_cmp);
        weakest = weakest.min(steps[steps.len() / 2]);
    }
    weakest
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
