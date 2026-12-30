//! What a page's drawing paints, thing by thing, and writing the drawing with
//! some of them changed.
//!
//! The engine writes a whole page anew when an object of it changes, and on
//! the way loses what it does not know. Here only the bytes that draw the
//! changed thing are replaced; everything else stays as the file has it.

use std::rc::Rc;

use lopdf::{Dictionary, Object};

use super::tokens::{Piece, Reader};

/// A matrix as a PDF writes it: a b c d e f.
pub(crate) type Matrix = [f64; 6];
pub(crate) type Point = [f64; 2];

pub(crate) const SAME: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// First `a`, then `b`.
pub(crate) fn then(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

/// The way back. `None` when the matrix makes everything flat.
pub(crate) fn back(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    let size = m[..4].iter().fold(0.0_f64, |a, v| a.max(v.abs()));
    if !det.is_finite() || det.abs() <= 1e-12 * size * size || det == 0.0 {
        return None;
    }
    Some([
        m[3] / det,
        -m[1] / det,
        -m[2] / det,
        m[0] / det,
        (m[2] * m[5] - m[3] * m[4]) / det,
        (m[1] * m[4] - m[0] * m[5]) / det,
    ])
}

pub(crate) fn at(m: &Matrix, p: Point) -> Point {
    [
        p[0] * m[0] + p[1] * m[2] + m[4],
        p[0] * m[1] + p[1] * m[3] + m[5],
    ]
}

/// A number as a PDF writes it, with seven digits that count.
pub(crate) fn num(v: f64) -> String {
    if !v.is_finite() || v.abs() < 1e-12 {
        return "0".into();
    }
    let places = (6 - v.abs().log10().floor() as i32).clamp(0, 14) as usize;
    let s = format!("{v:.places$}");
    match s.contains('.') {
        true => s.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => s,
    }
}

pub(crate) fn nums(v: &[f64]) -> String {
    v.iter().map(|n| num(*n) + " ").collect()
}

/// A part of the drawing: its first byte, and the byte after its last.
type Range = (usize, usize);

/// What a setting of the graphics state is about. A later one of the same
/// kind takes the place of the earlier.
#[derive(Debug, Clone, PartialEq)]
enum About {
    FillSpace,
    Fill,
    StrokeSpace,
    Stroke,
    /// A named state (`gs`), which can set many things.
    Named(Vec<u8>),
    /// Any other operator.
    Other(Vec<u8>),
}

/// What something is painted with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ink {
    /// `None` for patterns and spaces that are not read here.
    pub color: Option<[u8; 3]>,
    /// The engine writes this kind of colour again as it was.
    pub kept: bool,
}

const BLACK: Ink = Ink {
    color: Some([0; 3]),
    kept: true,
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Other,
}

impl Space {
    fn ink(self, v: &[f64]) -> Ink {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        match (self, v) {
            (Space::Gray, [g]) => Ink {
                color: Some([byte(*g); 3]),
                kept: true,
            },
            (Space::Rgb, [r, g, b]) => Ink {
                color: Some([byte(*r), byte(*g), byte(*b)]),
                kept: true,
            },
            (Space::Cmyk, [c, m, y, k]) => Ink {
                color: Some([c, m, y].map(|v| byte((1.0 - v) * (1.0 - k)))),
                kept: false,
            },
            _ => Ink {
                color: None,
                kept: false,
            },
        }
    }
}

/// A clip path and the matrix its numbers are in.
#[derive(Debug)]
struct Clip {
    matrix: Matrix,
    /// The path and `W`, without the `n` after it.
    range: Range,
    /// Settings among its operators, which are no part of it.
    among: Vec<Range>,
}

/// The graphics state at some place of the drawing.
#[derive(Debug, Clone)]
pub(crate) struct State {
    pub matrix: Matrix,
    clips: Vec<Rc<Clip>>,
    set: Vec<(About, Range)>,
    pub fill: Ink,
    pub stroke: Ink,
    fill_space: Space,
    stroke_space: Space,
    pub width: f64,
    /// How much of the paint covers what is below: fills, strokes.
    pub cover: (f64, f64),
    /// Room between letters, words and lines (`Tc`, `Tw`, `TL`).
    room: [f64; 3],
    /// A soft mask is on.
    pub mask: bool,
    /// Text is a clip here, which cannot be written again.
    pub by_text: bool,
    /// What the clips leave, as far as it is known: always all of it.
    pub open: Option<Vec<Point>>,
}

