//! How a comment is drawn. All here is in points of the page as it is seen,
//! from its top left corner, down.

use std::f64::consts::{PI, TAU};

use super::letters;
use super::{End, Kind, Style};
use crate::editor::drawing::{Point, num, nums};

/// What is drawn, and the box around it.
#[derive(Default)]
pub(super) struct Drawing {
    pub ops: String,
    around: Option<[f64; 4]>,
}

/// Height of a line of text, in sizes of its letters.
const LEADING: f64 = 1.2;
/// Room between a text box and its text.
const ROOM: f64 = 3.0;
/// Side of the sign of a note.
pub(super) const SIGN: f64 = 20.0;

fn ink(c: [u8; 3], what: &str) -> String {
    format!("{}{what}\n", nums(&c.map(|v| f64::from(v) / 255.0)))
}

/// The colour mixed with white or black.
fn mixed(c: [u8; 3], with: u8, part: f64) -> [u8; 3] {
    c.map(|v| (f64::from(v) * (1.0 - part) + f64::from(with) * part).round() as u8)
}

impl Drawing {
    /// Makes room for something at a point.
    fn hold(&mut self, p: Point, room: f64) {
        let a = self.around.get_or_insert([p[0], p[1], p[0], p[1]]);
        a[0] = a[0].min(p[0] - room);
        a[1] = a[1].min(p[1] - room);
        a[2] = a[2].max(p[0] + room);
        a[3] = a[3].max(p[1] + room);
    }

    /// The box around all of it.
    pub fn bounds(&self) -> [f64; 4] {
        self.around.unwrap_or_default()
    }

    fn say(&mut self, what: &str) {
        self.ops.push_str(what);
        self.ops.push('\n');
    }

    fn path(&mut self, points: &[Point], closed: bool) {
        for (i, p) in points.iter().enumerate() {
            let step = if i == 0 { "m" } else { "l" };
            self.say(&format!("{}{step}", nums(p)));
        }
        if closed {
            self.say("h");
        }
    }

    /// A line through points, its corners taken off as a pen would.
    fn soft(&mut self, points: &[Point]) {
        let [first, .., last] = points else {
            // A dot.
            if let [p] = points {
                self.say(&format!("{}m {}l", nums(p), nums(&[p[0] + 0.01, p[1]])));
            }
            return;
        };
        self.say(&format!("{}m", nums(first)));
        let mid = |a: &Point, b: &Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let mut from = *first;
        for pair in points[1..].windows(2) {
            let (by, to) = (pair[0], mid(&pair[0], &pair[1]));
            let near = |end: Point| {
                [
                    end[0] + (by[0] - end[0]) * 2.0 / 3.0,
                    end[1] + (by[1] - end[1]) * 2.0 / 3.0,
                ]
            };
            let (a, b) = (near(from), near(to));
            self.say(&format!("{}{}{}c", nums(&a), nums(&b), nums(&to)));
            from = to;
        }
        self.say(&format!("{}l", nums(last)));
    }

    fn ellipse(&mut self, [l, t, r, b]: [f64; 4]) {
        let (cx, cy, rx, ry) = ((l + r) / 2.0, (t + b) / 2.0, (r - l) / 2.0, (b - t) / 2.0);
        let k = 0.552_284_749_8;
        let at = |x: f64, y: f64| [cx + x * rx, cy + y * ry];
        self.say(&format!("{}m", nums(&at(1.0, 0.0))));
        for [a, b, c] in [
            [at(1.0, k), at(k, 1.0), at(0.0, 1.0)],
            [at(-k, 1.0), at(-1.0, k), at(-1.0, 0.0)],
            [at(-1.0, -k), at(-k, -1.0), at(0.0, -1.0)],
            [at(k, -1.0), at(1.0, -k), at(1.0, 0.0)],
        ] {
            self.say(&format!("{}{}{}c", nums(&a), nums(&b), nums(&c)));
        }
        self.say("h");
    }

