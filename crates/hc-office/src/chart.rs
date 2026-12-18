//! Charts in Office files (`chartN.xml`, the DrawingML chart format used by
//! Excel and PowerPoint): read into a small model, then drawn as shapes and
//! text boxes for `hc_pdf::typeset` canvases.
//!
//! Column, bar, line, area, pie, doughnut and scatter charts are drawn, with
//! clustered, stacked and 100% stacked groups. Other kinds (radar, bubble,
//! surface, stock, the newer "chartex" kinds) come back as
//! [`Chart::unsupported`] and are drawn as a grey box with their title.
//!
//! Values come from the cells a series points at when the caller can give
//! them (so a chart follows edits in the app), otherwise from the values
//! the file keeps beside each reference.

use hc_core::flow::Span;
use hc_pdf::typeset::{Anchor, Item, Para, Rgb, Run, TextAlign};
use roxmltree::Node;

/// The kind of one series' marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Upright bars.
    Column,
    /// Bars lying along the value axis.
    Bar,
    /// Points joined by lines.
    Line,
    /// A line filled down to the axis.
    Area,
    /// Slices of a circle.
    Pie,
    /// Slices of a ring.
    Doughnut,
    /// Points placed by two numbers.
    Scatter,
}

/// How the series of one group share a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    /// Side by side (bars) or each on its own (lines).
    #[default]
    Clustered,
    /// One on top of the other.
    Stacked,
    /// Stacked, each category filling 100%.
    Percent,
}

/// Where the legend sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legend {
    /// To the right of the plot.
    Right,
    /// To the left.
    Left,
    /// Above.
    Top,
    /// Below.
    Bottom,
}

/// One value read from cells or from the file's cache.
#[derive(Debug, Clone, PartialEq)]
pub enum Point {
    /// A number.
    Num(f64),
    /// Text.
    Text(String),
    /// Nothing.
    Blank,
}

impl Point {
    fn num(&self) -> Option<f64> {
        match self {
            Point::Num(n) if n.is_finite() => Some(*n),
            Point::Text(t) => t.trim().parse().ok(),
            _ => None,
        }
    }

    fn text(&self) -> String {
        match self {
            Point::Num(n) => crate::sheet::format::general(*n),
            Point::Text(t) => t.clone(),
            Point::Blank => String::new(),
        }
    }
}

/// One series of values.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// Its name, for the legend.
    pub name: String,
    /// How it is drawn.
    pub kind: Kind,
    /// How it shares categories with the rest of its group.
    pub grouping: Grouping,
    /// Which group (chart part) it belongs to.
    pub group: usize,
    /// Category labels (or, for scatter charts, the x values as text).
    pub cats: Vec<String>,
    /// X values (scatter charts).
    pub xs: Vec<Option<f64>>,
    /// The values; `None` for a blank.
    pub vals: Vec<Option<f64>>,
    /// Its colour, when the file sets one.
    pub color: Option<Rgb>,
    /// Colours of single points (pie slices), when set.
    pub point_colors: Vec<(usize, Rgb)>,
    /// A line is drawn through the points (line and scatter charts).
    pub line: bool,
    /// Markers are drawn on the points (line and scatter charts).
    pub markers: bool,
}

/// A chart read from a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chart {
    /// The title shown above it.
    pub title: Option<String>,
    /// The series, in drawing order.
    pub series: Vec<Series>,
    /// Where the legend is, if shown.
    pub legend: Option<Legend>,
    /// Space between bar groups as a share of a bar (1.5 = Excel's 150%).
    pub gap: f32,
    /// Bars of one category overlap by this share (-1 to 1).
    pub overlap: f32,
    /// Size of a doughnut's hole as a share of its radius.
    pub hole: f32,
    /// Angle of the first pie slice, degrees clockwise from the top.
    pub first_angle: f32,
    /// Pie slices show their share in per cent.
    pub show_percent: bool,
    /// Pie slices show their value.
    pub show_value: bool,
    /// Fixed lowest and highest value on the value axis.
    pub axis_min: Option<f64>,
    /// See `axis_min`.
    pub axis_max: Option<f64>,
    /// The kind of chart when it is one not drawn here (like "Radar").
    pub unsupported: Option<String>,
}

/// Office's default series colours (the "Office" theme's six accents, then
/// darker ones).
pub const PALETTE: [Rgb; 10] = [
    [0x44, 0x72, 0xC4],
    [0xED, 0x7D, 0x31],
    [0xA5, 0xA5, 0xA5],
    [0xFF, 0xC0, 0x00],
    [0x5B, 0x9B, 0xD5],
    [0x70, 0xAD, 0x47],
    [0x26, 0x44, 0x78],
    [0x9E, 0x48, 0x0E],
    [0x63, 0x63, 0x63],
    [0x99, 0x73, 0x00],
];

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

fn val_of<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    kid(n, name).and_then(|k| k.attribute("val"))
}

fn flag(n: Node, name: &str, default: bool) -> bool {
    match kid(n, name) {
        None => default,
        Some(k) => !matches!(k.attribute("val"), Some("0" | "false")),
    }
}

