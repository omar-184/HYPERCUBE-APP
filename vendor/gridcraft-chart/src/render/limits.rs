//! Axes with limits that were set, and what they cut off the chart.

use super::frame::Bx;
use super::{Ctx, Prim, Scale};
use gridcraft_model::AxisOptions;

/// Most labels an axis is given; a step that asks for more is not followed.
const MAX_STEPS: f64 = 50.0;

/// The size of step (1, 2 or 5 × 10ⁿ) that divides `span` in at most eight.
fn nice_step(span: f64) -> f64 {
    let p = 10f64.powf((span / 8.0).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).find(|s| span / s <= 8.0 + 1e-9).unwrap_or(span)
}

/// `auto`, worked out for values from `lo` to `hi`, with what `o` sets. Limits that leave no
/// room between them are not followed.
pub(super) fn limited(auto: Scale, (lo, hi): (f64, f64), o: &AxisOptions) -> Scale {
    let set = |v: Option<f64>| v.filter(|v| v.is_finite() && v.abs() < 1e15);
    let (mut min, mut max) = (set(o.min), set(o.max));
    if matches!((min, max), (Some(a), Some(b)) if a >= b) {
        (min, max) = (None, None);
    }
    let major = set(o.major).filter(|s| *s > 0.0);
    if min.is_none() && max.is_none() && major.is_none() {
        return auto;
    }
    // An end left open that lies on the wrong side of the other gives way.
    let wide = auto.max - auto.min;
    let mut from = min.unwrap_or(auto.min);
    let mut to = max.unwrap_or(auto.max);
    if from >= to {
        if min.is_some() { to = from + wide } else { from = to - wide }
    }
    let follows = |s: &f64| (to - from) / s <= MAX_STEPS;
    let step = major.filter(follows).unwrap_or_else(|| nice_step(to - from));
    // The open ends stand on a step.
    if max.is_none() {
        let base = min.unwrap_or(0.0);
        let near = base + ((hi.max(from) - base) / step - 1e-9).ceil() * step;
        to = if near > from { near } else { from + step };
    }
    if min.is_none() {
        let low = if auto.min == 0.0 { 0.0 } else { lo.min(to) };
        let near = (low / step + 1e-9).floor() * step;
        from = if near < to { near } else { to - step };
    }
    let made = Scale { min: from, max: to, step };
    if made.min.is_finite() && made.max.is_finite() && made.min < made.max { made } else { auto }
}

/// The decimals that labels need to tell the ticks of `s` apart, as a power of ten.
pub(super) fn grain(s: &Scale) -> f64 {
    let whole = |v: f64, p: f64| ((v / p) - (v / p).round()).abs() < 1e-6;
    (0..=9).map(|k| 10f64.powi(-k)).find(|p| whole(s.min, *p) && whole(s.step, *p)).unwrap_or(s.step).min(s.step)
}

pub(super) fn is_set(o: &AxisOptions) -> bool {
    o.min.is_some() || o.max.is_some()
}

/// Cuts what was drawn since `from` to the plot.
pub(super) fn clip(ctx: &mut Ctx, from: usize, plot: Bx) {
    let drawn = ctx.out.split_off(from.min(ctx.out.len()));
    let inside = |x: f32, y: f32| x >= plot.x - 0.5 && x <= plot.right() + 0.5 && y >= plot.y - 0.5 && y <= plot.bottom() + 0.5;
    for prim in drawn {
        match prim {
            Prim::Rect { x, y, w, h, fill, stroke, radius } => {
                let (x0, x1) = (x.max(plot.x), (x + w).min(plot.right()));
                let (y0, y1) = (y.max(plot.y), (y + h).min(plot.bottom()));
                if x1 > x0 && y1 > y0 {
                    ctx.out.push(Prim::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0, fill, stroke, radius });
                }
            }
            Prim::Line { pts, color, width, dash } => {
                for pts in clip_line(&pts, plot) {
                    ctx.out.push(Prim::Line { pts, color, width, dash });
                }
            }
            Prim::Polygon { pts, fill, stroke } => {
                let pts = clip_area(&pts, plot);
                if pts.len() >= 4 {
                    ctx.out.push(Prim::Polygon { pts, fill, stroke });
                }
            }
            Prim::Circle { cx, cy, .. } if !inside(cx, cy) => {}
            // A label stands a few points off its value.
            Prim::Text { x, y, .. } if x < plot.x - 6.0 || x > plot.right() + 6.0 || y < plot.y - 6.0 || y > plot.bottom() + 6.0 => {}
            other => ctx.out.push(other),
        }
    }
}

/// The parts of a line inside `b`.
fn clip_line(pts: &[[f32; 2]], b: Bx) -> Vec<Vec<[f32; 2]>> {
    let mut out: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut joined = false;
    for (p, q) in pts.iter().zip(pts.iter().skip(1)) {
        let Some((t0, t1)) = within(*p, *q, b) else {
            joined = false;
            continue;
        };
        let at = |t: f32| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
        match out.last_mut().filter(|_| joined && t0 == 0.0) {
            Some(run) => run.push(at(t1)),
            None => out.push(vec![at(t0), at(t1)]),
        }
        joined = t1 == 1.0;
    }
    out
}

