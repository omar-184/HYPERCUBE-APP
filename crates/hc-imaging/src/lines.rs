//! Finding the page by its straight edges.
//!
//! A page's sides are long straight lines where the photo changes
//! sharply. Edge pixels (strong colour change, the strongest across their
//! own direction) vote for the lines through them (a Hough transform that
//! only counts each pixel's own direction); the strongest lines, and the
//! photo's own borders for a page that runs out of the picture, are tried
//! four at a time. Each four-sided shape is scored by how much of each
//! side really lies on an edge, and larger pages win ties.

/// Line directions counted, one a degree.
const ANGLES: usize = 180;
/// Distance between lines counted, in pixels.
const RHO: f32 = 2.0;
/// Lines kept as candidate sides.
const LINES: usize = 18;
/// Points looked at along each side when scoring it.
const SAMPLES: usize = 48;
/// How much of a side's length must lie on an edge.
pub(crate) const MIN_SIDE: f32 = 0.35;

/// A colour picture with its edges, ready to look for lines in.
pub(crate) struct Edges {
    pub w: usize,
    pub h: usize,
    /// Change across x and across y at each pixel (largest of R, G, B).
    gx: Vec<f32>,
    gy: Vec<f32>,
    mag: Vec<f32>,
    /// A change at least this strong counts as an edge.
    pub strong: f32,
    /// Pixels that look like paper (bright and grey), when known: a page's
    /// outline holds paper inside and little outside.
    pub paper: Option<Vec<bool>>,
}