fn hex(s: &str) -> Option<Rgb> {
    if s.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// The colour in a `solidFill` (sRGB or a theme accent).
fn solid(fill: Node) -> Option<Rgb> {
    let c = fill.children().find(|c| c.is_element())?;
    match c.tag_name().name() {
        "srgbClr" => hex(c.attribute("val")?),
        "schemeClr" => {
            let v = c.attribute("val")?;
            let n: usize = v.strip_prefix("accent")?.parse().ok()?;
            PALETTE.get(n.checked_sub(1)?).copied()
        }
        _ => None,
    }
}

/// The fill colour of a shape's properties, or its line's colour for lines.
fn sp_color(sp: Node, line: bool) -> Option<Rgb> {
    if line {
        let ln = kid(sp, "ln")?;
        return kid(ln, "solidFill").and_then(solid);
    }
    kid(sp, "solidFill").and_then(solid)
}

fn line_hidden(sp: Option<Node>) -> bool {
    sp.and_then(|s| kid(s, "ln"))
        .is_some_and(|ln| kid(ln, "noFill").is_some())
}

/// Text of all `a:t` under a node, paragraphs joined by spaces.
fn rich_text(n: Node) -> String {
    let mut out = Vec::new();
    for p in n.descendants().filter(|d| is(d, "p")) {
        let t: String = p
            .descendants()
            .filter(|d| is(d, "t"))
            .filter_map(|d| d.text())
            .collect();
        if !t.trim().is_empty() {
            out.push(t.trim().to_string());
        }
    }
    out.join(" ")
}

/// Reads a reference's cached points (`numCache`, `strCache`, literals).
fn cached(n: Node) -> Vec<Point> {
    let cache = n
        .descendants()
        .find(|d| {
            matches!(
                d.tag_name().name(),
                "numCache" | "strCache" | "numLit" | "strLit"
            )
        })
        .or_else(|| n.descendants().find(|d| is(d, "lvl")));
    let Some(cache) = cache else {
        return Vec::new();
    };
    let numeric = matches!(cache.tag_name().name(), "numCache" | "numLit");
    let count = val_of(cache, "ptCount")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let pts: Vec<(usize, String)> = cache
        .children()
        .filter(|c| is(c, "pt"))
        .filter_map(|p| {
            let idx = p.attribute("idx")?.parse().ok()?;
            let v = kid(p, "v")?.text().unwrap_or_default().to_string();
            Some((idx, v))
        })
        .collect();
    let len = count.max(pts.iter().map(|(i, _)| i + 1).max().unwrap_or(0));
    let mut out = vec![Point::Blank; len.min(100_000)];
    for (i, v) in pts {
        if let Some(slot) = out.get_mut(i) {
            *slot = match (numeric, v.trim().parse::<f64>()) {
                (true, Ok(n)) => Point::Num(n),
                _ => Point::Text(v),
            };
        }
    }
    out
}

/// The points of a data source (`tx`, `cat`, `val`, `xVal`, `yVal`):
/// from the cells when `cells` can read its reference, else from the cache.
fn source(n: Node, cells: &dyn Fn(&str) -> Option<Vec<Point>>) -> Vec<Point> {
    if let Some(f) = n.descendants().find(|d| is(d, "f")).and_then(|f| f.text())
        && let Some(points) = cells(f.trim())
    {
        return points;
    }
    if let Some(v) = kid(n, "v").and_then(|v| v.text()) {
        return vec![Point::Text(v.to_string())];
    }
    cached(n)
}

/// What a plot-area child is, or `Err(label)` when not drawn here.
fn group_kind(g: Node) -> Option<Result<Kind, &'static str>> {
    Some(match g.tag_name().name() {
        "barChart" | "bar3DChart" => Ok(if val_of(g, "barDir") == Some("bar") {
            Kind::Bar
        } else {
            Kind::Column
        }),
        "lineChart" | "line3DChart" => Ok(Kind::Line),
        "areaChart" | "area3DChart" => Ok(Kind::Area),
        "pieChart" | "pie3DChart" => Ok(Kind::Pie),
        "doughnutChart" => Ok(Kind::Doughnut),
        "scatterChart" => Ok(Kind::Scatter),
        "radarChart" => Err("Radar chart"),
        "bubbleChart" => Err("Bubble chart"),
        "surfaceChart" | "surface3DChart" => Err("Surface chart"),
        "stockChart" => Err("Stock chart"),
        "ofPieChart" => Err("Pie of pie chart"),
        _ => return None,
    })
}

