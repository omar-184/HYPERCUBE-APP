//! Comments on the pages of a PDF: reading those of any program, adding,
//! answering, changing and deleting them.
//!
//! PDF calls them markup annotations. [`Comments`] keeps a file open while
//! its comments are worked on. Places are in points on the page as it is
//! seen, from its top left corner. Every comment written here brings its own
//! drawing, so that it looks the same in every reader.

pub(crate) mod letters;
mod look;
pub(crate) mod time;

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};

use crate::editor::drawing::{Matrix, Point, around, at, back, nums};
use crate::editor::things::{embed, page_id, seen_page};
use crate::forms::pdf_text;
use crate::structure::{fail, load, text_string, write};
use crate::{PdfError, Result};

/// What a comment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A see-through colour over words.
    Highlight,
    /// A line under words.
    Underline,
    /// A line through words.
    StrikeOut,
    /// A wavy line under words.
    Squiggly,
    /// A sign on the page whose words are read beside it.
    Note,
    /// Words in a box on the page.
    Text,
    /// Lines drawn by hand.
    Pen,
    /// The same, broad and see-through.
    Marker,
    /// A straight line.
    Line,
    /// A straight line with a head.
    Arrow,
    /// A rectangle.
    Box,
    /// An ellipse.
    Ellipse,
    /// An area with straight edges.
    Polygon,
    /// Several straight lines joined.
    Polyline,
    /// A rubber stamp or a picture used as one.
    Stamp,
    /// Anything else other programs make.
    Other,
}

impl Kind {
    /// The name `hc` uses.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Highlight => "highlight",
            Kind::Underline => "underline",
            Kind::StrikeOut => "strike",
            Kind::Squiggly => "squiggly",
            Kind::Note => "note",
            Kind::Text => "text",
            Kind::Pen => "pen",
            Kind::Marker => "marker",
            Kind::Line => "line",
            Kind::Arrow => "arrow",
            Kind::Box => "box",
            Kind::Ellipse => "ellipse",
            Kind::Polygon => "polygon",
            Kind::Polyline => "polyline",
            Kind::Stamp => "stamp",
            Kind::Other => "other",
        }
    }

    /// The kind with this name, of those that can be added.
    pub fn from_name(name: &str) -> Option<Kind> {
        use Kind::*;
        [
            Highlight, Underline, StrikeOut, Squiggly, Note, Text, Pen, Marker, Line, Arrow, Box,
            Ellipse, Polygon, Polyline, Stamp,
        ]
        .into_iter()
        .find(|k| k.name() == name)
    }

    /// It belongs to words of the page and stays with them.
    pub fn on_words(self) -> bool {
        use Kind::*;
        matches!(self, Highlight | Underline | StrikeOut | Squiggly)
    }

    fn pdf(self) -> &'static str {
        match self {
            Kind::Highlight => "Highlight",
            Kind::Underline => "Underline",
            Kind::StrikeOut => "StrikeOut",
            Kind::Squiggly => "Squiggly",
            Kind::Note | Kind::Other => "Text",
            Kind::Text => "FreeText",
            Kind::Pen | Kind::Marker => "Ink",
            Kind::Line | Kind::Arrow => "Line",
            Kind::Box => "Square",
            Kind::Ellipse => "Circle",
            Kind::Polygon => "Polygon",
            Kind::Polyline => "PolyLine",
            Kind::Stamp => "Stamp",
        }
    }
}

/// What the end of a line looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum End {
    /// Nothing.
    #[default]
    None,
    /// An arrow of two lines.
    Open,
    /// An arrow that is an area.
    Closed,
    /// The same two, pointing back.
    OpenBack,
    /// See [`End::OpenBack`].
    ClosedBack,
    /// A small circle.
    Circle,
    /// A small square.
    Square,
    /// A small square on its corner.
    Diamond,
    /// A line across.
    Butt,
    /// A slanted line across.
    Slash,
}

const ENDS: [(End, &str); 10] = [
    (End::None, "None"),
    (End::Open, "OpenArrow"),
    (End::Closed, "ClosedArrow"),
    (End::OpenBack, "ROpenArrow"),
    (End::ClosedBack, "RClosedArrow"),
    (End::Circle, "Circle"),
    (End::Square, "Square"),
    (End::Diamond, "Diamond"),
    (End::Butt, "Butt"),
    (End::Slash, "Slash"),
];

impl End {
    fn read(name: &Object) -> End {
        let name = name.as_name().unwrap_or(b"None");
        let found = ENDS.iter().find(|(_, n)| n.as_bytes() == name);
        found.map_or(End::None, |(e, _)| *e)
    }

    fn pdf(self) -> Object {
        let found = ENDS.iter().find(|(e, _)| *e == self);
        Object::Name(found.map_or("None", |(_, n)| n).as_bytes().to_vec())
    }

    fn is_arrow(self) -> bool {
        matches!(
            self,
            End::Open | End::Closed | End::OpenBack | End::ClosedBack
        )
    }
}

/// How a comment looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    /// Colour of its line and its words.
    pub color: [u8; 3],
    /// What its area is painted with.
    pub fill: Option<[u8; 3]>,
    /// Thickness of its line, in points; 0 for none.
    pub width: f32,
    /// How much it covers what is below it: 1 for all, 0 for nothing.
    pub cover: f32,
    /// Size of its words, in points.
    pub size: f32,
    /// What the line's two ends look like.
    pub ends: [End; 2],
    /// Lengths of the dashes and gaps the line is broken into.
    pub dash: Vec<f32>,
    /// How strongly its edge is drawn as a cloud, 0 for not at all.
    pub cloud: f32,
}

impl Style {
    /// How a new comment of a kind looks when nothing else is asked for.
    pub fn of(kind: Kind) -> Style {
        const RED: [u8; 3] = [220, 38, 38];
        let (color, width, cover) = match kind {
            Kind::Highlight => ([255, 220, 0], 0.0, 1.0),
            Kind::Marker => ([255, 220, 0], 14.0, 1.0),
            Kind::Underline | Kind::Squiggly => ([22, 140, 60], 1.0, 1.0),
            Kind::Note => ([255, 200, 0], 1.0, 1.0),
            Kind::Stamp => (RED, 0.0, 1.0),
            Kind::Text => (RED, 1.0, 1.0),
            _ => (RED, 2.0, 1.0),
        };
        let head = match kind {
            Kind::Arrow => End::Open,
            _ => End::None,
        };
        Style {
            color,
            fill: None,
            width,
            cover,
            size: 12.0,
            ends: [End::None, head],
            dash: Vec::new(),
            cloud: 0.0,
        }
    }
}