impl State {
    fn new() -> State {
        State {
            matrix: SAME,
            clips: Vec::new(),
            set: Vec::new(),
            fill: BLACK,
            stroke: BLACK,
            fill_space: Space::Gray,
            stroke_space: Space::Gray,
            width: 1.0,
            cover: (1.0, 1.0),
            room: [0.0; 3],
            mask: false,
            by_text: false,
            open: None,
        }
    }

    fn put(&mut self, about: About, range: Range) {
        let gone: &[About] = match about {
            About::FillSpace => &[About::FillSpace, About::Fill],
            About::StrokeSpace => &[About::StrokeSpace, About::Stroke],
            _ => std::slice::from_ref(&about),
        };
        self.set.retain(|(a, _)| !gone.contains(a));
        self.set.push((about, range));
    }

    pub fn clipped(&self) -> bool {
        !self.clips.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Picture(Vec<u8>),
    /// A picture written among the drawing itself.
    Inline,
    Form(Vec<u8>),
    Shading,
    Path,
    Text,
}

/// Something the page paints.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub kind: Kind,
    /// The operators that draw it.
    pub range: Range,
    /// The state it is drawn in, after those of the levels around it.
    pub levels: Vec<Rc<State>>,
    /// Its outline on the page, with curves as short lines.
    pub lines: Vec<Vec<Point>>,
    pub filled: bool,
    pub stroked: bool,
    /// Settings that are made between its operators: they hold for what
    /// follows, and `levels` has them.
    among: Vec<Range>,
    /// It is a clip for what follows too: the bytes up to `W`.
    clips: Option<Range>,
    /// The layers it is on, from the outside.
    layers: Vec<Range>,
    /// It stands where nothing can be put beside it.
    pub stuck: bool,
}

impl Item {
    pub fn state(&self) -> &State {
        self.levels.last().expect("there is always one")
    }

    /// The engine would lose or change this when it writes the page anew.
    fn fragile(&self) -> bool {
        let s = self.state();
        match self.kind {
            Kind::Text => false,
            Kind::Shading | Kind::Inline => true,
            Kind::Path => s.mask || self.filled && !s.fill.kept || self.stroked && !s.stroke.kept,
            Kind::Picture(_) | Kind::Form(_) => s.mask,
        }
    }
}

/// How a thing is written instead of how it was.
#[derive(Debug, Clone, Default)]
pub(crate) struct Written {
    /// Where it goes: a matrix on the page.
    pub moved: Option<Matrix>,
    /// Operators put before it, after its own settings.
    pub before: String,
    /// Parts of the page nothing of it is drawn outside of.
    pub crop: Option<Vec<Point>>,
    /// Without the clips that cut it.
    pub whole: bool,
    /// Operators in place of its own, for the matrix that is then in force.
    pub instead: Option<(Matrix, Vec<u8>)>,
}

/// A page's drawing, read.
pub(crate) struct Drawing {
    pub data: Vec<u8>,
    pub items: Vec<Item>,
    /// `Q` without a `q`.
    extra: Vec<Range>,
    /// `q` without a `Q` at the end.
    missing: usize,
    /// It ends in the state it began in.
    closed: bool,
}

/// Finds things a drawing names.
pub(crate) struct Names<'a> {
    pub doc: &'a lopdf::Document,
    pub resources: &'a Dictionary,
}