    /// A box with round corners.
    fn round(&mut self, [l, t, r, b]: [f64; 4], corner: f64) {
        let c = corner.min((r - l) / 2.0).min((b - t) / 2.0);
        let k = c * (1.0 - 0.552_284_749_8);
        self.say(&format!(
            "{}m {}l {}c {}l {}c {}l {}c {}l {}c h",
            nums(&[l + c, t]),
            nums(&[r - c, t]),
            nums(&[r - k, t, r, t + k, r, t + c]),
            nums(&[r, b - c]),
            nums(&[r, b - k, r - k, b, r - c, b]),
            nums(&[l + c, b]),
            nums(&[l + k, b, l, b - k, l, b - c]),
            nums(&[l, t + c]),
            nums(&[l, t + k, l + k, t, l + c, t]),
        ));
    }

    /// The path of a cloud along the edges of a shape.
    fn cloud(&mut self, points: &[Point], bump: f64) {
        let mut stops = Vec::new();
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            let long = (b[0] - a[0]).hypot(b[1] - a[1]);
            let count = (long / bump).round().max(1.0);
            for n in 0..count as usize {
                let k = n as f64 / count;
                stops.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
            }
        }
        let Some(first) = stops.first().copied() else {
            return;
        };
        // Outside is to the left of the way round, or to its right.
        let area: f64 = (stops.iter().zip(stops.iter().cycle().skip(1)))
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum();
        let side = if area > 0.0 { 1.0 } else { -1.0 };
        self.say(&format!("{}m", nums(&first)));
        for (i, a) in stops.iter().enumerate() {
            let b = stops[(i + 1) % stops.len()];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let out = [dy * side * 0.8, -dx * side * 0.8];
            self.say(&format!(
                "{}c",
                nums(&[
                    a[0] + out[0],
                    a[1] + out[1],
                    b[0] + out[0],
                    b[1] + out[1],
                    b[0],
                    b[1]
                ])
            ));
        }
        self.say("h");
    }

    /// Paints the path that was laid.
    fn paint(&mut self, style: &Style, fill: bool) {
        let line = style.width > 0.0;
        self.say(match (fill && style.fill.is_some(), line) {
            (true, true) => "B",
            (true, false) => "f",
            (false, true) => "S",
            (false, false) => "n",
        });
    }

    /// What is at the end of a line that comes from `from`.
    fn end(&mut self, end: End, from: Point, to: Point, style: &Style) {
        let width = f64::from(style.width).max(0.5);
        let size = width * 3.0 + 4.0;
        self.hold(to, size + width);
        let turn = (to[1] - from[1]).atan2(to[0] - from[0]);
        let at = |along: f64, across: f64| {
            let (sin, cos) = turn.sin_cos();
            [
                to[0] + along * cos - across * sin,
                to[1] + along * sin + across * cos,
            ]
        };
        let h = size / 2.0;
        match end {
            End::None => {}
            End::Open | End::OpenBack => {
                let k = if end == End::Open { -size } else { size };
                self.path(&[at(k, -size * 0.55), to, at(k, size * 0.55)], false);
                self.say("S");
            }
            End::Closed | End::ClosedBack => {
                let k = if end == End::Closed { -size } else { size };
                self.path(&[at(k, -size * 0.55), to, at(k, size * 0.55)], true);
                self.paint(style, true);
            }
            End::Butt => {
                self.path(&[at(0.0, -h), at(0.0, h)], false);
                self.say("S");
            }
            End::Slash => {
                self.path(&[at(-h / 2.0, h), at(h / 2.0, -h)], false);
                self.say("S");
            }
            End::Square => {
                self.path(&[at(-h, -h), at(h, -h), at(h, h), at(-h, h)], true);
                self.paint(style, true);
            }
            End::Diamond => {
                self.path(&[at(-h, 0.0), at(0.0, -h), at(h, 0.0), at(0.0, h)], true);
                self.paint(style, true);
            }
            End::Circle => {
                self.ellipse([to[0] - h, to[1] - h, to[0] + h, to[1] + h]);
                self.paint(style, true);
            }
        }
    }

    fn sign(&mut self, [x, y]: Point, style: &Style) {
        let c = style.color;
        self.hold([x, y], 0.0);
        self.hold([x + SIGN, y + SIGN], 0.0);
        // A bubble with three lines in it.
        self.say(&ink(c, "rg"));
        self.say(&ink(mixed(c, 0, 0.45), "RG"));
        self.say("1 w 1 j");
        let (l, t, r, b) = (x + 1.0, y + 1.5, x + SIGN - 1.0, y + SIGN - 5.0);
        self.round([l, t, r, b], 2.5);
        self.say("B");
        self.say(&format!(
            "{}m {}l {}l B",
            nums(&[x + 4.5, b - 0.4]),
            nums(&[x + 4.5, b + 4.2]),
            nums(&[x + 9.0, b - 0.4]),
        ));
        // The bubble's own edge across its tip goes.
        self.say(&format!(
            "{}{}m {}l S",
            ink(c, "RG"),
            nums(&[x + 5.2, b]),
            nums(&[x + 8.0, b])
        ));
        self.say(&ink(mixed(c, 0, 0.6), "RG"));
        for n in 0..3 {
            let line = y + 5.0 + 3.1 * f64::from(n);
            self.say(&format!(
                "{}m {}l S",
                nums(&[x + 4.5, line]),
                nums(&[x + SIGN - 4.5, line])
            ));
        }
    }
}

