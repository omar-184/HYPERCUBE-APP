//! Pictures and shapes under the pointer: which one is meant, and what
//! pulling at its frame does to it. All places are in points on the page as
//! it is seen, from its top left corner.

use hc_pdf::editor::{Thing, ThingKind, Things};

type Point = [f32; 2];

/// Four corners: in the frame's own turn the top left, top right, bottom
/// right and bottom left one.
pub type Frame = [Point; 4];

/// Where a frame is held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Grip {
    /// Anywhere: it moves.
    Inside,
    /// At a corner or the middle of a side: -1 is left or top, 1 right or
    /// bottom, 0 the middle.
    Side(i8, i8),
    /// At the knob that turns it.
    Turn,
}

/// Nothing gets smaller than this by pulling.
const LEAST: f32 = 4.0;

fn part(n: i8) -> f32 {
    f32::from(n + 1) / 2.0
}

fn less(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn long(v: Point) -> f32 {
    v[0].hypot(v[1])
}

fn cross(a: Point, b: Point) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

/// The two edges from the top left corner. One without length stands square
/// to the other, one point long.
fn edges(f: &Frame) -> (Point, Point) {
    let (mut u, mut v) = (less(f[1], f[0]), less(f[3], f[0]));
    if long(u) < 0.01 && long(v) < 0.01 {
        return ([1.0, 0.0], [0.0, 1.0]);
    }
    if long(u) < 0.01 {
        let n = long(v);
        u = [v[1] / n, -v[0] / n];
    } else if long(v) < 0.01 {
        let n = long(u);
        v = [-u[1] / n, u[0] / n];
    }
    (u, v)
}

/// A point in parts of the frame's edges.
fn inner(f: &Frame, p: Point) -> Point {
    let (u, v) = edges(f);
    let (d, all) = (less(p, f[0]), cross(u, v));
    [cross(d, v) / all, cross(u, d) / all]
}

fn outer(f: &Frame, [s, t]: Point) -> Point {
    let (u, v) = edges(f);
    [f[0][0] + s * u[0] + t * v[0], f[0][1] + s * u[1] + t * v[1]]
}

/// The box around points.
pub fn around(points: &[Point]) -> [f32; 4] {
    let boxes: Vec<[f32; 4]> = points.iter().map(|p| [p[0], p[1], p[0], p[1]]).collect();
    hc_pdf::editor::around(&boxes)
}

/// The frame of what is held: the thing's own, or the box around several.
pub fn frame_of(things: &[Thing]) -> Frame {
    if let [one] = things {
        return one.frame;
    }
    let boxes: Vec<[f32; 4]> = things.iter().map(|t| t.bounds).collect();
    let [l, t, r, b] = hc_pdf::editor::around(&boxes);
    [[l, t], [r, t], [r, b], [l, b]]
}

/// The frame with `room` on every side.
pub fn wider(f: &Frame, room: f32) -> Frame {
    let (u, v) = edges(f);
    let (a, b) = (room / long(u), room / long(v));
    let (w, h) = (
        if long(less(f[1], f[0])) < 0.01 {
            0.0
        } else {
            1.0
        },
        if long(less(f[3], f[0])) < 0.01 {
            0.0
        } else {
            1.0
        },
    );
    [[-a, -b], [w + a, -b], [w + a, h + b], [-a, h + b]].map(|p| outer(f, p))
}

/// Where a frame can be held besides its inside. `dot` is how many points a
/// pixel is; `page` how large the page is.
pub fn grips(f: &Frame, crop: bool, dot: f32, page: (f32, f32)) -> Vec<(Grip, Point)> {
    let shown = wider(f, 3.0 * dot);
    let (wide, high) = (long(less(f[1], f[0])), long(less(f[3], f[0])));
    let mut out = Vec::new();
    for y in -1..=1_i8 {
        for x in -1..=1_i8 {
            // The middles of a short side would lie on its corners.
            let room = (x != 0 || (y != 0 && wide > 28.0 * dot))
                && (y != 0 || (x != 0 && high > 28.0 * dot));
            // A line has no thickness to pull at.
            let flat = (wide < 0.01 && x != 0 && y == 0) || (high < 0.01 && y != 0 && x == 0);
            if room && !flat {
                out.push((Grip::Side(x, y), outer(&shown, [part(x), part(y)])));
            }
        }
    }
    if !crop {
        let away = 24.0 * dot / long(edges(&shown).1);
        let on = |p: Point| p[0] > 0.0 && p[1] > 0.0 && p[0] < page.0 && p[1] < page.1;
        let places = [-away, 1.0 + away, away].map(|t| outer(&shown, [0.5, t]));
        let at = places.into_iter().find(|p| on(*p)).unwrap_or(places[2]);
        out.push((Grip::Turn, at));
    }
    out
}

/// What of a frame is under a point, `near` points around counted as well.
pub fn grip_at(f: &Frame, grips: &[(Grip, Point)], p: Point, near: f32) -> Option<Grip> {
    let on = (grips.iter())
        .map(|(g, at)| (*g, long(less(*at, p))))
        .filter(|(_, d)| *d <= near)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((g, _)) = on {
        return Some(g);
    }
    let [s, t] = inner(&wider(f, near / 2.0), p);
    let inside = (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t);
    inside.then_some(Grip::Inside)
}

/// The change of place when the frame is pulled at `grip` from one point to
/// another. Corners keep its shape, sides stretch it.
pub fn pulled(f: &Frame, grip: Grip, from: Point, to: Point) -> [f64; 6] {
    let by = less(to, from);
    match grip {
        Grip::Inside => hc_pdf::editor::moved(by[0], by[1]),
        Grip::Turn => {
            let middle = outer(f, [0.5, 0.5]);
            let angle = |p: Point| {
                let d = less(p, middle);
                f64::from(d[1].atan2(d[0])).to_degrees()
            };
            let mut turn = angle(to) - angle(from);
            // It rests where the thing is level or half way.
            let (u, _) = edges(f);
            let own = f64::from(u[1].atan2(u[0])).to_degrees();
            let whole = ((own + turn) / 45.0).round() * 45.0;
            if (own + turn - whole).abs() < 3.0 {
                turn = whole - own;
            }
            hc_pdf::editor::turned((middle[0], middle[1]), turn)
        }
        Grip::Side(x, y) => {
            let (u, v) = edges(f);
            // The far side stays.
            let stay = [part(-x), part(-y)];
            let held = [part(x), part(y)];
            let at = inner(f, [outer(f, held)[0] + by[0], outer(f, held)[1] + by[1]]);
            let size = |i: usize, n: i8, edge: Point| {
                if n == 0 {
                    return 1.0;
                }
                let least = (LEAST / long(edge)).min(1.0);
                ((at[i] - stay[i]) / (held[i] - stay[i])).max(least)
            };
            let mut size = [size(0, x, u), size(1, y, v)];
            if x != 0 && y != 0 {
                // The larger of the two leads.
                let one = if (size[0] - 1.0).abs() * long(u) > (size[1] - 1.0).abs() * long(v) {
                    size[0]
                } else {
                    size[1]
                };
                size = [one, one];
            }
            // Out of the frame's own directions into those of the page.
            let all = f64::from(cross(u, v));
            let [ux, uy, vx, vy] = [u[0], u[1], v[0], v[1]].map(f64::from);
            let (p, q) = (f64::from(size[0]), f64::from(size[1]));
            let a = (p * ux * vy - q * vx * uy) / all;
            let c = (q * vx * ux - p * ux * vx) / all;
            let b = (p * uy * vy - q * vy * uy) / all;
            let d = (q * vy * ux - p * uy * vx) / all;
            let fixed = outer(f, stay).map(f64::from);
            [
                a,
                b,
                c,
                d,
                fixed[0] - a * fixed[0] - c * fixed[1],
                fixed[1] - b * fixed[0] - d * fixed[1],
            ]
        }
    }
}

/// The frame after a change of place.
pub fn placed(f: &Frame, m: &[f64; 6]) -> Frame {
    f.map(|p| {
        let [x, y] = p.map(f64::from);
        [
            (m[0] * x + m[2] * y + m[4]) as f32,
            (m[1] * x + m[3] * y + m[5]) as f32,
        ]
    })
}

/// How much is cut from the left, top, right and bottom when the frame is
/// pulled inwards at `grip`, in parts of the whole.
pub fn cropped(f: &Frame, grip: Grip, from: Point, to: Point) -> [f32; 4] {
    let Grip::Side(x, y) = grip else {
        return [0.0; 4];
    };
    let (a, b) = (inner(f, from), inner(f, to));
    let by = less(b, a);
    let cut = |n: i8, by: f32, side: i8| {
        if n == side {
            (-f32::from(side) * by).clamp(0.0, 0.95)
        } else {
            0.0
        }
    };
    [
        cut(x, by[0], -1),
        cut(y, by[1], -1),
        cut(x, by[0], 1),
        cut(y, by[1], 1),
    ]
}

/// The frame after cutting so much away.
pub fn without(f: &Frame, [l, t, r, b]: [f32; 4]) -> Frame {
    [[l, t], [1.0 - r, t], [1.0 - r, 1.0 - b], [l, 1.0 - b]].map(|p| outer(f, p))
}

/// How far a point is from a line between two others.
pub fn far(p: Point, a: Point, b: Point) -> f32 {
    let (d, e) = (less(b, a), less(p, a));
    let all = d[0] * d[0] + d[1] * d[1];
    let t = if all > 0.0 {
        ((e[0] * d[0] + e[1] * d[1]) / all).clamp(0.0, 1.0)
    } else {
        0.0
    };
    long([e[0] - t * d[0], e[1] - t * d[1]])
}

fn hits(thing: &Thing, p: Point, near: f32) -> bool {
    let [l, t, r, b] = thing.bounds;
    if p[0] < l - near || p[0] > r + near || p[1] < t - near || p[1] > b + near {
        return false;
    }
    if thing.kind != ThingKind::Shape || thing.lines.is_empty() {
        return grip_at(&thing.frame, &[], p, 0.0).is_some();
    }
    let on_line = (thing.lines.iter())
        .flat_map(|l| l.windows(2))
        .any(|w| far(p, w[0], w[1]) <= near + thing.width / 2.0);
    if on_line || thing.fill.is_none() {
        return on_line;
    }
    let mut inside = false;
    for line in &thing.lines {
        for (i, a) in line.iter().enumerate() {
            let b = line[(i + 1) % line.len()];
            if (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
            {
                inside = !inside;
            }
        }
    }
    inside
}

/// The topmost thing at a point: a shape by its line and its painted area.
pub fn thing_at(things: &Things, p: Point, near: f32) -> Option<usize> {
    (things.list.iter()).rposition(|t| hits(t, p, near))
}

/// A thing that takes most of the page, such as a scan or a background:
/// pressing it once must not drag it away.
pub fn fills_page(thing: &Thing, page: (f32, f32)) -> bool {
    let [l, t, r, b] = thing.bounds;
    (r.min(page.0) - l.max(0.0)) * (b.min(page.1) - t.max(0.0)) > 0.8 * page.0 * page.1
}

/// The things that lie whole in the box between two points.
pub fn within(things: &Things, a: Point, b: Point) -> Vec<usize> {
    let [l, t, r, d] = around(&[a, b]);
    (things.list.iter().enumerate())
        .filter(|(_, x)| {
            let c = x.bounds;
            c[0] >= l && c[1] >= t && c[2] <= r && c[3] <= d
        })
        .map(|(n, _)| n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Frame = [
        [100.0, 100.0],
        [200.0, 100.0],
        [200.0, 150.0],
        [100.0, 150.0],
    ];

    fn close(a: Frame, b: Frame) {
        let far = a.iter().flatten().zip(b.iter().flatten());
        assert!(
            far.clone().all(|(a, b)| (a - b).abs() < 0.01),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_corner_keeps_the_shape_and_a_side_stretches() {
        let corner = pulled(&BOX, Grip::Side(1, 1), [200.0, 150.0], [300.0, 160.0]);
        close(
            placed(&BOX, &corner),
            [
                [100.0, 100.0],
                [300.0, 100.0],
                [300.0, 200.0],
                [100.0, 200.0],
            ],
        );
        let side = pulled(&BOX, Grip::Side(-1, 0), [100.0, 120.0], [150.0, 190.0]);
        close(
            placed(&BOX, &side),
            [
                [150.0, 100.0],
                [200.0, 100.0],
                [200.0, 150.0],
                [150.0, 150.0],
            ],
        );
        // Never through itself.
        let over = pulled(&BOX, Grip::Side(-1, 0), [100.0, 120.0], [400.0, 120.0]);
        assert!((placed(&BOX, &over)[0][0] - 196.0).abs() < 0.01);
    }

    #[test]
    fn a_turned_frame_is_pulled_along_its_own_sides() {
        let turned = placed(&BOX, &hc_pdf::editor::turned((150.0, 125.0), 90.0));
        // Its right side is at the bottom now.
        let side = pulled(&turned, Grip::Side(1, 0), [150.0, 175.0], [170.0, 225.0]);
        let now = around(&placed(&turned, &side));
        assert!((now[3] - 225.0).abs() < 0.01 && (now[1] - 75.0).abs() < 0.01);
        assert!((now[2] - now[0] - 50.0).abs() < 0.01);
    }

    #[test]
    fn turning_rests_at_level_places() {
        let to = |x: f32, y: f32| placed(&BOX, &pulled(&BOX, Grip::Turn, [150.0, 60.0], [x, y]));
        let quarter = hc_pdf::editor::turned((150.0, 125.0), 90.0);
        close(to(230.0, 127.0), placed(&BOX, &quarter));
        assert!((to(200.0, 60.0)[0][1] - 100.0).abs() > 5.0);
    }

    #[test]
    fn cropping_cuts_only_inwards() {
        let cut = cropped(&BOX, Grip::Side(-1, 1), [100.0, 150.0], [125.0, 170.0]);
        assert_eq!(cut, [0.25, 0.0, 0.0, 0.0]);
        close(
            without(&BOX, cut),
            [
                [125.0, 100.0],
                [200.0, 100.0],
                [200.0, 150.0],
                [125.0, 150.0],
            ],
        );
    }

    #[test]
    fn grips_leave_the_inside_of_small_things_free() {
        let all = grips(&BOX, false, 1.0, (600.0, 800.0));
        assert_eq!(all.len(), 9);
        let small: Frame = [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
        let few = grips(&small, false, 1.0, (600.0, 800.0));
        assert_eq!(few.len(), 5);
        // The knob goes under it: there is no room above.
        assert!(few[4].1[1] > 20.0);
        assert_eq!(grip_at(&small, &few, [15.0, 15.0], 5.0), Some(Grip::Inside));
        assert_eq!(
            grip_at(&small, &few, [7.0, 7.0], 5.0),
            Some(Grip::Side(-1, -1))
        );
        // A level line is made longer, not thicker.
        let line: Frame = [[10.0, 50.0], [90.0, 50.0], [90.0, 50.0], [10.0, 50.0]];
        let ends = grips(&line, false, 1.0, (600.0, 800.0));
        assert!(!ends.iter().any(|(g, _)| *g == Grip::Side(0, 1)));
        let m = pulled(&line, Grip::Side(1, 1), [90.0, 50.0], [170.0, 50.0]);
        assert!((placed(&line, &m)[1][0] - 170.0).abs() < 0.01);
    }
}