/// Reads a chart part. `cells` turns a reference like `'Lab'!$B$2:$B$5`
/// into its cells' values, or `None` to use the values kept in the file.
pub fn parse(xml: &str, cells: &dyn Fn(&str) -> Option<Vec<Point>>) -> Option<Chart> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "chartSpace" {
        return None;
    }
    let chart = kid(root, "chart")?;
    let plot = kid(chart, "plotArea")?;
    let mut out = Chart {
        gap: 1.5,
        hole: 0.5,
        ..Chart::default()
    };
    let mut group = 0;
    for g in plot.children().filter(|c| c.is_element()) {
        let Some(kind) = group_kind(g) else { continue };
        let kind = match kind {
            Ok(k) => k,
            Err(label) => {
                out.unsupported.get_or_insert_with(|| label.to_string());
                continue;
            }
        };
        let grouping = match val_of(g, "grouping") {
            Some("stacked") => Grouping::Stacked,
            Some("percentStacked") => Grouping::Percent,
            _ => Grouping::Clustered,
        };
        if matches!(kind, Kind::Column | Kind::Bar) {
            if let Some(v) = val_of(g, "gapWidth").and_then(|v| v.parse::<f32>().ok()) {
                out.gap = (v / 100.0).clamp(0.0, 5.0);
            }
            if let Some(v) = val_of(g, "overlap").and_then(|v| v.parse::<f32>().ok()) {
                out.overlap = (v / 100.0).clamp(-1.0, 1.0);
            } else if grouping != Grouping::Clustered {
                out.overlap = 1.0;
            }
        }
        if let Some(v) = val_of(g, "holeSize").and_then(|v| v.parse::<f32>().ok()) {
            out.hole = (v / 100.0).clamp(0.1, 0.9);
        }
        if let Some(v) = val_of(g, "firstSliceAng").and_then(|v| v.parse::<f32>().ok()) {
            out.first_angle = v;
        }
        let group_markers = flag(g, "marker", true);
        let scatter_lines = !matches!(val_of(g, "scatterStyle"), Some("marker" | "none"));
        if let Some(l) = kid(g, "dLbls") {
            out.show_percent |= flag(l, "showPercent", false);
            out.show_value |= flag(l, "showVal", false);
        }
        for ser in g.children().filter(|c| is(c, "ser")) {
            let sp = kid(ser, "spPr");
            let name = kid(ser, "tx")
                .map(|t| {
                    source(t, cells)
                        .first()
                        .map(Point::text)
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let cats: Vec<Point> = kid(ser, "cat")
                .or_else(|| kid(ser, "xVal"))
                .map(|c| source(c, cells))
                .unwrap_or_default();
            let vals: Vec<Point> = kid(ser, "val")
                .or_else(|| kid(ser, "yVal"))
                .map(|c| source(c, cells))
                .unwrap_or_default();
            let line_kind = matches!(kind, Kind::Line | Kind::Scatter);
            let color = sp.and_then(|s| sp_color(s, line_kind).or_else(|| sp_color(s, !line_kind)));
            let point_colors = ser
                .children()
                .filter(|c| is(c, "dPt"))
                .filter_map(|d| {
                    let i = val_of(d, "idx")?.parse().ok()?;
                    Some((i, sp_color(kid(d, "spPr")?, false)?))
                })
                .collect();
            let symbol_none = kid(ser, "marker").and_then(|m| val_of(m, "symbol")) == Some("none");
            let n = ser.children().find(|c| is(c, "dLbls"));
            if let Some(l) = n {
                out.show_percent |= flag(l, "showPercent", false);
                out.show_value |= flag(l, "showVal", false);
            }
            out.series.push(Series {
                name,
                kind,
                grouping,
                group,
                xs: if kind == Kind::Scatter {
                    cats.iter().map(Point::num).collect()
                } else {
                    Vec::new()
                },
                cats: cats.iter().map(Point::text).collect(),
                vals: vals.iter().map(Point::num).collect(),
                color,
                point_colors,
                line: !line_hidden(sp) && (kind != Kind::Scatter || scatter_lines),
                markers: match kind {
                    Kind::Line => group_markers && !symbol_none,
                    Kind::Scatter => !symbol_none,
                    _ => false,
                },
            });
        }
        group += 1;
    }
    if let Some(ax) = plot.children().find(|c| is(c, "valAx"))
        && let Some(sc) = kid(ax, "scaling")
    {
        out.axis_min = val_of(sc, "min").and_then(|v| v.parse().ok());
        out.axis_max = val_of(sc, "max").and_then(|v| v.parse().ok());
    }
    out.legend = kid(chart, "legend").map(|l| match val_of(l, "legendPos") {
        Some("l") => Legend::Left,
        Some("t") => Legend::Top,
        Some("b") => Legend::Bottom,
        _ => Legend::Right,
    });
    let auto_deleted = flag(chart, "autoTitleDeleted", false);
    out.title = match kid(chart, "title") {
        Some(t) => {
            let text = kid(t, "tx")
                .map(|tx| match kid(tx, "rich") {
                    Some(r) => rich_text(r),
                    None => source(tx, cells)
                        .first()
                        .map(Point::text)
                        .unwrap_or_default(),
                })
                .unwrap_or_default();
            if !text.is_empty() {
                Some(text)
            } else if out.series.len() == 1 {
                Some(out.series[0].name.clone())
            } else {
                Some("Chart Title".to_string())
            }
        }
        // Excel shows a lone series' name as the title unless deleted.
        None if !auto_deleted && out.series.len() == 1 && !out.series[0].name.is_empty() => {
            Some(out.series[0].name.clone())
        }
        None => None,
    };
    Some(out)
}

// ---------------------------------------------------------------- drawing

const AXIS: Rgb = [0xBF, 0xBF, 0xBF];
const GRID: Rgb = [0xD9, 0xD9, 0xD9];
const LABEL: Rgb = [0x59, 0x59, 0x59];
const TITLE: Rgb = [0x40, 0x40, 0x40];

fn text_item(
    rect: [f32; 4],
    text: &str,
    size: f32,
    color: Rgb,
    align: TextAlign,
    bold: bool,
) -> Item {
    let span = if bold {
        Span {
            bold: true,
            ..Span::plain(text)
        }
    } else {
        Span::plain(text)
    };
    Item::Text {
        rect,
        inset: [0.0; 4],
        paras: vec![Para {
            runs: vec![Run { span, size, color }],
            align,
            size,
            spacing: 1.15,
            ..Para::default()
        }],
        anchor: Anchor::Middle,
        fill: None,
        line: None,
        round: false,
        scale: 1.0,
    }
}

/// A rough width of `text` set at `size` (no font measuring here).
fn guess_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | ' ' => 0.28,
            'm' | 'w' | 'M' | 'W' => 0.85,
            c if c.is_ascii_uppercase() || c.is_ascii_digit() => 0.6,
            _ => 0.52,
        })
        .sum::<f32>()
        * size
}