/// A comment of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    /// Page, from 1.
    pub page: usize,
    /// Its place among all that is attached to the page; it names the comment
    /// until something is deleted.
    pub at: usize,
    /// What it is.
    pub kind: Kind,
    /// The box around it: left, top, right, bottom.
    pub bounds: [f32; 4],
    /// Its points: the strokes of a pen, the corners of an area, the two ends
    /// of a line, or for words the corners of each stretch of them, from the
    /// top left on round.
    pub lines: Vec<Vec<[f32; 2]>>,
    /// Its words.
    pub text: String,
    /// Who made it, as the file tells.
    pub author: String,
    /// When it was made or last changed, in seconds since 1970.
    pub when: Option<i64>,
    /// How it looks.
    pub style: Style,
    /// The comment it answers.
    pub answers: Option<usize>,
    /// The comment it is one with, such as the sign that goes with words
    /// struck out.
    pub part_of: Option<usize>,
    /// What a reviewer said of it, as Acrobat writes it: "Accepted",
    /// "Rejected", "Cancelled", "Completed" or "Marked".
    pub state: Option<String>,
    /// Its colour and lines can be changed; a picture's cannot.
    pub looks: bool,
    /// It was locked by who made it.
    pub locked: bool,
    /// It is not shown on the page.
    pub hidden: bool,
}

/// A comment to be put on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    /// What it is.
    pub kind: Kind,
    /// Its points, as [`Comment::lines`] has them. A note needs one point; a
    /// box, an ellipse, words and a stamp need two corners.
    pub lines: Vec<Vec<[f32; 2]>>,
    /// Its words.
    pub text: String,
    /// How it looks.
    pub style: Style,
    /// A picture file, for a stamp.
    pub picture: Option<Vec<u8>>,
    /// Who makes it.
    pub author: String,
}

impl New {
    /// A comment with the usual look of its kind.
    pub fn of(kind: Kind, lines: Vec<Vec<[f32; 2]>>) -> New {
        New {
            kind,
            lines,
            text: String::new(),
            style: Style::of(kind),
            picture: None,
            author: String::new(),
        }
    }
}

/// What is to be done with a comment.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Move it by so much to the right and down.
    Move([f32; 2]),
    /// Fit it into this box: left, top, right, bottom.
    Size([f32; 4]),
    /// Give it other points.
    Points(Vec<Vec<[f32; 2]>>),
    /// Its colour.
    Color([u8; 3]),
    /// What its area is painted with.
    Fill(Option<[u8; 3]>),
    /// Thickness of its line, in points.
    Width(f32),
    /// See [`Style::cover`].
    Cover(f32),
    /// Size of its words.
    TextSize(f32),
    /// Its words.
    Text(String),
}

/// Width of a stamp for its height, so that these words fill it.
pub fn stamp_ratio(text: &str) -> f32 {
    look::stamp_ratio(text) as f32
}

/// Width and height a text box needs for a text that is not to break.
pub fn text_box(text: &str, style: &Style) -> (f32, f32) {
    let wide = look::text_width(text, style);
    (wide as f32, look::text_height(text, wide, style) as f32)
}

/// Height a text box needs for a text when it is this wide.
pub fn text_height(text: &str, wide: f32, style: &Style) -> f32 {
    look::text_height(text, f64::from(wide), style) as f32
}

/// A key of our own: the words a stamp was drawn from.
const WORDS: &[u8] = b"HypercubeStamp";
/// The mark of a highlighter's lines, as Acrobat has it.
const MARKER: &[u8] = b"InkHighlight";

const HIDDEN: i64 = 1 << 1;
const PRINT: i64 = 1 << 2;
const NO_VIEW: i64 = 1 << 5;
const READ_ONLY: i64 = 1 << 6;
const LOCKED: i64 = 1 << 7;

fn gone() -> PdfError {
    PdfError::Invalid("this comment is no longer there".into())
}

fn wide(p: [f32; 2]) -> Point {
    p.map(f64::from)
}

fn wide_all(lines: &[Vec<[f32; 2]>]) -> Vec<Vec<Point>> {
    (lines.iter())
        .map(|l| l.iter().map(|p| wide(*p)).collect())
        .collect()
}

fn thin(p: Point) -> [f32; 2] {
    p.map(|v| v as f32)
}

/// Reads parts of one annotation.
struct Read<'a> {
    doc: &'a lopdf::Document,
    dict: &'a Dictionary,
}

impl<'a> Read<'a> {
    fn get(&self, key: &[u8]) -> Option<&'a Object> {
        let o = self.dict.get(key).ok()?;
        self.doc.dereference(o).ok().map(|(_, o)| o)
    }

    fn sub(&self, key: &[u8]) -> Option<Read<'a>> {
        let dict = self.get(key)?.as_dict().ok()?;
        Some(Read { dict, ..*self })
    }

    fn numbers_of(&self, o: &Object) -> Vec<f64> {
        let list = o.as_array().map(Vec::as_slice).unwrap_or_default();
        (list.iter())
            .filter_map(|o| self.doc.dereference(o).ok()?.1.as_float().ok())
            .map(f64::from)
            .collect()
    }

    fn numbers(&self, key: &[u8]) -> Vec<f64> {
        self.get(key).map_or(Vec::new(), |o| self.numbers_of(o))
    }

    fn number(&self, key: &[u8]) -> Option<f64> {
        self.get(key)?.as_float().ok().map(f64::from)
    }

    fn whole(&self, key: &[u8]) -> i64 {
        self.get(key).and_then(|o| o.as_i64().ok()).unwrap_or(0)
    }

    fn name(&self, key: &[u8]) -> &'a [u8] {
        self.get(key)
            .and_then(|o| o.as_name().ok())
            .unwrap_or_default()
    }

    fn text(&self, key: &[u8]) -> Option<String> {
        match self.get(key)? {
            Object::String(s, _) => Some(text_string(s)),
            // Long rich text may be a stream.
            Object::Stream(s) => (s.decompressed_content().ok()).map(|c| text_string(&c)),
            _ => None,
        }
    }

    /// The colour of an entry; none for an empty one.
    fn color(&self, key: &[u8]) -> Option<[u8; 3]> {
        color_of(&self.numbers(key))
    }

    fn rect(&self) -> Option<[f64; 4]> {
        let r = self.numbers(b"Rect");
        let [a, b, c, d] = r[..] else { return None };
        Some([a.min(c), b.min(d), a.max(c), b.max(d)])
    }
}

