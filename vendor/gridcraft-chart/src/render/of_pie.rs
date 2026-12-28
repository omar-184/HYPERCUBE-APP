//! A pie of pie and a bar of pie: the small slices of a pie are one slice of it, and are drawn
//! apart in a second plot beside it.

use gridcraft_model::{OfPie, PieSplit};

use super::depth::{Slice, slices};
use super::frame::{Bx, on};
use super::kinds::{Ring, wedge};
use super::legend::point_color;
use super::{AXIS, Chart, ChartData, Ctx, Fmt, HAlign, LABEL_SIZE, MAX_LABELS, Rgba, Swatch, TAU, VAlign, WHITE};

/// The points that go to the second plot, in their order.
fn second(vals: &[f64], split: &PieSplit) -> Vec<bool> {
    let n = vals.len();
    let last = |k: usize| (0..n).map(|j| j + k >= n).collect();
    match split {
        PieSplit::Automatic => last(n.div_ceil(3)),
        PieSplit::Last(k) => last((*k as usize).min(n)),
        PieSplit::Below(v) => vals.iter().map(|x| x < v).collect(),
        PieSplit::BelowPercent(p) => {
            let total: f64 = vals.iter().sum();
            vals.iter().map(|x| x * 100.0 < p * total).collect()
        }
    }
}

fn values(data: &ChartData) -> Vec<f64> {
    let first = data.series.first();
    first.map(|s| s.values.iter().map(|v| v.map_or(0.0, f64::abs)).collect()).unwrap_or_default()
}

/// The legend's word for the slices of the second plot together, where there are any.
pub(super) fn legend(data: &ChartData) -> Option<(String, Rgba, Swatch)> {
    let vals = values(data);
    let told = data.options.of_pie.as_ref()?;
    second(&vals, &told.split).contains(&true).then(|| {
        // In the language of the names beside it.
        let arabic = |c: char| matches!(c, '\u{0620}'..='\u{064A}');
        let word = if data.categories.iter().any(|c| c.contains(arabic)) { "أخرى" } else { "Other" };
        (word.to_string(), point_color(data, vals.len()), Swatch::Box)
    })
}

pub(super) fn of_pie(ctx: &mut Ctx, chart: &Chart, data: &ChartData, told: &OfPie, area: Bx) {
    let Some(s) = data.series.first() else { return };
    let vals = values(data);
    let apart = second(&vals, &told.split);
    let part = |is: bool| -> Vec<(usize, f64)> { vals.iter().copied().enumerate().filter(|(j, _)| apart.get(*j) == Some(&is)).collect() };
    let (mut main, small) = (part(false), part(true));
    let other: f64 = small.iter().map(|(_, v)| v).sum();
    let total: f64 = vals.iter().sum();
    if !(total.is_finite() && total > 0.0) {
        return;
    }
    // Its colour is the one after those of the points.
    main.push((vals.len(), other));
    let size = f32::from(told.size.clamp(5, 200)) / 100.0;
    let gap = 0.5 * f32::from(told.gap.min(500)) / 100.0;
    let wide = if told.bar { size } else { 2.0 * size };
    let r = (area.h * 0.46 / size.max(1.0)).min(area.w * 0.96 / (2.0 + gap + wide));
    if r < 2.0 {
        return;
    }
    let (cy, r2) = (area.cy(), r * size);
    let left = area.cx() - r * (2.0 + gap + wide) / 2.0;
    let (cx, x2) = (left + r, left + r * (2.0 + gap));
    let f = Fmt::new(&s.number_format);
    let labels = chart.data_labels && vals.len() <= MAX_LABELS;
    let mut texts: Vec<(f32, f32, String, Rgba)> = Vec::new();
    // The slice that stands for the others looks at them: its middle is at the side.
    let share = (other / total) as f32 * TAU;
    let from = TAU / 4.0 + share / 2.0;

    // Lines from that slice to what it is made of.
    if other > 0.0 {
        let half = (share / 2.0).min(TAU / 4.0);
        let (x, y) = (cx + r * half.cos(), r * half.sin());
        let to = if told.bar { x2 } else { x2 + r2 };
        ctx.line(vec![[x, cy - y], [to, cy - r2]], AXIS, 0.75);
        ctx.line(vec![[x, cy + y], [to, cy + r2]], AXIS, 0.75);
    }
    let pie = |ctx: &mut Ctx, all: &[(usize, f64)], cx: f32, r: f32, from: f32, texts: &mut Vec<_>| {
        let ring = Ring { cx, cy, outer: r, inner: 0.0, stroke: Some((WHITE, 1.5)) };
        for Slice { at, sweep, point, value } in slices(all, from) {
            let fill = point_color(data, point);
            wedge(ctx, &ring, at, sweep, fill);
            let (mid, away) = (at + sweep / 2.0, r * 0.65);
            let t = f.format(value, None);
            if labels && ctx.tw(&t, LABEL_SIZE) <= (sweep * away).max(r) && sweep * away >= LABEL_SIZE {
                texts.push((cx + away * mid.sin(), cy - away * mid.cos(), t, on(fill)));
            }
        }
    };
    pie(ctx, &main, cx, r, from, &mut texts);
    if other > 0.0 && !told.bar {
        pie(ctx, &small, x2 + r2, r2, 0.0, &mut texts);
    } else if other > 0.0 {
        for Slice { at, sweep, point, value } in slices(&small, 0.0) {
            let fill = point_color(data, point);
            let (y, h) = (cy - r2 + at / TAU * 2.0 * r2, sweep / TAU * 2.0 * r2);
            ctx.rect(x2, y, r2, h, fill, (h > 3.0).then_some((WHITE, 1.5)));
            let t = f.format(value, None);
            if labels && h >= LABEL_SIZE && ctx.tw(&t, LABEL_SIZE) <= r2 {
                texts.push((x2 + r2 / 2.0, y + h / 2.0, t, on(fill)));
            }
        }
    }
    for (x, y, t, c) in texts {
        ctx.text(x, y, &t, LABEL_SIZE, c, (HAlign::Center, VAlign::Middle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_slices_go_apart() {
        let of = |split| -> Vec<usize> {
            let all = second(&[50.0, 5.0, 30.0, 10.0, 5.0], &split);
            (0..5).filter(|j| all.get(*j) == Some(&true)).collect()
        };
        assert_eq!(of(PieSplit::Automatic), [3, 4]);
        assert_eq!(of(PieSplit::Last(1)), [4]);
        assert_eq!(of(PieSplit::Last(9)), [0, 1, 2, 3, 4]);
        assert_eq!(of(PieSplit::Below(10.0)), [1, 4]);
        assert_eq!(of(PieSplit::BelowPercent(30.0)), [1, 3, 4]);
    }
}