impl<'a> Names<'a> {
    pub fn get(&self, kind: &[u8], name: &[u8]) -> Option<&'a Object> {
        let list = self.follow(self.resources.get(kind).ok()?);
        Some(self.follow(list.as_dict().ok()?.get(name).ok()?))
    }

    pub fn follow(&self, o: &'a Object) -> &'a Object {
        self.doc.dereference(o).map_or(o, |(_, o)| o)
    }

    fn space(&self, name: &[u8]) -> Space {
        match name {
            b"DeviceGray" | b"G" | b"CalGray" => Space::Gray,
            b"DeviceRGB" | b"RGB" | b"CalRGB" => Space::Rgb,
            b"DeviceCMYK" | b"CMYK" => Space::Cmyk,
            _ => (self.get(b"ColorSpace", name)).map_or(Space::Other, |o| self.space_of(o)),
        }
    }

    fn space_of(&self, o: &'a Object) -> Space {
        let list = match o {
            Object::Name(n) if n.starts_with(b"Device") => return self.space(n),
            Object::Array(list) => list,
            _ => return Space::Other,
        };
        let first = list.first().and_then(|o| self.follow(o).as_name().ok());
        match first {
            Some(b"CalGray") => Space::Gray,
            Some(b"CalRGB") => Space::Rgb,
            Some(b"ICCBased") => {
                let n = (list.get(1))
                    .and_then(|o| self.follow(o).as_stream().ok())
                    .and_then(|s| s.dict.get(b"N").ok())
                    .and_then(|n| self.follow(n).as_i64().ok());
                match n {
                    Some(1) => Space::Gray,
                    Some(3) => Space::Rgb,
                    Some(4) => Space::Cmyk,
                    _ => Space::Other,
                }
            }
            _ => Space::Other,
        }
    }

    /// Takes a named graphics state into `s`.
    fn state(&self, name: &[u8], s: &mut State) {
        let Some(Ok(d)) = self.get(b"ExtGState", name).map(Object::as_dict) else {
            return;
        };
        let number = |key: &[u8]| {
            let v = self.follow(d.get(key).ok()?).as_float().ok()?;
            Some(f64::from(v))
        };
        s.cover.0 = number(b"ca").unwrap_or(s.cover.0);
        s.cover.1 = number(b"CA").unwrap_or(s.cover.1);
        s.width = number(b"LW").unwrap_or(s.width);
        if let Ok(mask) = d.get(b"SMask") {
            s.mask = self.follow(mask).as_dict().is_ok();
        }
    }
}

/// A path being drawn.
#[derive(Default)]
struct Path {
    from: Option<usize>,
    lines: Vec<Vec<Point>>,
    /// The last point, in the numbers of the drawing.
    pen: Point,
    first: Point,
    /// The bytes up to and with `W`.
    clip: Option<usize>,
    /// Other operators since it began, and whether one of them paints.
    among: Vec<Range>,
    paints: bool,
}

/// More points than this in one thing are not kept.
const MANY: usize = 4000;

impl Path {
    fn count(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }

    fn start(&mut self, p: Point, m: &Matrix) {
        self.pen = p;
        self.first = p;
        self.lines.push(vec![at(m, p)]);
    }

    fn to(&mut self, p: Point, m: &Matrix) {
        if self.lines.is_empty() {
            self.start(self.pen, m);
        }
        self.pen = p;
        if let Some(l) = self.lines.last_mut() {
            l.push(at(m, p));
        }
    }

    fn curve(&mut self, a: Point, b: Point, c: Point, m: &Matrix) {
        let from = self.pen;
        let steps = if self.count() > MANY { 1 } else { 12 };
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let v = |i: usize| k[0] * from[i] + k[1] * a[i] + k[2] * b[i] + k[3] * c[i];
            self.to([v(0), v(1)], m);
        }
    }

    fn close(&mut self, m: &Matrix) {
        if !self.lines.is_empty() {
            self.to(self.first, m);
            // What follows without a new start begins here.
            let first = self.first;
            self.lines.push(vec![at(m, first)]);
        }
    }

    fn rect(&mut self, v: &[f64], m: &Matrix) {
        let [x, y, w, h] = [v[0], v[1], v[2], v[3]];
        self.start([x, y], m);
        for p in [[x + w, y], [x + w, y + h], [x, y + h]] {
            self.to(p, m);
        }
        self.close(m);
    }
}

/// The text matrices, for where text is on the page.
struct Writing {
    line: Matrix,
    now: Matrix,
    size: f64,
    leading: f64,
    mode: f64,
    from: Option<usize>,
    lines: Vec<Vec<Point>>,
}

impl Writing {
    fn next(&mut self, x: f64, y: f64) {
        self.line = then(&[1.0, 0.0, 0.0, 1.0, x, y], &self.line);
        self.now = self.line;
    }

    /// Takes the room text of about this many letters needs.
    fn show(&mut self, letters: usize, page: &Matrix) {
        let wide = letters as f64 * 0.5 * self.size;
        let m = then(&self.now, page);
        let (low, high) = (-0.2 * self.size, 0.8 * self.size);
        self.lines.push(vec![
            at(&m, [0.0, low]),
            at(&m, [wide, low]),
            at(&m, [wide, high]),
            at(&m, [0.0, high]),
        ]);
        self.now = then(&[1.0, 0.0, 0.0, 1.0, wide, 0.0], &self.now);
    }
}

