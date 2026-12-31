//! The pictures and drawn shapes of a page, and changing them.
//!
//! [`read`] lists what a page shows beside its text. Places are in points on
//! the page as it is seen, from its top left corner. [`change`] writes a file
//! with some of the things changed; what is not named stays byte for byte
//! what it was.

mod carry;

use std::collections::HashSet;

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};

use super::drawing::{
    Drawing, Item, Kind, Matrix, Names, Point, SAME, UNIT, Written, around, at, back, cut, num,
    nums, then,
};
use super::tokens::{Piece, Reader};
use crate::structure::{fail, load, write};
use crate::{Document, PdfError, Result};

pub(super) use carry::each_reference;
pub use carry::{Drawn, Lifted};

/// What a thing on a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThingKind {
    /// A picture made of pixels.
    Picture,
    /// Lines or an area.
    Shape,
    /// Several things the file draws as one.
    Group,
}

/// Something on a page that is not text.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    /// What it is.
    pub kind: ThingKind,
    /// The corners of what is seen of it: top left, top right, bottom right,
    /// bottom left, turned as it is turned.
    pub frame: [[f32; 2]; 4],
    /// The box around that: left, top, right, bottom.
    pub bounds: [f32; 4],
    /// The outline of a shape, to find it by.
    pub lines: Vec<Vec<[f32; 2]>>,
    /// Whether the area of a shape is painted, and with what, when that is
    /// one plain colour.
    pub fill: Option<Option<[u8; 3]>>,
    /// The same for its line.
    pub stroke: Option<Option<[u8; 3]>>,
    /// Thickness of its line, in points.
    pub width: f32,
    /// How much it covers what is below it: 1 for all, 0 for nothing.
    pub cover: f32,
    /// Width and height of a picture in pixels.
    pub pixels: Option<(u32, u32)>,
    /// Some of it is cut away.
    pub cut: bool,
    /// Why it cannot be changed.
    pub locked: Option<String>,
    /// Which of the things painted on the page it is.
    item: usize,
}

/// The things of a page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Things {
    /// Width and height of the page as it is seen, in points.
    pub size: (f32, f32),
    /// From the lowest to the one on top.
    pub list: Vec<Thing>,
}

/// What is to be done with a thing.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Move, size and turn it: `x' = a x + c y + e`, `y' = b x + d y + f`.
    Place([f64; 6]),
    /// Leave it and put one like it over everything else, placed so.
    Copy([f64; 6]),
    /// Cut parts of what is seen away: from the left, top, right and bottom,
    /// each a part of the whole.
    Crop([f32; 4]),
    /// Show what was cut away again.
    Whole,
    /// How much it covers what is below it (see [`Thing::cover`]).
    Cover(f32),
    /// Paint the area of a shape, or leave it empty.
    Fill(Option<[u8; 3]>),
    /// Draw the line of a shape, or leave it out.
    Stroke(Option<[u8; 3]>),
    /// Thickness of the line, in points.
    Width(f32),
    /// Take it off the page.
    Delete,
    /// Put this picture file in its place.
    Replace(Vec<u8>),
    /// Over everything else.
    Front,
    /// Under everything else.
    Back,
    /// Over the next thing or text that lies on it.
    Forward,
    /// Under the next thing or text that it lies on.
    Backward,
    /// Make a group the things it is made of.
    Apart,
}

/// A page's drawing with all that is needed to read and write it.
pub(super) struct Sheet {
    pub(super) id: ObjectId,
    /// The page as it is seen, in points from its top left, to the page's own
    /// numbers.
    to_page: Matrix,
    size: (f64, f64),
    pub(super) resources: Dictionary,
    pub(super) drawing: Drawing,
}

fn unreadable() -> PdfError {
    PdfError::Invalid("the drawing of this page cannot be read for certain".into())
}

pub(crate) fn page_id(doc: &lopdf::Document, page: usize) -> Result<ObjectId> {
    let pages = doc.get_pages();
    let id = u32::try_from(page).ok().and_then(|p| pages.get(&p));
    id.copied().ok_or(PdfError::NoSuchPage {
        page,
        pages: pages.len(),
    })
}

/// The page's drawing as one piece.
pub(crate) fn content(doc: &lopdf::Document, id: ObjectId) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for part in doc.get_page_contents(id) {
        let Some(Ok(stream)) = doc.objects.get(&part).map(Object::as_stream) else {
            continue;
        };
        let plain = if stream.dict.has(b"Filter") {
            stream.decompressed_content().map_err(|_| unreadable())?
        } else {
            stream.content.clone()
        };
        out.extend_from_slice(&plain);
        out.push(b'\n');
    }
    Ok(out)
}

/// The names a page can use, its own copy.
pub(crate) fn resources(doc: &lopdf::Document, id: ObjectId) -> Dictionary {
    let found = crate::forms::inherited(doc, id, b"Resources");
    let mut out = (found.and_then(|o| o.as_dict().ok())).map_or_else(Dictionary::new, Clone::clone);
    for (_, list) in out.iter_mut() {
        if let Ok((_, o)) = doc.dereference(list)
            && o.as_dict().is_ok()
        {
            *list = o.clone();
        }
    }
    out
}

/// The page as it is seen, in points from its top left, to the page's own
/// numbers; and its width and height as seen.
pub(crate) fn seen_page(doc: &lopdf::Document, id: ObjectId) -> Result<(Matrix, (f64, f64))> {
    let frame = crate::forms::page_frame(doc, id)?;
    let (w, h) = frame.visible();
    let point = |x: f32, y: f32| {
        let (x, y) = frame.to_page(x, h - y);
        [f64::from(x), f64::from(y)]
    };
    let (o, x, y) = (point(0.0, 0.0), point(1.0, 0.0), point(0.0, 1.0));
    // Steps of one point along the page's own axes.
    let step = |a: f64, b: f64| (a - b).round();
    let to_page = [
        step(x[0], o[0]),
        step(x[1], o[1]),
        step(y[0], o[0]),
        step(y[1], o[1]),
        o[0],
        o[1],
    ];
    Ok((to_page, (f64::from(w), f64::from(h))))
}