impl Edges {
    pub fn new(rgb: &[[f32; 3]], w: usize, h: usize) -> Edges {
        let mut gx = vec![0.0; w * h];
        let mut gy = vec![0.0; w * h];
        let mut mag = vec![0.0; w * h];
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let (mut bx, mut by, mut bm) = (0.0f32, 0.0f32, 0.0f32);
                // `c` picks the colour inside the neighbour lookup
                #[allow(clippy::needless_range_loop)]
                for c in 0..3 {
                    let p = |dx: isize, dy: isize| {
                        rgb[(y as isize + dy) as usize * w + (x as isize + dx) as usize][c]
                    };
                    let sx = (p(1, -1) + 2.0 * p(1, 0) + p(1, 1))
                        - (p(-1, -1) + 2.0 * p(-1, 0) + p(-1, 1));
                    let sy = (p(-1, 1) + 2.0 * p(0, 1) + p(1, 1))
                        - (p(-1, -1) + 2.0 * p(0, -1) + p(1, -1));
                    let m = (sx * sx + sy * sy).sqrt();
                    if m > bm {
                        (bx, by, bm) = (sx, sy, m);
                    }
                }
                let i = y * w + x;
                gx[i] = bx / 8.0;
                gy[i] = by / 8.0;
                mag[i] = bm / 8.0;
            }
        }
        // Strong: well above most of the photo, and never below a step
        // a person would see.
        let mut sorted: Vec<f32> = mag.iter().copied().filter(|&m| m > 0.5).collect();
        sorted.sort_by(f32::total_cmp);
        let p90 = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
        let strong = (p90 * 0.3).clamp(4.0, 16.0);
        Edges {
            w,
            h,
            gx,
            gy,
            mag,
            strong,
            paper: None,
        }
    }

    /// The share of paper pixels inside `q`, and outside it.
    fn paper_inside_outside(&self, q: &[[f32; 2]; 4]) -> Option<(f32, f32)> {
        let paper = self.paper.as_ref()?;
        let inside = |x: f32, y: f32| {
            let mut sign = 0.0f32;
            for i in 0..4 {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                let z = (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
                if sign == 0.0 {
                    sign = z.signum();
                } else if z.signum() != sign && z != 0.0 {
                    return false;
                }
            }
            true
        };
        let (mut pi, mut ni, mut po, mut no) = (0usize, 0usize, 0usize, 0usize);
        for y in (0..self.h).step_by(3) {
            for x in (0..self.w).step_by(3) {
                let p = paper[y * self.w + x];
                if inside(x as f32, y as f32) {
                    ni += 1;
                    pi += p as usize;
                } else {
                    no += 1;
                    po += p as usize;
                }
            }
        }
        let share = |a: usize, n: usize| if n == 0 { 0.0 } else { a as f32 / n as f32 };
        Some((share(pi, ni), share(po, no)))
    }

    /// The change at (x, y) across the direction (nx, ny), largest within
    /// two pixels along it.
    fn across(&self, x: f32, y: f32, nx: f32, ny: f32) -> f32 {
        let mut best = 0.0f32;
        for k in -2..=2 {
            let (px, py) = (x + k as f32 * nx, y + k as f32 * ny);
            if px < 1.0 || py < 1.0 || px >= (self.w - 1) as f32 || py >= (self.h - 1) as f32 {
                continue;
            }
            let i = py as usize * self.w + px as usize;
            best = best.max((self.gx[i] * nx + self.gy[i] * ny).abs());
        }
        best
    }

    /// Whether a side from `a` to `b` runs along the picture's own border
    /// (the page goes on outside the photo).
    fn on_border(&self, a: [f32; 2], b: [f32; 2]) -> bool {
        let (w, h) = (self.w as f32 - 1.0, self.h as f32 - 1.0);
        let near = |v: f32, edge: f32| (v - edge).abs() < 2.5;
        (near(a[0], 0.0) && near(b[0], 0.0))
            || (near(a[0], w) && near(b[0], w))
            || (near(a[1], 0.0) && near(b[1], 0.0))
            || (near(a[1], h) && near(b[1], h))
    }

    /// The share of the side from `a` to `b` that lies on an edge. A side
    /// along the photo's border counts as half on an edge.
    pub fn side(&self, a: [f32; 2], b: [f32; 2]) -> f32 {
        if self.on_border(a, b) {
            return 0.5;
        }
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len < 4.0 {
            return 0.0;
        }
        let (nx, ny) = (-(b[1] - a[1]) / len, (b[0] - a[0]) / len);
        let mut hits = 0;
        for k in 0..SAMPLES {
            // the ends are left out: corners are often torn, folded or held
            let t = 0.06 + 0.88 * (k as f32 + 0.5) / SAMPLES as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            if self.across(x, y, nx, ny) >= self.strong {
                hits += 1;
            }
        }
        hits as f32 / SAMPLES as f32
    }

    /// How well a four-sided shape sits on edges: its weakest side and
    /// its average side, and its share of the picture.
    pub fn score(&self, q: &[[f32; 2]; 4]) -> (f32, f32) {
        let sides: Vec<f32> = (0..4).map(|i| self.side(q[i], q[(i + 1) % 4])).collect();
        let weakest = sides.iter().copied().fold(f32::MAX, f32::min);
        let mean = sides.iter().sum::<f32>() / 4.0;
        let share = area(q) / (self.w * self.h) as f32;
        let (paper_in, paper_out) = self.paper_inside_outside(q).unwrap_or((0.5, 0.5));
        if paper_in < 0.4 {
            // mostly not paper: lines of a patterned table, not a page
            return (0.0, 0.0);
        }
        (
            weakest,
            0.35 * weakest + 0.25 * mean + 0.3 * (paper_in - paper_out) + 0.1 * share.min(1.0),
        )
    }

    /// The strongest straight lines, as (angle in radians, distance from
    /// the top-left corner): x cos a + y sin a = d.
    fn lines(&self) -> Vec<(f32, f32)> {
        let diag = ((self.w * self.w + self.h * self.h) as f32).sqrt().ceil() as usize;
        let rows = (2 * diag) / RHO as usize + 2;
        let mut votes = vec![0u32; ANGLES * rows];
        let table: Vec<(f32, f32)> = (0..ANGLES)
            .map(|t| {
                let a = t as f32 * std::f32::consts::PI / ANGLES as f32;
                (a.cos(), a.sin())
            })
            .collect();
        for y in 1..self.h - 1 {
            for x in 1..self.w - 1 {
                let i = y * self.w + x;
                let m = self.mag[i];
                if m < self.strong {
                    continue;
                }
                // thin edges: keep only the strongest across the edge
                let (ux, uy) = (self.gx[i] / m, self.gy[i] / m);
                let step = |s: f32| {
                    let (px, py) = (x as f32 + s * ux, y as f32 + s * uy);
                    let j = (py.round() as usize).min(self.h - 1) * self.w
                        + (px.round() as usize).min(self.w - 1);
                    self.mag[j]
                };
                if step(1.0) > m || step(-1.0) > m {
                    continue;
                }
                // vote only near the edge's own direction
                let mut a = uy.atan2(ux);
                if a < 0.0 {
                    a += std::f32::consts::PI;
                }
                let centre = (a / std::f32::consts::PI * ANGLES as f32).round() as isize;
                for dt in -6..=6isize {
                    let t = (centre + dt).rem_euclid(ANGLES as isize) as usize;
                    let (c, s) = table[t];
                    let d = x as f32 * c + y as f32 * s;
                    let r = ((d + diag as f32) / RHO).round() as usize;
                    if r < rows {
                        votes[t * rows + r] += 1;
                    }
                }
            }
        }
        // a slightly bent or blurred side spreads its votes over
        // neighbouring lines: count each line with its neighbours
        let mut votes2 = vec![0u32; votes.len()];
        for t in 0..ANGLES {
            for r in 1..rows - 1 {
                let mut sum = 0;
                for dt in [ANGLES - 1, 0, 1] {
                    let tt = (t + dt) % ANGLES;
                    for rr in r - 1..=r + 1 {
                        sum += votes[tt * rows + rr];
                    }
                }
                votes2[t * rows + r] = sum;
            }
        }
        let votes = votes2;
        let mut out = Vec::new();
        let min_votes = (self.w.min(self.h) / 5) as u32;
        let mut order: Vec<usize> = (0..votes.len())
            .filter(|&i| votes[i] >= min_votes)
            .collect();
        order.sort_by(|&a, &b| votes[b].cmp(&votes[a]));
        for i in order {
            let (t, r) = (i / rows, i % rows);
            let a = t as f32 * std::f32::consts::PI / ANGLES as f32;
            let d = r as f32 * RHO - diag as f32;
            let near = out.iter().any(|&(oa, od): &(f32, f32)| {
                let mut da = (a - oa).abs();
                da = da.min(std::f32::consts::PI - da);
                // the same line, also when its angle wraps round
                let same_d = if (a - oa).abs() > std::f32::consts::FRAC_PI_2 {
                    (d + od).abs()
                } else {
                    (d - od).abs()
                };
                da < 6f32.to_radians() && same_d < 10.0
            });
            if !near {
                out.push((a, d));
                if out.len() == LINES {
                    break;
                }
            }
        }
        out
    }
}

