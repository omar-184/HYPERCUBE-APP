//! The charts, pictures, shapes and controls that lie over a sheet, and
//! the small charts inside cells, as pictures.
//!
//! GridCraft says what a chart is made of (bars, lines, words); the lines
//! and areas are filled by its own code, and everything with words in it
//! goes through the PowerPoint engine, which sets Arabic and turned text.
//! One unit here is one pixel of the sheet.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use deckcraft_engine::icons;
use deckcraft_engine::model::style::{ColorRef, Fill, Line as DeckLine, PictureFill, Shadow};
use deckcraft_engine::model::text::{
    Align, Anchor as Hold, AutoFit, BodyProps, RunProps, TextBody,
};
use deckcraft_engine::model::{
    CustomPath, Geom, Presentation, Rgba, Shape as Drawn, ShapeId, ShapeKind as DrawnKind, Size,
    Theme, Xfrm, defaults,
};
use deckcraft_engine::render::{RenderOpts, render_slide};
use gridcraft_chart::{HAlign, Measure, Prim, VAlign};
use gridcraft_engine::cmd::{equation, slicer};
use gridcraft_engine::math::{Item, PathCmd};
use gridcraft_model::{
    Anchor, Chart, Color, ControlKind, FormControl, Image, Shape, ShapeKind, ShapeTextAlign,
    ShapeTextAnchor, Sheet,
};

use super::pivot_slicers::{STEP_WIDTH, Shown, Timeline, track};
use super::{Area, Book, fail, range, rgb};
use crate::Result;
use crate::word::Picture;

/// Something that lies over the sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    /// Its number, by which tools name it.
    pub id: u32,
    /// What it is: `chart`, `image`, `shape`, `slicer`, `equation` or
    /// `control`.
    pub kind: &'static str,
    /// Its name for people: `Chart, Sales`.
    pub name: String,
    /// Where it is: from the sheet's first column, from the top, width and
    /// height.
    pub rect: [f32; 4],
    /// What its picture covers: more than its place when it is turned.
    pub seen: [f32; 4],
    /// The picture has to be drawn again when this changes.
    pub key: u64,
}

struct Widths;

/// A comment that stays open on the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// The row and column of its cell.
    pub cell: (u32, u32),
    /// Its width and height in pixels.
    pub size: (f32, f32),
}

impl Measure for Widths {
    fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        // Sizes here are pixels already.
        super::cells::width_of(text, size * 0.75, bold)
    }
}

fn hash(what: &impl std::fmt::Debug, more: u64) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{what:?}").hash(&mut h);
    more.hash(&mut h);
    h.finish()
}

/// Things to draw, from the back to the front.
#[derive(Default)]
struct Paper {
    shapes: Vec<Drawn>,
    media: Vec<Vec<u8>>,
}

/// Words put on the paper.
struct Words<'a> {
    text: &'a str,
    size: f32,
    bold: bool,
    italic: bool,
    font: Option<&'a str>,
    color: [u8; 4],
}

fn colored(c: [u8; 4]) -> ColorRef {
    ColorRef::rgb(Rgba::rgba(c[0], c[1], c[2], c[3]))
}

fn solid(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
}

fn place(rect: [f32; 4]) -> Xfrm {
    Xfrm::new(
        f64::from(rect[0]),
        f64::from(rect[1]),
        f64::from(rect[2]),
        f64::from(rect[3]),
    )
}

fn body(words: &Words, align: Align, hold: Hold, wrap: bool) -> TextBody {
    let mut body = TextBody::from_text(words.text);
    body.body = BodyProps {
        inset_l: Some(0.0),
        inset_t: Some(0.0),
        inset_r: Some(0.0),
        inset_b: Some(0.0),
        anchor: Some(hold),
        wrap: Some(wrap),
        autofit: Some(AutoFit::None),
        ..BodyProps::default()
    };
    let font = words.font.unwrap_or("Calibri").to_string();
    let props = RunProps {
        font: Some(font),
        font_cs: Some("Arial".into()),
        size: Some(f64::from(words.size)),
        bold: Some(words.bold),
        italic: Some(words.italic),
        fill: Some(Fill::solid(colored(words.color))),
        ..RunProps::default()
    };
    for p in &mut body.paragraphs {
        p.props.align = Some(align);
        p.props.rtl = Some(super::cells::is_rtl(words.text));
        for r in &mut p.runs {
            r.props = props.clone();
        }
        p.end_props = props.clone();
    }
    body
}

impl Paper {
    fn put(&mut self, shape: Drawn) {
        self.shapes.push(shape);
    }

    fn form(
        &mut self,
        preset: &str,
        rect: [f32; 4],
        fill: Option<[u8; 4]>,
        line: Option<([u8; 4], f32)>,
    ) {
        self.put(Drawn {
            xfrm: Some(place(rect)),
            geom: Geom::preset(preset),
            fill: Some(fill.map_or(Fill::None, |c| Fill::solid(colored(c)))),
            line: Some(line.map_or_else(DeckLine::none, |(c, w)| {
                DeckLine::solid(colored(c), f64::from(w))
            })),
            ..Drawn::default()
        });
    }

    fn path(
        &mut self,
        size: [f32; 2],
        d: String,
        fill: Option<[u8; 4]>,
        line: Option<([u8; 4], f32)>,
    ) {
        self.put(Drawn {
            xfrm: Some(place([0.0, 0.0, size[0], size[1]])),
            geom: Geom::Custom {
                paths: vec![CustomPath {
                    w: f64::from(size[0]),
                    h: f64::from(size[1]),
                    d,
                    ..CustomPath::default()
                }],
            },
            fill: Some(fill.map_or(Fill::None, |c| Fill::solid(colored(c)))),
            line: Some(line.map_or_else(DeckLine::none, |(c, w)| {
                DeckLine::solid(colored(c), f64::from(w))
            })),
            ..Drawn::default()
        });
    }