impl Drawing {
    /// Reads a drawing. `None` when it cannot be read for certain.
    pub fn read(data: Vec<u8>, names: &Names) -> Option<Drawing> {
        let mut out = Drawing {
            data: Vec::new(),
            items: Vec::new(),
            extra: Vec::new(),
            missing: 0,
            closed: false,
        };
        let mut levels = vec![Rc::new(State::new())];
        let mut path = Path::default();
        let mut text = Writing {
            line: SAME,
            now: SAME,
            size: 0.0,
            leading: 0.0,
            mode: 0.0,
            from: None,
            lines: Vec::new(),
        };
        // Marked content that is open; with its bytes when it is a layer.
        let mut marks: Vec<Option<Range>> = Vec::new();
        let mut given: Vec<Piece> = Vec::new();
        let mut start = 0;
        let mut inline = None;
        let mut deep = 0_i32;
        let mut reader = Reader::new(&data);
        while let Some((place, piece)) = reader.next() {
            if given.is_empty() {
                start = place;
            }
            let word = &data[place..reader.at];
            match word {
                b"<<" => deep += 1,
                b">>" => deep -= 1,
                _ => {}
            }
            let value = deep > 0 || matches!(word, b"true" | b"false" | b"null");
            if piece != Piece::Operator || value {
                given.push(piece);
                continue;
            }
            let range = (start, reader.at);
            let v: Vec<f64> = (given.iter())
                .filter_map(|p| match p {
                    Piece::Number(n) => Some(f64::from(*n)),
                    _ => None,
                })
                .collect();
            let name = given.iter().rev().find_map(|p| match p {
                Piece::Name(n) => Some(n.as_slice()),
                _ => None,
            });
            let m = levels.last()?.matrix;
            let lowest = levels.len() == 1;
            // Changes the state.
            let level = levels.last_mut()?;
            macro_rules! set {
                ($about:expr) => {
                    Rc::make_mut(level).put($about, range)
                };
            }
            let many = |n: usize| v.len() >= n;
            if matches!(word, b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re") {
                path.from.get_or_insert(start);
            }
            let of_path = matches!(
                word,
                b"m" | b"l"
                    | b"c"
                    | b"v"
                    | b"y"
                    | b"h"
                    | b"re"
                    | b"W"
                    | b"W*"
                    | b"f"
                    | b"F"
                    | b"f*"
                    | b"B"
                    | b"B*"
                    | b"b"
                    | b"b*"
                    | b"S"
                    | b"s"
                    | b"n"
            );
            if path.from.is_some() && !of_path {
                path.among.push(range);
                path.paints |= matches!(word, b"BT" | b"Do" | b"sh" | b"BI" | b"q" | b"Q" | b"cm");
            }
            match word {
                b"q" => {
                    let copy = Rc::clone(level);
                    levels.push(copy);
                }
                b"Q" if lowest => out.extra.push(range),
                b"Q" => {
                    levels.pop();
                }
                b"cm" if many(6) => {
                    let by: Matrix = v[..6].try_into().ok()?;
                    Rc::make_mut(level).matrix = then(&by, &m);
                }
                b"w" if many(1) => {
                    Rc::make_mut(level).width = v[0];
                    set!(About::Other(word.to_vec()));
                }
                b"J" | b"j" | b"M" | b"d" | b"ri" | b"i" | b"Tz" | b"Ts" => {
                    set!(About::Other(word.to_vec()));
                }
                b"Tc" if many(1) => Rc::make_mut(level).room[0] = v[0],
                b"Tw" if many(1) => Rc::make_mut(level).room[1] = v[0],
                b"TL" if many(1) => {
                    text.leading = v[0];
                    Rc::make_mut(level).room[2] = v[0];
                }
                b"Tf" if many(1) => {
                    text.size = v[0];
                    set!(About::Other(word.to_vec()));
                }
                b"Tr" if many(1) => {
                    text.mode = v[0];
                    set!(About::Other(word.to_vec()));
                }
                b"gs" => {
                    let name = name?;
                    names.state(name, Rc::make_mut(level));
                    set!(About::Named(name.to_vec()));
                }
                b"g" | b"rg" | b"k" => {
                    let space = [Space::Gray, Space::Rgb, Space::Cmyk]
                        [usize::from(word == b"rg") + 2 * usize::from(word == b"k")];
                    let s = Rc::make_mut(level);
                    (s.fill_space, s.fill) = (space, space.ink(&v));
                    s.put(About::FillSpace, range);
                }
                b"G" | b"RG" | b"K" => {
                    let space = [Space::Gray, Space::Rgb, Space::Cmyk]
                        [usize::from(word == b"RG") + 2 * usize::from(word == b"K")];
                    let s = Rc::make_mut(level);
                    (s.stroke_space, s.stroke) = (space, space.ink(&v));
                    s.put(About::StrokeSpace, range);
                }
                b"cs" | b"CS" => {
                    let space = names.space(name?);
                    // A new space begins with black.
                    let ink = match space {
                        Space::Cmyk => space.ink(&[0.0, 0.0, 0.0, 1.0]),
                        Space::Other => space.ink(&[]),
                        _ => BLACK,
                    };
                    let s = Rc::make_mut(level);
                    if word == b"cs" {
                        (s.fill_space, s.fill) = (space, ink);
                        s.put(About::FillSpace, range);
                    } else {
                        (s.stroke_space, s.stroke) = (space, ink);
                        s.put(About::StrokeSpace, range);
                    }
                }
                b"sc" | b"scn" => {
                    let s = Rc::make_mut(level);
                    s.fill = s.fill_space.ink(&v);
                    s.put(About::Fill, range);
                }
                b"SC" | b"SCN" => {
                    let s = Rc::make_mut(level);
                    s.stroke = s.stroke_space.ink(&v);
                    s.put(About::Stroke, range);
                }
                b"m" if many(2) => path.start([v[0], v[1]], &m),
                b"l" if many(2) => path.to([v[0], v[1]], &m),
                b"c" if many(6) => path.curve([v[0], v[1]], [v[2], v[3]], [v[4], v[5]], &m),
                b"v" if many(4) => path.curve(path.pen, [v[0], v[1]], [v[2], v[3]], &m),
                b"y" if many(4) => path.curve([v[0], v[1]], [v[2], v[3]], [v[2], v[3]], &m),
                b"h" => path.close(&m),
                b"re" if many(4) => path.rect(&v, &m),
                b"W" | b"W*" => path.clip = Some(reader.at),
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" | b"n" => {
                    let done = std::mem::take(&mut path);
                    let clip = done.from.zip(done.clip);
                    let lines: Vec<Vec<Point>> =
                        (done.lines.into_iter()).filter(|l| l.len() > 1).collect();
                    if word != b"n"
                        && let Some(from) = done.from
                    {
                        let stroke = word.to_ascii_lowercase()[0] != b'f';
                        out.items.push(Item {
                            kind: Kind::Path,
                            range: (from, reader.at),
                            levels: levels.clone(),
                            lines: lines.clone(),
                            filled: !matches!(word, b"S" | b"s"),
                            stroked: stroke,
                            among: done.among.clone(),
                            clips: clip,
                            layers: marks.iter().flatten().copied().collect(),
                            stuck: text.from.is_some() || done.paints,
                        });
                    }
                    if let Some(range) = clip {
                        let s = Rc::make_mut(levels.last_mut()?);
                        s.clips.push(Rc::new(Clip {
                            matrix: m,
                            range,
                            among: done.among,
                        }));
                        s.open = Some(match s.open.take() {
                            None => outline(&lines),
                            Some(was) => cut(&was, &outline(&lines)),
                        });
                    }
                }
                b"Do" | b"sh" => {
                    let name = name?.to_vec();
                    let (kind, lines) = if word == b"sh" {
                        (Kind::Shading, Vec::new())
                    } else {
                        let (kind, corners) = named(names, &name);
                        (kind, vec![corners.map(|p| at(&m, p)).to_vec()])
                    };
                    let one = thing(kind, range, &levels, lines, &marks, text.from.is_some());
                    out.items.push(one);
                }
                b"BI" => inline = Some(start),
                b"ID" => {
                    reader.past_picture()?;
                    let all = (inline.take()?, reader.at);
                    let lines = vec![UNIT.map(|p| at(&m, p)).to_vec()];
                    let stuck = text.from.is_some();
                    let one = thing(Kind::Inline, all, &levels, lines, &marks, stuck);
                    out.items.push(one);
                }
                b"BT" => {
                    (text.line, text.now) = (SAME, SAME);
                    text.from = Some(start);
                    text.lines.clear();
                }
                b"ET" => {
                    if let Some(from) = text.from.take() {
                        let lines = std::mem::take(&mut text.lines);
                        let all = (from, reader.at);
                        let one = thing(Kind::Text, all, &levels, lines, &marks, false);
                        out.items.push(one);
                    }
                    if text.mode >= 4.0 {
                        Rc::make_mut(levels.last_mut()?).by_text = true;
                    }
                }
                b"Td" if many(2) => text.next(v[0], v[1]),
                b"TD" if many(2) => {
                    text.leading = -v[1];
                    text.next(v[0], v[1]);
                    Rc::make_mut(level).room[2] = -v[1];
                }
                b"T*" => text.next(0.0, -text.leading),
                b"Tm" if many(6) => {
                    text.line = v[..6].try_into().ok()?;
                    text.now = text.line;
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if word == b"'" || word == b"\"" {
                        text.next(0.0, -text.leading);
                    }
                    if word == b"\"" && many(2) {
                        let s = Rc::make_mut(level);
                        (s.room[1], s.room[0]) = (v[0], v[1]);
                    }
                    let bytes: usize = (given.iter())
                        .map(|p| match p {
                            Piece::Text(t) => t.len(),
                            _ => 0,
                        })
                        .sum();
                    text.show(bytes, &m);
                }
                b"BDC" | b"BMC" => {
                    let layer = matches!(given.first(), Some(Piece::Name(n)) if n == b"OC");
                    marks.push(layer.then_some(range));
                }
                b"EMC" => {
                    marks.pop();
                }
                _ => {}
            }
            given.clear();
        }
        out.missing = levels.len() - 1;
        let low = &levels[0];
        out.closed = out.missing == 0
            && out.extra.is_empty()
            && low.matrix == SAME
            && low.clips.is_empty()
            && low.set.is_empty()
            && low.room == [0.0; 3]
            && !low.by_text;
        if text.from.is_some() || deep != 0 {
            return None;
        }
        out.data = data;
        Some(out)
    }

    fn bytes(&self, r: Range) -> &[u8] {
        &self.data[r.0..r.1]
    }

    /// The bytes of a range without those of others inside it.
    fn without(&self, (from, to): Range, among: &[Range]) -> Vec<u8> {
        let mut out = Vec::with_capacity(to - from);
        let mut at = from;
        for (a, b) in among.iter().filter(|r| r.1 <= to) {
            out.extend_from_slice(&self.data[at..*a]);
            at = *b;
        }
        out.extend_from_slice(&self.data[at..to]);
        out
    }

    /// The operators that draw an item, and nothing else.
    pub fn own(&self, item: &Item) -> Vec<u8> {
        self.without(item.range, &item.among)
    }

    /// Writes the settings `now` has and `was` has not. The matrix comes
    /// last, so that everything before it is in the numbers of the page.
    fn settings(
        &self,
        out: &mut Vec<u8>,
        was: Option<&State>,
        now: &State,
        moved: &Matrix,
        whole: bool,
    ) -> Option<()> {
        // The matrix the drawing is in here; the page's own at first.
        let mut here = was.map_or(SAME, |s| s.matrix);
        let mut go = |out: &mut Vec<u8>, to: &Matrix| -> Option<()> {
            if *to != here {
                let by = then(to, &back(&here)?);
                out.extend_from_slice(format!("{}cm\n", nums(&by)).as_bytes());
                here = *to;
            }
            Some(())
        };
        if !whole {
            for clip in &now.clips[was.map_or(0, |s| s.clips.len())..] {
                go(out, &then(&clip.matrix, moved))?;
                out.extend_from_slice(&self.without(clip.range, &clip.among));
                out.extend_from_slice(b" n\n");
            }
        }
        for one in &now.set {
            if was.is_some_and(|s| s.set.contains(one)) {
                continue;
            }
            out.extend_from_slice(self.bytes(one.1));
            out.push(b'\n');
        }
        let room = was.map_or([0.0; 3], |s| s.room);
        for (i, word) in ["Tc", "Tw", "TL"].iter().enumerate() {
            if now.room[i] != room[i] {
                out.extend_from_slice(format!("{} {word}\n", num(now.room[i])).as_bytes());
            }
        }
        go(out, &then(&now.matrix, moved))
    }

    /// Draws an item from the page's own state, all settings with it.
    pub fn alone(&self, item: &Item, how: &Written) -> Option<Vec<u8>> {
        let state = item.state();
        if state.by_text {
            return None;
        }
        let mut out = Vec::new();
        for layer in &item.layers {
            out.extend_from_slice(self.bytes(*layer));
            out.push(b'\n');
        }
        out.extend_from_slice(b"q\n");
        let moved = how.moved.unwrap_or(SAME);
        if let Some(crop) = &how.crop {
            for (i, p) in crop.iter().enumerate() {
                let step = if i == 0 { "m " } else { "l " };
                out.extend_from_slice(format!("{}{step}", nums(p)).as_bytes());
            }
            out.extend_from_slice(b"h W n\n");
        }
        self.settings(&mut out, None, state, &moved, how.whole)?;
        out.extend_from_slice(how.before.as_bytes());
        match &how.instead {
            Some((to, bytes)) => {
                let by = then(to, &back(&then(&state.matrix, &moved))?);
                out.extend_from_slice(format!("{}cm\n", nums(&by)).as_bytes());
                out.extend_from_slice(bytes);
            }
            None => out.extend_from_slice(&self.own(item)),
        }
        out.extend_from_slice(b"\nQ\n");
        for _ in &item.layers {
            out.extend_from_slice(b"EMC\n");
        }
        Some(out)
    }

    /// `body`, which begins in the page's own state, put where `item` is.
    pub fn outside(&self, item: &Item, body: &[u8]) -> Option<Vec<u8>> {
        if item.stuck || item.levels.iter().any(|l| l.by_text) {
            return None;
        }
        let mut out = vec![b'\n'];
        for _ in &item.levels {
            out.extend_from_slice(b"Q ");
        }
        out.extend_from_slice(body);
        let mut was: Option<&State> = None;
        for level in &item.levels {
            out.extend_from_slice(b"q\n");
            self.settings(&mut out, was, level, &SAME, false)?;
            was = Some(level);
        }
        Some(out)
    }

    /// What has to stay when an item goes: settings among it, and its clip
    /// for what follows.
    pub fn rest(&self, item: &Item) -> Vec<u8> {
        let mut out = self.settings_among(item);
        if let Some(r) = item.clips {
            out.push(b'\n');
            out.extend_from_slice(&self.without(r, &item.among));
            out.extend_from_slice(b" n");
        }
        out
    }

    /// The settings made between the operators of a path.
    pub fn settings_among(&self, item: &Item) -> Vec<u8> {
        let mut out = Vec::new();
        for one in &item.among {
            out.push(b'\n');
            out.extend_from_slice(self.bytes(*one));
        }
        out
    }

    /// The drawing with parts of it written anew. What is put after
    /// everything begins in the page's own state.
    pub fn with(&self, mut parts: Vec<(Range, Vec<u8>)>, last: &[u8]) -> Vec<u8> {
        parts.extend(self.extra.iter().map(|r| (*r, Vec::new())));
        parts.sort_by_key(|(r, _)| *r);
        let mut out = Vec::with_capacity(self.data.len() + 256);
        if !self.closed {
            out.extend_from_slice(b"q\n");
        }
        let mut copied = 0;
        for ((from, to), new) in parts {
            out.extend_from_slice(&self.data[copied..from]);
            out.push(b' ');
            out.extend_from_slice(&new);
            out.push(b' ');
            copied = to;
        }
        out.extend_from_slice(&self.data[copied..]);
        for _ in 0..self.missing {
            out.extend_from_slice(b"\nQ");
        }
        out.extend_from_slice(if self.closed { b"\n" } else { b"\nQ\n" });
        out.extend_from_slice(last);
        out
    }

    /// The items the engine would lose or change (see [`Item::fragile`]).
    pub fn fragile(&self) -> Vec<usize> {
        (self.items.iter().enumerate())
            .filter(|(_, i)| i.fragile())
            .map(|(n, _)| n)
            .collect()
    }

    /// The path of an item with its points moved on the page, so that lines
    /// keep their thickness.
    pub fn path_moved(&self, item: &Item, moved: &Matrix) -> Option<Vec<u8>> {
        let m = item.state().matrix;
        let by = then(&then(&m, moved), &back(&m)?);
        let data = &self.own(item)[..];
        let mut reader = Reader::new(data);
        let mut out = String::new();
        let mut v: Vec<f64> = Vec::new();
        while let Some((from, piece)) = reader.next() {
            if let Piece::Number(n) = piece {
                v.push(f64::from(n));
                continue;
            }
            let word = &data[from..reader.at];
            if word == b"re" && v.len() >= 4 {
                let [x, y, w, h] = [v[0], v[1], v[2], v[3]];
                let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
                for (p, step) in corners.iter().zip(["m ", "l ", "l ", "l h\n"]) {
                    out.push_str(&nums(&at(&by, *p)));
                    out.push_str(step);
                }
            } else {
                for p in v.chunks_exact(2) {
                    out.push_str(&nums(&at(&by, [p[0], p[1]])));
                }
                out.push_str(std::str::from_utf8(word).ok()?);
                out.push('\n');
            }
            v.clear();
        }
        Some(out.into_bytes())
    }
}