/// The part of the way from `p` to `q` that lies in `b`.
fn within(p: [f32; 2], q: [f32; 2], b: Bx) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, d, lo, hi) in [(p[0], q[0] - p[0], b.x - 0.01, b.right() + 0.01), (p[1], q[1] - p[1], b.y - 0.01, b.bottom() + 0.01)] {
        if d == 0.0 {
            if p < lo || p > hi {
                return None;
            }
            continue;
        }
        let (a, z) = ((lo - p) / d, (hi - p) / d);
        t0 = t0.max(a.min(z));
        t1 = t1.min(a.max(z));
    }
    (t0 <= t1).then_some((t0, t1))
}

/// An area cut above and below. Its points are its top from left to right and its base back
/// again, one below the other, and stay so: a column is added where an edge crosses a limit.
fn clip_area(pts: &[[f32; 2]], b: Bx) -> Vec<[f32; 2]> {
    let n = pts.len() / 2;
    let columns: Vec<(f32, f32, f32)> =
        (0..n).filter_map(|i| Some((pts.get(i)?[0], pts.get(i)?[1], pts.get((2 * n).checked_sub(1 + i)?)?[1]))).collect();
    let mut cut: Vec<(f32, f32, f32)> = Vec::with_capacity(columns.len());
    for (i, c) in columns.iter().enumerate() {
        if let Some(p) = i.checked_sub(1).and_then(|i| columns.get(i)) {
            let mut at: Vec<f32> = [(p.1, c.1), (p.2, c.2)]
                .into_iter()
                .flat_map(|(from, to)| [b.y, b.bottom()].map(|limit| (limit - from) / (to - from)))
                .filter(|t| t.is_finite() && *t > 0.0 && *t < 1.0)
                .collect();
            at.sort_by(f32::total_cmp);
            cut.extend(at.into_iter().map(|t| (p.0 + (c.0 - p.0) * t, p.1 + (c.1 - p.1) * t, p.2 + (c.2 - p.2) * t)));
        }
        cut.push(*c);
    }
    let hold = |y: f32| y.clamp(b.y, b.bottom());
    let top = cut.iter().map(|c| [c.0, hold(c.1)]);
    let base = cut.iter().rev().map(|c| [c.0, hold(c.2)]);
    top.chain(base).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(min: Option<f64>, max: Option<f64>, major: Option<f64>) -> AxisOptions {
        AxisOptions { min, max, major, format: None }
    }

    #[test]
    fn limits_are_kept_and_open_ends_stand_on_a_step() {
        let auto = Scale { min: 0.0, max: 35.0, step: 5.0 };
        let made = |o| {
            let s = limited(auto, (10.0, 30.0), &o);
            (s.min, s.max, s.step)
        };
        assert_eq!(made(set(None, None, None)), (0.0, 35.0, 5.0));
        assert_eq!(made(set(Some(8.0), Some(22.0), Some(7.0))), (8.0, 22.0, 7.0));
        assert_eq!(made(set(None, Some(100.0), None)), (0.0, 100.0, 20.0));
        assert_eq!(made(set(None, None, Some(12.0))), (0.0, 36.0, 12.0));
        // From 5 in steps of 10 the next label over 30 is 35.
        assert_eq!(made(set(Some(5.0), None, Some(10.0))), (5.0, 35.0, 10.0));
        // Limits the wrong way round, and a step far too small, are not followed.
        assert_eq!(made(set(Some(9.0), Some(3.0), None)), (0.0, 35.0, 5.0));
        assert_eq!(made(set(None, None, Some(1e-9))), (0.0, 30.0, 5.0));
        // A limit beyond every value still leaves room.
        let s = limited(auto, (10.0, 30.0), &set(Some(500.0), None, None));
        assert!(s.min == 500.0 && s.max > 500.0);
        let s = limited(auto, (10.0, 30.0), &set(None, Some(-5.0), None));
        assert!(s.max == -5.0 && s.min < -5.0);
    }

    #[test]
    fn ticks_stop_at_the_limit() {
        let s = Scale { min: 0.0, max: 25.0, step: 10.0 };
        assert_eq!(s.ticks(), [0.0, 10.0, 20.0]);
        assert_eq!(grain(&Scale { min: 0.0, max: 1.0, step: 0.25 }), 0.01);
        assert_eq!(grain(&Scale { min: 2.5, max: 9.0, step: 1.0 }), 0.1);
    }

    #[test]
    fn a_line_and_an_area_are_cut_where_they_cross() {
        let b = Bx { x: 0.0, y: 0.0, w: 10.0, h: 10.0 };
        let parts = clip_line(&[[0.0, 5.0], [4.0, -5.0], [8.0, 5.0], [10.0, 5.0]], b);
        assert_eq!(parts.len(), 2);
        assert!((parts[0][1][0] - 2.0).abs() < 0.02 && parts[1].len() == 3);
        let area = clip_area(&[[0.0, 5.0], [4.0, -5.0], [4.0, 10.0], [0.0, 10.0]], b);
        assert_eq!(area, [[0.0, 5.0], [2.0, 0.0], [4.0, 0.0], [4.0, 10.0], [2.0, 10.0], [0.0, 10.0]]);
    }
}
