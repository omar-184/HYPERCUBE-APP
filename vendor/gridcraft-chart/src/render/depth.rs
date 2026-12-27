//! Charts of solids: columns, bars and pies with a depth. They are seen from the front and a
//! little from the side and above, with right angles kept, as Excel starts with.

use gridcraft_model::Depth;

use super::cartesian::{Fam, axis_scales, column_slots, family, series_spans};
use super::frame::{Bx, Labels, ValAxis, frame, on};
use super::legend::point_color;
use super::{
    AXIS, Chart, ChartData, ChartKind, Ctx, Fmt, GRID, HAlign, LABEL_SIZE, MAX_LABELS, MAX_WEDGES, Prim, Rgba, TAU, TEXT, VAlign, WHITE,
};

/// Columns narrower than this are drawn flat: their sides would hide them.
const MIN_BAR: f32 = 2.0;

/// Whether a chart of this kind can be drawn as solids: a pie, or columns or bars alone.
pub fn can_have_depth(chart: &Chart) -> bool {
    use ChartKind::*;
    let bars = |k: ChartKind| matches!(k, ColumnClustered | ColumnStacked | ColumnStacked100 | BarClustered | BarStacked | BarStacked100);
    chart.kind == Pie || bars(chart.kind) && chart.series_kinds().iter().all(|k| *k == chart.kind)
}

/// A colour in the shade, or in the light.
fn lit(c: Rgba, by: f32) -> Rgba {
    let [r, g, b, a] = c;
    let f = |v: u8| {
        let v = f32::from(v);
        (if by < 1.0 { v * by } else { v + (255.0 - v) * (by - 1.0) }) as u8
    };
    [f(r), f(g), f(b), a]
}

/// A slice of a pie: where it starts, how far it goes, its point and its value.
pub(super) struct Slice {
    pub(super) at: f32,
    pub(super) sweep: f32,
    pub(super) point: usize,
    pub(super) value: f64,
}

/// The slices of these points, from the angle `from` on. Those too thin to be seen go together, in
/// the colour of the largest.
pub(super) fn slices(all: &[(usize, f64)], from: f32) -> Vec<Slice> {
    let total: f64 = all.iter().map(|(_, v)| v).sum();
    if !(total.is_finite() && total > 0.0) {
        return Vec::new();
    }
    let tau = f64::from(TAU);
    let least = tau / MAX_WEDGES as f64;
    let mut made = Vec::new();
    let mut at = f64::from(from);
    // Those that wait: their sweep, and the largest of them.
    let mut thin: Option<(f64, usize, f64)> = None;
    for (i, (point, value)) in all.iter().enumerate() {
        let (mut sweep, mut most) = (value / total * tau, (*point, *value));
        if let Some((s, p, v)) = thin.take() {
            sweep += s;
            most = if v > most.1 { (p, v) } else { most };
        }
        if sweep < least && i + 1 < all.len() {
            thin = Some((sweep, most.0, most.1));
        } else if sweep > 0.0 {
            made.push(Slice { at: at as f32, sweep: sweep as f32, point: most.0, value: most.1 });
            at += sweep;
        }
    }
    made
}