fn rect_shape(x: f32, y: f32, w: f32, h: f32, fill: Rgb) -> Item {
    Item::Shape {
        points: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        closed: true,
        fill: Some(fill),
        line: None,
    }
}

fn line(a: [f32; 2], b: [f32; 2], color: Rgb, width: f32) -> Item {
    Item::Shape {
        points: vec![a, b],
        closed: false,
        fill: None,
        line: Some((color, width)),
    }
}

fn marker(at: [f32; 2], r: f32, color: Rgb) -> Item {
    Item::Shape {
        points: (0..8)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                [at[0] + r * a.cos(), at[1] + r * a.sin()]
            })
            .collect(),
        closed: true,
        fill: Some(color),
        line: None,
    }
}

/// A tidy step for about `want` divisions of `span` (1, 2 or 5 times a
/// power of ten).
fn nice_step(span: f64, want: f64) -> f64 {
    if span <= 0.0 || !span.is_finite() {
        return 1.0;
    }
    let raw = span / want;
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    let n = if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    n * p
}

/// The value axis: low end, high end and step.
fn value_axis(lo: f64, hi: f64, fixed: (Option<f64>, Option<f64>), want: f64) -> (f64, f64, f64) {
    let (mut lo, mut hi) = (lo.min(0.0), hi.max(0.0));
    if let Some(m) = fixed.0 {
        lo = m;
    }
    if let Some(m) = fixed.1 {
        hi = m;
    }
    if hi <= lo {
        hi = lo + 1.0;
    }
    let step = nice_step(hi - lo, want);
    let lo = if fixed.0.is_some() {
        lo
    } else {
        (lo / step).floor() * step
    };
    let hi = if fixed.1.is_some() {
        hi
    } else {
        (hi / step).ceil() * step
    };
    (lo, hi.max(lo + step), step)
}

fn tick_text(v: f64, step: f64, percent: bool) -> String {
    if percent {
        return format!("{}%", (v * 100.0).round());
    }
    let decimals = if step >= 1.0 {
        0
    } else {
        (-step.log10().floor()) as usize
    };
    let s = format!("{v:.decimals$}");
    // Thousands separators for big round numbers, as Excel's General shows
    // them on axes.
    if decimals == 0 && v.abs() >= 10_000.0 {
        let neg = s.starts_with('-');
        let digits: Vec<char> = s.trim_start_matches('-').chars().collect();
        let mut out = String::new();
        for (i, c) in digits.iter().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(*c);
        }
        return if neg { format!("-{out}") } else { out };
    }
    s
}

impl Chart {
    fn color(&self, i: usize) -> Rgb {
        self.series[i].color.unwrap_or(PALETTE[i % PALETTE.len()])
    }

    fn is_round(&self) -> bool {
        self.series
            .first()
            .is_some_and(|s| matches!(s.kind, Kind::Pie | Kind::Doughnut))
    }

    /// The category labels: the longest list among the series.
    fn categories(&self) -> Vec<String> {
        let n = self.series.iter().map(|s| s.vals.len()).max().unwrap_or(0);
        let cats = self
            .series
            .iter()
            .map(|s| &s.cats)
            .max_by_key(|c| c.len())
            .cloned()
            .unwrap_or_default();
        (0..n)
            .map(|i| cats.get(i).cloned().unwrap_or_else(|| (i + 1).to_string()))
            .collect()
    }

    /// The legend's entries: (label, colour).
    fn legend_entries(&self) -> Vec<(String, Rgb)> {
        if self.is_round() {
            let s = &self.series[0];
            return self
                .categories()
                .into_iter()
                .enumerate()
                .map(|(i, c)| (c, slice_color(s, i)))
                .collect();
        }
        (0..self.series.len())
            .map(|i| {
                let name = &self.series[i].name;
                let name = if name.is_empty() {
                    format!("Series {}", i + 1)
                } else {
                    name.clone()
                };
                (name, self.color(i))
            })
            .collect()
    }

    /// Draws the chart in `rect` (left, top, width, height in points), on a
    /// white background with a thin border, as Office does.
    pub fn draw(&self, rect: [f32; 4]) -> Vec<Item> {
        let [x, y, w, h] = rect;
        let mut out = vec![Item::Shape {
            points: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            closed: true,
            fill: Some([255, 255, 255]),
            line: Some(([0xD9, 0xD9, 0xD9], 0.75)),
        }];
        // Office sets labels at 9 pt and titles at 14 pt; small charts
        // shrink them.
        let k = (w.min(h * 1.6) / 340.0).clamp(0.6, 1.0);
        let small = 9.0 * k;
        let pad = 8.0 * k.max(0.6);
        let mut area = [x + pad, y + pad, w - 2.0 * pad, h - 2.0 * pad];
        if let Some(t) = &self.title {
            let size = 14.0 * k;
            out.push(text_item(
                [area[0], area[1], area[2], size * 1.5],
                t,
                size,
                TITLE,
                TextAlign::Center,
                false,
            ));
            area[1] += size * 1.7;
            area[3] -= size * 1.7;
        }
        if let Some(what) = &self.unsupported
            && self.series.is_empty()
        {
            out.push(Item::Placeholder {
                rect: area,
                label: what.clone(),
            });
            return out;
        }
        if self.series.is_empty() || area[2] < 20.0 || area[3] < 20.0 {
            return out;
        }
        if let Some(pos) = self.legend {
            area = self.draw_legend(pos, area, small, &mut out);
        }
        if self.is_round() {
            self.draw_round(area, small, &mut out);
        } else {
            self.draw_axes(area, small, &mut out);
        }
        out
    }