impl Sheet {
    pub(super) fn read(doc: &lopdf::Document, page: usize) -> Result<Sheet> {
        let id = page_id(doc, page)?;
        let (to_page, size) = seen_page(doc, id)?;
        let mut resources = resources(doc, id);
        let mut data = content(doc, id)?;
        // Things that were put away while the engine wrote the page.
        loop {
            let names = Names {
                doc,
                resources: &resources,
            };
            let drawing = Drawing::read(data, &names).ok_or_else(unreadable)?;
            let mut held = Vec::new();
            for item in &drawing.items {
                if let Kind::Form(name) = &item.kind
                    && let Some(form) = names.get(b"XObject", name)
                    && let Ok(form) = form.as_stream()
                    && form.dict.has(HELD)
                {
                    held.push((item.range, form));
                }
            }
            if held.is_empty() {
                return Ok(Sheet {
                    id,
                    to_page,
                    size,
                    resources,
                    drawing,
                });
            }
            let mut parts = Vec::new();
            let mut own = resources.clone();
            for (range, form) in held {
                parts.push((range, inside(doc, form, &mut own)?));
            }
            data = drawing.with(parts, b"");
            resources = own;
        }
    }

    fn names<'a>(&'a self, doc: &'a lopdf::Document) -> Names<'a> {
        Names {
            doc,
            resources: &self.resources,
        }
    }

    /// What is seen of an item: its corners in its own turn, whether the clip
    /// takes some of it away. `None` when nothing is seen.
    fn seen(&self, item: &Item) -> Option<([Point; 4], bool)> {
        let from_page = back(&self.to_page)?;
        let state = item.state();
        let sheet = UNIT.map(|p| at(&self.to_page, [p[0] * self.size.0, p[1] * self.size.1]));
        let open = state.open.clone();
        let mut points: Vec<Point> = item.lines.iter().flatten().copied().collect();
        if item.kind == Kind::Shading {
            points = open.clone().unwrap_or_else(|| sheet.to_vec());
        }
        let m = then(&state.matrix, &from_page);
        // Which way its own upper edge runs, made to be nearly level.
        let edge = match (&item.kind, &item.lines[..]) {
            (Kind::Path, [line]) if matches!(line.len(), 2 | 4 | 5) => {
                let (a, b) = (at(&from_page, line[0]), at(&from_page, line[1]));
                [b[0] - a[0], b[1] - a[1]]
            }
            (Kind::Path | Kind::Shading | Kind::Text, _) => [1.0, 0.0],
            _ => [m[0], m[1]],
        };
        let angle = level(edge[1].atan2(edge[0]));
        let mut cuts = false;
        if let Some(open) = &open {
            let [l, b, r, t] = around(&points)?;
            let all = [[l, b], [r, b], [r, t], [l, t]];
            // Straight boxes are compared by themselves, others by the box
            // around them.
            let whole = if points.len() == 4 { &points[..] } else { &all };
            let left = cut(whole, open);
            let [a, c, d, e] = around(&left)?;
            let inner = (points.iter()).all(|p| near(*p, &left));
            if !inner {
                cuts = (a - l).abs() + (c - b).abs() + (d - r).abs() + (e - t).abs() > 0.05
                    || points.len() == 4;
                points = left;
            }
        }
        if item.stroked {
            let half = item.line_width() / 2.0;
            points = (points.iter())
                .flat_map(|p| {
                    UNIT.map(|u| {
                        [
                            p[0] + (2.0 * u[0] - 1.0) * half,
                            p[1] + (2.0 * u[1] - 1.0) * half,
                        ]
                    })
                })
                .collect();
        }
        let (sin, cos) = angle.sin_cos();
        let own: Vec<Point> = (points.iter())
            .map(|p| at(&from_page, *p))
            .map(|p| [p[0] * cos + p[1] * sin, p[1] * cos - p[0] * sin])
            .collect();
        let [l, t, r, b] = around(&own)?;
        let corner = |x: f64, y: f64| [x * cos - y * sin, x * sin + y * cos];
        let frame = [corner(l, t), corner(r, t), corner(r, b), corner(l, b)];
        // On the page at all?
        let [l, t, r, b] = around(&frame)?;
        let on = r > 0.0 && b > 0.0 && l < self.size.0 && t < self.size.1;
        on.then_some((frame, cuts))
    }

    /// A shape as large as the page: its paper, not a thing on it.
    fn paper(&self, item: &Item) -> bool {
        let from_page = back(&self.to_page).unwrap_or(SAME);
        let points: Vec<Point> = (item.lines.iter().flatten())
            .map(|p| at(&from_page, *p))
            .collect();
        item.kind == Kind::Path
            && item.filled
            && around(&points).is_some_and(|[l, t, r, b]| {
                let (w, h) = (0.02 * self.size.0, 0.02 * self.size.1);
                l < w && t < h && r > self.size.0 - w && b > self.size.1 - h
            })
    }