pub(super) fn pie(ctx: &mut Ctx, chart: &Chart, data: &ChartData, told: Option<&Depth>, area: Bx) {
    let (Some(s), Some(told)) = (data.series.first(), told) else { return };
    let vals: Vec<(usize, f64)> = s.values.iter().map(|v| v.map_or(0.0, f64::abs)).enumerate().collect();
    // Seen from the edge there would be nothing to see.
    let tilt = f32::from(told.tilt.clamp(10, 90)).to_radians();
    let flat = tilt.sin();
    let high = 0.3 * tilt.cos() * f32::from(told.deep.clamp(20, 300)) / 100.0;
    let rx = (area.w * 0.46).min(area.h * 0.92 / (2.0 * flat + high));
    if rx < 2.0 {
        return;
    }
    let (ry, high) = (rx * flat, rx * high);
    let (cx, cy) = (area.cx(), area.cy() - high / 2.0);
    let on_edge = |a: f32, down: f32| [cx + rx * a.sin(), cy - ry * a.cos() + down];
    let arc = |a0: f32, a1: f32, down: f32| -> Vec<[f32; 2]> {
        let n = ((a1 - a0) / 0.05).ceil().max(1.0) as usize;
        (0..=n).map(|i| on_edge(a0 + (a1 - a0) * i as f32 / n as f32, down)).collect()
    };
    let all = slices(&vals, f32::from(told.turn % 360).to_radians());
    // The rim that looks at us: the lower half of the ellipse, met once or twice around.
    for s in &all {
        for round in 0..2 {
            let start = TAU * (round as f32 + 0.25);
            let (a0, a1) = (s.at.max(start), (s.at + s.sweep).min(start + TAU / 2.0));
            if a1 > a0 && high >= 0.5 {
                let mut pts = arc(a0, a1, 0.0);
                pts.extend(arc(a0, a1, high).into_iter().rev());
                ctx.out.push(Prim::Polygon { pts, fill: lit(point_color(data, s.point), 0.7), stroke: None });
            }
        }
    }
    let f = Fmt::new(&s.number_format);
    let mut texts = Vec::new();
    for s in &all {
        let fill = point_color(data, s.point);
        let whole = s.sweep > TAU - 1e-3;
        let mut pts = arc(s.at, s.at + s.sweep, 0.0);
        if !whole {
            pts.push([cx, cy]);
        }
        let stroke = (!whole && s.sweep * rx > 3.0).then_some((WHITE, 1.0));
        ctx.out.push(Prim::Polygon { pts, fill, stroke });
        let (mid, t) = (s.at + s.sweep / 2.0, f.format(s.value, None));
        let room = s.sweep * ry * 0.65;
        if chart.data_labels && vals.len() <= MAX_LABELS && room >= LABEL_SIZE && ctx.tw(&t, LABEL_SIZE) <= rx * 0.9 {
            texts.push((cx + 0.65 * rx * mid.sin(), cy - 0.65 * ry * mid.cos(), t, on(fill)));
        }
    }
    for (x, y, t, c) in texts {
        ctx.text(x, y, &t, LABEL_SIZE, c, (HAlign::Center, VAlign::Middle));
    }
}

/// A box of a column or bar: its front, and what is seen of its side and its top.
struct Solid {
    front: Bx,
    fill: Rgba,
    label: Option<String>,
    stacked: bool,
    negative: bool,
}