/// The dash a line is broken into.
fn dashes(style: &Style) -> String {
    match &style.dash[..] {
        [] => String::new(),
        dash => {
            let dash: Vec<f64> = dash.iter().map(|d| f64::from(*d)).collect();
            format!("[{}] 0 d\n", nums(&dash))
        }
    }
}

/// The lines of a text box as wide as `wide` with so much room around them,
/// and how high it has to be for them.
fn set(text: &str, wide: f64, room: f64, style: &Style) -> (Vec<letters::Line>, f64) {
    let size = f64::from(style.size).max(1.0);
    let edge = f64::from(style.width) + room;
    // A box that was made for these very words is rarely as wide to a hair.
    let fits = (wide - 2.0 * edge) / size * 1.01;
    let lines = letters::lines(text, fits.max(0.5), false);
    let tall = lines.len() as f64 * size * LEADING + 2.0 * edge;
    (lines, tall)
}

/// How high a text box as wide as `wide` has to be for its text.
pub(super) fn text_height(text: &str, wide: f64, style: &Style) -> f64 {
    set(text, wide, ROOM, style).1
}

/// The room around the text of a box: less in one that is as tight as other
/// programs make them.
fn room(text: &str, wide: f64, tall: f64, style: &Style) -> f64 {
    let fits = |room: &f64| set(text, wide, *room, style).1 <= tall + 0.5;
    [ROOM, 1.0, 0.0].into_iter().find(fits).unwrap_or(ROOM)
}

/// Whether all of a box's text is seen in it.
pub(super) fn fits(text: &str, wide: f64, tall: f64, style: &Style) -> bool {
    set(text, wide, 0.0, style).1 <= tall + 0.5
}

/// How wide a text is that nothing breaks, with the room around it.
pub(super) fn text_width(text: &str, style: &Style) -> f64 {
    let widest = (letters::lines(text, f64::MAX, false).iter())
        .map(|l| l.width)
        .fold(0.0, f64::max);
    widest * f64::from(style.size) + 2.0 * (f64::from(style.width) + ROOM) + 0.5
}

/// Width of a stamp for its height, with these words.
pub(super) fn stamp_ratio(text: &str) -> f64 {
    let widest = (letters::lines(text, f64::MAX, true).iter())
        .map(|l| l.width)
        .fold(0.0, f64::max);
    let lines = text.lines().count().max(1) as f64;
    // The letters are 0.62 of a line's part of the height.
    (widest * 0.62 / lines + 0.5).max(1.0)
}