    /// Puts the legend on one side and gives back the room left.
    fn draw_legend(&self, pos: Legend, area: [f32; 4], size: f32, out: &mut Vec<Item>) -> [f32; 4] {
        let entries = self.legend_entries();
        if entries.is_empty() {
            return area;
        }
        let sw = size * 0.8;
        let row = size * 1.6;
        let [x, y, w, h] = area;
        match pos {
            Legend::Right | Legend::Left => {
                let widest = entries
                    .iter()
                    .map(|(t, _)| guess_width(t, size))
                    .fold(0.0, f32::max);
                let lw = (widest + sw + size * 1.2).min(w * 0.35);
                let rows = ((h / row).floor() as usize).max(1);
                let shown = entries.len().min(rows);
                let top = y + (h - shown as f32 * row) / 2.0;
                let lx = if pos == Legend::Right { x + w - lw } else { x };
                for (i, (t, c)) in entries.iter().take(shown).enumerate() {
                    let ry = top + i as f32 * row;
                    out.push(rect_shape(
                        lx + size * 0.4,
                        ry + (row - sw) / 2.0,
                        sw,
                        sw,
                        *c,
                    ));
                    out.push(text_item(
                        [lx + sw + size * 0.8, ry, lw - sw - size * 0.8, row],
                        t,
                        size,
                        LABEL,
                        TextAlign::Left,
                        false,
                    ));
                }
                if pos == Legend::Right {
                    [x, y, w - lw - size, h]
                } else {
                    [x + lw + size, y, w - lw - size, h]
                }
            }
            Legend::Top | Legend::Bottom => {
                let widths: Vec<f32> = entries
                    .iter()
                    .map(|(t, _)| (guess_width(t, size) + sw + size * 1.6).min(w))
                    .collect();
                // Lay entries out in rows, centred.
                let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
                let mut used = 0.0;
                for (i, ew) in widths.iter().enumerate() {
                    if used + ew > w && !lines.last().is_some_and(Vec::is_empty) {
                        lines.push(Vec::new());
                        used = 0.0;
                    }
                    if let Some(l) = lines.last_mut() {
                        l.push(i);
                    }
                    used += ew;
                }
                lines.truncate(3);
                let lh = lines.len() as f32 * row;
                let ly = if pos == Legend::Bottom { y + h - lh } else { y };
                for (r, l) in lines.iter().enumerate() {
                    let total: f32 = l.iter().map(|i| widths[*i]).sum();
                    let mut lx = x + (w - total) / 2.0;
                    let ry = ly + r as f32 * row;
                    for i in l {
                        let (t, c) = &entries[*i];
                        out.push(rect_shape(lx, ry + (row - sw) / 2.0, sw, sw, *c));
                        out.push(text_item(
                            [lx + sw + size * 0.4, ry, widths[*i] - sw - size * 0.4, row],
                            t,
                            size,
                            LABEL,
                            TextAlign::Left,
                            false,
                        ));
                        lx += widths[*i];
                    }
                }
                if pos == Legend::Bottom {
                    [x, y, w, h - lh - size * 0.5]
                } else {
                    [x, y + lh + size * 0.5, w, h - lh - size * 0.5]
                }
            }
        }
    }

    fn draw_round(&self, area: [f32; 4], size: f32, out: &mut Vec<Item>) {
        let s = &self.series[0];
        let total: f64 = s.vals.iter().flatten().filter(|v| **v > 0.0).sum();
        if total <= 0.0 {
            return;
        }
        let [x, y, w, h] = area;
        let r = (w.min(h) / 2.0 - 2.0).max(4.0);
        let c = [x + w / 2.0, y + h / 2.0];
        let inner = if s.kind == Kind::Doughnut {
            r * self.hole
        } else {
            0.0
        };
        let mut angle = self.first_angle.to_radians();
        let at = |a: f32, rad: f32| [c[0] + rad * a.sin(), c[1] - rad * a.cos()];
        for (i, v) in s.vals.iter().enumerate() {
            let Some(v) = v.filter(|v| *v > 0.0) else {
                continue;
            };
            let sweep = (v / total) as f32 * std::f32::consts::TAU;
            let steps = ((sweep.to_degrees() / 3.0).ceil() as usize).max(1);
            let mut pts: Vec<[f32; 2]> = (0..=steps)
                .map(|j| at(angle + sweep * j as f32 / steps as f32, r))
                .collect();
            if inner > 0.0 {
                pts.extend(
                    (0..=steps)
                        .rev()
                        .map(|j| at(angle + sweep * j as f32 / steps as f32, inner)),
                );
            } else {
                pts.push(c);
            }
            out.push(Item::Shape {
                points: pts,
                closed: true,
                fill: Some(slice_color(s, i)),
                line: Some(([255, 255, 255], 0.75)),
            });
            if (self.show_percent || self.show_value) && sweep > 0.15 {
                let mid = angle + sweep / 2.0;
                let p = at(
                    mid,
                    (r + inner) / 2.0 + if inner > 0.0 { 0.0 } else { r * 0.15 },
                );
                let label = match (self.show_value, self.show_percent) {
                    (true, true) => format!(
                        "{}; {}%",
                        crate::sheet::format::general(v),
                        (v / total * 100.0).round()
                    ),
                    (true, false) => crate::sheet::format::general(v),
                    _ => format!("{}%", (v / total * 100.0).round()),
                };
                let lw = guess_width(&label, size) + 4.0;
                out.push(text_item(
                    [p[0] - lw / 2.0, p[1] - size, lw, size * 2.0],
                    &label,
                    size,
                    [0xFF, 0xFF, 0xFF],
                    TextAlign::Center,
                    true,
                ));
            }
            angle += sweep;
        }
    }