    fn things(&self, doc: &lopdf::Document) -> Things {
        let names = self.names(doc);
        let from_page = back(&self.to_page).unwrap_or(SAME);
        let mut out = Things {
            size: (self.size.0 as f32, self.size.1 as f32),
            list: Vec::new(),
        };
        for (n, item) in self.drawing.items.iter().enumerate() {
            let kind = match item.kind {
                Kind::Text => continue,
                Kind::Picture(_) | Kind::Inline => ThingKind::Picture,
                Kind::Form(_) => ThingKind::Group,
                Kind::Path | Kind::Shading => ThingKind::Shape,
            };
            if self.paper(item) {
                continue;
            }
            // Paper over a scan belongs to the scan.
            if let Kind::Picture(name) = &item.kind
                && let Some(picture) = names.get(b"XObject", name)
                && (picture.as_stream()).is_ok_and(|p| p.dict.has(crate::retype::PAPER))
            {
                continue;
            }
            // Headers and backgrounds have their own tool.
            if let Kind::Form(name) = &item.kind
                && let Some(form) = names.get(b"XObject", name)
                && (form.as_stream()).is_ok_and(|f| f.dict.has(crate::furniture::MARK))
            {
                continue;
            }
            let Some((frame, cut)) = self.seen(item) else {
                continue;
            };
            let state = item.state();
            let small = |p: Point| [p[0] as f32, p[1] as f32];
            let mut lines = Vec::new();
            if item.kind == Kind::Path && !cut {
                lines = (item.lines.iter())
                    .map(|l| l.iter().map(|p| small(at(&from_page, *p))).collect())
                    .collect();
            }
            let pixels = match &item.kind {
                Kind::Picture(name) => (names.get(b"XObject", name))
                    .and_then(|o| o.as_stream().ok())
                    .and_then(|s| {
                        let side = |key: &[u8]| {
                            let v = names.follow(s.dict.get(key).ok()?).as_i64().ok()?;
                            u32::try_from(v).ok()
                        };
                        Some((side(b"Width")?, side(b"Height")?))
                    }),
                _ => None,
            };
            let [l, t, r, b] = around(&frame).unwrap_or_default();
            out.list.push(Thing {
                kind,
                frame: frame.map(small),
                bounds: [l as f32, t as f32, r as f32, b as f32],
                lines,
                fill: item.filled.then_some(state.fill.color),
                stroke: item.stroked.then_some(state.stroke.color),
                width: item.line_width() as f32,
                cover: if item.stroked && !item.filled {
                    state.cover.1 as f32
                } else {
                    state.cover.0 as f32
                },
                pixels,
                cut,
                locked: (item.stuck || item.levels.iter().any(|l| l.by_text)).then(|| {
                    "this is drawn among letters and cannot be changed by itself".to_string()
                }),
                item: n,
            });
        }
        out
    }

    /// Gives the page the drawing `data` and the names it uses.
    pub(super) fn put(self, doc: &mut lopdf::Document, data: Vec<u8>) -> Result<Sheet> {
        let Sheet {
            id,
            to_page,
            size,
            resources,
            ..
        } = self;
        let names = Names {
            doc,
            resources: &resources,
        };
        let drawing = Drawing::read(data, &names).ok_or_else(unreadable)?;
        let mut stream = Stream::new(dictionary! {}, drawing.data.clone());
        stream.compress().map_err(fail)?;
        let stream = doc.add_object(stream);
        let page = (doc.get_object_mut(id))
            .and_then(Object::as_dict_mut)
            .map_err(fail)?;
        page.set("Contents", Object::Reference(stream));
        page.set("Resources", resources.clone());
        Ok(Sheet {
            id,
            to_page,
            size,
            resources,
            drawing,
        })
    }

    /// A form that draws an item as the page does, and is opened again when
    /// the things of a page are read.
    fn form_of(&self, item: &Item) -> Option<Stream> {
        let body = self.drawing.alone(item, &Written::default())?;
        let used = names_in(&body);
        let mut own = self.resources.clone();
        for (_, list) in own.iter_mut() {
            if let Ok(d) = list.as_dict_mut() {
                let not: Vec<Vec<u8>> = (d.iter())
                    .map(|(k, _)| k.clone())
                    .filter(|k| !used.contains(k))
                    .collect();
                for k in not {
                    d.remove(&k);
                }
            }
        }
        let corners = [[0.0, 0.0], [self.size.0, self.size.1]];
        let [l, b, r, t] = around(&corners.map(|p| at(&self.to_page, p))).unwrap_or_default();
        let mut dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => own,
            "BBox" => [l, b, r, t].map(|v| Object::Real(v as f32)).to_vec(),
        };
        dict.set(HELD, true);
        Some(Stream::new(dict, body))
    }

    /// Adds something to name in the drawing, under a free name.
    fn name(&mut self, kind: &str, what: Object) -> String {
        add_name(&mut self.resources, kind.as_bytes(), "Hc", what)
    }
}