    /// Words on one line, held at a point and turned about it (radians,
    /// clockwise).
    fn words(&mut self, at: [f32; 2], words: &Words, h: HAlign, v: VAlign, turn: f32) {
        let (w, tall) = (2000.0, words.size * 1.3);
        // From the point to the middle of the box.
        let dx = match h {
            HAlign::Left => w / 2.0,
            HAlign::Center => 0.0,
            HAlign::Right => -w / 2.0,
        };
        let dy = match v {
            VAlign::Top => tall / 2.0,
            VAlign::Middle => 0.0,
            VAlign::Bottom => -tall / 2.0,
        };
        let (sin, cos) = turn.sin_cos();
        let (cx, cy) = (at[0] + dx * cos - dy * sin, at[1] + dx * sin + dy * cos);
        let align = match h {
            HAlign::Left => Align::Left,
            HAlign::Center => Align::Center,
            HAlign::Right => Align::Right,
        };
        let mut xfrm = place([cx - w / 2.0, cy - tall / 2.0, w, tall]);
        xfrm.rot = f64::from(turn.to_degrees());
        self.put(Drawn {
            xfrm: Some(xfrm),
            fill: Some(Fill::None),
            line: Some(DeckLine::none()),
            text: Some(body(words, align, Hold::Middle, false)),
            ..Drawn::default()
        });
    }

    /// Draws all of it turned about its middle, on as much room as that
    /// takes.
    fn turned(mut self, w: f32, h: f32, turn: f32, scale: f32) -> Option<Picture> {
        let (rw, rh) = room(w, h, turn);
        if turn.is_finite() && turn != 0.0 {
            let (sin, cos) = f64::from(turn).to_radians().sin_cos();
            for x in self.shapes.iter_mut().filter_map(|d| d.xfrm.as_mut()) {
                let dx = x.x + x.w / 2.0 - f64::from(w) / 2.0;
                let dy = x.y + x.h / 2.0 - f64::from(h) / 2.0;
                x.x = f64::from(rw) / 2.0 + dx * cos - dy * sin - x.w / 2.0;
                x.y = f64::from(rh) / 2.0 + dx * sin + dy * cos - x.h / 2.0;
                x.rot += f64::from(turn);
            }
        }
        self.draw(rw, rh, scale)
    }

    /// Draws all of it, clear where nothing is.
    fn draw(self, w: f32, h: f32, scale: f32) -> Option<Picture> {
        crate::deck::fonts();
        let size = Size::new(f64::from(w.max(1.0)), f64::from(h.max(1.0)));
        let mut doc: Presentation = defaults::blank_presentation(size, Theme::default(), true);
        let slide = Arc::make_mut(doc.slides.first_mut()?);
        slide.shapes = self.shapes;
        for (i, s) in slide.shapes.iter_mut().enumerate() {
            s.id = ShapeId(100_000 + i as u32);
        }
        // Pictures were named by their place in `media`.
        let mut ids = Vec::new();
        for data in self.media {
            let kind = kind_of_picture(&data);
            ids.push(doc.add_media(&format!("p.{kind}"), &format!("image/{kind}"), data)?);
        }
        let slide = Arc::make_mut(doc.slides.first_mut()?);
        for s in &mut slide.shapes {
            if let DrawnKind::Picture { fill } = &mut s.kind {
                fill.media = *ids.get(fill.media.0 as usize)?;
            }
        }
        let r = render_slide(
            &doc,
            0,
            &RenderOpts {
                scale: f64::from(scale),
                transparent_background: true,
                ..RenderOpts::default()
            },
        );
        (r.width > 0 && r.height > 0).then_some(Picture {
            width: r.width,
            height: r.height,
            rgba: r.pixels,
        })
    }
}

fn kind_of_picture(data: &[u8]) -> &'static str {
    match data {
        [0xFF, 0xD8, ..] => "jpeg",
        [b'G', b'I', b'F', ..] => "gif",
        [b'B', b'M', ..] => "bmp",
        _ => "png",
    }
}

fn from_start(sh: &Sheet, a: &Anchor) -> [f32; 4] {
    [
        sh.col_left(a.cell.col) as f32 + a.dx,
        sh.row_top(a.cell.row) as f32 + a.dy,
        a.width.max(1.0),
        a.height.max(1.0),
    ]
}

/// How wide a shape's line is, in pixels.
fn wide(s: &Shape) -> f32 {
    // Ink has no line of its own: the engine keeps its width in the fill.
    if s.kind == ShapeKind::Ink {
        return match s.fill {
            Color::Rgb(v) => ((v >> 16) & 0xFF).max(1) as f32,
            _ => 2.0,
        };
    }
    s.format
        .stroke_width_pt()
        .map_or(1.0, |w| w as f32 * 4.0 / 3.0)
        .max(0.5)
}

/// How far ink goes past its place: half the pen.
fn edge(s: &Shape) -> f32 {
    match s.kind {
        ShapeKind::Ink => (wide(s) / 2.0).ceil() + 1.0,
        _ => 0.0,
    }
}