    #[allow(clippy::needless_range_loop)] // `i` indexes several lists at once
    fn draw_axes(&self, area: [f32; 4], size: f32, out: &mut Vec<Item>) {
        let cats = self.categories();
        let n = cats.len().max(1);
        let scatter = self.series.iter().all(|s| s.kind == Kind::Scatter);
        let horizontal = self.series.iter().any(|s| s.kind == Kind::Bar);
        let percent = self.series.iter().any(|s| s.grouping == Grouping::Percent);

        // Value range, adding up stacked groups.
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut groups: Vec<usize> = self.series.iter().map(|s| s.group).collect();
        groups.dedup();
        for g in &groups {
            let members: Vec<&Series> = self.series.iter().filter(|s| s.group == *g).collect();
            let stacked = members
                .first()
                .is_some_and(|s| s.grouping != Grouping::Clustered);
            for i in 0..n {
                if stacked {
                    let vals = members
                        .iter()
                        .filter_map(|s| s.vals.get(i).copied().flatten());
                    let (pos, neg): (Vec<f64>, Vec<f64>) = vals.partition(|v| *v >= 0.0);
                    let (p, q): (f64, f64) = (pos.iter().sum(), neg.iter().sum());
                    if members[0].grouping == Grouping::Percent {
                        let t = p - q;
                        if t > 0.0 {
                            hi = hi.max(p / t);
                            lo = lo.min(q / t);
                        }
                    } else {
                        hi = hi.max(p);
                        lo = lo.min(q);
                    }
                } else {
                    for s in &members {
                        if let Some(Some(v)) = s.vals.get(i) {
                            hi = hi.max(*v);
                            lo = lo.min(*v);
                        }
                    }
                }
            }
        }
        if !lo.is_finite() {
            (lo, hi) = (0.0, 1.0);
        }
        let fixed = if percent {
            (
                self.axis_min.or(Some(lo.min(0.0))),
                self.axis_max.or(Some(hi.max(1.0))),
            )
        } else {
            (self.axis_min, self.axis_max)
        };
        let (vlo, vhi, vstep) = value_axis(lo, hi, fixed, if horizontal { 4.0 } else { 5.0 });

        // X range for scatter charts.
        let (xlo, xhi, xstep) = if scatter {
            let xs = self
                .series
                .iter()
                .flat_map(|s| s.xs.iter().flatten().copied());
            let (a, b) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
            if a.is_finite() {
                value_axis(a, b, (None, None), 5.0)
            } else {
                value_axis(1.0, n as f64, (None, None), 5.0)
            }
        } else {
            (0.0, 1.0, 1.0)
        };

        // Room for the labels.
        let ticks: Vec<f64> = {
            let count = ((vhi - vlo) / vstep).round() as usize;
            (0..=count.min(50))
                .map(|i| vlo + vstep * i as f64)
                .collect()
        };
        let tick_labels: Vec<String> = ticks
            .iter()
            .map(|v| tick_text(*v, vstep, percent))
            .collect();
        let [x, y, w, h] = area;
        let row = size * 1.5;
        let (plot, cat_room);
        if horizontal {
            let widest = cats
                .iter()
                .map(|c| guess_width(c, size))
                .fold(0.0, f32::max);
            cat_room = (widest + size).min(w * 0.35);
            plot = [x + cat_room, y, w - cat_room - size, h - row];
        } else {
            let widest = tick_labels
                .iter()
                .map(|t| guess_width(t, size))
                .fold(0.0, f32::max);
            let left = widest + size * 0.6;
            cat_room = row;
            plot = [
                x + left,
                y + size * 0.5,
                w - left - size * 0.5,
                h - row - size * 0.5,
            ];
        }
        if plot[2] < 10.0 || plot[3] < 10.0 {
            return;
        }
        let [px, py, pw, ph] = plot;
        let span = (vhi - vlo).max(f64::MIN_POSITIVE);
        // Where a value sits along the value axis.
        let vpos = |v: f64| -> f32 {
            let t = ((v - vlo) / span) as f32;
            if horizontal {
                px + t * pw
            } else {
                py + ph - t * ph
            }
        };
        let xspan = (xhi - xlo).max(f64::MIN_POSITIVE);
        let xpos = |v: f64| px + ((v - xlo) / xspan) as f32 * pw;
        // Bar charts list the first category at the bottom, as Excel does.
        let slot = if horizontal {
            ph / n as f32
        } else {
            pw / n as f32
        };
        let cat_start = |i: usize| -> f32 {
            if horizontal {
                py + ph - (i + 1) as f32 * slot
            } else {
                px + i as f32 * slot
            }
        };

        // Gridlines and value labels.
        for (v, t) in ticks.iter().zip(&tick_labels) {
            let p = vpos(*v);
            if horizontal {
                out.push(line([p, py], [p, py + ph], GRID, 0.5));
                let tw = guess_width(t, size) + size;
                out.push(text_item(
                    [p - tw / 2.0, py + ph + 2.0, tw, row],
                    t,
                    size,
                    LABEL,
                    TextAlign::Center,
                    false,
                ));
            } else {
                out.push(line([px, p], [px + pw, p], GRID, 0.5));
                out.push(text_item(
                    [x, p - row / 2.0, px - x - size * 0.4, row],
                    t,
                    size,
                    LABEL,
                    TextAlign::Right,
                    false,
                ));
            }
        }
        // Category labels (thinned out when they would collide).
        if scatter {
            let count = ((xhi - xlo) / xstep).round() as usize;
            for i in 0..=count.min(50) {
                let v = xlo + xstep * i as f64;
                let t = tick_text(v, xstep, false);
                let p = xpos(v);
                let tw = guess_width(&t, size) + size;
                out.push(text_item(
                    [p - tw / 2.0, py + ph + 2.0, tw, row],
                    &t,
                    size,
                    LABEL,
                    TextAlign::Center,
                    false,
                ));
                out.push(line([p, py], [p, py + ph], GRID, 0.5));
            }
        } else {
            let widest = cats
                .iter()
                .map(|c| guess_width(c, size))
                .fold(1.0, f32::max);
            let every = if horizontal {
                ((row / slot).ceil() as usize).max(1)
            } else {
                (((widest + size * 0.5) / slot).ceil() as usize).max(1)
            };
            for (i, c) in cats.iter().enumerate().step_by(every) {
                let s0 = cat_start(i);
                if horizontal {
                    out.push(text_item(
                        [x, s0 + slot / 2.0 - row / 2.0, cat_room - size * 0.5, row],
                        c,
                        size,
                        LABEL,
                        TextAlign::Right,
                        false,
                    ));
                } else {
                    let cw = slot * every as f32;
                    out.push(text_item(
                        [s0 + slot / 2.0 - cw / 2.0, py + ph + 2.0, cw, cat_room],
                        c,
                        size,
                        LABEL,
                        TextAlign::Center,
                        false,
                    ));
                }
            }
        }
        // The axis line at zero (or the low end).
        let zero = vpos(0f64.clamp(vlo, vhi));
        if horizontal {
            out.push(line([zero, py], [zero, py + ph], AXIS, 0.75));
        } else {
            out.push(line([px, zero], [px + pw, zero], AXIS, 0.75));
        }

        // Areas first (behind), then bars, then lines and points.
        for pass in [Kind::Area, Kind::Column, Kind::Line] {
            for g in &groups {
                let members: Vec<usize> = (0..self.series.len())
                    .filter(|i| self.series[*i].group == *g)
                    .collect();
                let Some(&first) = members.first() else {
                    continue;
                };
                let kind = self.series[first].kind;
                let this_pass = match kind {
                    Kind::Area => Kind::Area,
                    Kind::Column | Kind::Bar => Kind::Column,
                    _ => Kind::Line,
                };
                if this_pass != pass {
                    continue;
                }
                let grouping = self.series[first].grouping;
                // Running totals for stacked groups: (positive, negative).
                let mut base: Vec<(f64, f64)> = vec![(0.0, 0.0); n];
                let totals: Vec<f64> = (0..n)
                    .map(|i| {
                        members
                            .iter()
                            .filter_map(|s| self.series[*s].vals.get(i).copied().flatten())
                            .map(f64::abs)
                            .sum()
                    })
                    .collect();
                let scale = |i: usize, v: f64| {
                    if grouping == Grouping::Percent && totals[i] > 0.0 {
                        v / totals[i]
                    } else {
                        v
                    }
                };
                let bars = members.len() as f32;
                for (k, &si) in members.iter().enumerate() {
                    let s = &self.series[si];
                    let color = self.color(si);
                    match kind {
                        Kind::Column | Kind::Bar => {
                            // Excel: a group takes slot / (1 + gap); bars in a
                            // cluster overlap by `overlap`.
                            let group_w = slot / (1.0 + self.gap);
                            let ov = self.overlap.clamp(-1.0, 1.0);
                            let bw = group_w / (bars - (bars - 1.0) * ov).max(1.0);
                            for i in 0..n {
                                let Some(v) = s.vals.get(i).copied().flatten() else {
                                    continue;
                                };
                                let v = scale(i, v);
                                let (a, b) = if grouping == Grouping::Clustered {
                                    (0.0, v)
                                } else if v >= 0.0 {
                                    let a = base[i].0;
                                    base[i].0 += v;
                                    (a, a + v)
                                } else {
                                    let a = base[i].1;
                                    base[i].1 += v;
                                    (a, a + v)
                                };
                                let off = (slot - group_w) / 2.0 + k as f32 * bw * (1.0 - ov);
                                let (p0, p1) = (vpos(a.clamp(vlo, vhi)), vpos(b.clamp(vlo, vhi)));
                                if horizontal {
                                    let top = cat_start(i) + slot - off - bw;
                                    out.push(rect_shape(
                                        p0.min(p1),
                                        top,
                                        (p1 - p0).abs(),
                                        bw,
                                        color,
                                    ));
                                } else {
                                    let left = cat_start(i) + off;
                                    out.push(rect_shape(
                                        left,
                                        p0.min(p1),
                                        bw,
                                        (p1 - p0).abs(),
                                        color,
                                    ));
                                }
                            }
                        }
                        Kind::Area => {
                            let mut top = Vec::new();
                            let mut bottom = Vec::new();
                            for i in 0..n {
                                let v = scale(i, s.vals.get(i).copied().flatten().unwrap_or(0.0));
                                let a = if grouping == Grouping::Clustered {
                                    0.0
                                } else {
                                    base[i].0
                                };
                                if grouping != Grouping::Clustered {
                                    base[i].0 += v;
                                }
                                let cx = cat_start(i) + slot / 2.0;
                                top.push([cx, vpos((a + v).clamp(vlo, vhi))]);
                                bottom.push([cx, vpos(a.clamp(vlo, vhi))]);
                            }
                            bottom.reverse();
                            top.extend(bottom);
                            out.push(Item::Shape {
                                points: top,
                                closed: true,
                                fill: Some(color),
                                line: None,
                            });
                        }
                        Kind::Line | Kind::Scatter => {
                            let mut pts: Vec<Option<[f32; 2]>> = Vec::new();
                            for i in 0..s.vals.len().max(n) {
                                let Some(v) = s.vals.get(i).copied().flatten() else {
                                    pts.push(None);
                                    continue;
                                };
                                let v = if grouping == Grouping::Clustered {
                                    v
                                } else {
                                    base[i.min(n - 1)].0 += scale(i.min(n - 1), v);
                                    base[i.min(n - 1)].0
                                };
                                let px_ = if kind == Kind::Scatter {
                                    match s.xs.get(i).copied().flatten() {
                                        Some(xv) => xpos(xv),
                                        None if s.xs.is_empty() => xpos((i + 1) as f64),
                                        None => {
                                            pts.push(None);
                                            continue;
                                        }
                                    }
                                } else {
                                    cat_start(i.min(n - 1)) + slot / 2.0
                                };
                                pts.push(Some([px_, vpos(v.clamp(vlo, vhi))]));
                            }
                            let lw = 2.25 * size / 9.0;
                            if s.line {
                                // Blanks break the line.
                                for run in pts.split(Option::is_none) {
                                    let run: Vec<[f32; 2]> =
                                        run.iter().flatten().copied().collect();
                                    if run.len() >= 2 {
                                        out.push(Item::Shape {
                                            points: run,
                                            closed: false,
                                            fill: None,
                                            line: Some((color, lw)),
                                        });
                                    }
                                }
                            }
                            if s.markers || !s.line {
                                for p in pts.iter().flatten() {
                                    out.push(marker(*p, lw * 1.4, color));
                                }
                            }
                        }
                        Kind::Pie | Kind::Doughnut => {}
                    }
                }
            }
        }
    }
}