impl Item {
    /// The thickness of its line on the page.
    fn line_width(&self) -> f64 {
        let m = self.state().matrix;
        if !self.stroked {
            return 0.0;
        }
        self.state().width * (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
    }
}

/// An angle turned by quarters until it is nearly level.
fn level(angle: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    let a = (angle + FRAC_PI_4).rem_euclid(FRAC_PI_2) - FRAC_PI_4;
    if a.abs() < 1e-4 { 0.0 } else { a }
}

/// Whether a point is inside a shape without dents, or nearly.
fn near(p: Point, shape: &[Point]) -> bool {
    let Some([l, b, r, t]) = around(shape) else {
        return false;
    };
    let edge = 0.02;
    if p[0] < l - edge || p[0] > r + edge || p[1] < b - edge || p[1] > t + edge {
        return false;
    }
    let mut way = 0.0_f64;
    for (i, a) in shape.iter().enumerate() {
        let c = shape[(i + 1) % shape.len()];
        let (x, y) = (c[0] - a[0], c[1] - a[1]);
        let long = x.hypot(y);
        if long < 1e-9 {
            continue;
        }
        let off = (x * (p[1] - a[1]) - y * (p[0] - a[0])) / long;
        if off.abs() < edge {
            continue;
        }
        if way * off < 0.0 {
            return false;
        }
        way = off;
    }
    true
}

/// Marks a form that holds something the engine would lose.
const HELD: &[u8] = b"HypercubeHeld";

fn add_name(resources: &mut Dictionary, kind: &[u8], stem: &str, what: Object) -> String {
    if resources.get(kind).and_then(Object::as_dict).is_err() {
        resources.set(kind, Dictionary::new());
    }
    let list = (resources.get_mut(kind))
        .and_then(Object::as_dict_mut)
        .expect("it was just made");
    let name = (1..)
        .map(|n| format!("{stem}{n}"))
        .find(|n| !list.has(n.as_bytes()))
        .expect("there is always a free number");
    list.set(name.as_bytes(), what);
    name
}

/// What a form draws, for the page that shows it: its names are taken into
/// `resources`, under other names where the page has its own.
pub(super) fn inside(
    doc: &lopdf::Document,
    form: &Stream,
    resources: &mut Dictionary,
) -> Result<Vec<u8>> {
    let data = if form.dict.has(b"Filter") {
        form.decompressed_content().map_err(|_| unreadable())?
    } else {
        form.content.clone()
    };
    let follow = |o: &Object| {
        doc.dereference(o)
            .map_or_else(|_| o.clone(), |(_, o)| o.clone())
    };
    let own = match form.dict.get(b"Resources").map(follow) {
        Ok(Object::Dictionary(d)) => d,
        // It uses those of the page.
        _ => return Ok(data),
    };
    let mut changed: Vec<(Vec<u8>, Vec<u8>, String)> = Vec::new();
    for (kind, list) in own.iter() {
        let Object::Dictionary(list) = follow(list) else {
            continue;
        };
        for (name, what) in list.iter() {
            let there = (resources.get(kind).and_then(Object::as_dict))
                .ok()
                .and_then(|d| d.get(name).ok());
            match there {
                Some(o) if o == what => {}
                Some(_) => {
                    let new = add_name(resources, kind, "Hc", what.clone());
                    changed.push((kind.clone(), name.clone(), new));
                }
                None => {
                    if resources.get(kind).and_then(Object::as_dict).is_err() {
                        resources.set(kind.clone(), Dictionary::new());
                    }
                    if let Ok(d) = resources.get_mut(kind).and_then(Object::as_dict_mut) {
                        d.set(name.clone(), what.clone());
                    }
                }
            }
        }
    }
    renamed(&data, &changed)
}

/// A drawing with other names for some things, and without the marks that say
/// what its parts are: they count from the form's own beginning.
fn renamed(data: &[u8], changed: &[(Vec<u8>, Vec<u8>, String)]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut copied = 0;
    let mut reader = Reader::new(data);
    let mut names: Vec<((usize, usize), Vec<u8>)> = Vec::new();
    let mut from = None;
    let mut marks: Vec<bool> = Vec::new();
    let mut deep = 0_i32;
    while let Some((place, piece)) = reader.next() {
        let start = *from.get_or_insert(place);
        let word = &data[place..reader.at];
        match word {
            b"<<" => deep += 1,
            b">>" => deep -= 1,
            _ => {}
        }
        if let Piece::Name(n) = piece {
            names.push(((place, reader.at), n));
            continue;
        }
        if piece != Piece::Operator || deep > 0 || matches!(word, b"true" | b"false" | b"null") {
            continue;
        }
        let kind: &[u8] = match word {
            b"Do" => b"XObject",
            b"gs" => b"ExtGState",
            b"Tf" => b"Font",
            b"cs" | b"CS" | b"ID" => b"ColorSpace",
            b"scn" | b"SCN" => b"Pattern",
            b"sh" => b"Shading",
            b"BDC" | b"DP" => b"Properties",
            _ => b"",
        };
        let layer = names.first().is_some_and(|(_, n)| n == b"OC");
        let gone = match word {
            b"BDC" | b"BMC" => {
                marks.push(layer);
                !layer
            }
            b"EMC" => !marks.pop().unwrap_or(false),
            b"MP" | b"DP" => true,
            _ => false,
        };
        if gone {
            out.extend_from_slice(&data[copied..start]);
            copied = reader.at;
        } else {
            for ((a, b), name) in &names {
                let new = (changed.iter()).find(|(k, was, _)| k == kind && was == name);
                if let Some((_, _, new)) = new {
                    out.extend_from_slice(&data[copied..*a]);
                    out.push(b'/');
                    out.extend_from_slice(new.as_bytes());
                    copied = *b;
                }
            }
        }
        if word == b"ID" {
            reader.past_picture().ok_or_else(unreadable)?;
        }
        names.clear();
        from = None;
    }
    out.extend_from_slice(&data[copied..]);
    Ok(out)
}

/// The things of a page of a file that was read with [`parse`].
pub fn read(doc: &lopdf::Document, page: usize) -> Result<Things> {
    Ok(Sheet::read(doc, page)?.things(doc))
}

/// Reads a file for [`read`].
pub fn parse(bytes: &[u8]) -> Result<lopdf::Document> {
    load(bytes)
}

/// Changes things of a page, by their places in [`Things::list`]. Gives the
/// new file, and where the changed things are now in the list.
pub fn change(
    bytes: &[u8],
    page: usize,
    changes: &[(usize, Change)],
) -> Result<(Vec<u8>, Vec<usize>)> {
    let mut doc = load(bytes)?;
    let now = change_in(&mut doc, page, changes)?;
    Ok((write(&mut doc)?, now))
}

/// How a thing's place in the painting changes.
struct Moving {
    item: usize,
    body: Vec<u8>,
}

fn change_in(
    doc: &mut lopdf::Document,
    page: usize,
    changes: &[(usize, Change)],
) -> Result<Vec<usize>> {
    let mut sheet = Sheet::read(doc, page)?;
    let things = sheet.things(doc);
    let find = |n: usize| {
        let has = things.list.len();
        (things.list.get(n))
            .ok_or_else(|| PdfError::Invalid(format!("page {page} has {has} pictures and shapes")))
    };
    let chosen: HashSet<usize> = (changes.iter())
        .map(|(n, _)| find(*n).map(|t| t.item))
        .collect::<Result<_>>()?;
    let mut parts: Vec<((usize, usize), Vec<u8>)> = Vec::new();
    // What goes over everything else, and how many things that is.
    let (mut last, mut on_top) = (Vec::new(), 0);
    // Which items the changed ones are afterwards: those that stay by their
    // number, those on top counted from the end.
    let mut stay: Vec<usize> = Vec::new();
    let mut gone: Vec<Vec<u8>> = Vec::new();
    let mut moving: Vec<Moving> = Vec::new();
    let cannot = || PdfError::Invalid("this cannot be changed by itself".into());
    let mut order: Vec<&(usize, Change)> = changes.iter().collect();
    order.sort_by_key(|(n, _)| *n);
    for (n, change) in order {
        let thing = find(*n)?;
        if let Some(why) = &thing.locked {
            return Err(PdfError::Invalid(why.clone()));
        }
        let item = sheet.drawing.items[thing.item].clone();
        let state = item.state().clone();
        let range = item.range;
        let own = sheet.drawing.own(&item);
        let rest = sheet.drawing.rest(&item);
        let frame = thing.frame.map(|p| p.map(f64::from));
        // In its place, with other settings. Those among it hold for it as
        // well, so they come before it.
        let first = sheet.drawing.settings_among(&item);
        let set = |before: &str, own: &[u8]| {
            [
                &first[..],
                b" q ",
                before.as_bytes(),
                b" ",
                own,
                b" Q ",
                &rest,
            ]
            .concat()
        };
        let apart = |how: &Written| -> Result<Vec<u8>> {
            let body = sheet.drawing.alone(&item, how).ok_or_else(cannot)?;
            let mut out = sheet.drawing.outside(&item, &body).ok_or_else(cannot)?;
            out.extend_from_slice(&rest);
            Ok(out)
        };
        let shape = |what: &str| match item.kind {
            Kind::Path => Ok(()),
            _ => Err(PdfError::Invalid(format!("only a drawn shape has {what}"))),
        };
        let new = match change {
            Change::Place(m) => {
                let from_page = back(&sheet.to_page).ok_or_else(cannot)?;
                let moved = then(&then(&from_page, m), &sheet.to_page);
                if back(&moved).is_none() {
                    return Err(PdfError::Invalid("a thing cannot be made that flat".into()));
                }
                let path = (item.kind == Kind::Path)
                    .then(|| sheet.drawing.path_moved(&item, &moved))
                    .flatten();
                if state.clipped() || item.kind == Kind::Shading {
                    apart(&Written {
                        moved: Some(moved),
                        instead: path.map(|p| (state.matrix, p)),
                        ..Written::default()
                    })?
                } else if let Some(path) = path {
                    set("", &path)
                } else {
                    let own_way = back(&state.matrix).ok_or_else(cannot)?;
                    let by = then(&then(&state.matrix, &moved), &own_way);
                    set(&format!("{}cm", nums(&by)), &own)
                }
            }
            Change::Copy(m) => {
                let from_page = back(&sheet.to_page).ok_or_else(cannot)?;
                let moved = Some(then(&then(&from_page, m), &sheet.to_page));
                let how = Written {
                    moved,
                    ..Written::default()
                };
                last.extend_from_slice(&sheet.drawing.alone(&item, &how).ok_or_else(cannot)?);
                on_top += 1;
                continue;
            }
            Change::Crop([l, t, r, b]) => {
                let [l, t, r, b] = [l, t, r, b].map(|v| f64::from(v.clamp(0.0, 1.0)));
                if l + r > 0.99 || t + b > 0.99 {
                    return Err(PdfError::Invalid("nothing would be left of it".into()));
                }
                let crop = [[l, t], [1.0 - r, t], [1.0 - r, 1.0 - b], [l, 1.0 - b]];
                apart(&Written {
                    crop: Some(crop.map(|p| at(&sheet.to_page, inner(&frame, p))).to_vec()),
                    ..Written::default()
                })?
            }
            Change::Whole => apart(&Written {
                whole: true,
                ..Written::default()
            })?,
            Change::Cover(v) => {
                let v = num(f64::from(v.clamp(0.0, 1.0)));
                let gs = dictionary! {
                    "Type" => "ExtGState",
                    "ca" => Object::Real(v.parse().unwrap_or(1.0)),
                    "CA" => Object::Real(v.parse().unwrap_or(1.0)),
                };
                let name = sheet.name("ExtGState", Object::Dictionary(gs));
                set(&format!("/{name} gs"), &own)
            }
            Change::Fill(color) => {
                shape("an area")?;
                let own = painted(&own, color.is_some(), item.stroked)?;
                set(&color.map_or_else(String::new, |c| ink(c) + "rg"), &own)
            }
            Change::Stroke(color) => {
                shape("a line")?;
                let own = painted(&own, item.filled, color.is_some())?;
                set(&color.map_or_else(String::new, |c| ink(c) + "RG"), &own)
            }
            Change::Width(w) => {
                shape("a line")?;
                let m = state.matrix;
                let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt().max(1e-9);
                set(&format!("{} w", num(f64::from(w.max(0.0)) / scale)), &own)
            }
            Change::Delete => {
                if let Kind::Picture(name) | Kind::Form(name) = &item.kind {
                    gone.push(name.clone());
                }
                parts.push((range, rest));
                continue;
            }
            Change::Replace(file) => {
                let (picture, (w, h)) = embed(doc, file)?;
                let name = sheet.name("XObject", Object::Reference(picture));
                if let Kind::Picture(name) | Kind::Form(name) = &item.kind {
                    gone.push(name.clone());
                }
                let fit = fitted(&frame, w / h);
                let page = fit.map(|p| at(&sheet.to_page, p));
                apart_of(
                    &sheet,
                    &item,
                    &rest,
                    &Written {
                        whole: true,
                        instead: Some((onto(&page), format!("/{name} Do").into_bytes())),
                        ..Written::default()
                    },
                )?
            }
            Change::Front | Change::Back | Change::Forward | Change::Backward => {
                let body = (sheet.drawing.alone(&item, &Written::default())).ok_or_else(cannot)?;
                moving.push(Moving {
                    item: thing.item,
                    body,
                });
                parts.push((range, rest));
                continue;
            }
            Change::Apart => {
                let Kind::Form(name) = &item.kind else {
                    return Err(PdfError::Invalid("this is one thing already".into()));
                };
                if state.mask || state.cover != (1.0, 1.0) {
                    return Err(PdfError::Invalid(
                        "this group is transparent as a whole and cannot be taken apart".into(),
                    ));
                }
                let form = (sheet.names(doc).get(b"XObject", name))
                    .and_then(|o| o.as_stream().ok())
                    .cloned()
                    .ok_or_else(unreadable)?;
                gone.push(name.clone());
                opened(doc, &form, &mut sheet.resources)?
            }
        };
        stay.push(thing.item);
        parts.push((range, new));
    }

    // Things that go over or under others.
    let boxes: Vec<Option<[f64; 4]>> = (sheet.drawing.items.iter())
        .map(|i| sheet.seen(i).and_then(|(f, _)| around(&f)))
        .collect();
    let mut placed: Vec<(usize, usize)> = Vec::new();
    for m in &moving {
        let kind = (changes.iter())
            .find(|(n, _)| things.list[*n].item == m.item)
            .map(|(_, c)| c);
        let touches = |j: &usize| {
            !chosen.contains(j)
                && !sheet.drawing.items[*j].stuck
                && boxes[m.item]
                    .zip(boxes[*j])
                    .is_some_and(|(a, b)| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3])
                && !sheet.paper(&sheet.drawing.items[*j])
        };
        let count = sheet.drawing.items.len();
        let (target, over) = match kind {
            Some(Change::Front) => {
                last.extend_from_slice(&m.body);
                on_top += 1;
                continue;
            }
            Some(Change::Back) => {
                let lowest = (0..count)
                    .find(|j| !chosen.contains(j) && !sheet.paper(&sheet.drawing.items[*j]));
                match lowest {
                    Some(j) => (j, false),
                    None => {
                        last.extend_from_slice(&m.body);
                        on_top += 1;
                        continue;
                    }
                }
            }
            Some(Change::Forward) => match (m.item + 1..count).find(touches) {
                Some(j) => (j, true),
                None => return Err(PdfError::Invalid("nothing lies over it".into())),
            },
            _ => match (0..m.item).rev().find(touches) {
                Some(j) => (j, false),
                None => return Err(PdfError::Invalid("nothing lies under it".into())),
            },
        };
        let beside = &sheet.drawing.items[target];
        let mut out = (sheet.drawing.outside(beside, &m.body)).ok_or_else(cannot)?;
        let place = if over { beside.range.1 } else { beside.range.0 };
        if over {
            out.extend_from_slice(&sheet.drawing.rest(beside));
        }
        placed.push((target, usize::from(over)));
        parts.push(((place, place), out));
    }