/// The room a thing takes when turned by so many degrees.
fn room(w: f32, h: f32, turn: f32) -> (f32, f32) {
    if !turn.is_finite() || turn == 0.0 {
        return (w, h);
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    (w * cos + h * sin, w * sin + h * cos)
}

/// Lays one picture over another of the same size.
fn over(under: &mut Picture, top: &Picture) {
    for (a, b) in under.rgba.chunks_exact_mut(4).zip(top.rgba.chunks_exact(4)) {
        let clear = 255 - u16::from(b[3]);
        for i in 0..4 {
            a[i] = (u16::from(b[i]) + u16::from(a[i]) * clear / 255).min(255) as u8;
        }
    }
}

/// Draws what a chart is made of.
fn prims(list: Vec<Prim>, w: f32, h: f32, scale: f32, back: [u8; 4]) -> Option<Picture> {
    let (pw, ph) = ((w * scale).round() as u32, (h * scale).round() as u32);
    let mut paper = Paper::default();
    let mut lines = Vec::with_capacity(list.len());
    for p in list {
        match p {
            Prim::Text {
                x,
                y,
                text,
                size,
                color,
                bold,
                align,
                valign,
                rotation,
            } => paper.words(
                [x, y],
                &Words {
                    text: &text,
                    size,
                    bold,
                    italic: false,
                    font: None,
                    color,
                },
                align,
                valign,
                rotation,
            ),
            other => lines.push(scaled(other, scale)),
        }
    }
    let mut rgba = gridcraft_chart::rasterize(&lines, pw, ph, back);
    if rgba.is_empty() {
        return None;
    }
    // The screen takes colours already dimmed by how clear they are.
    for p in rgba.chunks_exact_mut(4) {
        let a = u16::from(p[3]);
        for c in &mut p[..3] {
            *c = (u16::from(*c) * a / 255) as u8;
        }
    }
    let mut out = Picture {
        width: pw,
        height: ph,
        rgba,
    };
    if !paper.shapes.is_empty() {
        let words = paper.draw(w, h, scale)?;
        if (words.width, words.height) == (pw, ph) {
            over(&mut out, &words);
        } else {
            // A pixel more or less from rounding: line by line.
            let mut same = Picture {
                width: pw,
                height: ph,
                rgba: vec![0; (pw * ph * 4) as usize],
            };
            let n = (pw.min(words.width) * 4) as usize;
            for y in 0..ph.min(words.height) as usize {
                let (to, from) = (y * pw as usize * 4, y * words.width as usize * 4);
                same.rgba[to..to + n].copy_from_slice(&words.rgba[from..from + n]);
            }
            over(&mut out, &same);
        }
    }
    Some(out)
}

fn scaled(p: Prim, k: f32) -> Prim {
    let many = |v: Vec<[f32; 2]>| v.into_iter().map(|p| [p[0] * k, p[1] * k]).collect();
    let line = |s: Option<([u8; 4], f32)>| s.map(|(c, w)| (c, w * k));
    match p {
        Prim::Rect {
            x,
            y,
            w,
            h,
            fill,
            stroke,
            radius,
        } => Prim::Rect {
            x: x * k,
            y: y * k,
            w: w * k,
            h: h * k,
            fill,
            stroke: line(stroke),
            radius: radius * k,
        },
        Prim::Line {
            pts,
            color,
            width,
            dash,
        } => Prim::Line {
            pts: many(pts),
            color,
            width: width * k,
            dash,
        },
        Prim::Polygon { pts, fill, stroke } => Prim::Polygon {
            pts: many(pts),
            fill,
            stroke: line(stroke),
        },
        Prim::Wedge {
            cx,
            cy,
            r_outer,
            r_inner,
            a0,
            a1,
            fill,
            stroke,
        } => Prim::Wedge {
            cx: cx * k,
            cy: cy * k,
            r_outer: r_outer * k,
            r_inner: r_inner * k,
            a0,
            a1,
            fill,
            stroke: line(stroke),
        },
        Prim::Circle {
            cx,
            cy,
            r,
            fill,
            stroke,
        } => Prim::Circle {
            cx: cx * k,
            cy: cy * k,
            r: r * k,
            fill,
            stroke: line(stroke),
        },
        text => text,
    }
}

/// The entries of a comment thread: who wrote each, and the words.
pub type Entries = Vec<(String, String)>;

impl Book {
    /// What lies over the sheet in view, from the back to the front.
    pub fn objects(&self) -> Vec<Object> {
        let (sh, si, wb) = (self.sheet(), self.at(), self.wb());
        let rev = self.revision();
        let mut out: Vec<Object> = Vec::new();
        let mut turned = Vec::new();
        let mut put = |id, kind, name: String, anchor: &Anchor, key| {
            out.push(Object {
                id,
                kind,
                name,
                rect: from_start(sh, anchor),
                seen: from_start(sh, anchor),
                key,
            });
        };
        let named = |what: &str, own: &str| {
            if own.trim().is_empty() {
                what.to_string()
            } else {
                let own: String = own.chars().take(40).collect();
                format!("{what}, {}", own.replace('\n', " "))
            }
        };
        for s in &sh.shapes {
            if let Some(own) = &s.format.pivot {
                let what = own.timeline.as_ref().map_or("Slicer", |_| "Timeline");
                // It follows the cells it is about.
                put(
                    s.id,
                    "slicer",
                    named(what, &own.caption),
                    &s.anchor,
                    hash(s, rev),
                );
                continue;
            }
            let (kind, name) = match s.kind {
                ShapeKind::Equation => ("equation", named("Equation", &s.text)),
                ShapeKind::Ink => ("shape", "Ink".into()),
                ShapeKind::Icon => ("shape", named("Icon", &s.text)),
                ShapeKind::WordArt => ("shape", named("WordArt", &s.text)),
                ShapeKind::TextBox => ("shape", named("Text box", &s.text)),
                _ => ("shape", named("Shape", &s.text)),
            };
            put(s.id, kind, name, &s.anchor, hash(s, 0));
            turned.push((s.id, s.rotation, edge(s)));
        }
        for i in &sh.images {
            let key = hash(&(i.anchor, i.data.len(), &i.alt), i.data.as_ptr() as u64);
            put(i.id, "image", named("Picture", &i.alt), &i.anchor, key);
        }
        for c in &sh.charts {
            let title = c.title.clone().unwrap_or_default();
            let data = gridcraft_chart::resolve(wb, si, c);
            put(
                c.id,
                "chart",
                named("Chart", &title),
                &c.anchor,
                hash(&(c, data), 0),
            );
        }
        // These two follow the cells they are about.
        for s in &sh.slicers {
            put(
                s.id,
                "slicer",
                named("Slicer", &s.column),
                &s.anchor,
                hash(s, rev),
            );
        }
        for c in &sh.controls {
            put(
                c.id,
                "control",
                named("Control", &c.text),
                &c.anchor,
                hash(c, 0),
            );
        }
        for o in &mut out {
            if let Some((_, turn, edge)) = turned.iter().find(|t| t.0 == o.id) {
                let [x, y, w, h] = o.rect;
                let (sw, sh) = room(w, h, *turn);
                let (sw, sh) = (sw + edge * 2.0, sh + edge * 2.0);
                o.seen = [x + (w - sw) / 2.0, y + (h - sh) / 2.0, sw, sh];
            }
        }
        out
    }

    /// The object at a place on the sheet (from its start), if one is there.
    pub fn object_at(&self, x: f32, y: f32) -> Option<Object> {
        self.objects().into_iter().rev().find(|o| {
            let [l, t, w, h] = o.rect;
            // Lines are thin: near is enough.
            (l - 3.0..=l + w + 3.0).contains(&x) && (t - 3.0..=t + h + 3.0).contains(&y)
        })
    }

    /// What the engine calls an object: the slicers of PivotTables are
    /// shapes to it.
    pub(super) fn engine_kind(&self, o: &Object) -> &'static str {
        match self.pivot_slicer(o.id) {
            Some(_) => "shape",
            None => o.kind,
        }
    }

    /// Moves and sizes an object: from the sheet's start, from the top,
    /// width and height.
    pub fn place(&mut self, id: u32, rect: [f32; 4]) -> Result<()> {
        let kind = self
            .objects()
            .into_iter()
            .find(|o| o.id == id)
            .map(|o| self.engine_kind(&o))
            .ok_or_else(|| fail("It is no longer on the sheet."))?;
        let sh = self.sheet();
        let (x, y) = (f64::from(rect[0].max(0.0)), f64::from(rect[1].max(0.0)));
        let (row, col) = (sh.row_at(y), sh.col_at(x));
        let told = serde_json::json!({
            "kind": kind,
            "id": id,
            "at": super::at(row, col).a1(),
            "dx": x - sh.col_left(col),
            "dy": y - sh.row_top(row),
            "width": rect[2].max(1.0),
            "height": rect[3].max(1.0),
        });
        self.run("object.move", told)
            .map(|_| ())
            .map_err(crate::tools::plainly)
    }

    /// Draws with the pen: points from the sheet's start and top, and the
    /// pen's width in pixels.
    pub fn ink(&mut self, points: &[[f32; 2]], color: [u8; 3], width: f32) -> Result<()> {
        let [r, g, b] = color;
        self.run(
            "draw.stroke",
            serde_json::json!({
                "points": points,
                "color": format!("#{r:02X}{g:02X}{b:02X}"),
                "width": width,
            }),
        )
        .map(|_| ())
        .map_err(crate::tools::plainly)
    }

    /// Takes away the ink the rubber touches, if any.
    pub fn rub(&mut self, x: f32, y: f32, size: f32) -> Result<bool> {
        let sh = self.sheet();
        let hit = sh.shapes.iter().rfind(|s| {
            if s.kind != ShapeKind::Ink {
                return false;
            }
            let [left, top, ..] = from_start(sh, &s.anchor);
            let points: Vec<[f32; 2]> = s
                .text
                .split(';')
                .filter_map(|p| p.split_once(','))
                .filter_map(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]))
                .collect();
            let reach = size / 2.0 + wide(s) / 2.0;
            points
                .windows(2)
                .any(|l| far([x - left, y - top], l[0], l[1]) <= reach)
        });
        let Some(id) = hit.map(|s| s.id) else {
            return Ok(false);
        };
        self.remove(id).map(|()| true)
    }

    /// Takes an object off the sheet.
    pub fn remove(&mut self, id: u32) -> Result<()> {
        let kind = self.objects().into_iter().find(|o| o.id == id);
        let kind = kind.map_or("shape", |o| self.engine_kind(&o));
        self.run(
            "object.delete",
            serde_json::json!({ "kind": kind, "id": id }),
        )
        .map(|_| ())
        .map_err(crate::tools::plainly)
    }

    /// The words in a shape, a text box or an equation; none where there
    /// can be none.
    pub fn words(&self, id: u32) -> Option<String> {
        self.sheet()
            .shapes
            .iter()
            .find(|s| s.id == id)
            .filter(|s| {
                matches!(
                    s.kind,
                    ShapeKind::TextBox | ShapeKind::WordArt | ShapeKind::Equation
                )
            })
            .map(|s| s.text.clone())
    }

    /// Puts other words in a text box, a WordArt or an equation.
    pub fn set_words(&mut self, id: u32, text: &str) -> Result<()> {
        let kind = self.sheet().shapes.iter().find(|s| s.id == id);
        let (tool, told) = match kind.map(|s| s.kind) {
            Some(ShapeKind::Equation) => (
                "equation.edit",
                serde_json::json!({"id": id, "latex": text}),
            ),
            Some(ShapeKind::WordArt) => {
                ("wordArt.set", serde_json::json!({"id": id, "text": text}))
            }
            _ => ("shape.setText", serde_json::json!({"id": id, "text": text})),
        };
        self.run(tool, told)
            .map(|_| ())
            .map_err(crate::tools::plainly)
    }

    /// Presses inside a slicer or a control, at a place in it: picks the
    /// value there, presses the button, moves the slider. False when there
    /// is nothing to press.
    pub fn press(&mut self, id: u32, x: f32, y: f32) -> Result<bool> {
        let sh = self.sheet();
        if let Some(s) = sh.slicers.iter().find(|s| s.id == id) {
            let items = slicer::slicer_items(self.wb(), self.at(), s);
            let tiles = tiles(&s.anchor, s.columns, items);
            let hit = tiles.into_iter().find(|(r, ..)| {
                (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y)
            });
            let Some((_, value, _)) = hit else {
                return Ok(false);
            };
            self.run(
                "slicer.toggle",
                serde_json::json!({"slicer": id, "value": value}),
            )
            .map_err(crate::tools::plainly)?;
            return Ok(true);
        }
        if let Some(s) = sh.shapes.iter().find(|s| s.id == id)
            && let Some(own) = &s.format.pivot
        {
            let Some(Shown::Buttons(items)) = self.shown_by(own, s.anchor.width) else {
                return self.press_timeline(id, x, y);
            };
            let hit = (tiles(&s.anchor, own.columns, items).into_iter()).find(|(r, ..)| {
                (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y)
            });
            return hit.map_or(Ok(false), |(_, value, _)| self.press_pivot(id, &value));
        }
        let Some(c) = sh.controls.iter().find(|c| c.id == id).cloned() else {
            return Ok(false);
        };
        if c.kind == ControlKind::Button {
            self.run("control.press", serde_json::json!({ "id": id }))
                .map_err(crate::tools::plainly)?;
            return Ok(true);
        }
        let (along, whole, thick) = if c.horizontal {
            (x, c.anchor.width, c.anchor.height)
        } else {
            (y, c.anchor.height, c.anchor.width)
        };
        let step = i64::from(c.step.max(1));
        let now = i64::from(c.value);
        let value = if c.kind == ControlKind::Spin {
            // The first half of a standing one is the arrow up.
            let up = (along < whole / 2.0) != c.horizontal;
            if up { now + step } else { now - step }
        } else if along < thick {
            now - step
        } else if along > whole - thick {
            now + step
        } else {
            let share = (along - thick) / (whole - 2.0 * thick).max(1.0);
            i64::from(c.min) + (share * c.max.saturating_sub(c.min) as f32).round() as i64
        };
        let value = value.clamp(i64::from(c.min), i64::from(c.max));
        self.run(
            "control.setValue",
            serde_json::json!({"id": id, "value": value}),
        )
        .map_err(crate::tools::plainly)?;
        Ok(true)
    }

    /// Draws an object at `scale` pixels to the sheet's pixel, clear where
    /// the sheet shows through.
    pub fn draw_object(&self, id: u32, scale: f32) -> Option<Picture> {
        let (sh, si, wb) = (self.sheet(), self.at(), self.wb());
        let scale = scale.clamp(0.1, 8.0);
        if let Some(c) = sh.charts.iter().find(|c| c.id == id) {
            return self.draw_chart(c, scale);
        }
        if let Some(i) = sh.images.iter().find(|i| i.id == id) {
            let (w, h) = (i.anchor.width.max(1.0), i.anchor.height.max(1.0));
            let mut paper = Paper::default();
            paper.media.push(i.data.to_vec());
            paper.put(picture([0.0, 0.0, w, h]));
            return paper.draw(w, h, scale);
        }
        // Slicers in a sheet that runs from the right do too.
        let rtl = sh.right_to_left;
        if let Some(s) = sh.shapes.iter().find(|s| s.id == id) {
            if let Some(own) = &s.format.pivot {
                return match self.shown_by(own, s.anchor.width) {
                    Some(Shown::Timeline(t)) => {
                        draw_timeline(&s.anchor, &own.caption, &t, rtl, scale)
                    }
                    Some(Shown::Buttons(items)) => {
                        draw_slicer(&s.anchor, &own.caption, own.columns, items, rtl, scale)
                    }
                    None => draw_slicer(&s.anchor, &own.caption, 1, Vec::new(), rtl, scale),
                };
            }
            return self.draw_shape(s, scale);
        }
        if let Some(s) = sh.slicers.iter().find(|s| s.id == id) {
            let title = if s.caption.is_empty() {
                &s.column
            } else {
                &s.caption
            };
            let items = slicer::slicer_items(wb, si, s);
            return draw_slicer(&s.anchor, title, s.columns, items, rtl, scale);
        }
        sh.controls
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| draw_control(c, scale))
    }

    /// Puts pictures in the place of what the engine leaves off paper:
    /// slicers, timelines and controls. This is for a copy to print.
    pub(super) fn put_on_paper(&mut self) {
        let of_pivot = |s: &gridcraft_model::Shape| s.format.pivot.is_some();
        for at in 0..self.wb().sheets.len() {
            let sh = &self.wb().sheets[at];
            let shapes = sh.shapes.iter().filter(|s| of_pivot(s));
            let all: Vec<(u32, Anchor)> = (shapes.map(|s| (s.id, s.anchor)))
                .chain(sh.slicers.iter().map(|s| (s.id, s.anchor)))
                .chain(sh.controls.iter().map(|c| (c.id, c.anchor)))
                .collect();
            if all.is_empty() {
                continue;
            }
            self.go_to(at);
            if self.at() != at {
                continue;
            }
            let drawn: Vec<Image> = (all.into_iter())
                .filter_map(|(id, anchor)| {
                    let seen = self.draw_object(id, 3.0)?;
                    Some(Image {
                        id,
                        anchor,
                        data: Arc::new(seen.to_png()),
                        mime: "image/png".into(),
                        alt: String::new(),
                    })
                })
                .collect();
            let wb = self.s.doc_mut().ok().map(|d| Arc::make_mut(&mut d.wb));
            if let Some(sheet) = wb.and_then(|wb| wb.sheet_mut(at)) {
                sheet.shapes.retain(|s| !of_pivot(s));
                sheet.slicers.clear();
                sheet.controls.clear();
                sheet.images.extend(drawn);
            }
        }
    }

    pub(super) fn draw_chart(&self, c: &Chart, scale: f32) -> Option<Picture> {
        let (w, h) = (c.anchor.width.max(8.0), c.anchor.height.max(8.0));
        let data = gridcraft_chart::resolve(self.wb(), self.at(), c);
        let made = gridcraft_chart::render(c, &data, w, h, &Widths);
        prims(made, w, h, scale, [255, 255, 255, 255])
    }

    fn draw_shape(&self, s: &Shape, scale: f32) -> Option<Picture> {
        let wb = self.wb();
        let (w, h) = (s.anchor.width.max(1.0), s.anchor.height.max(1.0));
        let of = |c: Color| rgb(c, wb).map(solid);
        let fill = of(s.fill).filter(|_| !s.format.no_fill);
        let wide = wide(s);
        let line = of(s.line).filter(|_| !s.format.no_line).map(|c| (c, wide));
        let mut paper = Paper::default();
        // The line's own half stays inside the picture.
        let inside = line.map_or(0.0, |l| l.1 / 2.0).min(w / 2.0).min(h / 2.0);
        let rect = [inside, inside, w - 2.0 * inside, h - 2.0 * inside];
        let ends = |from: [f32; 2], to: [f32; 2]| {
            format!("M {} {} L {} {}", from[0], from[1], to[0], to[1])
        };
        match s.kind {
            ShapeKind::Equation => {
                let ink = of(s.line).unwrap_or([0, 0, 0, 255]);
                match s.math.get(&s.text) {
                    Some(Ok(list)) => paper.equation(list, w, h, ink),
                    _ => paper.put(Drawn {
                        xfrm: Some(place([0.0, 0.0, w, h])),
                        fill: Some(Fill::None),
                        line: Some(DeckLine::none()),
                        text: Some(body(
                            &Words {
                                text: &s.text,
                                size: 13.0,
                                bold: false,
                                italic: false,
                                font: Some("Consolas"),
                                color: ink,
                            },
                            Align::Left,
                            Hold::Top,
                            true,
                        )),
                        ..Drawn::default()
                    }),
                }
                return paper.turned(w, h, s.rotation, scale);
            }
            ShapeKind::Ink => {
                let edge = edge(s);
                let points: Vec<[f32; 2]> = s
                    .text
                    .split(';')
                    .filter_map(|p| {
                        let (x, y) = p.split_once(',')?;
                        let (x, y): (f32, f32) = (x.parse().ok()?, y.parse().ok()?);
                        Some([x + edge, y + edge])
                    })
                    .collect();
                let color = of(s.line).unwrap_or([0, 0, 0, 255]);
                let made = vec![Prim::Line {
                    pts: points,
                    color,
                    width: wide.max(1.0),
                    dash: false,
                }];
                return prims(made, w + edge * 2.0, h + edge * 2.0, scale, [0; 4]);
            }
            ShapeKind::Icon => {
                let ink = fill.unwrap_or([0, 0, 0, 255]);
                let icon = icons::find(icon_of(&s.text)).or_else(|| icons::find("star"))?;
                paper.put(Drawn {
                    xfrm: Some(place([0.0, 0.0, w, h])),
                    geom: Geom::Custom {
                        paths: vec![CustomPath {
                            w: icons::VIEW,
                            h: icons::VIEW,
                            d: icons::path_data(icon.name)?,
                            ..CustomPath::default()
                        }],
                    },
                    fill: Some(Fill::None),
                    line: Some(DeckLine::solid(
                        colored(ink),
                        icons::stroke_width(icon, f64::from(w), f64::from(h)),
                    )),
                    ..Drawn::default()
                });
                return paper.turned(w, h, s.rotation, scale);
            }
            ShapeKind::Line | ShapeKind::Arrow => {
                let l = line.unwrap_or((fill.unwrap_or([0, 0, 0, 255]), wide));
                paper.path([w, h], ends([0.0, 0.0], [w, h]), None, Some(l));
                if s.kind == ShapeKind::Arrow {
                    let angle = h.atan2(w);
                    let long = (8.0 + 2.0 * l.1).min(w.hypot(h));
                    let back = |turn: f32| {
                        [
                            w - long * (angle + turn).cos(),
                            h - long * (angle + turn).sin(),
                        ]
                    };
                    let (a, b) = (back(0.4), back(-0.4));
                    let d = format!("M {w} {h} L {} {} L {} {} Z", a[0], a[1], b[0], b[1]);
                    paper.path([w, h], d, Some(l.0), None);
                }
            }
            ShapeKind::Ellipse => paper.form("ellipse", rect, fill, line),
            ShapeKind::Triangle => paper.form("triangle", rect, fill, line),
            ShapeKind::RoundedRectangle => paper.form("roundRect", rect, fill, line),
            ShapeKind::WordArt => {}
            _ => paper.form("rect", rect, fill, line),
        }
        if !s.text.is_empty() {
            let f = &s.format;
            let own = s.kind == ShapeKind::TextBox;
            let align = match f.align {
                Some(ShapeTextAlign::Left) => Align::Left,
                Some(ShapeTextAlign::Center) => Align::Center,
                Some(ShapeTextAlign::Right) => Align::Right,
                None if own && super::cells::is_rtl(&s.text) => Align::Right,
                None if own => Align::Left,
                None => Align::Center,
            };
            let hold = match f.anchor {
                Some(ShapeTextAnchor::Top) => Hold::Top,
                Some(ShapeTextAnchor::Middle) => Hold::Middle,
                Some(ShapeTextAnchor::Bottom) => Hold::Bottom,
                None if own => Hold::Top,
                None => Hold::Middle,
            };
            let color = f.text_color.and_then(of).unwrap_or([0, 0, 0, 255]);
            let words = Words {
                text: &s.text,
                size: f.font_size.unwrap_or(11.0).clamp(1.0, 400.0) * 4.0 / 3.0,
                bold: f.bold,
                italic: f.italic,
                font: f.font.as_deref(),
                color,
            };
            let mut text = body(&words, align, hold, s.kind != ShapeKind::WordArt);
            for r in text.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                if let Some((c, w)) = f.text_outline
                    && let Some(c) = of(c)
                {
                    r.props.outline = Some(DeckLine::solid(colored(c), f64::from(w) * 4.0 / 3.0));
                }
                if let Some(c) = f.text_shadow.and_then(of) {
                    r.props.shadow = Some(Shadow {
                        color: colored(c),
                        blur: 1.0,
                        dist: f64::from(words.size) * 0.08,
                        dir: 45.0,
                        inner: false,
                        sx: 1.0,
                        sy: 1.0,
                        kx: 0.0,
                        ky: 0.0,
                        align: String::new(),
                        rotate_with_shape: true,
                    });
                }
            }
            paper.put(Drawn {
                xfrm: Some(place([4.0, 3.0, (w - 8.0).max(1.0), (h - 6.0).max(1.0)])),
                fill: Some(Fill::None),
                line: Some(DeckLine::none()),
                text: Some(text),
                ..Drawn::default()
            });
        }
        paper.turned(w, h, s.rotation, scale)
    }

    /// The small charts in the cells of a block, with the cell each is in.
    pub fn small_charts(&self, block: Area, scale: f32) -> Vec<((u32, u32), Picture)> {
        let (sh, si, wb) = (self.sheet(), self.at(), self.wb());
        let seen = range(block);
        let mut out = Vec::new();
        for s in sh.sparklines.iter().filter(|s| seen.contains(s.cell)) {
            let (w, h) = (sh.col_width(s.cell.col), sh.row_height(s.cell.row));
            if w < 4.0 || h < 4.0 {
                continue;
            }
            let found = gridcraft_engine::calc::evaluate(wb, si, s.cell, &s.source);
            let values: Vec<Option<f64>> = match found {
                gridcraft_core::Value::Array(a) => {
                    a.iter().take(10_000).map(|v| v.as_f64()).collect()
                }
                v => vec![v.as_f64()],
            };
            let c = solid(rgb(s.color, wb).unwrap_or([0x15, 0x60, 0x82]));
            let mut made = gridcraft_chart::render_sparkline(s.kind, &values, c, s.markers, w, h);
            if sh.right_to_left {
                for p in &mut made {
                    match p {
                        Prim::Rect { x, w: wide, .. } => *x = w - *x - *wide,
                        Prim::Line { pts, .. } => pts.iter_mut().for_each(|p| p[0] = w - p[0]),
                        Prim::Circle { cx, .. } => *cx = w - *cx,
                        _ => {}
                    }
                }
            }
            if let Some(p) = prims(made, w, h, scale, [0; 4]) {
                out.push(((s.cell.row, s.cell.col), p));
            }
        }
        out
    }

    /// The pictures that fill cells of a block, with the cell each is in and
    /// its file's bytes.
    pub fn cell_pictures(&self, block: Area) -> Vec<((u32, u32), Vec<u8>)> {
        let seen = range(block);
        self.sheet()
            .cell_pictures
            .iter()
            .filter(|(c, _)| seen.contains(**c))
            .map(|(c, p)| ((c.row, c.col), p.data.to_vec()))
            .collect()
    }

    /// The comment threads of the sheet: the cell, and each entry with who
    /// wrote it.
    pub fn comments(&self) -> Vec<((u32, u32), Entries)> {
        self.sheet()
            .comments
            .iter()
            .map(|(c, m)| {
                let mut said = vec![(m.author.clone(), m.text.clone())];
                said.extend(m.replies.iter().cloned());
                ((c.row, c.col), said)
            })
            .collect()
    }

    /// The comments that stay open on the sheet: those told to, or all.
    pub fn open_notes(&self) -> Vec<Note> {
        let sheet = self.sheet();
        let all = self.s.show_all_notes;
        sheet
            .comments
            .iter()
            .filter(|(_, m)| all || m.visible)
            .map(|(c, m)| {
                // Excel gives sizes in points.
                let size = m.note_box.and_then(|b| b.size_pt);
                let px = |v: f64| (v as f32 * 4.0 / 3.0).clamp(24.0, 1200.0);
                Note {
                    cell: (c.row, c.col),
                    size: size.map_or((144.0, 80.0), |(w, h)| (px(w), px(h))),
                }
            })
            .collect()
    }
}