fn slice_color(s: &Series, i: usize) -> Rgb {
    s.point_colors
        .iter()
        .find(|(k, _)| *k == i)
        .map(|(_, c)| *c)
        .unwrap_or(PALETTE[i % PALETTE.len()])
}

/// Where a drawing puts a chart on a sheet: from a cell (with an offset in
/// points) to another cell, or with a fixed size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Top-left cell (column, row), 0-based, and the offset into it in
    /// points (x, y).
    pub from: (u32, u32, f32, f32),
    /// Bottom-right cell and offset, when the drawing gives one.
    pub to: Option<(u32, u32, f32, f32)>,
    /// Width and height in points, when given instead of `to`.
    pub size: Option<(f32, f32)>,
}

/// EMUs (English metric units) in a point.
pub const EMU_PER_POINT: f32 = 12_700.0;

fn emu(n: Option<Node>) -> f32 {
    n.and_then(|n| n.text())
        .and_then(|t| t.trim().parse::<f32>().ok())
        .map_or(0.0, |v| v / EMU_PER_POINT)
}

fn cell_mark(n: Node) -> (u32, u32, f32, f32) {
    let num = |name: &str| {
        kid(n, name)
            .and_then(|k| k.text())
            .and_then(|t| t.trim().parse::<u32>().ok())
            .unwrap_or(0)
    };
    (
        num("col"),
        num("row"),
        emu(kid(n, "colOff")),
        emu(kid(n, "rowOff")),
    )
}