    // Where each of them is then.
    let out_of: Vec<usize> = (changes.iter())
        .filter(|(_, c)| {
            matches!(
                c,
                Change::Delete | Change::Front | Change::Back | Change::Forward | Change::Backward
            )
        })
        .map(|(n, _)| things.list[*n].item)
        .collect();
    let before = |i: usize| {
        i - out_of.iter().filter(|o| **o < i).count()
            + placed.iter().filter(|(t, over)| t + over <= i).count()
    };
    let mut now: Vec<usize> = stay.iter().map(|i| before(*i)).collect();
    for (k, (t, over)) in placed.iter().enumerate() {
        let same = placed[..k].iter().filter(|p| **p == (*t, *over)).count();
        let earlier = (placed.iter()).filter(|(u, o)| u + o < t + over).count();
        now.push(t + over - out_of.iter().filter(|o| **o < t + over).count() + earlier + same);
    }

    let data = sheet.drawing.with(parts, &last);
    let mut sheet = sheet.put(doc, data)?;
    let count = sheet.drawing.items.len();
    now.extend(count.saturating_sub(on_top)..count);
    if !gone.is_empty() {
        let used = names_in(&sheet.drawing.data);
        if let Ok(list) = (sheet.resources.get_mut(b"XObject")).and_then(Object::as_dict_mut) {
            for name in gone.iter().filter(|n| !used.contains(*n)) {
                list.remove(name);
            }
        }
        let data = sheet.drawing.data.clone();
        sheet = sheet.put(doc, data)?;
    }
    // Nothing that was taken off a page stays in the file unseen.
    doc.prune_objects();
    let things = sheet.things(doc);
    Ok((things.list.iter().enumerate())
        .filter(|(_, t)| now.contains(&t.item))
        .map(|(n, _)| n)
        .collect())
}