fn color_of(v: &[f64]) -> Option<[u8; 3]> {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    match *v {
        [g] => Some([byte(g); 3]),
        [r, g, b] => Some([byte(r), byte(g), byte(b)]),
        [c, m, y, k] => Some([c, m, y].map(|v| byte((1.0 - v.min(1.0)) * (1.0 - k.min(1.0))))),
        _ => None,
    }
}

/// Size and colour of the letters from the line that tells them to a reader
/// ("0 0 1 rg /Helv 12 Tf").
fn letters_of(da: &str) -> (Option<f32>, Option<[u8; 3]>) {
    let words: Vec<&str> = da.split_whitespace().collect();
    let (mut size, mut color) = (None, None);
    for (i, word) in words.iter().enumerate() {
        let before = |n: usize| -> Vec<f64> {
            let from = i.saturating_sub(n);
            words[from..i]
                .iter()
                .filter_map(|w| w.parse().ok())
                .collect()
        };
        match *word {
            "Tf" => size = before(1).first().map(|v| *v as f32),
            "rg" => color = color_of(&before(3)),
            "g" => color = color_of(&before(1)),
            "k" => color = color_of(&before(4)),
            _ => {}
        }
    }
    (size.filter(|s| *s > 0.0), color)
}

/// The same from the way a web page tells it, as rich text has it: the last
/// one counts, which is nearest to the words.
fn letters_in(css: &str) -> (Option<f32>, Option<[u8; 3]>) {
    let color = css.rsplit("color:").find_map(|part| {
        let digits = part.trim_start().strip_prefix('#')?.get(..6)?;
        let v = u32::from_str_radix(digits, 16).ok()?;
        Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
    });
    let number = |part: &str| -> Option<f32> {
        let part = &part[..part.find("pt")?];
        let from = part.rfind(|c: char| !c.is_ascii_digit() && c != '.');
        part[from.map_or(0, |i| i + 1)..].parse().ok()
    };
    // "font-size:14.0pt", or all in one: "font: Arial 14.0pt; ...".
    let after = |what: &str| {
        let (_, rest) = css.rsplit_once(what)?;
        number(rest.split([';', '"', '>']).next()?)
    };
    let size = after("font-size:").or_else(|| after("font:"));
    (size.filter(|s| *s > 0.0), color)
}

/// Whether the drawing a comment has lets what is below it show through.
fn see_through(r: &Read) -> bool {
    (|| {
        let form = r.sub(b"AP")?.get(b"N")?.as_stream().ok()?;
        let form = Read {
            doc: r.doc,
            dict: &form.dict,
        };
        let states = form.sub(b"Resources")?.sub(b"ExtGState")?;
        Some(
            (states.dict.iter())
                .any(|(name, _)| (states.sub(name)).is_some_and(|s| s.name(b"BM") == b"Multiply")),
        )
    })()
    .unwrap_or(false)
}

/// Pairs of numbers as points seen.
fn points(v: &[f64], m: &Matrix) -> Vec<Point> {
    v.chunks_exact(2).map(|p| at(m, [p[0], p[1]])).collect()
}

/// The corners of one stretch of words, from its top left on round. Programs
/// write them in two ways, along each edge or round the box.
fn corners(p: [Point; 4]) -> Vec<Point> {
    let [mut a, mut b, mut c, mut d] = p;
    let step = |from: Point, to: Point| [to[0] - from[0], to[1] - from[1]];
    let (ab, cd) = (step(a, b), step(c, d));
    if ab[0] * cd[0] + ab[1] * cd[1] < 0.0 {
        (c, d) = (d, c);
    }
    // Now a to b and c to d go the same way; the upper edge comes first.
    let (ab, ac) = (step(a, b), step(a, c));
    if ab[0] * ac[1] - ab[1] * ac[0] < 0.0 {
        (a, b, c, d) = (c, d, a, b);
    }
    vec![a, b, d, c]
}

/// A box in the page's own numbers.
fn turned(b: [f64; 4], m: &Matrix) -> [f64; 4] {
    let two = [at(m, [b[0], b[1]]), at(m, [b[2], b[3]])];
    around(&two).unwrap_or_default()
}

/// A file whose comments are read and changed.
#[derive(Clone)]
pub struct Comments {
    doc: lopdf::Document,
}

impl Comments {
    /// Reads a file.
    pub fn open(bytes: &[u8]) -> Result<Comments> {
        Ok(Comments { doc: load(bytes)? })
    }