/// Columns, or bars where `horizontal`, as boxes. False when there are too many for that.
pub(super) fn columns(ctx: &mut Ctx, chart: &Chart, data: &ChartData, told: &Depth, area: Bx, horizontal: bool) -> bool {
    let ncat = data.categories.len().max(data.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    if ncat == 0 {
        return true;
    }
    let fams: Vec<Fam> = data.series.iter().map(|_| family(chart.kind)).collect();
    let sec = vec![false; fams.len()];
    let (slot_of, nslots) = column_slots(&fams, &sec);
    let along = if horizontal { area.h } else { area.w };
    let about = along / ncat as f32 / (nslots + 1.5);
    if about < MIN_BAR {
        return false;
    }
    // The floor is deeper than the columns, which stand in its middle.
    let deep = f32::from(told.deep.clamp(20, 2000)) / 100.0;
    let floor = (about * 1.6 * deep).clamp(6.0, (area.w.min(area.h) * 0.5).max(6.0));
    let (tilt, turn) = (f32::from(told.tilt.min(90)).to_radians(), f32::from(told.turn % 360).to_radians());
    let (dx, dy) = (floor * turn.sin(), floor * tilt.sin());
    let area = Bx { x: area.x + (-dx).max(0.0), y: area.y + dy, w: area.w - dx.abs(), h: area.h - dy };
    if !area.ok() {
        return false;
    }

    let spans = series_spans(data, &fams, &sec, ncat);
    let axes = axis_scales(data, &fams, &sec, &spans);
    let Some((scale, fmt)) = axes.first() else { return true };
    let outer: Vec<&[String]> = data.category_levels.iter().map(|l| l.get(..ncat).unwrap_or(l)).collect();
    let (area, table) = super::table::reserve(ctx, chart, data, area, ncat);
    let across = super::table::category_axis(&table, Labels::cats(data, ncat), &outer);
    let plot = frame(ctx, area, across, &ValAxis { scale: *scale, fmt }, None, horizontal, false);
    if !plot.ok() {
        return true;
    }
    let at = |v: f64| {
        let part = scale.frac(v.clamp(scale.min, scale.max));
        if horizontal { plot.x + part * plot.w } else { plot.bottom() - part * plot.h }
    };
    walls(ctx, &plot, (dx, dy), horizontal, scale.ticks().iter().filter(|_| chart.gridlines).map(|v| at(*v)), at(0.0));

    let cw = if horizontal { plot.h } else { plot.w } / ncat as f32;
    let bw = cw / (nslots + 1.5);
    let labels = chart.data_labels && ncat <= MAX_LABELS;
    // From the far end of what covers what: a box hides a part of those drawn before it.
    let mut cats: Vec<usize> = (0..ncat).collect();
    let back = dx < 0.0 && !horizontal;
    if back {
        cats.reverse();
    }
    let mut drawn: Vec<Solid> = Vec::new();
    for j in cats {
        let mut all: Vec<Solid> = Vec::new();
        for (i, s) in data.series.iter().enumerate() {
            let Some((b, t)) = spans.get(i).and_then(|r| r.get(j)).copied().flatten() else { continue };
            let k = slot_of.get(i).copied().unwrap_or(0) as f32;
            let (p, q) = (at(b), at(t));
            let (lo, len) = (p.min(q), (p - q).abs());
            let front = if horizontal {
                let c = plot.bottom() - (j as f32 + 0.5) * cw;
                Bx { x: lo, y: c + nslots * bw / 2.0 - (k + 1.0) * bw, w: len, h: bw }
            } else {
                Bx { x: plot.x + (j as f32 + 0.5) * cw - nslots * bw / 2.0 + k * bw, y: lo, w: bw, h: len }
            };
            let value = s.values.get(j).copied().flatten().unwrap_or(0.0);
            let label = labels.then(|| Fmt::new(&s.number_format).format(value, None));
            all.push(Solid { front, fill: s.color, label, stacked: fams.get(i) != Some(&Fam::Col), negative: value < 0.0 });
        }
        // Those further up and to the side it leans to come last.
        all.sort_by(|a, b| {
            let side = if dx < 0.0 { b.front.x.total_cmp(&a.front.x) } else { a.front.x.total_cmp(&b.front.x) };
            let up = b.front.y.total_cmp(&a.front.y);
            if horizontal { up.then(side) } else { side.then(up) }
        });
        for one in &all {
            solid(ctx, one, (dx, dy), horizontal);
        }
        drawn.extend(all.into_iter().filter(|one| one.label.is_some()));
    }
    // No box hides a label.
    for one in &drawn {
        write(ctx, one, (dx, dy), horizontal);
    }
    super::table::draw(ctx, chart, data, plot, table.as_ref());
    true
}

/// The wall behind the columns, the one beside them and the floor, with the lines of the axis at
/// `lines`.
fn walls(ctx: &mut Ctx, plot: &Bx, (dx, dy): (f32, f32), horizontal: bool, lines: impl Iterator<Item = f32>, zero: f32) {
    let (l, r, t, b) = (plot.x, plot.right(), plot.y, plot.bottom());
    for at in lines {
        let pts = if horizontal { vec![[at, b], [at + dx, b - dy], [at + dx, t - dy]] } else { vec![[l, at], [l + dx, at - dy], [r + dx, at - dy]] };
        ctx.line(pts, GRID, 0.75);
    }
    let pts = if horizontal { vec![[zero, t], [zero, b], [zero + dx, b - dy], [zero + dx, t - dy]] } else { vec![[l, zero], [r, zero], [r + dx, zero - dy], [l + dx, zero - dy]] };
    ctx.out.push(Prim::Polygon { pts, fill: lit(GRID, 1.5), stroke: Some((AXIS, 0.75)) });
}

/// Where the front of a box stands, moved in from the edge of the floor, and how deep it is.
fn placed(one: &Solid, (dx, dy): (f32, f32)) -> (Bx, f32, f32) {
    let f = one.front;
    (Bx { x: f.x + dx * 0.19, y: f.y - dy * 0.19, w: f.w, h: f.h }, dx * 0.62, dy * 0.62)
}

fn solid(ctx: &mut Ctx, one: &Solid, by: (f32, f32), horizontal: bool) {
    let (f, dx, dy) = placed(one, by);
    // Nothing of a value of 0 but its flat side.
    if (if horizontal { f.w } else { f.h }) <= 0.0 && one.stacked {
        return;
    }
    let (l, r, t, b) = (f.x, f.right(), f.y, f.bottom());
    let mut side = |pts: Vec<[f32; 2]>, by: f32| {
        ctx.out.push(Prim::Polygon { pts, fill: lit(one.fill, by), stroke: None });
    };
    if dy > 0.1 {
        side(vec![[l, t], [r, t], [r + dx, t - dy], [l + dx, t - dy]], 1.25);
    }
    if dx.abs() > 0.1 {
        let x = if dx > 0.0 { r } else { l };
        side(vec![[x, t], [x, b], [x + dx, b - dy], [x + dx, t - dy]], 0.7);
    }
    ctx.rect(l, t, f.w, f.h, one.fill, None);
}

fn write(ctx: &mut Ctx, one: &Solid, by: (f32, f32), horizontal: bool) {
    let Some(text) = &one.label else { return };
    let (f, dx, dy) = placed(one, by);
    let (x, y) = (f.cx(), f.cy());
    let (x, y, color, place) = match (one.stacked, horizontal, one.negative) {
        (true, ..) => (x, y, on(one.fill), (HAlign::Center, VAlign::Middle)),
        (_, true, false) => (f.right() + dx.max(0.0) + 3.0, y - dy / 2.0, TEXT, (HAlign::Left, VAlign::Middle)),
        (_, true, true) => (f.x - 3.0, y, TEXT, (HAlign::Right, VAlign::Middle)),
        (_, false, false) => (x + dx / 2.0, f.y - dy - 2.0, TEXT, (HAlign::Center, VAlign::Bottom)),
        (_, false, true) => (x, f.bottom() + 2.0, TEXT, (HAlign::Center, VAlign::Top)),
    };
    ctx.text(x, y, text, LABEL_SIZE, color, place);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_slices_go_together_and_all_go_around() {
        let mut all: Vec<(usize, f64)> = (0..50_000).map(|j| (j, 1.0)).collect();
        all.push((50_000, 50_000.0));
        let made = slices(&all, 1.0);
        assert!(made.len() <= MAX_WEDGES, "{}", made.len());
        let around: f32 = made.iter().map(|s| s.sweep).sum();
        assert!((around - TAU).abs() < 1e-2, "{around}");
        assert!(slices(&[(0, 0.0)], 0.0).is_empty());
    }

    #[test]
    fn shade_and_light() {
        assert_eq!(lit([100, 200, 0, 255], 0.5), [50, 100, 0, 255]);
        assert_eq!(lit([155, 255, 55, 255], 1.5), [205, 255, 155, 255]);
    }
}