fn apart_of(sheet: &Sheet, item: &Item, rest: &[u8], how: &Written) -> Result<Vec<u8>> {
    let cannot = || PdfError::Invalid("this cannot be changed by itself".into());
    let body = sheet.drawing.alone(item, how).ok_or_else(cannot)?;
    let mut out = sheet.drawing.outside(item, &body).ok_or_else(cannot)?;
    out.extend_from_slice(rest);
    Ok(out)
}

/// What a form draws, as part of the page.
fn opened(doc: &lopdf::Document, form: &Stream, own: &mut Dictionary) -> Result<Vec<u8>> {
    let list = |key: &[u8]| -> Vec<f64> {
        let Ok(o) = form.dict.get(key) else {
            return Vec::new();
        };
        let list = doc.dereference(o).ok().and_then(|(_, o)| o.as_array().ok());
        (list.into_iter().flatten())
            .filter_map(|o| doc.dereference(o).ok()?.1.as_float().ok())
            .map(f64::from)
            .collect()
    };
    let mut out = b"q\n".to_vec();
    if let m @ [_, _, _, _, _, _] = &list(b"Matrix")[..] {
        out.extend_from_slice(format!("{}cm\n", nums(m)).as_bytes());
    }
    if let [a, b, c, d] = list(b"BBox")[..] {
        let clip = nums(&[a, b, c - a, d - b]);
        out.extend_from_slice(format!("{clip}re W n\n").as_bytes());
    }
    let data = inside(doc, form, own)?;
    let names = Names {
        doc,
        resources: own,
    };
    let drawing = Drawing::read(data, &names).ok_or_else(unreadable)?;
    out.extend_from_slice(&drawing.with(Vec::new(), b""));
    out.extend_from_slice(b"Q");
    Ok(out)
}