/// How far a point is from a line between two others.
fn far(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// A picture filling a place; its bytes are the first of the paper's.
fn picture(rect: [f32; 4]) -> Drawn {
    Drawn {
        xfrm: Some(place(rect)),
        kind: DrawnKind::Picture {
            fill: PictureFill::default(),
        },
        ..Drawn::default()
    }
}

impl Paper {
    fn equation(&mut self, list: &gridcraft_engine::math::MathList, w: f32, h: f32, ink: [u8; 4]) {
        let s = equation::fit_scale(list, w, h);
        if !s.is_finite() || s <= 0.01 {
            return;
        }
        let x0 = (w - list.width * s) / 2.0;
        let y0 = (h - list.total_height() * s) / 2.0;
        let of = |c: Option<[u8; 3]>| c.map_or(ink, solid);
        for item in &list.items {
            match item {
                Item::Glyph(g) => {
                    let text = g.ch.to_string();
                    let large = matches!(g.face, gridcraft_engine::math::Face::Large(_));
                    let size = if large {
                        (g.height + g.depth) * s
                    } else {
                        g.size * s
                    };
                    // The line's middle is a third of the size over its foot.
                    let middle = if large {
                        y0 + (g.y - (g.height - g.depth) / 2.0) * s
                    } else {
                        y0 + g.y * s - size * 0.27
                    };
                    self.words(
                        [x0 + (g.x + g.width / 2.0) * s, middle],
                        &Words {
                            text: &text,
                            size,
                            bold: g.face.is_bold(),
                            italic: g.face.is_italic(),
                            font: Some("Cambria Math"),
                            color: of(g.color),
                        },
                        HAlign::Center,
                        VAlign::Middle,
                        0.0,
                    );
                }
                Item::Rule(r) => self.form(
                    "rect",
                    [
                        x0 + r.x * s,
                        y0 + r.y * s,
                        r.width * s,
                        (r.height * s).max(0.6),
                    ],
                    Some(of(r.color)),
                    None,
                ),
                Item::Path(p) => {
                    let at =
                        |x: f32, y: f32| format!("{} {}", x0 + (p.x + x) * s, y0 + (p.y + y) * s);
                    let d: Vec<String> = p
                        .commands
                        .iter()
                        .map(|c| match *c {
                            PathCmd::MoveTo(x, y) => format!("M {}", at(x, y)),
                            PathCmd::LineTo(x, y) => format!("L {}", at(x, y)),
                            PathCmd::QuadTo(a, b, x, y) => format!("Q {} {}", at(a, b), at(x, y)),
                            PathCmd::CubicTo(a, b, c, d, x, y) => {
                                format!("C {} {} {}", at(a, b), at(c, d), at(x, y))
                            }
                            PathCmd::Close => "Z".into(),
                        })
                        .collect();
                    let c = of(p.color);
                    let (fill, line) = if p.fill {
                        (Some(c), None)
                    } else {
                        (None, Some((c, 0.04 * s)))
                    };
                    self.path([w, h], d.join(" "), fill, line);
                }
            }
        }
    }
}

/// The icon the app has for one of GridCraft's names.
fn icon_of(name: &str) -> &str {
    match name {
        "close" => "x",
        "chart" | "table" => "chart-column",
        "line chart" | "scatter" => "trending-up",
        "pie chart" => "chart-pie",
        "sum" | "calculator" => "plus",
        "comment" | "note" => "message-circle",
        "picture" => "image",
        "book" => "bookmark",
        "pen" | "text" => "file-text",
        "share" => "share-2",
        "home" => "house",
        "save" => "download",
        "validation" => "circle-check",
        name => name,
    }
}

const GREEN: [u8; 4] = [0x10, 0x7C, 0x41, 255];
const GREY: [u8; 4] = [0x8A, 0x8A, 0x8A, 255];
const PALE: [u8; 4] = [0xF3, 0xF3, 0xF3, 255];
const WHITE: [u8; 4] = [255; 4];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// Where each value of a slicer is, inside it, from the side the sheet
/// begins with.
fn tiles(a: &Anchor, columns: u32, items: Vec<(String, bool)>) -> Vec<([f32; 4], String, bool)> {
    let across = columns.clamp(1, 20) as usize;
    let wide = (a.width - 12.0) / across as f32;
    items
        .into_iter()
        .enumerate()
        .map(|(i, (value, on))| {
            let (col, row) = ((i % across) as f32, (i / across) as f32);
            let rect = [6.0 + col * wide, 32.0 + row * 26.0, wide - 4.0, 22.0];
            (rect, value, on)
        })
        .filter(|(r, ..)| r[1] + r[3] <= a.height)
        .collect()
}

/// The box of a slicer or timeline with its title.
fn slicer_box(w: f32, h: f32, title: &str) -> Paper {
    let mut p = Paper::default();
    p.form(
        "rect",
        [0.5, 0.5, w - 1.0, h - 1.0],
        Some(WHITE),
        Some((GREY, 1.0)),
    );
    label(
        &mut p,
        title,
        [0.0, 4.0, w, 24.0],
        (13.0, true, BLACK),
        None,
    );
    p
}

/// Words in a part of a slicer: their size, whether they are bold, and
/// their colour. They begin where their language does unless told.
fn label(
    p: &mut Paper,
    text: &str,
    rect: [f32; 4],
    (size, bold, color): (f32, bool, [u8; 4]),
    align: Option<Align>,
) {
    let words = Words {
        text,
        size,
        bold,
        italic: false,
        font: None,
        color,
    };
    let own = if super::cells::is_rtl(text) {
        Align::Right
    } else {
        Align::Left
    };
    p.put(Drawn {
        xfrm: Some(place([
            rect[0] + 6.0,
            rect[1],
            (rect[2] - 12.0).max(1.0),
            rect[3],
        ])),
        fill: Some(Fill::None),
        line: Some(DeckLine::none()),
        text: Some(body(&words, align.unwrap_or(own), Hold::Middle, false)),
        ..Drawn::default()
    });
}

/// The same place counted from the other side, where the sheet runs from
/// the right.
fn turned_over(rect: [f32; 4], w: f32, rtl: bool) -> [f32; 4] {
    let x = if rtl { w - rect[0] - rect[2] } else { rect[0] };
    [x, rect[1], rect[2], rect[3]]
}

fn draw_slicer(
    a: &Anchor,
    title: &str,
    columns: u32,
    items: Vec<(String, bool)>,
    rtl: bool,
    scale: f32,
) -> Option<Picture> {
    let (w, h) = (a.width.max(20.0), a.height.max(20.0));
    let mut p = slicer_box(w, h, title);
    for (rect, value, on) in tiles(a, columns, items) {
        let rect = turned_over(rect, w, rtl);
        let (back, ink) = if on { (GREEN, WHITE) } else { (PALE, BLACK) };
        p.form("roundRect", rect, Some(back), None);
        label(&mut p, &value, rect, (13.0, false, ink), None);
    }
    p.draw(w, h, scale)
}

fn draw_timeline(a: &Anchor, title: &str, t: &Timeline, rtl: bool, scale: f32) -> Option<Picture> {
    let (w, h) = (a.width.max(20.0), a.height.max(20.0));
    let mut p = slicer_box(w, h, title);
    let side = if rtl { Align::Right } else { Align::Left };
    let small = (11.0, false, BLACK);
    let (top, high) = track(h);
    label(&mut p, &t.period, [0.0, 24.0, w, 16.0], small, Some(side));
    for (x, own, over, on) in &t.steps {
        let over_at = turned_over([*x, top - 34.0, 2.0 * STEP_WIDTH, 16.0], w, rtl);
        if !over.is_empty() {
            label(&mut p, over, over_at, (11.0, true, GREY), Some(side));
        }
        let own_at = turned_over([*x - 4.0, top - 19.0, STEP_WIDTH + 8.0, 16.0], w, rtl);
        label(&mut p, own, own_at, small, Some(Align::Center));
        let bar = turned_over([x + 1.0, top, STEP_WIDTH - 2.0, high], w, rtl);
        p.form("rect", bar, Some(if *on { GREEN } else { PALE }), None);
    }
    let end = t.steps.last().map_or(0.0, |s| s.0) + STEP_WIDTH;
    let start = t.steps.first().map_or(0.0, |s| s.0);
    for (there, x, back) in [(t.more.0, start - 16.0, true), (t.more.1, end + 6.0, false)] {
        if there {
            let at = turned_over([x, top + high / 2.0 - 6.0, 10.0, 12.0], w, rtl);
            let (l, r) = (at[0], at[0] + at[2]);
            let (tip, foot) = if back != rtl { (l, r) } else { (r, l) };
            let (y, mid) = (at[1], at[1] + at[3] / 2.0);
            let d = format!("M {foot} {y} L {tip} {mid} L {foot} {} Z", y + at[3]);
            p.path([w, h], d, Some(BLACK), None);
        }
    }
    p.draw(w, h, scale)
}

fn draw_control(c: &FormControl, scale: f32) -> Option<Picture> {
    let (w, h) = (c.anchor.width.max(8.0), c.anchor.height.max(8.0));
    let mut p = Paper::default();
    p.form(
        "roundRect",
        [0.5, 0.5, w - 1.0, h - 1.0],
        Some(PALE),
        Some((GREY, 1.0)),
    );
    let arrow = |p: &mut Paper, at: [f32; 2], turn: f64, size: f32| {
        let mut x = place([at[0] - size / 2.0, at[1] - size / 2.0, size, size * 0.8]);
        x.rot = turn;
        p.put(Drawn {
            xfrm: Some(x),
            geom: Geom::preset("triangle"),
            fill: Some(Fill::solid(colored(BLACK))),
            line: Some(DeckLine::none()),
            ..Drawn::default()
        });
    };
    match c.kind {
        ControlKind::Button => {
            let text = if c.text.is_empty() { "Button" } else { &c.text };
            let words = Words {
                text,
                size: 14.0,
                bold: false,
                italic: false,
                font: None,
                color: BLACK,
            };
            p.words(
                [w / 2.0, h / 2.0],
                &words,
                HAlign::Center,
                VAlign::Middle,
                0.0,
            );
        }
        ControlKind::Spin | ControlKind::Slider => {
            let thick = if c.horizontal { h } else { w };
            let end = if c.kind == ControlKind::Spin {
                if c.horizontal { w / 4.0 } else { h / 4.0 }
            } else {
                thick / 2.0
            };
            let size = (thick * 0.4).clamp(4.0, 12.0);
            if c.horizontal {
                arrow(&mut p, [end, h / 2.0], 270.0, size);
                arrow(&mut p, [w - end, h / 2.0], 90.0, size);
            } else {
                arrow(&mut p, [w / 2.0, end], 0.0, size);
                arrow(&mut p, [w / 2.0, h - end], 180.0, size);
            }
            if c.kind == ControlKind::Slider {
                let whole = if c.horizontal { w } else { h };
                let share = c.value.saturating_sub(c.min) as f32
                    / c.max.saturating_sub(c.min).max(1) as f32;
                let at = thick + share.clamp(0.0, 1.0) * (whole - 2.0 * thick - 10.0).max(0.0);
                let grip = if c.horizontal {
                    [at, 2.0, 10.0, h - 4.0]
                } else {
                    [2.0, at, w - 4.0, 10.0]
                };
                p.form("rect", grip, Some(GREY), None);
            }
        }
    }
    p.draw(w, h, scale)
}