/// `q` with each side moved onto the edge it lies on: points of the
/// strongest change near the side are found and a line is fitted through
/// them; the corners are where the fitted lines meet. Lines are found a
/// degree apart, which is a few pixels off along a long side.
pub(crate) fn refine(e: &Edges, q: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
    let mut fitted: Vec<Option<(f32, f32)>> = Vec::new();
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        if e.on_border(a, b) {
            fitted.push(None);
            continue;
        }
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len < 8.0 {
            fitted.push(None);
            continue;
        }
        let (nx, ny) = (-(b[1] - a[1]) / len, (b[0] - a[0]) / len);
        let mut pts = Vec::new();
        for k in 0..80 {
            let t = 0.1 + 0.8 * k as f32 / 79.0;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            let mut best = (0.0f32, 0.0f32);
            for s in -8..=8 {
                let o = s as f32 * 0.5;
                let (px, py) = (x + o * nx, y + o * ny);
                if px < 1.0 || py < 1.0 || px >= (e.w - 1) as f32 || py >= (e.h - 1) as f32 {
                    continue;
                }
                let j = py as usize * e.w + px as usize;
                let v = (e.gx[j] * nx + e.gy[j] * ny).abs();
                if v > best.0 {
                    best = (v, o);
                }
            }
            if best.0 >= e.strong {
                pts.push([x + best.1 * nx, y + best.1 * ny]);
            }
        }
        if pts.len() < 12 {
            fitted.push(None);
            continue;
        }
        // total least squares: the line through the mean along the
        // points' main direction
        let n = pts.len() as f32;
        let (mx, my) = (
            pts.iter().map(|p| p[0]).sum::<f32>() / n,
            pts.iter().map(|p| p[1]).sum::<f32>() / n,
        );
        let (mut sxx, mut sxy, mut syy) = (0.0f32, 0.0f32, 0.0f32);
        for p in &pts {
            let (dx, dy) = (p[0] - mx, p[1] - my);
            sxx += dx * dx;
            sxy += dx * dy;
            syy += dy * dy;
        }
        let along = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        let normal = along + std::f32::consts::FRAC_PI_2;
        let fit = (normal, mx * normal.cos() + my * normal.sin());
        // a fit that turns far from the side found is not trusted
        let turn = (normal.cos() * nx + normal.sin() * ny).abs();
        fitted.push((turn > 0.99).then_some(fit));
    }
    let mut out = q;
    for i in 0..4 {
        // corner i joins side i-1 (from corner i-1) and side i
        let (before, after) = (fitted[(i + 3) % 4], fitted[i]);
        if let (Some(l1), Some(l2)) = (before, after)
            && let Some(p) = meet(l1, l2)
            && (p[0] - q[i][0]).abs() < 12.0
            && (p[1] - q[i][1]).abs() < 12.0
        {
            out[i] = p;
        }
    }
    out
}

fn area(q: &[[f32; 2]; 4]) -> f32 {
    let mut a = 0.0;
    for i in 0..4 {
        let (p, r) = (q[i], q[(i + 1) % 4]);
        a += p[0] * r[1] - r[0] * p[1];
    }
    a.abs() / 2.0
}

fn meet(l1: (f32, f32), l2: (f32, f32)) -> Option<[f32; 2]> {
    let (c1, s1, c2, s2) = (l1.0.cos(), l1.0.sin(), l2.0.cos(), l2.0.sin());
    let det = c1 * s2 - s1 * c2;
    if det.abs() < 1e-4 {
        return None;
    }
    Some([(l1.1 * s2 - s1 * l2.1) / det, (c1 * l2.1 - l1.1 * c2) / det])
}