pub(crate) const UNIT: [Point; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn thing(
    kind: Kind,
    range: Range,
    levels: &[Rc<State>],
    lines: Vec<Vec<Point>>,
    marks: &[Option<Range>],
    stuck: bool,
) -> Item {
    Item {
        kind,
        range,
        levels: levels.to_vec(),
        lines,
        filled: false,
        stroked: false,
        among: Vec::new(),
        clips: None,
        layers: marks.iter().flatten().copied().collect(),
        stuck,
    }
}

/// What `Do` draws, and its corners.
fn named(names: &Names, name: &[u8]) -> (Kind, [Point; 4]) {
    let picture = (Kind::Picture(name.to_vec()), UNIT);
    let Some(Ok(stream)) = names.get(b"XObject", name).map(Object::as_stream) else {
        return picture;
    };
    let form = (stream.dict.get(b"Subtype").and_then(Object::as_name)).is_ok_and(|n| n == b"Form");
    if !form {
        return picture;
    }
    let list = |key: &[u8]| -> Vec<f64> {
        let Ok(Ok(list)) = stream.dict.get(key).map(|o| names.follow(o).as_array()) else {
            return Vec::new();
        };
        (list.iter().filter_map(|o| names.follow(o).as_float().ok()))
            .map(f64::from)
            .collect()
    };
    let m = Matrix::try_from(list(b"Matrix")).unwrap_or(SAME);
    let corners = match list(b"BBox")[..] {
        [a, b, c, d] => [[a, b], [c, b], [c, d], [a, d]],
        _ => UNIT,
    };
    (Kind::Form(name.to_vec()), corners.map(|p| at(&m, p)))
}

/// The box around some points: left, bottom, right, top.
pub(crate) fn around<'a>(points: impl IntoIterator<Item = &'a Point>) -> Option<[f64; 4]> {
    let mut points = points.into_iter();
    let p = points.next()?;
    Some(points.fold([p[0], p[1], p[0], p[1]], |b, p| {
        [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ]
    }))
}

