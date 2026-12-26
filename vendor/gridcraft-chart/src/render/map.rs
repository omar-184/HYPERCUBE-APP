//! A chart as a map: each country or state of the data in the colour of its value.

use std::collections::HashMap;

use gridcraft_model::{LegendPos, MapArea, MapOptions};

use super::frame::{Bx, on};
use super::legend::{Swatch, point_color};
use super::{Chart, ChartData, Ctx, Fmt, HAlign, LABEL_SIZE, Prim, Rgba, TEXT, VAlign, WHITE};
use crate::world;

/// Places without a value, and the lines around them.
const LAND: Rgba = [0xE7, 0xE7, 0xE7, 0xFF];

type P = [f32; 2];

/// The names in the first column of the data that are not on the map, each once.
pub fn map_misses(data: &ChartData) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, at) in data.categories.iter().zip(found(data)) {
        let name = name.trim();
        if at.is_none() && !name.is_empty() && !out.iter().any(|n| n == name) {
            out.push(name.into());
        }
    }
    out
}

fn found(data: &ChartData) -> Vec<Option<usize>> {
    let names: Vec<&str> = data.categories.iter().map(String::as_str).collect();
    // The column before the names: the country of each, written where it begins.
    let mut within = Vec::new();
    if let Some(outer) = data.category_levels.first() {
        let mut last = "";
        for name in outer {
            if !name.is_empty() {
                last = name;
            }
            within.push(last);
        }
    }
    world::find(&names, &within)
}