fn convex(q: &[[f32; 2]; 4]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let z = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        if z.abs() < 1e-3 {
            return false;
        }
        if sign == 0.0 {
            sign = z.signum();
        } else if z.signum() != sign {
            return false;
        }
    }
    true
}

/// The best page outline made of four of the photo's straight lines (or
/// its borders), with its score; `None` when no four lines make a page.
pub(crate) fn find(e: &Edges, min_area: f32) -> Option<(f32, f32, [[f32; 2]; 4])> {
    let mut lines = e.lines();
    let (w, h) = (e.w as f32 - 1.0, e.h as f32 - 1.0);
    // the photo's borders, for pages that run out of it
    lines.extend([
        (0.0, 0.0),
        (0.0, w),
        (std::f32::consts::FRAC_PI_2, 0.0),
        (std::f32::consts::FRAC_PI_2, h),
    ]);
    let n = lines.len();
    let angle_gap = |a: f32, b: f32| {
        let d = (a - b).abs();
        d.min(std::f32::consts::PI - d)
    };
    // pairs of nearly parallel lines far enough apart to be two sides
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if angle_gap(lines[i].0, lines[j].0) < 30f32.to_radians() {
                pairs.push((i, j));
            }
        }
    }
    let slack = 0.04 * w.max(h);
    let inside =
        |p: [f32; 2]| p[0] >= -slack && p[1] >= -slack && p[0] <= w + slack && p[1] <= h + slack;
    let mut best: Option<(f32, f32, [[f32; 2]; 4])> = None;
    for (k, &(a, b)) in pairs.iter().enumerate() {
        for &(c, d) in &pairs[k + 1..] {
            if [a, b].contains(&c) || [a, b].contains(&d) {
                continue;
            }
            if angle_gap(lines[a].0, lines[c].0) < 45f32.to_radians() {
                continue;
            }
            let corners = [
                meet(lines[a], lines[c]),
                meet(lines[c], lines[b]),
                meet(lines[b], lines[d]),
                meet(lines[d], lines[a]),
            ];
            let Some(q) = corners
                .iter()
                .copied()
                .collect::<Option<Vec<_>>>()
                .and_then(|v| <[[f32; 2]; 4]>::try_from(v).ok())
            else {
                continue;
            };
            if !q.iter().all(|&p| inside(p)) || !convex(&q) {
                continue;
            }
            let q = q.map(|p| [p[0].clamp(0.0, w), p[1].clamp(0.0, h)]);
            if area(&q) < min_area * (e.w * e.h) as f32 {
                continue;
            }
            // the whole photo is not a page found
            let borders = (0..4)
                .filter(|&i| e.on_border(q[i], q[(i + 1) % 4]))
                .count();
            if borders > 2 {
                continue;
            }
            let (weakest, score) = e.score(&q);
            if weakest >= MIN_SIDE && best.is_none_or(|(_, s, _)| score > s) {
                best = Some((weakest, score, q));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize, page: [[f32; 2]; 4]) -> Vec<[f32; 3]> {
        let inside = |x: f32, y: f32| {
            let side = |i: usize| {
                let (a, b) = (page[i], page[(i + 1) % 4]);
                (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
            };
            (0..4).all(|i| side(i) >= 0.0) || (0..4).all(|i| side(i) <= 0.0)
        };
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                if inside(x, y) {
                    [235.0, 232.0, 225.0]
                } else {
                    [120.0, 90.0, 60.0]
                }
            })
            .collect()
    }

    #[test]
    fn a_tilted_page_is_found_by_its_sides() {
        let page = [[60.0, 40.0], [300.0, 70.0], [270.0, 380.0], [30.0, 350.0]];
        let (w, h) = (360, 420);
        let e = Edges::new(&picture(w, h, page), w, h);
        let (_, _, q) = find(&e, 0.12).expect("found");
        let q = crate::edges::order(refine(&e, q));
        for (a, b) in q.iter().zip(page.iter()) {
            assert!(
                (a[0] - b[0]).abs() < 4.0 && (a[1] - b[1]).abs() < 4.0,
                "{q:?}"
            );
        }
    }

    #[test]
    fn a_page_running_out_of_the_photo_uses_the_border() {
        let page = [[50.0, -40.0], [320.0, -40.0], [320.0, 380.0], [50.0, 380.0]];
        let (w, h) = (360, 420);
        let e = Edges::new(&picture(w, h, page), w, h);
        let (_, _, q) = find(&e, 0.12).expect("found");
        let q = crate::edges::order(q);
        assert!(q[0][1] < 3.0 && q[1][1] < 3.0, "{q:?}");
        assert!((q[2][1] - 380.0).abs() < 4.0, "{q:?}");
    }
}