pub(super) fn names_in(data: &[u8]) -> HashSet<Vec<u8>> {
    let mut reader = Reader::new(data);
    let mut out = HashSet::new();
    while let Some((at, piece)) = reader.next() {
        match piece {
            Piece::Name(n) => {
                out.insert(n);
            }
            Piece::Operator if &data[at..reader.at] == b"ID" && reader.past_picture().is_none() => {
                break;
            }
            _ => {}
        }
    }
    out
}

fn ink(c: [u8; 3]) -> String {
    nums(&c.map(|v| f64::from(v) / 255.0))
}

/// The operators of a path with another way to paint it.
fn painted(own: &[u8], fill: bool, stroke: bool) -> Result<Vec<u8>> {
    let from = (own.iter().rposition(|b| b.is_ascii_alphabetic())).ok_or_else(unreadable)?;
    let (path, word) = own.split_at(from);
    let odd = word.contains(&b'*');
    let close = matches!(word[0], b's' | b'b');
    let new = match (fill, stroke) {
        (true, true) => "B",
        (true, false) => "f",
        (false, true) => "S",
        (false, false) => {
            return Err(PdfError::Invalid(
                "a shape needs a line or a filled area; delete it instead".into(),
            ));
        }
    };
    let mut out = path.to_vec();
    if close {
        out.extend_from_slice(b"h ");
    }
    out.extend_from_slice(new.as_bytes());
    if odd && fill {
        out.push(b'*');
    }
    Ok(out)
}

/// A place in a frame given as parts of its sides.
fn inner(frame: &[Point; 4], p: Point) -> Point {
    let [o, x, _, y] = frame;
    [0, 1].map(|i| o[i] + p[0] * (x[i] - o[i]) + p[1] * (y[i] - o[i]))
}

/// The largest frame of a shape (width to height) in the middle of `frame`.
fn fitted(frame: &[Point; 4], ratio: f64) -> [Point; 4] {
    let long = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]).max(1e-6);
    let own = long(frame[0], frame[1]) / long(frame[0], frame[3]);
    let (w, h) = if ratio > own {
        (1.0, own / ratio)
    } else {
        (ratio / own, 1.0)
    };
    let (l, t) = ((1.0 - w) / 2.0, (1.0 - h) / 2.0);
    [[l, t], [l + w, t], [l + w, t + h], [l, t + h]].map(|p| inner(frame, p))
}

/// The matrix that puts a picture on a frame of the page.
fn onto([top, _, right, low]: &[Point; 4]) -> Matrix {
    [
        right[0] - low[0],
        right[1] - low[1],
        top[0] - low[0],
        top[1] - low[1],
        low[0],
        low[1],
    ]
}

/// Puts a picture file into the PDF. Gives it, and its size in pixels.
pub(crate) fn embed(doc: &mut lopdf::Document, file: &[u8]) -> Result<(ObjectId, (f64, f64))> {
    let bad = |e: image::ImageError| PdfError::Invalid(format!("not a picture: {e}"));
    let ((w, h), turned) = crate::edit::upright_size(file).map_err(bad)?;
    let size = (f64::from(w.max(1)), f64::from(h.max(1)));
    let dict = |space: &str| {
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => i64::from(w), "Height" => i64::from(h),
            "ColorSpace" => Object::Name(space.as_bytes().to_vec()), "BitsPerComponent" => 8,
        }
    };
    // A photo stays as the camera packed it.
    if !turned && let Some(space) = jpeg_space(file) {
        let mut dict = dict(space);
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let picture = Stream::new(dict, file.to_vec()).with_compression(false);
        return Ok((doc.add_object(picture), size));
    }
    let picture = crate::edit::upright(file).map_err(bad)?;
    let packed = |dict: Dictionary, data: Vec<u8>| -> Result<Stream> {
        let mut s = Stream::new(dict, data);
        s.compress().map_err(fail)?;
        Ok(s)
    };
    let mut own = dict("DeviceRGB");
    if picture.color().has_alpha() {
        let cover: Vec<u8> = picture.to_rgba8().pixels().map(|p| p.0[3]).collect();
        if cover.iter().any(|v| *v < 255) {
            let mask = packed(dict("DeviceGray"), cover)?;
            own.set("SMask", Object::Reference(doc.add_object(mask)));
        }
    }
    let data = packed(own, picture.to_rgb8().into_raw())?;
    Ok((doc.add_object(data), size))
}

/// The colours of a JPEG that every reader shows alike.
fn jpeg_space(file: &[u8]) -> Option<&'static str> {
    use image::{ColorType, ImageDecoder};
    if image::guess_format(file).ok()? != image::ImageFormat::Jpeg {
        return None;
    }
    let decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(file)).ok()?;
    // Four colours are told as three here, but the file has them all.
    let four = file
        .windows(2)
        .enumerate()
        .find_map(|(i, w)| matches!(w, [0xff, 0xc0..=0xc2]).then(|| file.get(i + 9).copied())?);
    match (decoder.color_type(), four) {
        (ColorType::L8, Some(1)) => Some("DeviceGray"),
        (ColorType::Rgb8, Some(3)) => Some("DeviceRGB"),
        _ => None,
    }
}

/// Puts a picture file on a page, over everything else: left, top, width and
/// height in points of the page as it is seen, or its own size in the middle
/// of the page. Gives the new file and which thing of the page it is.
pub fn add_picture(
    bytes: &[u8],
    page: usize,
    file: &[u8],
    place: Option<[f32; 4]>,
) -> Result<(Vec<u8>, usize)> {
    let mut doc = load(bytes)?;
    let place = add_picture_in(&mut doc, page, file, place)?;
    Ok((write(&mut doc)?, place))
}