/// Draws a comment. `lines` are its points (see `Comment::lines`), `bounds`
/// the box it fills.
pub(super) fn draw(
    kind: Kind,
    lines: &[Vec<Point>],
    bounds: [f64; 4],
    text: &str,
    style: &Style,
) -> Drawing {
    let mut d = Drawing::default();
    let width = f64::from(style.width);
    let [l, t, r, b] = bounds;
    let inner = |by: f64| {
        let (x, y) = (by.min((r - l) / 2.0), by.min((b - t) / 2.0));
        [l + x, t + y, r - x, b - y]
    };
    d.ops.push_str(&ink(style.color, "RG"));
    if let Some(fill) = style.fill {
        d.ops.push_str(&ink(fill, "rg"));
    }
    match kind {
        Kind::Highlight => {
            d.ops.push_str(&ink(style.color, "rg"));
            for q in lines {
                q.iter().for_each(|p| d.hold(*p, 0.0));
                d.path(q, true);
            }
            d.say("f");
        }
        Kind::Underline | Kind::StrikeOut | Kind::Squiggly => {
            for q in lines {
                let [tl, tr, br, bl] = q[..] else { continue };
                q.iter().for_each(|p| d.hold(*p, 1.0));
                let tall = (bl[0] - tl[0]).hypot(bl[1] - tl[1]);
                let k = if kind == Kind::StrikeOut { 0.42 } else { 0.07 };
                let on = |low: Point, high: Point| {
                    [
                        low[0] + (high[0] - low[0]) * k,
                        low[1] + (high[1] - low[1]) * k,
                    ]
                };
                let (from, to) = (on(bl, tl), on(br, tr));
                d.say(&format!("{} w", num((tall / 16.0).clamp(0.5, 4.0))));
                if kind == Kind::Squiggly {
                    let step = (tall / 8.0).clamp(1.0, 4.0);
                    let long = (to[0] - from[0]).hypot(to[1] - from[1]);
                    let (dx, dy) = ((to[0] - from[0]) / long, (to[1] - from[1]) / long);
                    let points: Vec<Point> = (0..=(long / step) as usize)
                        .map(|n| {
                            let along = n as f64 * step;
                            let up = if n % 2 == 0 { 0.0 } else { step };
                            [
                                from[0] + dx * along + dy * up,
                                from[1] + dy * along - dx * up,
                            ]
                        })
                        .collect();
                    d.path(&points, false);
                } else {
                    d.path(&[from, to], false);
                }
                d.say("S");
            }
        }
        Kind::Note => d.sign([l, t], style),
        Kind::Pen | Kind::Marker => {
            d.say(&format!("{} w 1 J 1 j", num(width.max(0.1))));
            d.ops.push_str(&dashes(style));
            for stroke in lines {
                stroke.iter().for_each(|p| d.hold(*p, width / 2.0 + 0.5));
                d.soft(stroke);
            }
            d.say("S");
        }
        Kind::Line | Kind::Arrow | Kind::Polyline => {
            d.say(&format!("{} w", num(width.max(0.1))));
            d.ops.push_str(&dashes(style));
            for points in lines {
                points.iter().for_each(|p| d.hold(*p, width + 1.0));
                d.path(points, false);
                d.say("S");
                d.say("[] 0 d");
                if let [first, second, ..] = points[..] {
                    d.end(style.ends[0], second, first, style);
                }
                if let [.., before, last] = points[..] {
                    d.end(style.ends[1], before, last, style);
                }
            }
        }
        Kind::Polygon => {
            d.say(&format!("{} w 1 j", num(width)));
            d.ops.push_str(&dashes(style));
            for points in lines {
                let room = width + 1.0 + f64::from(style.cloud) * 6.0;
                points.iter().for_each(|p| d.hold(*p, room));
                match style.cloud > 0.0 {
                    true => d.cloud(points, 4.0 + 6.0 * f64::from(style.cloud)),
                    false => d.path(points, true),
                }
                d.paint(style, true);
            }
        }
        Kind::Box | Kind::Ellipse => {
            d.hold([l, t], 0.0);
            d.hold([r, b], 0.0);
            d.say(&format!("{} w", num(width)));
            d.ops.push_str(&dashes(style));
            let bump = 4.0 + 6.0 * f64::from(style.cloud);
            if style.cloud > 0.0 {
                let [l, t, r, b] = inner(width / 2.0 + bump * 0.6);
                let points: Vec<Point> = if kind == Kind::Box {
                    vec![[l, t], [r, t], [r, b], [l, b]]
                } else {
                    let (rx, ry) = ((r - l) / 2.0, (b - t) / 2.0);
                    let count = (PI * (rx + ry) / bump).max(8.0);
                    (0..count as usize)
                        .map(|n| {
                            let (sin, cos) = (n as f64 / count.floor() * TAU).sin_cos();
                            [(l + r) / 2.0 + rx * cos, (t + b) / 2.0 + ry * sin]
                        })
                        .collect()
                };
                d.cloud(&points, bump);
            } else if kind == Kind::Box {
                let [l, t, r, b] = inner(width / 2.0);
                d.say(&format!("{}re", nums(&[l, t, r - l, b - t])));
            } else {
                d.ellipse(inner(width / 2.0));
            }
            d.paint(style, true);
        }
        Kind::Text => {
            d.hold([l, t], 0.0);
            d.hold([r, b], 0.0);
            d.say(&format!("{} w", num(width)));
            d.ops.push_str(&dashes(style));
            // The line that leads to what is meant.
            for points in lines {
                points.iter().for_each(|p| d.hold(*p, width + 1.0));
                d.path(points, false);
                d.say("S");
                if let [first, second, ..] = points[..] {
                    d.end(style.ends[0], second, first, style);
                }
            }
            let [x, y, x2, y2] = inner(width / 2.0);
            d.say(&format!("{}re", nums(&[x, y, x2 - x, y2 - y])));
            d.paint(style, true);
            d.say(&format!("{}re W n", nums(&[l, t, r - l, b - t])));
            d.ops.push_str(&ink(style.color, "rg"));
            let size = f64::from(style.size).max(1.0);
            let room = room(text, r - l, b - t, style);
            let edge = width + room;
            let mut down = t + edge + size * 0.92;
            for line in set(text, r - l, room, style).0 {
                let x = if line.rtl {
                    r - edge - line.width * size
                } else {
                    l + edge
                };
                letters::draw(&line, &mut d.ops, (x, down), size, false);
                down += size * LEADING;
            }
        }
        Kind::Stamp => {
            d.hold([l, t], 0.0);
            d.hold([r, b], 0.0);
            let tall = b - t;
            let edge = (tall / 18.0).clamp(0.5, 6.0);
            d.say(&ink(mixed(style.color, 255, 0.9), "rg"));
            d.say(&format!("{} w", num(edge)));
            d.round(inner(edge / 2.0), tall / 6.0);
            d.say("B");
            d.ops.push_str(&ink(style.color, "rg"));
            let lines = letters::lines(text, f64::MAX, true);
            let part = tall * 0.92 / lines.len().max(1) as f64;
            let widest = lines.iter().map(|l| l.width).fold(0.01, f64::max);
            let size = (part * 0.68).min((r - l - tall * 0.35).max(1.0) / widest);
            for (n, line) in lines.iter().enumerate() {
                let x = (l + r - line.width * size) / 2.0;
                let y = t + tall * 0.04 + part * (n as f64 + 0.5) + size * 0.36;
                letters::draw(line, &mut d.ops, (x, y), size, true);
            }
        }
        Kind::Other => {}
    }
    d
}