/// The words of a map that colours by words, each once and in order.
fn words(data: &ChartData) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for w in data.words.iter().map(|w| w.trim()) {
        if !w.is_empty() && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

pub(super) fn legend(data: &ChartData) -> Vec<(String, Rgba, Swatch)> {
    words(data).iter().enumerate().map(|(i, w)| (w.to_string(), point_color(data, i), Swatch::Box)).collect()
}

fn mix(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let one = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round().clamp(0.0, 255.0) as u8;
    [one(a[0], b[0]), one(a[1], b[1]), one(a[2], b[2])]
}

/// The colours from the smallest value to the largest.
struct Shades {
    low: [u8; 3],
    middle: Option<[u8; 3]>,
    high: [u8; 3],
}

impl Shades {
    fn at(&self, t: f64) -> Rgba {
        let [r, g, b] = match self.middle {
            Some(m) if t < 0.5 => mix(self.low, m, t * 2.0),
            Some(m) => mix(m, self.high, t * 2.0 - 1.0),
            None => mix(self.low, self.high, t),
        };
        [r, g, b, 0xFF]
    }
}

/// From degrees to a flat map, before it is fitted into its box.
#[derive(Clone, Copy)]
enum Flat {
    /// Robinson's projection, for the whole world.
    Round,
    /// Degrees as they are, narrowed as they are at this many degrees north.
    Even(f32),
}

/// Robinson's table: the length of each fifth parallel, and its distance from the equator.
#[rustfmt::skip]
const ROBINSON: [(f32, f32); 19] = [
    (1.0, 0.0), (0.9986, 0.062), (0.9954, 0.124), (0.99, 0.186), (0.9822, 0.248), (0.973, 0.31), (0.96, 0.372),
    (0.9427, 0.434), (0.9216, 0.4958), (0.8962, 0.5571), (0.8679, 0.6176), (0.835, 0.6769), (0.7986, 0.7346),
    (0.7597, 0.7903), (0.7186, 0.8435), (0.6732, 0.8936), (0.6213, 0.9394), (0.5722, 0.9761), (0.5322, 1.0),
];

impl Flat {
    fn put(self, [x, y]: P) -> P {
        match self {
            Flat::Even(north) => [x * north.to_radians().cos(), -y],
            Flat::Round => {
                let at = (y.abs() / 5.0).clamp(0.0, 18.0);
                let i = (at as usize).min(17);
                let t = at - i as f32;
                let of = |i: usize| ROBINSON.get(i).copied().unwrap_or((1.0, 0.0));
                let ((l0, d0), (l1, d1)) = (of(i), of(i + 1));
                let (long, far) = (l0 + (l1 - l0) * t, d0 + (d1 - d0) * t);
                // In degrees again: 0.8487 and 1.3523 radii.
                [0.8487 * x * long, -(1.3523 * far).to_degrees() * y.signum()]
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: P,
    hi: P,
}

impl Bounds {
    const NONE: Self = Bounds { lo: [f32::MAX; 2], hi: [f32::MIN; 2] };
    fn of<'a>(pts: impl IntoIterator<Item = &'a P>) -> Self {
        pts.into_iter().fold(Self::NONE, |b, p| b.with(Bounds { lo: *p, hi: *p }))
    }
    fn with(self, o: Self) -> Self {
        Bounds { lo: [self.lo[0].min(o.lo[0]), self.lo[1].min(o.lo[1])], hi: [self.hi[0].max(o.hi[0]), self.hi[1].max(o.hi[1])] }
    }
    fn size(&self) -> P {
        [self.hi[0] - self.lo[0], self.hi[1] - self.lo[1]]
    }
    fn middle(&self) -> P {
        [(self.lo[0] + self.hi[0]) / 2.0, (self.lo[1] + self.hi[1]) / 2.0]
    }
    fn meets(&self, o: &Self) -> bool {
        (0..2).all(|i| self.lo.get(i) <= o.hi.get(i) && self.hi.get(i) >= o.lo.get(i))
    }
}

/// Twice the area of a ring, and its centre of mass.
fn mass(ring: &[P]) -> (f32, P) {
    let next = ring.iter().skip(1).chain(ring.first());
    let (mut a, mut x, mut y) = (0.0f64, 0.0f64, 0.0f64);
    for (p, q) in ring.iter().zip(next) {
        let [px, py, qx, qy] = [p[0], p[1], q[0], q[1]].map(f64::from);
        let c = px * qy - qx * py;
        a += c;
        x += (px + qx) * c;
        y += (py + qy) * c;
    }
    if a.abs() < 1e-9 {
        return (0.0, Bounds::of(ring).middle());
    }
    (a.abs() as f32, [(x / (3.0 * a)) as f32, (y / (3.0 * a)) as f32])
}

/// Where a place is, its far and small parts aside: France without its islands overseas.
fn main_part(place: &world::Place) -> Bounds {
    let parts: Vec<(f32, Bounds)> = (place.rings.iter())
        .map(|r| {
            let b = Bounds::of(r);
            (mass(r).0 * b.middle()[1].to_radians().cos(), b)
        })
        .collect();
    let Some((most, home)) = parts.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0)) else { return Bounds::NONE };
    let near = |b: &Bounds| {
        let ([x, y], [hx, hy]) = (b.middle(), home.middle());
        (x - hx).hypot(y - hy) < 65.0
    };
    parts.iter().filter(|(size, b)| *size > most * 0.08 && near(b)).fold(home, |all, (_, b)| all.with(*b))
}

/// The part of a ring inside the box (Sutherland and Hodgman).
fn cut(ring: Vec<P>, b: &Bounds) -> Vec<P> {
    let mut pts = ring;
    for (axis, edge, keep_more) in [(0usize, b.lo[0], true), (0, b.hi[0], false), (1, b.lo[1], true), (1, b.hi[1], false)] {
        let of = |p: &P| p.get(axis).copied().unwrap_or(0.0);
        let inside = |p: &P| if keep_more { of(p) >= edge } else { of(p) <= edge };
        let Some(mut last) = pts.last().copied() else { return pts };
        let mut out = Vec::with_capacity(pts.len() + 4);
        for p in pts {
            if inside(&p) != inside(&last) {
                let t = (edge - of(&last)) / (of(&p) - of(&last));
                out.push([last[0] + (p[0] - last[0]) * t, last[1] + (p[1] - last[1]) * t]);
            }
            if inside(&p) {
                out.push(p);
            }
            last = p;
        }
        pts = out;
    }
    pts
}

/// The lines around a ring as far as they are in the box and not where the map ends.
fn edges(ring: &[P], ends: &[bool], b: &Bounds) -> Vec<Vec<P>> {
    let inside = |p: &P| p[0] >= b.lo[0] && p[0] <= b.hi[0] && p[1] >= b.lo[1] && p[1] <= b.hi[1];
    let mut out = Vec::new();
    let mut line: Vec<P> = Vec::new();
    let next = ring.iter().zip(ends).skip(1).chain(ring.iter().zip(ends).take(1));
    for ((p, pe), (q, qe)) in ring.iter().zip(ends).zip(next) {
        if inside(p) && inside(q) && !(*pe && *qe) {
            if line.is_empty() {
                line.push(*p);
            }
            line.push(*q);
        } else if !line.is_empty() {
            out.push(std::mem::take(&mut line));
        }
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// Draws the scale from the smallest value to the largest, and returns what is left of the area.
fn scale(ctx: &mut Ctx, pos: LegendPos, shades: &Shades, ends: [&str; 2], area: Bx) -> Bx {
    const STEPS: usize = 48;
    let [low, high] = ends;
    let thick = LABEL_SIZE;
    match pos {
        LegendPos::None => area,
        LegendPos::Top | LegendPos::Bottom => {
            let used = thick + 8.0;
            let long = (area.w * 0.4).min(180.0);
            let y = if pos == LegendPos::Top { area.y } else { area.bottom() - thick };
            let x = area.cx() - long / 2.0;
            let one = long / STEPS as f32;
            for i in 0..STEPS {
                // A little wider than its step, so that no line shows between two.
                let wide = if i + 1 < STEPS { one + 0.6 } else { one };
                ctx.rect(x + i as f32 * one, y, wide, thick, shades.at(i as f64 / (STEPS - 1) as f64), None);
            }
            let room = (x - area.x - 4.0).max(0.0);
            let (low, high) = (ctx.fit(low, LABEL_SIZE, room), ctx.fit(high, LABEL_SIZE, room));
            ctx.text(x - 4.0, y + thick / 2.0, &low, LABEL_SIZE, TEXT, (HAlign::Right, VAlign::Middle));
            ctx.text(x + long + 4.0, y + thick / 2.0, &high, LABEL_SIZE, TEXT, (HAlign::Left, VAlign::Middle));
            Bx { y: if pos == LegendPos::Top { area.y + used } else { area.y }, h: area.h - used, ..area }
        }
        LegendPos::Left | LegendPos::Right => {
            let wide = ctx.tw(low, LABEL_SIZE).max(ctx.tw(high, LABEL_SIZE)).max(thick).min(area.w * 0.3);
            let used = wide + 8.0;
            let long = (area.h * 0.5).min(160.0);
            let left = if pos == LegendPos::Left { area.x } else { area.right() - wide };
            let (x, y) = (left + (wide - thick) / 2.0, area.cy() - long / 2.0);
            let one = long / STEPS as f32;
            for i in 0..STEPS {
                let tall = if i + 1 < STEPS { one + 0.6 } else { one };
                ctx.rect(x, y + i as f32 * one, thick, tall, shades.at(1.0 - i as f64 / (STEPS - 1) as f64), None);
            }
            let (low, high) = (ctx.fit(low, LABEL_SIZE, wide), ctx.fit(high, LABEL_SIZE, wide));
            let cx = left + wide / 2.0;
            ctx.text(cx, y - 3.0, &high, LABEL_SIZE, TEXT, (HAlign::Center, VAlign::Bottom));
            ctx.text(cx, y + long + 3.0, &low, LABEL_SIZE, TEXT, (HAlign::Center, VAlign::Top));
            Bx { x: if pos == LegendPos::Left { area.x + used } else { area.x }, w: area.w - used, ..area }
        }
    }
}

/// What the data says of a place.
struct Told {
    fill: Rgba,
    /// The name and the value, as the chart is to write them.
    label: Vec<String>,
}

pub(super) fn map(ctx: &mut Ctx, chart: &Chart, data: &ChartData, told: &MapOptions, area: Bx) {
    let Some(series) = data.series.first() else { return };
    let at = found(data);
    let label = |name: usize, value: Option<String>| {
        let own = data.categories.get(name).filter(|_| told.names).map(|n| n.trim().to_string());
        own.into_iter().chain(value.filter(|_| chart.data_labels)).collect::<Vec<_>>()
    };
    let mut places: HashMap<usize, Told> = HashMap::new();
    let mut area = area;
    if told.words {
        let all = words(data);
        for (j, (place, word)) in at.iter().zip(&data.words).enumerate() {
            let nth = all.iter().position(|w| *w == word.trim());
            if let (Some(place), Some(nth)) = (place, nth) {
                let label = label(j, Some(word.trim().into()));
                places.insert(*place, Told { fill: point_color(data, nth), label });
            }
        }
    } else {
        // A place named twice has the sum.
        let mut sums: HashMap<usize, (usize, f64)> = HashMap::new();
        for (j, (place, value)) in at.iter().zip(&series.values).enumerate() {
            if let (Some(place), Some(value)) = (place, value) {
                sums.entry(*place).or_insert((j, 0.0)).1 += value;
            }
        }
        let (lo, hi) = sums.values().fold((f64::MAX, f64::MIN), |(lo, hi), (_, v)| (lo.min(*v), hi.max(*v)));
        let [r, g, b, _] = series.color;
        let high = told.high.unwrap_or([r, g, b]);
        let shades = Shades { low: told.low.unwrap_or(mix(high, [255; 3], 0.8)), middle: told.middle, high };
        let f = Fmt::new(&series.number_format);
        for (place, (j, v)) in &sums {
            let t = if hi > lo { (v - lo) / (hi - lo) } else { 1.0 };
            places.insert(*place, Told { fill: shades.at(t), label: label(*j, Some(f.format(*v, None))) });
        }
        if !sums.is_empty() {
            area = scale(ctx, chart.legend, &shades, [&f.format(lo, None), &f.format(hi, None)], area);
        }
    }
    if !area.ok() {
        return;
    }
    let all = world::places();
    let on_map = |i: &usize| all.get(*i);

    // What to show of the world.
    let seen = places.keys().filter_map(on_map).map(main_part).fold(Bounds::NONE, Bounds::with);
    let far = seen.size()[0] > 200.0 || seen.size()[1] > 130.0;
    let whole = places.is_empty() || told.area == MapArea::World || (told.area == MapArea::Automatic && far);
    let antarctic = |p: &world::Place| p.country == "AQ";
    let flat = if whole { Flat::Round } else { Flat::Even(seen.middle()[1].clamp(-75.0, 75.0)) };
    let shown = if whole {
        // The far south is left out while nothing is said of it.
        let south = if places.keys().filter_map(on_map).any(antarctic) { -90.0 } else { -57.0 };
        Bounds { lo: [flat.put([-180.0, 0.0])[0], flat.put([0.0, 84.0])[1]], hi: [flat.put([180.0, 0.0])[0], flat.put([0.0, south])[1]] }
    } else {
        let b = Bounds::of(&[flat.put(seen.lo), flat.put(seen.hi)]);
        // Something of what lies around it, and never less than about 200 km.
        let ([w, h], [x, y]) = (b.size(), b.middle());
        let (w, h) = ((w * 1.12).max(2.0) / 2.0, (h * 1.12).max(2.0) / 2.0);
        Bounds { lo: [x - w, y - h], hi: [x + w, y + h] }
    };
    let [w, h] = shown.size();
    let zoom = (area.w / w).min(area.h / h);
    let [mx, my] = shown.middle();
    let put = |p: P| {
        let [x, y] = flat.put(p);
        [area.cx() + (x - mx) * zoom, area.cy() + (y - my) * zoom]
    };
    // A map of a part fills its box; the whole world ends where it ends.
    let clip = if whole {
        let half = [w * zoom / 2.0, h * zoom / 2.0];
        Bounds { lo: [area.cx() - half[0], area.cy() - half[1]], hi: [area.cx() + half[0], area.cy() + half[1]] }
    } else {
        Bounds { lo: [area.x, area.y], hi: [area.right(), area.bottom()] }
    };

    // The countries, then the states of those the data has states of.
    let of_states: Vec<&str> = places.keys().filter_map(on_map).filter(|p| p.state).map(|p| p.country.as_str()).collect();
    let line = if zoom < 4.0 { 0.4 } else { 0.7 };
    let fine = 0.3 / ctx.m.pixels_per_unit().max(1.0);
    let mut lines = Vec::new();
    let mut labels = Vec::new();
    for (i, place) in all.iter().enumerate() {
        let own = places.get(&i);
        let around = told.area != MapArea::Data && (!place.state || of_states.contains(&place.country.as_str()));
        if own.is_none() && (!around || (whole && antarctic(place))) {
            continue;
        }
        let mut largest: Option<(f32, P, f32)> = None;
        for ring in &place.rings {
            let mut pts: Vec<P> = Vec::with_capacity(ring.len());
            let mut ends = Vec::with_capacity(ring.len());
            for p in ring {
                let end = p[0].abs() >= 179.99;
                let q = put(*p);
                // Points on top of each other tell nothing.
                if !end && pts.last().is_some_and(|l| (l[0] - q[0]).abs() + (l[1] - q[1]).abs() < fine) {
                    continue;
                }
                pts.push(q);
                ends.push(end);
            }
            let b = Bounds::of(&pts);
            if !b.meets(&clip) {
                continue;
            }
            if pts.len() < 3 || b.size()[0].max(b.size()[1]) < 1.0 {
                // An island too small to see is a dot when the data has it.
                if let Some(own) = own {
                    let [cx, cy] = b.middle();
                    ctx.out.push(Prim::Circle { cx, cy, r: 1.2, fill: Some(own.fill), stroke: None });
                }
                continue;
            }
            for l in edges(&pts, &ends, &clip) {
                lines.push(l);
            }
            let pts = cut(pts, &clip);
            if pts.len() < 3 {
                continue;
            }
            let (size, centre) = mass(&pts);
            if own.is_some() && largest.is_none_or(|(s, ..)| size > s) {
                largest = Some((size, centre, Bounds::of(&pts).size()[0]));
            }
            ctx.out.push(Prim::Polygon { pts, fill: own.map_or(LAND, |o| o.fill), stroke: None });
        }
        if let (Some(own), Some((_, centre, wide))) = (own, largest)
            && !own.label.is_empty()
        {
            labels.push((wide, centre, own));
        }
    }
    for l in lines {
        ctx.line(l, WHITE, line);
    }

    // The widest places have their labels first; one with no room for it goes without.
    labels.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut taken: Vec<Bounds> = Vec::new();
    for (wide, [x, y], own) in labels {
        let row = LABEL_SIZE * 1.25;
        let long = own.label.iter().map(|t| ctx.tw(t, LABEL_SIZE)).fold(0.0, f32::max);
        let tall = own.label.len() as f32 * row;
        let b = Bounds { lo: [x - long / 2.0, y - tall / 2.0], hi: [x + long / 2.0, y + tall / 2.0] };
        let fits = long < wide * 0.95 && b.lo[0] >= clip.lo[0] && b.hi[0] <= clip.hi[0];
        if !fits || taken.iter().any(|t| t.meets(&b)) {
            continue;
        }
        taken.push(b);
        for (i, t) in own.label.iter().enumerate() {
            let y = b.lo[1] + row * (i as f32 + 0.5);
            ctx.text(x, y, t, LABEL_SIZE, on(own.fill), (HAlign::Center, VAlign::Middle));
        }
    }
}