fn add_picture_in(
    doc: &mut lopdf::Document,
    page: usize,
    file: &[u8],
    place: Option<[f32; 4]>,
) -> Result<usize> {
    let mut sheet = Sheet::read(doc, page)?;
    let (picture, (w, h)) = embed(doc, file)?;
    let name = sheet.name("XObject", Object::Reference(picture));
    let place = place.map(|p| p.map(f64::from)).unwrap_or_else(|| {
        // As large as 150 dots to an inch make it, but half the page at most.
        let (pw, ph) = sheet.size;
        let k = (72.0 / 150.0_f64).min(pw / 2.0 / w).min(ph / 2.0 / h);
        [(pw - w * k) / 2.0, (ph - h * k) / 2.0, w * k, h * k]
    });
    let [x, y, bw, bh] = place;
    if !(bw > 0.0 && bh > 0.0) {
        return Err(PdfError::Invalid("the area is off the page".into()));
    }
    let frame = [[x, y], [x + bw, y], [x + bw, y + bh], [x, y + bh]];
    let on = fitted(&frame, w / h).map(|p| at(&sheet.to_page, p));
    let last = format!("q {}cm /{name} Do Q\n", nums(&onto(&on)));
    let data = sheet.drawing.with(Vec::new(), last.as_bytes());
    let sheet = sheet.put(doc, data)?;
    let things = sheet.things(doc);
    if things.list.is_empty() {
        return Err(PdfError::Invalid("the area is off the page".into()));
    }
    Ok(things.list.len() - 1)
}

/// Lays pictures over a page, each on an area in parts of the visible page.
pub(crate) fn lay_pictures(
    doc: &mut lopdf::Document,
    page: usize,
    pictures: &[(ObjectId, [f32; 4])],
) -> Result<()> {
    let mut sheet = Sheet::read(doc, page)?;
    let mut last = String::new();
    for (picture, area) in pictures {
        let name = sheet.name("XObject", Object::Reference(*picture));
        let [l, t, r, b] = area.map(f64::from);
        let (w, h) = sheet.size;
        let frame =
            [[l, t], [r, t], [r, b], [l, b]].map(|p| at(&sheet.to_page, [p[0] * w, p[1] * h]));
        last += &format!("q {}cm /{name} Do Q\n", nums(&onto(&frame)));
    }
    let data = sheet.drawing.with(Vec::new(), last.as_bytes());
    sheet.put(doc, data).map(|_| ())
}

/// Turns the drawing of a page clockwise around the middle of the page.
pub(crate) fn turn_drawing(doc: &mut lopdf::Document, page: usize, degrees: f64) -> Result<()> {
    let sheet = Sheet::read(doc, page)?;
    let [x, y] = at(&sheet.to_page, [sheet.size.0 / 2.0, sheet.size.1 / 2.0]);
    let (s, c) = (-degrees).to_radians().sin_cos();
    let around = [c, s, -s, c, x - c * x + s * y, y - s * x - c * y];
    let mut data = format!("q {}cm\n", nums(&around)).into_bytes();
    data.extend(sheet.drawing.with(Vec::new(), b"Q\n"));
    sheet.put(doc, data).map(|_| ())
}

impl Document {
    /// The pictures and drawn shapes of a page.
    pub fn things(&self, page: usize) -> Result<Things> {
        read(&load(&self.to_bytes()?)?, page)
    }

    /// Changes pictures and shapes of a page (see [`change`]). Gives where
    /// they are in the list afterwards.
    pub fn change_things(
        &mut self,
        page: usize,
        changes: &[(usize, Change)],
    ) -> Result<Vec<usize>> {
        let (bytes, now) = change(&self.to_bytes()?, page, changes)?;
        *self = Document::from_bytes(bytes)?;
        Ok(now)
    }

    /// The picture of a page as a file, and the ending of its name.
    pub fn picture_file(&self, page: usize, thing: usize) -> Result<(Vec<u8>, &'static str)> {
        let doc = load(&self.to_bytes()?)?;
        let sheet = Sheet::read(&doc, page)?;
        let things = sheet.things(&doc);
        let found = (things.list.get(thing))
            .filter(|t| t.kind == ThingKind::Picture)
            .ok_or_else(|| PdfError::Invalid("this is not a picture".into()))?;
        // The engine unpacks it: from a page that has nothing else.
        let item = &sheet.drawing.items[found.item];
        let own = &sheet.drawing.data[item.range.0..item.range.1];
        let data = [&b"q 100 0 0 100 0 0 cm "[..], own, b" Q"].concat();
        let mut doc = doc.clone();
        sheet.put(&mut doc, data)?;
        let alone = Document::from_bytes(write(&mut doc)?)?;
        let p = alone.page(page)?;
        let mut out = None;
        for object in pdfium_render::prelude::PdfPageObjectsCommon::iter(p.objects()) {
            crate::extract::collect_images(&object, &mut |img| {
                out = crate::extract::image_file(img)?;
                Ok(())
            })?;
        }
        out.ok_or_else(|| {
            PdfError::Invalid("this picture is packed in a way that cannot be saved".into())
        })
    }

    /// Readies pages for the engine to write them anew: what it would lose
    /// or change goes into forms, which it keeps. They are opened again when
    /// the things of the page are read.
    pub(crate) fn hold(doc: &mut lopdf::Document, page: usize) -> Result<bool> {
        let Ok(mut sheet) = Sheet::read(doc, page) else {
            return Ok(false);
        };
        let mut parts = Vec::new();
        for n in sheet.drawing.fragile() {
            let item = &sheet.drawing.items[n];
            let Some(form) = sheet.form_of(item) else {
                continue;
            };
            let form = doc.add_object(form);
            let name = add_name(
                &mut sheet.resources,
                b"XObject",
                "Hc",
                Object::Reference(form),
            );
            let item = &sheet.drawing.items[n];
            let put = format!("q /{name} Do Q\n");
            let Some(mut out) = sheet.drawing.outside(item, put.as_bytes()) else {
                continue;
            };
            out.extend_from_slice(&sheet.drawing.rest(item));
            parts.push((item.range, out));
        }
        if parts.is_empty() {
            return Ok(false);
        }
        let data = sheet.drawing.with(parts, b"");
        sheet.put(doc, data)?;
        Ok(true)
    }
}