    /// The file with the changes.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        write(&mut self.doc)
    }

    /// Number of pages.
    pub fn pages(&self) -> usize {
        self.doc.get_pages().len()
    }

    /// Width and height of a page as it is seen.
    pub fn page_size(&self, page: usize) -> Result<(f32, f32)> {
        let (_, (w, h)) = seen_page(&self.doc, page_id(&self.doc, page)?)?;
        Ok((w as f32, h as f32))
    }

    /// Everything that is attached to a page.
    fn attached(&self, page: ObjectId) -> Vec<Object> {
        let list = (self.doc.get_dictionary(page).ok())
            .and_then(|p| p.get(b"Annots").ok())
            .and_then(|o| self.doc.dereference(o).ok())
            .and_then(|(_, o)| o.as_array().ok());
        list.cloned().unwrap_or_default()
    }

    fn attach(&mut self, page: ObjectId, list: Vec<Object>) -> Result<()> {
        let page = self.doc.get_dictionary_mut(page).map_err(fail)?;
        let old = page.get(b"Annots").ok();
        if let Some(id) = old.and_then(|o| o.as_reference().ok()) {
            self.doc.objects.insert(id, Object::Array(list));
        } else {
            page.set("Annots", Object::Array(list));
        }
        Ok(())
    }

    fn dict<'a>(&'a self, o: &'a Object) -> Option<&'a Dictionary> {
        self.doc.dereference(o).ok()?.1.as_dict().ok()
    }

    /// The comments of a page, answers included, from the lowest to the one
    /// on top.
    pub fn list(&self, page: usize) -> Result<Vec<Comment>> {
        let id = page_id(&self.doc, page)?;
        let (to_page, _) = seen_page(&self.doc, id)?;
        let seen = back(&to_page).ok_or_else(gone)?;
        let all = self.attached(id);
        let places: BTreeMap<ObjectId, usize> = (all.iter().enumerate())
            .filter_map(|(i, o)| Some((o.as_reference().ok()?, i)))
            .collect();
        let mut out = Vec::new();
        let mut states: Vec<(usize, Option<i64>, String)> = Vec::new();
        for (i, o) in all.iter().enumerate() {
            let Some(dict) = self.dict(o) else { continue };
            let r = Read {
                doc: &self.doc,
                dict,
            };
            let to = (dict.get(b"IRT").ok())
                .and_then(|o| o.as_reference().ok())
                .and_then(|id| places.get(&id).copied())
                .filter(|to| *to != i);
            if let Some(state) = r.text(b"State") {
                if let Some(to) = to {
                    states.push((to, r.text(b"M").and_then(|t| time::read(&t)), state));
                }
                continue;
            }
            if let Some(mut c) = read(&r, page, i, &seen) {
                if r.name(b"RT") == b"Group" {
                    c.part_of = to;
                } else {
                    c.answers = to;
                }
                out.push(c);
            }
        }
        // The newest word on a comment counts.
        states.sort_by_key(|(_, when, _)| *when);
        for (to, _, state) in states {
            if let Some(c) = out.iter_mut().find(|c| c.at == to) {
                c.state = (state != "None" && state != "Unmarked").then_some(state);
            }
        }
        // An answer to something that is not a comment stands for itself, and
        // so does one that answers itself in the end.
        let there: BTreeMap<usize, Option<usize>> = (out.iter())
            .map(|c| (c.at, c.answers.or(c.part_of)))
            .collect();
        for c in &mut out {
            let mut up = c.answers.or(c.part_of);
            let mut steps = 0;
            while let Some(n) = up {
                steps += 1;
                match there.get(&n) {
                    Some(next) if steps <= there.len() => up = *next,
                    _ => {
                        (c.answers, c.part_of) = (None, None);
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// The comments of all pages.
    pub fn all(&self) -> Result<Vec<Comment>> {
        let pages = self.pages();
        let mut out = Vec::new();
        for page in 1..=pages {
            crate::step(page - 1, pages)?;
            out.extend(self.list(page)?);
        }
        Ok(out)
    }

    /// One of the page's comments, and the page.
    fn one(&self, page: usize, n: usize) -> Result<(ObjectId, Matrix, Comment)> {
        let id = page_id(&self.doc, page)?;
        let (to_page, _) = seen_page(&self.doc, id)?;
        let found = self.list(page)?.into_iter().find(|c| c.at == n);
        Ok((id, to_page, found.ok_or_else(gone)?))
    }

    /// The object of something attached to a page; it becomes one of its own
    /// when it was written into the list.
    fn own(&mut self, page: ObjectId, n: usize) -> Result<ObjectId> {
        let mut all = self.attached(page);
        let o = all.get_mut(n).ok_or_else(gone)?;
        if let Ok(id) = o.as_reference() {
            return Ok(id);
        }
        let id = self.doc.add_object(o.clone());
        *o = Object::Reference(id);
        self.attach(page, all)?;
        Ok(id)
    }

    /// Puts a comment on a page, over the others. Gives its place.
    pub fn add(&mut self, page: usize, new: &New) -> Result<usize> {
        let id = page_id(&self.doc, page)?;
        let (to_page, _) = seen_page(&self.doc, id)?;
        let points = new.lines.iter().flatten().count();
        let enough = match new.kind {
            Kind::Note | Kind::Pen | Kind::Marker => points > 0,
            Kind::Highlight | Kind::Underline | Kind::StrikeOut | Kind::Squiggly => {
                points > 0 && new.lines.iter().all(|l| l.len() == 4)
            }
            Kind::Polygon => points > 2,
            Kind::Other => false,
            _ => points > 1,
        };
        let real = new.lines.iter().flatten().flatten().all(|v| v.is_finite());
        if !enough || !real {
            return Err(PdfError::Invalid("the comment has no place".into()));
        }
        let corners: Vec<Point> = new.lines.iter().flatten().map(|p| wide(*p)).collect();
        let mut b = around(&corners).ok_or_else(gone)?;
        if new.kind == Kind::Note {
            b = [b[0], b[1], b[0] + look::SIGN, b[1] + look::SIGN];
        }
        let boxed = matches!(
            new.kind,
            Kind::Box | Kind::Ellipse | Kind::Text | Kind::Stamp
        );
        if boxed && (b[2] - b[0] < 1.0 || b[3] - b[1] < 1.0) {
            return Err(PdfError::Invalid("the comment has no place".into()));
        }
        let c = Comment {
            page,
            at: 0,
            kind: new.kind,
            bounds: b.map(|v| v as f32),
            lines: match boxed || new.kind == Kind::Note {
                true => Vec::new(),
                false => new.lines.clone(),
            },
            text: new.text.clone(),
            author: new.author.clone(),
            when: None,
            style: new.style.clone(),
            answers: None,
            part_of: None,
            state: None,
            looks: true,
            locked: false,
            hidden: false,
        };
        let now = time::write(time::now());
        let mut dict = dictionary! {
            "Type" => "Annot",
            "Subtype" => new.kind.pdf(),
            "P" => Object::Reference(id),
            "F" => PRINT,
            "NM" => Object::string_literal(name()?),
            "CreationDate" => Object::string_literal(now),
        };
        if !new.author.is_empty() {
            dict.set("T", pdf_text(&new.author));
        }
        match (&new.picture, new.kind) {
            (Some(file), Kind::Stamp) => {
                let (picture, (w, h)) = embed(&mut self.doc, file)?;
                // As large as fits, in the middle.
                let k = ((b[2] - b[0]) / w).min((b[3] - b[1]) / h);
                let (x, y) = ((b[0] + b[2] - w * k) / 2.0, (b[1] + b[3] - h * k) / 2.0);
                let place = [w * k, 0.0, 0.0, -h * k, x, y + h * k];
                let ops = format!("{}cm /Pic Do\n", nums(&place));
                let own = dictionary! {
                    "XObject" => dictionary! { "Pic" => Object::Reference(picture) },
                };
                let rect = turned([x, y, x + w * k, y + h * k], &to_page);
                self.dress(&mut dict, rect, &ops, own, &new.style, false, &to_page);
                dict.set("Contents", pdf_text(&new.text));
                dict.set("Subj", Object::string_literal("Stamp"));
            }
            (_, Kind::Stamp) => {
                dict.set(WORDS, pdf_text(&new.text));
                let known = match new.text.trim() {
                    "Approved" | "APPROVED" => Some("Approved"),
                    "Draft" | "DRAFT" => Some("Draft"),
                    "Confidential" | "CONFIDENTIAL" => Some("Confidential"),
                    _ => None,
                };
                if let Some(known) = known {
                    dict.set("Name", Object::Name(known.as_bytes().to_vec()));
                }
                self.fill_in(&mut dict, &c, &to_page)?;
            }
            _ => self.fill_in(&mut dict, &c, &to_page)?,
        }
        dict.set("M", Object::string_literal(time::write(time::now())));
        self.append(id, dict)
    }

    fn append(&mut self, page: ObjectId, dict: Dictionary) -> Result<usize> {
        let new = self.doc.add_object(dict);
        let mut all = self.attached(page);
        all.push(Object::Reference(new));
        let place = all.len() - 1;
        self.attach(page, all)?;
        Ok(place)
    }

    /// Answers a comment. Gives the place of the answer.
    pub fn answer(&mut self, page: usize, n: usize, text: &str, author: &str) -> Result<usize> {
        let (id, _, _) = self.one(page, n)?;
        let to = self.own(id, n)?;
        let now = Object::string_literal(time::write(time::now()));
        let rect = (self.doc.get_dictionary(to).map_err(fail)?)
            .get(b"Rect")
            .cloned()
            .map_err(fail)?;
        // As Acrobat writes one: a note that is not shown on the page.
        self.append(
            id,
            dictionary! {
                "Type" => "Annot",
                "Subtype" => "Text",
                "P" => Object::Reference(id),
                "F" => PRINT | HIDDEN | (1 << 3) | (1 << 4),
                "NM" => Object::string_literal(name()?),
                "Rect" => rect,
                "IRT" => Object::Reference(to),
                "RT" => "R",
                "Contents" => pdf_text(text),
                "T" => pdf_text(author),
                "CreationDate" => now.clone(),
                "M" => now,
            },
        )
    }

    /// Changes a comment, one thing after the other.
    pub fn change(&mut self, page: usize, n: usize, changes: &[Change]) -> Result<()> {
        let (id, to_page, mut c) = self.one(page, n)?;
        if c.locked {
            return Err(PdfError::Invalid(
                "this comment was locked by who made it".into(),
            ));
        }
        let own = self.own(id, n)?;
        let mut dict = self.doc.get_dictionary(own).map_err(fail)?.clone();
        let mut redraw = false;
        for change in changes {
            let plain = matches!(change, Change::Move(_) | Change::Text(_) | Change::Size(_));
            if !plain && !c.looks {
                return Err(PdfError::Invalid(
                    "the look of this comment cannot be changed".into(),
                ));
            }
            let moves = matches!(
                change,
                Change::Move(_) | Change::Size(_) | Change::Points(_)
            );
            if moves && c.kind.on_words() {
                return Err(PdfError::Invalid(
                    "this comment belongs to its words and cannot be moved".into(),
                ));
            }
            match change {
                Change::Move(by) => {
                    // The drawing goes along with its box as it is.
                    let step = [
                        f64::from(by[0]) * to_page[0] + f64::from(by[1]) * to_page[2],
                        f64::from(by[0]) * to_page[1] + f64::from(by[1]) * to_page[3],
                    ];
                    shift(&self.doc, &mut dict, step);
                    let go = |p: &mut [f32; 2]| *p = [p[0] + by[0], p[1] + by[1]];
                    c.lines.iter_mut().flatten().for_each(go);
                    let b = c.bounds;
                    c.bounds = [b[0] + by[0], b[1] + by[1], b[2] + by[0], b[3] + by[1]];
                }
                Change::Size(to) => {
                    let to = [
                        to[0].min(to[2]),
                        to[1].min(to[3]),
                        to[0].max(to[2]).max(to[0].min(to[2]) + 2.0),
                        to[1].max(to[3]).max(to[1].min(to[3]) + 2.0),
                    ];
                    let was = c.bounds;
                    let k = |i: usize| {
                        let wide = was[i + 2] - was[i];
                        if wide > 0.01 {
                            (to[i + 2] - to[i]) / wide
                        } else {
                            1.0
                        }
                    };
                    let (kx, ky) = (k(0), k(1));
                    // The line that leads from a text box stays where it is.
                    if c.kind != Kind::Text {
                        for p in c.lines.iter_mut().flatten() {
                            *p = [to[0] + (p[0] - was[0]) * kx, to[1] + (p[1] - was[1]) * ky];
                        }
                    }
                    if c.kind != Kind::Note {
                        c.bounds = to;
                    }
                    if c.looks {
                        redraw = true;
                    } else {
                        // What cannot be drawn anew is stretched.
                        let rect = turned(to.map(f64::from), &to_page);
                        dict.set("Rect", reals(&rect));
                    }
                }
                Change::Points(lines) => {
                    if lines.len() != c.lines.len() || lines.iter().any(Vec::is_empty) {
                        return Err(PdfError::Invalid("the comment has no place".into()));
                    }
                    c.lines.clone_from(lines);
                    redraw = true;
                }
                Change::Color(color) => {
                    c.style.color = *color;
                    // The head of an arrow goes with its line.
                    if c.kind == Kind::Arrow && c.style.fill.is_some() {
                        c.style.fill = Some(*color);
                    }
                    redraw = true;
                }
                Change::Fill(fill) => {
                    c.style.fill = *fill;
                    redraw = true;
                }
                Change::Width(width) => {
                    c.style.width = width.clamp(0.0, 100.0);
                    redraw = true;
                }
                Change::Cover(cover) => {
                    c.style.cover = cover.clamp(0.05, 1.0);
                    redraw = true;
                }
                Change::TextSize(size) => {
                    c.style.size = size.clamp(2.0, 300.0);
                    redraw = true;
                }
                Change::Text(text) => {
                    c.text.clone_from(text);
                    dict.set("Contents", pdf_text(text));
                    // The same words with fonts and colours, now old.
                    dict.remove(b"RC");
                    redraw |= c.kind == Kind::Text && c.looks;
                    if dict.has(WORDS) {
                        dict.set(WORDS, pdf_text(text));
                        dict.remove(b"Name");
                        redraw = true;
                    }
                }
            }
        }
        if redraw {
            if c.kind == Kind::Text {
                // The box grows with its text.
                let b = c.bounds;
                let [wide, tall] = [b[2] - b[0], b[3] - b[1]].map(f64::from);
                if !look::fits(&c.text, wide, tall, &c.style) {
                    // A line made for a slightly narrower font stays a line.
                    let line = look::text_width(&c.text, &c.style);
                    let same = !changes.iter().any(|c| matches!(c, Change::Text(_)));
                    if same && line < wide * 1.35 && look::fits(&c.text, line, tall, &c.style) {
                        if letters::reads_rtl(&c.text) {
                            c.bounds[0] = b[2] - line as f32;
                        } else {
                            c.bounds[2] = b[0] + line as f32;
                        }
                    } else {
                        c.bounds[3] = b[1] + look::text_height(&c.text, wide, &c.style) as f32;
                    }
                }
            }
            self.fill_in(&mut dict, &c, &to_page)?;
        }
        dict.set("M", Object::string_literal(time::write(time::now())));
        self.doc.objects.insert(own, Object::Dictionary(dict));
        Ok(())
    }

    /// Takes comments off a page, with their answers.
    pub fn delete(&mut self, page: usize, list: &[usize]) -> Result<()> {
        let id = page_id(&self.doc, page)?;
        let all = self.attached(id);
        let known: HashSet<usize> = self.list(page)?.iter().map(|c| c.at).collect();
        if list.iter().any(|n| !known.contains(n)) {
            return Err(gone());
        }
        let mut off: HashSet<usize> = list.iter().copied().collect();
        // What answers them, belongs to them or shows their words goes too.
        loop {
            let ids: HashSet<ObjectId> = (off.iter())
                .filter_map(|n| all[*n].as_reference().ok())
                .collect();
            let popups: HashSet<ObjectId> = (off.iter())
                .filter_map(|n| self.dict(&all[*n])?.get(b"Popup").ok()?.as_reference().ok())
                .collect();
            let before = off.len();
            for (i, o) in all.iter().enumerate() {
                let Some(dict) = self.dict(o) else { continue };
                let points = |key: &[u8]| {
                    (dict.get(key).ok().and_then(|o| o.as_reference().ok()))
                        .is_some_and(|to| ids.contains(&to))
                };
                let popup =
                    (dict.get(b"Subtype").and_then(Object::as_name)).is_ok_and(|n| n == b"Popup");
                if points(b"IRT")
                    || popup && points(b"Parent")
                    || o.as_reference().is_ok_and(|id| popups.contains(&id))
                {
                    off.insert(i);
                }
            }
            if off.len() == before {
                break;
            }
        }
        let mut left = Vec::new();
        for (i, o) in all.into_iter().enumerate() {
            if !off.contains(&i) {
                left.push(o);
            } else if let Ok(id) = o.as_reference() {
                self.doc.objects.remove(&id);
            }
        }
        self.attach(id, left)?;
        // Their drawings hold the words as well.
        self.doc.prune_objects();
        Ok(())
    }

    /// Writes all of a comment into its dictionary, with its drawing.
    fn fill_in(&mut self, dict: &mut Dictionary, c: &Comment, to_page: &Matrix) -> Result<()> {
        let s = &c.style;
        if matches!(c.kind, Kind::Text | Kind::Stamp) && !crate::can_write(&shown(&c.text)) {
            return Err(crate::writing::cannot_write(&shown(&c.text)));
        }
        let lines = wide_all(&c.lines);
        let drawn = look::draw(c.kind, &lines, c.bounds.map(f64::from), &c.text, s);
        let own: Vec<Vec<Point>> = (lines.iter())
            .map(|l| l.iter().map(|p| at(to_page, *p)).collect())
            .collect();
        let flat = |l: &[Point]| reals(&l.iter().flatten().copied().collect::<Vec<_>>());
        let color = |c: [u8; 3]| reals(&c.map(|v| f64::from(v) / 255.0));
        dict.set("Contents", pdf_text(&c.text));
        dict.set("C", color(s.color));
        dict.set("CA", Object::Real(s.cover));
        for key in [&b"RD"[..], b"Border", b"BE", b"DS", b"ca"] {
            dict.remove(key);
        }
        let fill = match s.fill {
            Some(fill) => color(fill),
            None => Object::Array(Vec::new()),
        };
        match c.kind {
            Kind::Highlight | Kind::Underline | Kind::StrikeOut | Kind::Squiggly => {
                // Along each edge, as every program reads it.
                let quads: Vec<Point> = (own.iter())
                    .flat_map(|q| [q[0], q[1], q[3], q[2]])
                    .collect();
                dict.set("QuadPoints", flat(&quads));
            }
            Kind::Note => {
                if !dict.has(b"Name") {
                    dict.set("Name", "Comment");
                }
            }
            Kind::Pen | Kind::Marker => {
                dict.set(
                    "InkList",
                    Object::Array(own.iter().map(|l| flat(l)).collect()),
                );
                if c.kind == Kind::Marker {
                    dict.set("IT", Object::Name(MARKER.to_vec()));
                }
            }
            Kind::Line | Kind::Arrow => {
                dict.set("L", flat(&own[0]));
                dict.set("IC", fill);
            }
            Kind::Polygon | Kind::Polyline => {
                dict.set("Vertices", flat(&own[0]));
                dict.set("IC", fill);
            }
            Kind::Box | Kind::Ellipse => dict.set("IC", fill),
            Kind::Text => {
                dict.set("C", fill);
                let [r, g, b] = s.color.map(|v| f64::from(v) / 255.0);
                let size = f64::from(s.size);
                let tell = format!("{}rg /Helv {}Tf", nums(&[r, g, b]), nums(&[size]));
                dict.set("DA", Object::string_literal(tell));
                dict.set("Q", if letters::reads_rtl(&c.text) { 2 } else { 0 });
                if let Some(leads) = own.first() {
                    dict.set("CL", flat(leads));
                }
            }
            Kind::Stamp | Kind::Other => {}
        }
        if matches!(c.kind, Kind::Line | Kind::Arrow | Kind::Polyline) {
            dict.set("LE", Object::Array(s.ends.map(End::pdf).to_vec()));
        } else if c.kind == Kind::Text && !own.is_empty() {
            dict.set("LE", s.ends[0].pdf());
        }
        if !c.kind.on_words() && !matches!(c.kind, Kind::Note | Kind::Stamp) {
            let mut edge = dictionary! { "Type" => "Border", "W" => s.width, "S" => "S" };
            if !s.dash.is_empty() {
                let dash: Vec<f64> = s.dash.iter().map(|v| f64::from(*v)).collect();
                edge.set("S", "D");
                edge.set("D", reals(&dash));
            }
            dict.set("BS", edge);
        }
        if s.cloud > 0.0 {
            dict.set("BE", dictionary! { "S" => "C", "I" => s.cloud });
        }
        let all = drawn.bounds();
        if c.kind == Kind::Text && !own.is_empty() {
            // Where in the whole the box is.
            let (whole, part) = (
                turned(all, to_page),
                turned(c.bounds.map(f64::from), to_page),
            );
            let room = [
                part[0] - whole[0],
                part[1] - whole[1],
                whole[2] - part[2],
                whole[3] - part[3],
            ];
            dict.set("RD", reals(&room));
        }
        let font = |name: &str| {
            dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name,
                "Encoding" => "WinAnsiEncoding",
            }
        };
        let mut resources = Dictionary::new();
        if matches!(c.kind, Kind::Text | Kind::Stamp) {
            resources.set(
                "Font",
                dictionary! { "Hv" => font("Helvetica"), "Hb" => font("Helvetica-Bold") },
            );
        }
        let was = see_through(&Read {
            doc: &self.doc,
            dict,
        });
        let see_through = was || matches!(c.kind, Kind::Highlight | Kind::Marker);
        let rect = turned(all, to_page);
        self.dress(dict, rect, &drawn.ops, resources, s, see_through, to_page);
        Ok(())
    }

    /// Gives a comment its drawing, in the page's own numbers.
    #[allow(clippy::too_many_arguments)]
    fn dress(
        &mut self,
        dict: &mut Dictionary,
        rect: [f64; 4],
        ops: &str,
        mut resources: Dictionary,
        style: &Style,
        see_through: bool,
        to_page: &Matrix,
    ) {
        let mut state = dictionary! { "CA" => style.cover, "ca" => style.cover };
        if see_through {
            state.set("BM", "Multiply");
        }
        resources.set("ExtGState", dictionary! { "Gs" => state });
        let data = format!("q /Gs gs {}cm\n{ops}Q\n", nums(to_page));
        let mut form = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => reals(&rect), "Resources" => resources,
            },
            data.into_bytes(),
        );
        // Not packed is as good, only larger.
        let _ = form.compress();
        let form = self.doc.add_object(form);
        dict.set("AP", dictionary! { "N" => Object::Reference(form) });
        dict.remove(b"AS");
        dict.set("Rect", reals(&rect));
    }
}

/// The text without the line ends, to ask which letters can be written.
fn shown(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

fn reals(v: &[f64]) -> Object {
    Object::Array(v.iter().map(|v| Object::Real(*v as f32)).collect())
}

/// A name no other comment has.
fn name() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| PdfError::Invalid(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Moves every place a comment names.
fn shift(doc: &lopdf::Document, dict: &mut Dictionary, by: [f64; 2]) {
    fn go(doc: &lopdf::Document, o: &Object, by: [f64; 2]) -> Object {
        let list = (doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
        let mut i = 0;
        Object::Array(
            (list.into_iter().flatten())
                .map(|o| {
                    let o = doc.dereference(o).map_or(o, |(_, o)| o);
                    if o.as_array().is_ok() {
                        return go(doc, o, by);
                    }
                    i += 1;
                    match o.as_float() {
                        Ok(v) => Object::Real((f64::from(v) + by[(i + 1) % 2]) as f32),
                        Err(_) => o.clone(),
                    }
                })
                .collect(),
        )
    }
    for key in [
        &b"Rect"[..],
        b"QuadPoints",
        b"InkList",
        b"L",
        b"Vertices",
        b"CL",
    ] {
        if let Ok(o) = dict.get(key) {
            let moved = go(doc, o, by);
            dict.set(key, moved);
        }
    }
}

/// Reads one annotation; `None` for what is not a comment.
fn read(r: &Read, page: usize, n: usize, seen: &Matrix) -> Option<Comment> {
    let ends = match r.get(b"LE") {
        Some(Object::Array(l)) => {
            let end = |i: usize| l.get(i).map_or(End::None, End::read);
            [end(0), end(1)]
        }
        Some(one) => [End::read(one), End::None],
        None => [End::None; 2],
    };
    let kind = match r.name(b"Subtype") {
        b"Highlight" => Kind::Highlight,
        b"Underline" => Kind::Underline,
        b"StrikeOut" => Kind::StrikeOut,
        b"Squiggly" => Kind::Squiggly,
        b"Text" => Kind::Note,
        b"FreeText" => Kind::Text,
        b"Ink" if r.name(b"IT") == MARKER => Kind::Marker,
        b"Ink" => Kind::Pen,
        b"Line" if ends.iter().any(|e| e.is_arrow()) => Kind::Arrow,
        b"Line" => Kind::Line,
        b"Square" => Kind::Box,
        b"Circle" => Kind::Ellipse,
        b"Polygon" => Kind::Polygon,
        b"PolyLine" => Kind::Polyline,
        b"Stamp" => Kind::Stamp,
        b"Caret" | b"FileAttachment" | b"Sound" | b"Redact" => Kind::Other,
        _ => return None,
    };
    let rect = r.rect()?;
    let mut bounds = turned(rect, seen);
    let mut style = Style {
        ends,
        width: 1.0,
        ..Style::of(kind)
    };
    if let Some(color) = r.color(b"C") {
        style.color = color;
    }
    style.cover = r.number(b"CA").unwrap_or(1.0).clamp(0.0, 1.0) as f32;
    style.fill = r.color(b"IC");
    if let [_, _, width, ..] = r.numbers(b"Border")[..] {
        style.width = width as f32;
    }
    if let Some(edge) = r.sub(b"BS") {
        style.width = edge.number(b"W").unwrap_or(1.0) as f32;
        if edge.name(b"S") == b"D" {
            let dash = edge.numbers(b"D");
            style.dash = match dash.iter().sum::<f64>() > 0.0 {
                true => dash.iter().map(|v| *v as f32).collect(),
                false => vec![3.0],
            };
        }
    }
    if let Some(edge) = r.sub(b"BE").filter(|e| e.name(b"S") == b"C") {
        style.cloud = edge.number(b"I").unwrap_or(1.0).clamp(0.1, 2.0) as f32;
    }
    let mut lines: Vec<Vec<Point>> = Vec::new();
    let mut looks = true;
    match kind {
        Kind::Highlight | Kind::Underline | Kind::StrikeOut | Kind::Squiggly => {
            for q in r.numbers(b"QuadPoints").chunks_exact(8) {
                let p = points(q, seen);
                lines.push(corners([p[0], p[1], p[2], p[3]]));
            }
            if lines.is_empty() {
                let [l, t, r, b] = bounds;
                lines.push(vec![[l, t], [r, t], [r, b], [l, b]]);
            }
        }
        Kind::Pen | Kind::Marker => {
            let list = r.get(b"InkList").and_then(|o| o.as_array().ok());
            for stroke in list.into_iter().flatten() {
                let stroke = r.doc.dereference(stroke).map_or(stroke, |(_, o)| o);
                lines.push(points(&r.numbers_of(stroke), seen));
            }
            lines.retain(|l| !l.is_empty());
        }
        Kind::Line | Kind::Arrow => {
            lines.push(points(&r.numbers(b"L"), seen));
            // With a measure written on it or lines that lead to it.
            let more = r.number(b"LL").is_some_and(|v| v != 0.0)
                || r.get(b"Cap")
                    .is_some_and(|c| matches!(c, Object::Boolean(true)));
            looks = !more && lines[0].len() == 2;
        }
        Kind::Polygon | Kind::Polyline => {
            lines.push(points(&r.numbers(b"Vertices"), seen));
            looks = lines[0].len() > 1;
        }
        Kind::Text => {
            style.fill = r.color(b"C");
            // What the rich text says is what is seen, if there is any.
            let (size, color) = letters_of(&r.text(b"DA").unwrap_or_default());
            let whole = letters_in(&r.text(b"DS").unwrap_or_default());
            let words = letters_in(&r.text(b"RC").unwrap_or_default());
            style.size = words.0.or(whole.0).or(size).unwrap_or(12.0);
            style.color = words.1.or(whole.1).or(color).unwrap_or_default();
            if !r.dict.has(b"BS") && !r.dict.has(b"Border") && r.dict.has(b"AP") {
                style.width = 0.0;
            }
            looks = r.number(b"Rotate").is_none_or(|v| v == 0.0);
            let leads = points(&r.numbers(b"CL"), seen);
            if leads.len() > 1 {
                lines.push(leads);
                if let [l, b, rr, t] = r.numbers(b"RD")[..] {
                    let part = [rect[0] + l, rect[1] + b, rect[2] - rr, rect[3] - t];
                    bounds = turned(part, seen);
                }
            }
        }
        Kind::Stamp => looks = r.dict.has(WORDS),
        Kind::Other => looks = false,
        // Ticks, stars, keys and the like are not drawn here.
        Kind::Note => looks = matches!(r.name(b"Name"), b"" | b"Comment" | b"Note"),
        Kind::Box | Kind::Ellipse => {}
    }
    if matches!(kind, Kind::Pen | Kind::Marker) {
        looks = !lines.is_empty();
    }
    let flags = r.whole(b"F");
    let when = |key: &[u8]| r.text(key).and_then(|t| time::read(&t));
    let text = r.text(b"Contents").filter(|t| !t.is_empty());
    Some(Comment {
        page,
        at: n,
        kind,
        bounds: bounds.map(|v| v as f32),
        lines: (lines.iter())
            .map(|l| l.iter().map(|p| thin(*p)).collect())
            .collect(),
        text: (text
            .or_else(|| r.text(b"RC").map(|t| plain(&t)))
            .unwrap_or_default())
        .replace("\r\n", "\n")
        .replace('\r', "\n"),
        author: r.text(b"T").unwrap_or_default(),
        when: when(b"M").or_else(|| when(b"CreationDate")),
        style,
        answers: None,
        part_of: None,
        state: None,
        looks,
        locked: flags & (READ_ONLY | LOCKED) != 0,
        hidden: flags & (HIDDEN | NO_VIEW) != 0,
    })
}

/// The words of rich text, which is written like a web page.
fn plain(rich: &str) -> String {
    let mut out = String::new();
    for (i, part) in rich.split('<').enumerate() {
        let (tag, words) = match (i, part.split_once('>')) {
            (0, _) => ("", part),
            (_, Some(two)) => two,
            (_, None) => continue,
        };
        if (tag.starts_with("/p") || tag.starts_with("br")) && !out.is_empty() {
            out.push('\n');
        }
        out.push_str(words.trim_matches(['\r', '\n']));
    }
    (out.trim().replace("&lt;", "<").replace("&gt;", ">"))
        .replace("&quot;", "\"")
        .replace("&#13;", "")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests;