/// The charts a sheet drawing (`xl/drawings/drawingN.xml`) places: each
/// chart's relationship id and where it goes.
pub fn sheet_anchors(xml: &str) -> Vec<(String, Place)> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for a in doc.root_element().children().filter(|c| c.is_element()) {
        let name = a.tag_name().name();
        if !matches!(name, "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor") {
            continue;
        }
        let Some(rid) = a.descendants().find(|d| is(d, "chart")).and_then(|c| {
            c.attributes()
                .find(|at| at.name() == "id")
                .map(|at| at.value().to_string())
        }) else {
            continue;
        };
        let ext = kid(a, "ext").map(|e| {
            let v = |k: &str| {
                e.attribute(k)
                    .and_then(|t| t.parse::<f32>().ok())
                    .map_or(0.0, |v| v / EMU_PER_POINT)
            };
            (v("cx"), v("cy"))
        });
        let place = match name {
            "twoCellAnchor" => Place {
                from: kid(a, "from").map(cell_mark).unwrap_or_default(),
                to: kid(a, "to").map(cell_mark),
                size: None,
            },
            "oneCellAnchor" => Place {
                from: kid(a, "from").map(cell_mark).unwrap_or_default(),
                to: None,
                size: ext,
            },
            _ => {
                // An absolute place: kept as a size from the first cell.
                let pos = kid(a, "pos");
                let p = |k: &str| {
                    pos.and_then(|p| p.attribute(k))
                        .and_then(|t| t.parse::<f32>().ok())
                        .map_or(0.0, |v| v / EMU_PER_POINT)
                };
                Place {
                    from: (0, 0, p("x"), p("y")),
                    to: None,
                    size: ext,
                }
            }
        };
        out.push((rid, place));
    }
    out
}

#[cfg(test)]
#[path = "chart/tests.rs"]
mod tests;