/// The shape a clip leaves open: itself when it is one box, however it is
/// turned, else the box around it.
fn outline(lines: &[Vec<Point>]) -> Vec<Point> {
    if let [line] = lines {
        let mut line = line.clone();
        let near = |a: Point, b: Point| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-3;
        while line.len() > 3 && near(line[0], line[line.len() - 1]) {
            line.pop();
        }
        if line.len() == 4 && turning(&line) != 0.0 {
            return line;
        }
    }
    let Some([l, b, r, t]) = around(lines.iter().flatten()) else {
        return Vec::new();
    };
    vec![[l, b], [r, b], [r, t], [l, t]]
}

/// Which way round a shape without dents goes: 1 or -1; 0 when it has dents.
fn turning(shape: &[Point]) -> f64 {
    let n = shape.len();
    let mut way = 0.0;
    for i in 0..n {
        let (a, b, c) = (shape[i], shape[(i + 1) % n], shape[(i + 2) % n]);
        let turn = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        if turn.abs() < 1e-9 {
            continue;
        }
        if way * turn < 0.0 {
            return 0.0;
        }
        way = turn.signum();
    }
    way
}

/// What two shapes without dents share.
pub(crate) fn cut(shape: &[Point], by: &[Point]) -> Vec<Point> {
    let way = turning(by);
    let mut out = shape.to_vec();
    if way == 0.0 {
        return Vec::new();
    }
    for i in 0..by.len() {
        let (a, b) = (by[i], by[(i + 1) % by.len()]);
        let side = |p: Point| way * ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]));
        let was = std::mem::take(&mut out);
        for j in 0..was.len() {
            let (p, q) = (was[j], was[(j + 1) % was.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if sp * sq < 0.0 {
                let t = sp / (sp - sq);
                out.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
            }
        }
    }
    out
}
