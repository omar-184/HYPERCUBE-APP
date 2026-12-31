//! What stands on many pages of a PDF alike: headers and footers with page
//! numbers and dates, Bates numbers, and backgrounds.
//!
//! Each is drawn by itself and marked as made here, together with how it was
//! asked for, so that it can be read back, changed and taken away later. The
//! drawing of the page is left as it is.

use std::collections::HashMap;

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};

use crate::comments::letters;
use crate::editor::drawing::{Drawing, Kind as Drawn, Names, around, at, nums};
use crate::editor::things::{content, embed, page_id, resources, seen_page};
use crate::forms::pdf_text;
use crate::structure::{fail, load, text_string, write};
use crate::{PdfError, Result};

/// What kind of thing it is. A page has one of each at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Lines at the top and the bottom.
    Header,
    /// A number that counts on over many files.
    Bates,
    /// A colour or a picture under everything.
    Background,
}

impl Kind {
    /// All of them.
    pub const ALL: [Kind; 3] = [Kind::Header, Kind::Bates, Kind::Background];

    /// The name `hc` uses, and the file.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Header => "header",
            Kind::Bates => "bates",
            Kind::Background => "background",
        }
    }

    /// The kind with this name.
    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Lines at the top and the bottom of pages.
///
/// In the texts, `{page}` stands for the number of the page, `{pages}` for
/// the last number, `{date}` and `{file}` for [`Band::date`] and
/// [`Band::file`], and `{bates}` for the Bates number.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// Top left, top middle, top right, then the same at the bottom.
    pub texts: [String; 6],
    /// Size of the letters, in points.
    pub size: f32,
    /// Their colour.
    pub color: [u8; 3],
    /// From the edge of the page to the text: up and down, and to the sides.
    pub margins: [f32; 2],
    /// The number of the first of the pages.
    pub start: usize,
    /// The date, as it is to be written.
    pub date: String,
    /// The name of the file, as it is to be written.
    pub file: String,
    /// What stands before the Bates number.
    pub before: String,
    /// What stands after it.
    pub after: String,
    /// How many digits it has at least.
    pub digits: usize,
}

impl Default for Band {
    fn default() -> Self {
        Band {
            texts: Default::default(),
            size: 10.0,
            color: [0; 3],
            margins: [28.0, 40.0],
            start: 1,
            date: String::new(),
            file: String::new(),
            before: String::new(),
            after: String::new(),
            digits: 6,
        }
    }
}

impl Band {
    /// A text with the parts of the page `n`-th in the list put in.
    fn filled(&self, text: &str, n: usize, count: usize) -> String {
        let number = self.start + n;
        let bates = format!(
            "{}{number:0digits$}{}",
            self.before,
            self.after,
            digits = self.digits.clamp(1, 15)
        );
        // One pass, so that a file called "{page}" is written so.
        let mut out = String::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let parts = [
                ("{page}", number.to_string()),
                ("{pages}", (self.start + count.max(1) - 1).to_string()),
                ("{date}", self.date.clone()),
                ("{file}", self.file.clone()),
                ("{bates}", bates.clone()),
            ];
            match parts.iter().find(|(name, _)| rest.starts_with(name)) {
                Some((name, with)) => {
                    out.push_str(with);
                    rest = &rest[name.len()..];
                }
                None => {
                    out.push('{');
                    rest = &rest[1..];
                }
            }
        }
        out + rest
    }
}

/// What lies under everything on a page. A page that brings its own white
/// paper or a scan covers it.
#[derive(Debug, Clone, PartialEq)]
pub struct Back {
    /// The colour of the whole page.
    pub color: Option<[u8; 3]>,
    /// A picture file, as large as fits on the page.
    pub picture: Option<Vec<u8>>,
    /// How strongly it is seen: 1 for all, 0 for nothing.
    pub cover: f32,
}

impl Default for Back {
    fn default() -> Self {
        Back {
            color: None,
            picture: None,
            cover: 1.0,
        }
    }
}

/// What is to stand on the pages.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Headers and footers.
    Header(Band),
    /// Bates numbers.
    Bates(Band),
    /// A background.
    Background(Back),
}

impl What {
    /// Which kind it is.
    pub fn kind(&self) -> Kind {
        match self {
            What::Header(_) => Kind::Header,
            What::Bates(_) => Kind::Bates,
            What::Background(_) => Kind::Background,
        }
    }
}

/// Something found in a file, and the pages it stands on.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// What it is and how it was asked for. The picture of a background is
    /// not given, only that there is one: it is empty then.
    pub what: What,
    /// The pages, from 1.
    pub pages: Vec<usize>,
}

/// Our mark on a drawing and on the part of the page that calls it. Its value
/// names the kind.
pub(crate) const MARK: &[u8] = b"HypercubePart";
/// How it was asked for.
const ASKED: &[u8] = b"HypercubeAsked";
/// How far each of the six texts was moved inwards, to be beside the other
/// kind and not on it.
const MOVED: &[u8] = b"HypercubeMoved";

fn marked(dict: &Dictionary) -> Option<Kind> {
    let name = dict.get(MARK).ok()?.as_name().ok()?;
    Kind::from_name(std::str::from_utf8(name).ok()?)
}

fn stream<'a>(doc: &'a lopdf::Document, o: &'a Object) -> Option<&'a Stream> {
    doc.dereference(o).ok()?.1.as_stream().ok()
}

fn color(c: [u8; 3]) -> Object {
    let list = c.iter().map(|v| Object::Integer(i64::from(*v)));
    Object::Array(list.collect())
}

/// How it was asked for, to be kept in the file.
fn asked(what: &What, picture: Option<ObjectId>) -> Dictionary {
    match what {
        What::Header(b) | What::Bates(b) => dictionary! {
            "Texts" => b.texts.iter().map(|t| pdf_text(t)).collect::<Vec<_>>(),
            "Size" => Object::Real(b.size), "Color" => color(b.color),
            "Margins" => b.margins.iter().map(|m| Object::Real(*m)).collect::<Vec<_>>(),
            "Start" => b.start as i64, "Digits" => b.digits as i64,
            "Date" => pdf_text(&b.date), "File" => pdf_text(&b.file),
            "Before" => pdf_text(&b.before), "After" => pdf_text(&b.after),
        },
        What::Background(b) => {
            let mut out = dictionary! { "Cover" => Object::Real(b.cover) };
            if let Some(c) = b.color {
                out.set("Color", color(c));
            }
            if let Some(p) = picture {
                out.set("Picture", p);
            }
            out
        }
    }
}

fn read(doc: &lopdf::Document, kind: Kind, form: &Dictionary) -> Option<What> {
    let asked = doc
        .dereference(form.get(ASKED).ok()?)
        .ok()?
        .1
        .as_dict()
        .ok()?;
    let get = |key: &str| Some(doc.dereference(asked.get(key.as_bytes()).ok()?).ok()?.1);
    let text = |o: &Object| o.as_str().map(text_string).unwrap_or_default();
    let words = |key: &str| get(key).map(text).unwrap_or_default();
    let number = |key: &str| get(key).and_then(|o| o.as_float().ok());
    let whole = |key: &str| {
        let n = get(key).and_then(|o| o.as_i64().ok());
        n.and_then(|n| usize::try_from(n).ok())
    };
    let numbers = |key: &str| -> Vec<f32> {
        let list = get(key).and_then(|o| o.as_array().ok());
        (list.into_iter().flatten())
            .filter_map(|o| o.as_float().ok())
            .collect()
    };
    let color: Option<[u8; 3]> = numbers("Color")
        .iter()
        .map(|v| *v as u8)
        .collect::<Vec<_>>()
        .try_into()
        .ok();
    if kind == Kind::Background {
        return Some(What::Background(Back {
            color,
            picture: get("Picture").map(|_| Vec::new()),
            cover: number("Cover").unwrap_or(1.0),
        }));
    }
    let usual = Band::default();
    let texts = get("Texts")?.as_array().ok()?;
    let mut band = Band {
        size: number("Size").unwrap_or(usual.size),
        color: color.unwrap_or(usual.color),
        margins: numbers("Margins").try_into().unwrap_or(usual.margins),
        start: whole("Start").unwrap_or(usual.start),
        digits: whole("Digits").unwrap_or(usual.digits),
        date: words("Date"),
        file: words("File"),
        before: words("Before"),
        after: words("After"),
        ..usual
    };
    for (to, from) in band.texts.iter_mut().zip(texts) {
        *to = text(from);
    }
    Some(match kind {
        Kind::Bates => What::Bates(band),
        _ => What::Header(band),
    })
}

/// A file whose headers, numbers and backgrounds are worked on.
pub struct Furniture {
    doc: lopdf::Document,
}

impl Furniture {
    /// Reads a file.
    pub fn open(bytes: &[u8]) -> Result<Furniture> {
        Ok(Furniture { doc: load(bytes)? })
    }

    /// The file with the changes.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        write(&mut self.doc)
    }

    /// Number of pages.
    pub fn pages(&self) -> usize {
        self.doc.get_pages().len()
    }

    /// The names by which a page can call drawings of ours.
    fn ours(&self, page: ObjectId) -> Vec<(Vec<u8>, Kind)> {
        let own = resources(&self.doc, page);
        let list = own.get(b"XObject").ok().and_then(|o| o.as_dict().ok());
        (list.into_iter().flat_map(|l| l.iter()))
            .filter_map(|(name, o)| Some((name.clone(), marked(&stream(&self.doc, o)?.dict)?)))
            .collect()
    }

    /// What Hypercube has put on the pages.
    pub fn list(&self) -> Vec<Found> {
        let mut out: Vec<Found> = Vec::new();
        for (page, id) in self.doc.get_pages() {
            for (name, kind) in self.ours(id) {
                let own = resources(&self.doc, id);
                let what = (own.get(b"XObject").ok())
                    .and_then(|o| o.as_dict().ok()?.get(&name).ok())
                    .and_then(|o| read(&self.doc, kind, &stream(&self.doc, o)?.dict));
                let Some(what) = what else { continue };
                match out.iter_mut().find(|f| f.what == what) {
                    Some(f) => f.pages.push(page as usize),
                    None => out.push(Found {
                        what,
                        pages: vec![page as usize],
                    }),
                }
            }
        }
        out
    }

    /// Takes everything of a kind away again. Gives how many pages had it.
    pub fn remove(&mut self, kind: Kind) -> Result<usize> {
        let pages = self.doc.get_pages();
        let mut had = 0;
        for (n, id) in pages.values().enumerate() {
            crate::step(n, pages.len())?;
            let names: Vec<Vec<u8>> = (self.ours(*id).into_iter())
                .filter(|(_, k)| *k == kind)
                .map(|(name, _)| name)
                .collect();
            if names.is_empty() {
                continue;
            }
            had += 1;
            self.take_off(*id, kind, &names)?;
        }
        if had > 0 {
            self.doc.prune_objects();
        }
        Ok(had)
    }

    fn take_off(&mut self, id: ObjectId, kind: Kind, names: &[Vec<u8>]) -> Result<()> {
        // The parts of the page that only call it.
        let had = self.doc.get_page_contents(id);
        let parts: Vec<Object> = (had.iter())
            .filter(|part| {
                let part = self.doc.objects.get(part).and_then(|o| o.as_stream().ok());
                part.and_then(|s| marked(&s.dict)) != Some(kind)
            })
            .map(|part| Object::Reference(*part))
            .collect();
        // Another change may have written the page anew, in one part.
        let merged = had.len() - parts.len() < names.len();
        let mut own = resources(&self.doc, id);
        let page = self.doc.get_dictionary_mut(id).map_err(fail)?;
        page.set("Contents", parts);
        let mut new = None;
        if merged {
            let data = content(&self.doc, id)?;
            let names_in = Names {
                doc: &self.doc,
                resources: &own,
            };
            let drawing = Drawing::read(data, &names_in).ok_or_else(|| {
                PdfError::Invalid("the drawing of this page cannot be read for certain".into())
            })?;
            let gone = (drawing.items.iter())
                .filter(|i| matches!(&i.kind, Drawn::Form(name) if names.contains(name)))
                .map(|i| (i.range, Vec::new()))
                .collect();
            let mut s = Stream::new(dictionary! {}, drawing.with(gone, b""));
            s.compress().map_err(fail)?;
            new = Some(s);
        }
        if let Ok(list) = own.get_mut(b"XObject").and_then(Object::as_dict_mut) {
            for name in names {
                list.remove(name);
            }
        }
        let new = new.map(|s| self.doc.add_object(s));
        let page = self.doc.get_dictionary_mut(id).map_err(fail)?;
        page.set("Resources", own);
        if let Some(new) = new {
            page.set("Contents", new);
        }
        Ok(())
    }

    /// Puts it on the given pages, counted from 1, in place of what of its
    /// kind was in the file. An empty picture keeps the one that was there.
    pub fn put(&mut self, what: &What, pages: &[usize]) -> Result<()> {
        let mut sorted = pages.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.is_empty() {
            return Err(PdfError::Invalid("no pages given".into()));
        }
        for page in &sorted {
            page_id(&self.doc, *page)?;
        }
        let picture = match what {
            What::Background(b) => {
                if !(b.cover.is_finite() && (b.color.is_some() || b.picture.is_some())) {
                    return Err(PdfError::Invalid("choose a color or a picture".into()));
                }
                self.picture(b)?
            }
            What::Header(b) | What::Bates(b) => {
                check(b)?;
                None
            }
        };
        let kept = asked(what, picture.map(|p| p.0));
        self.remove_but(what.kind(), picture.map(|p| p.0))?;
        let kept = self.doc.add_object(kept);
        let open = (self.doc).add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
        let close = (self.doc).add_object(Stream::new(dictionary! {}, b"\nQ\n".to_vec()));
        // Pages of one size share a drawing where it is the same on all.
        let mut made: HashMap<String, ObjectId> = HashMap::new();
        for (n, page) in sorted.iter().enumerate() {
            crate::step(n, sorted.len())?;
            let id = page_id(&self.doc, *page)?;
            let (to_page, size) = seen_page(&self.doc, id)?;
            let moved = match what {
                What::Header(b) | What::Bates(b) => self.room(id, b),
                What::Background(_) => [0.0; 6],
            };
            let body = match what {
                What::Header(b) | What::Bates(b) => band(b, moved, n, sorted.len(), size)?,
                What::Background(b) => back(b, picture.map(|p| p.1), size),
            };
            let body = format!("{}cm\n{body}", nums(&to_page));
            let form = match made.get(&body) {
                Some(form) => *form,
                None => {
                    let corners = [[0.0, 0.0], [size.0, size.1]].map(|p| at(&to_page, p));
                    let frame = around(&corners).unwrap_or_default();
                    let form = self.form(what, &body, frame, kept, picture.map(|p| p.0))?;
                    if let Some(Object::Stream(s)) = self.doc.objects.get_mut(&form) {
                        s.dict
                            .set(MOVED, moved.map(|m| Object::Real(m as f32)).to_vec());
                    }
                    made.insert(body, form);
                    form
                }
            };
            self.call(id, what.kind(), form, (open, close))?;
        }
        Ok(())
    }

    /// How far each text has to move inwards so that it does not stand on a
    /// header or a Bates number the page has already.
    fn room(&self, page: ObjectId, b: &Band) -> [f64; 6] {
        let own = resources(&self.doc, page);
        let list = own.get(b"XObject").ok().and_then(|o| o.as_dict().ok());
        let mut out = [0.0; 6];
        for (_, o) in list.into_iter().flat_map(|l| l.iter()) {
            let Some(form) = stream(&self.doc, o).map(|s| &s.dict) else {
                continue;
            };
            let other = marked(form).and_then(|kind| read(&self.doc, kind, form));
            let Some(What::Header(other) | What::Bates(other)) = other else {
                continue;
            };
            let moved = form.get(MOVED).and_then(Object::as_array).ok();
            let high = |b: &Band, i: usize| {
                let lines = b.texts[i].lines().count().max(1);
                f64::from(b.size) * 1.2 * lines as f64
            };
            for (i, to) in out.iter_mut().enumerate() {
                let empty = |b: &Band| b.texts[i].trim().is_empty();
                if empty(b) || empty(&other) {
                    continue;
                }
                let at = moved.and_then(|m| m.get(i)?.as_float().ok());
                let from = f64::from(other.margins[0] + at.unwrap_or(0.0));
                let end = from + high(&other, i);
                let mine = f64::from(b.margins[0]);
                if mine + 0.1 < end && from + 0.1 < mine + high(b, i) {
                    *to = end - mine;
                }
            }
        }
        out
    }

    /// Removes a kind, but not this picture, which is used again.
    fn remove_but(&mut self, kind: Kind, picture: Option<ObjectId>) -> Result<()> {
        // Nothing points to it for a moment, so it would be swept away.
        let held = picture.and_then(|id| Some((id, self.doc.objects.get(&id)?.clone())));
        let mask = held.as_ref().and_then(|(_, o)| {
            let id = (o.as_stream().ok()?.dict.get(b"SMask").ok()?)
                .as_reference()
                .ok()?;
            Some((id, self.doc.objects.get(&id)?.clone()))
        });
        self.remove(kind)?;
        for (id, o) in held.into_iter().chain(mask) {
            self.doc.objects.insert(id, o);
        }
        Ok(())
    }

    /// The picture of a background, in the file, with its size in pixels.
    fn picture(&mut self, b: &Back) -> Result<Option<(ObjectId, (f64, f64))>> {
        match &b.picture {
            None => Ok(None),
            Some(file) if !file.is_empty() => embed(&mut self.doc, file).map(Some),
            Some(_) => {
                let found = (self.doc.get_pages().values())
                    .flat_map(|id| {
                        let own = resources(&self.doc, *id);
                        let list = own.get(b"XObject").and_then(Object::as_dict).cloned();
                        list.unwrap_or_default()
                    })
                    .find_map(|(_, o)| {
                        let form = &stream(&self.doc, &o)?.dict;
                        (marked(form)? == Kind::Background).then_some(())?;
                        let asked = self.doc.dereference(form.get(ASKED).ok()?).ok()?.1;
                        let id = asked.as_dict().ok()?.get(b"Picture").ok()?;
                        let id = id.as_reference().ok()?;
                        let dict = &self.doc.objects.get(&id)?.as_stream().ok()?.dict;
                        let side = |key: &[u8]| dict.get(key).ok()?.as_float().ok();
                        let size = (side(b"Width")?.into(), side(b"Height")?.into());
                        Some((id, size))
                    });
                found
                    .map(Some)
                    .ok_or_else(|| PdfError::Invalid("choose a picture first".into()))
            }
        }
    }

    fn form(
        &mut self,
        what: &What,
        body: &str,
        frame: [f64; 4],
        kept: ObjectId,
        picture: Option<ObjectId>,
    ) -> Result<ObjectId> {
        let own = match what {
            What::Background(b) => {
                let c = Object::Real(b.cover.clamp(0.0, 1.0));
                let mut own = dictionary! {
                    "ExtGState" => dictionary! { "Gs" => dictionary! { "ca" => c } },
                };
                if let Some(p) = picture {
                    own.set("XObject", dictionary! { "Im" => p });
                }
                own
            }
            _ => dictionary! {
                "Font" => dictionary! { "Hv" => dictionary! {
                    "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
                    "Encoding" => "WinAnsiEncoding",
                } },
            },
        };
        let mut dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => own,
            "BBox" => frame.map(|v| Object::Real(v as f32)).to_vec(),
        };
        dict.set(MARK, what.kind().name());
        dict.set(ASKED, kept);
        let mut form = Stream::new(dict, body.as_bytes().to_vec());
        form.compress().map_err(fail)?;
        Ok(self.doc.add_object(form))
    }

    /// Has a page draw it, under everything or over it.
    fn call(
        &mut self,
        id: ObjectId,
        kind: Kind,
        form: ObjectId,
        (open, close): (ObjectId, ObjectId),
    ) -> Result<()> {
        let mut own = resources(&self.doc, id);
        if own.get(b"XObject").and_then(Object::as_dict).is_err() {
            own.set("XObject", Dictionary::new());
        }
        let list = own.get_mut(b"XObject").and_then(Object::as_dict_mut);
        let list = list.map_err(fail)?;
        let name = (1..)
            .map(|n| format!("HcPart{n}"))
            .find(|n| !list.has(n.as_bytes()))
            .unwrap_or_default();
        list.set(name.as_str(), form);
        let about = match kind {
            Kind::Background => "/Type /Background",
            _ => "/Type /Pagination",
        };
        let mut dict = dictionary! {};
        dict.set(MARK, kind.name());
        let call = format!("q /Artifact <<{about}>> BDC /{name} Do EMC Q\n");
        let call = self.doc.add_object(Stream::new(dict, call.into_bytes()));
        let mut parts: Vec<ObjectId> = self.doc.get_page_contents(id);
        if kind == Kind::Background {
            parts.insert(0, call);
        } else {
            // Many programs leave the page moved or scaled at its end.
            let ours = |part: &ObjectId| {
                let part = self.doc.objects.get(part).and_then(|o| o.as_stream().ok());
                part.is_some_and(|s| marked(&s.dict).is_some())
            };
            let closed = parts.iter().rev().find(|p| !ours(p)).is_none_or(|p| {
                let last = self.doc.objects.get(p).and_then(|o| o.as_stream().ok());
                last.is_some_and(|s| s.content == b"\nQ\n")
            });
            if !closed {
                parts.insert(0, open);
                parts.push(close);
            }
            parts.push(call);
        }
        let page = self.doc.get_dictionary_mut(id).map_err(fail)?;
        page.set("Resources", own);
        let parts: Vec<Object> = parts.into_iter().map(Object::Reference).collect();
        page.set("Contents", parts);
        Ok(())
    }
}

fn check(b: &Band) -> Result<()> {
    let bad = |why: &str| Err(PdfError::Invalid(why.into()));
    if b.texts.iter().all(|t| t.trim().is_empty()) {
        return bad("type what is to stand on the pages first");
    }
    if !(b.size.is_finite() && (2.0..=200.0).contains(&b.size)) {
        return bad("the size of the letters must be between 2 and 200");
    }
    if !b.margins.iter().all(|m| m.is_finite() && *m >= 0.0) {
        return bad("the margins must be 0 or more");
    }
    let whole = [&b.date, &b.file, &b.before, &b.after];
    for text in b.texts.iter().chain(whole) {
        if !crate::can_write(text) {
            return Err(crate::writing::cannot_write(text));
        }
    }
    Ok(())
}

/// The lines of a page, counted from its top left corner.
fn band(b: &Band, moved: [f64; 6], n: usize, count: usize, (w, h): (f64, f64)) -> Result<String> {
    let mut out = String::new();
    let c = b.color.map(|v| f64::from(v) / 255.0);
    out.push_str(&format!("{0}rg {0}RG\n", nums(&c)));
    let size = f64::from(b.size);
    let [up, side] = b.margins.map(f64::from);
    for (i, text) in b.texts.iter().enumerate() {
        let text = b.filled(text, n, count);
        if text.trim().is_empty() {
            continue;
        }
        let lines = letters::lines(&text, f64::INFINITY, false);
        let step = size * 1.2;
        let up = up + moved[i];
        for (k, line) in lines.iter().enumerate() {
            let wide = line.width * size;
            let x = match i % 3 {
                0 => side,
                1 => (w - wide) / 2.0,
                _ => w - side - wide,
            };
            // The top of the first line, or the foot of the last one.
            let y = if i < 3 {
                up + size * 0.75 + step * k as f64
            } else {
                h - up - step * (lines.len() - 1 - k) as f64
            };
            letters::draw(line, &mut out, (x, y), size, false);
        }
    }
    Ok(out)
}

fn back(b: &Back, picture: Option<(f64, f64)>, (w, h): (f64, f64)) -> String {
    let mut out = "/Gs gs\n".to_string();
    if let Some(c) = b.color {
        let c = c.map(|v| f64::from(v) / 255.0);
        out.push_str(&format!("{}rg {}re f\n", nums(&c), nums(&[0.0, 0.0, w, h])));
    }
    if let Some((pw, ph)) = picture {
        let k = (w / pw).min(h / ph);
        let (iw, ih) = (pw * k, ph * k);
        let (x, y) = ((w - iw) / 2.0, (h - ih) / 2.0);
        out.push_str(&format!(
            "q {}cm /Im Do Q\n",
            nums(&[iw, 0.0, 0.0, -ih, x, y + ih])
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, PageSize};

    fn file(turn: i64) -> Vec<u8> {
        let size = PageSize {
            width: 400.0,
            height: 600.0,
        };
        let made = Document::blank(&[size; 4]).unwrap().to_bytes().unwrap();
        let mut doc = load(&made).unwrap();
        // Pages that end moved and scaled, as some programs leave them.
        let part = doc.add_object(Stream::new(
            dictionary! {},
            b"0.5 0 0 0.5 90 90 cm 0 0 1 rg 100 100 50 50 re f".to_vec(),
        ));
        for (_, id) in doc.get_pages() {
            let page = doc.get_dictionary_mut(id).unwrap();
            page.set("Rotate", turn);
            page.set("Contents", part);
        }
        write(&mut doc).unwrap()
    }

    fn header() -> Band {
        let mut b = Band {
            date: "30/12/2026".into(),
            file: "Report {page}".into(),
            start: 5,
            ..Band::default()
        };
        b.texts[0] = "{file}".into();
        b.texts[4] = "{page} of {pages}, {date} {x}".into();
        b
    }

    fn text(bytes: &[u8], page: usize) -> String {
        let doc = Document::from_bytes(bytes.to_vec()).unwrap();
        doc.text(&[page]).unwrap()
    }

    /// The colour drawn at a point, in parts of the page.
    fn seen(bytes: &[u8], x: f32, y: f32) -> [u8; 3] {
        let doc = Document::from_bytes(bytes.to_vec()).unwrap();
        let shot = doc.render(1, 400).unwrap();
        let at = |v: f32, n: u32| ((v * n as f32) as u32).min(n - 1);
        let i = ((at(y, shot.height) * shot.width + at(x, shot.width)) * 4) as usize;
        shot.rgba[i..i + 3].try_into().unwrap()
    }

    #[test]
    fn a_number_and_a_footer_in_one_corner_stand_one_above_the_other() {
        let band = |text: &str| {
            let mut b = Band::default();
            b.texts[5] = text.into();
            b
        };
        let inside = |bytes: &[u8], y: f32| {
            let doc = Document::from_bytes(bytes.to_vec()).unwrap();
            let area = [0.0, y / 600.0, 1.0, 11.0 / 600.0];
            doc.text_inside(1, area).unwrap().trim().to_string()
        };
        let mut f = Furniture::open(&file(0)).unwrap();
        f.put(&What::Header(band("Foot")), &[1]).unwrap();
        f.put(&What::Bates(band("Number")), &[1]).unwrap();
        // Changing the first again does not bring them together either.
        for _ in 0..2 {
            let bytes = f.to_bytes().unwrap();
            assert_eq!(inside(&bytes, 563.0), "Foot");
            assert_eq!(inside(&bytes, 551.0), "Number");
            f.put(&What::Header(band("Foot")), &[1]).unwrap();
        }
    }

    #[test]
    fn headers_are_put_read_changed_and_removed() {
        for turn in [0, 90] {
            let plain = file(turn);
            let mut f = Furniture::open(&plain).unwrap();
            f.put(&What::Header(header()), &[2, 3, 4]).unwrap();
            let bytes = f.to_bytes().unwrap();
            assert!(text(&bytes, 1).trim().is_empty());
            let two = text(&bytes, 2);
            assert!(two.contains("Report {page}"), "{two}");
            assert!(two.contains("5 of 7, 30/12/2026 {x}"), "{two}");
            assert!(text(&bytes, 4).contains("7 of 7"));

            let mut f = Furniture::open(&bytes).unwrap();
            let found = f.list();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].pages, [2, 3, 4]);
            assert_eq!(found[0].what, What::Header(header()));

            let mut other = header();
            other.texts = Default::default();
            other.texts[2] = "Draft".into();
            f.put(&What::Header(other), &[1]).unwrap();
            let bytes = f.to_bytes().unwrap();
            assert!(text(&bytes, 1).contains("Draft"));
            assert!(text(&bytes, 2).trim().is_empty());

            assert_eq!(f.remove(Kind::Header).unwrap(), 1);
            let bytes = f.to_bytes().unwrap();
            assert!(f.list().is_empty() && text(&bytes, 1).trim().is_empty());
            for (x, y) in [(0.3, 0.3), (0.3, 0.7), (0.7, 0.3), (0.45, 0.7)] {
                assert_eq!(seen(&bytes, x, y), seen(&plain, x, y));
            }
        }
    }

    #[test]
    fn a_page_written_anew_still_gives_it_back() {
        let mut f = Furniture::open(&file(0)).unwrap();
        f.put(&What::Header(header()), &[1]).unwrap();
        let mut b = Band {
            before: "AB-".into(),
            after: "-X".into(),
            start: 41,
            ..Band::default()
        };
        b.texts[5] = "{bates}".into();
        f.put(&What::Bates(b), &[1, 2]).unwrap();
        // All its parts in one, as moving a picture leaves it.
        let id = page_id(&f.doc, 1).unwrap();
        let one = content(&f.doc, id).unwrap();
        let one = f.doc.add_object(Stream::new(dictionary! {}, one));
        f.doc.get_dictionary_mut(id).unwrap().set("Contents", one);
        let mut f = Furniture::open(&f.to_bytes().unwrap()).unwrap();
        assert_eq!(f.list().len(), 2);
        assert_eq!(f.remove(Kind::Header).unwrap(), 1);
        let bytes = f.to_bytes().unwrap();
        assert!(!text(&bytes, 1).contains("of"));
        assert!(text(&bytes, 1).contains("AB-000041-X"));
        assert!(text(&bytes, 2).contains("AB-000042-X"));
    }

    #[test]
    fn a_background_lies_under_the_page_and_keeps_its_picture() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(40, 20, image::Rgb([255, 0, 0]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut f = Furniture::open(&file(0)).unwrap();
        let mut b = Back {
            color: Some([200, 255, 200]),
            picture: Some(png.into_inner()),
            cover: 1.0,
        };
        f.put(&What::Background(b.clone()), &[1, 2, 3, 4]).unwrap();
        let bytes = f.to_bytes().unwrap();
        assert_eq!(seen(&bytes, 0.1, 0.1), [200, 255, 200]);
        assert_eq!(seen(&bytes, 0.8, 0.5), [255, 0, 0]);
        // What the page draws lies over it: a blue box from (140, 140).
        assert_eq!(seen(&bytes, 0.38, 0.75), [0, 0, 255]);
        // Changed without giving the picture again.
        let mut f = Furniture::open(&bytes).unwrap();
        b.picture = Some(Vec::new());
        assert_eq!(f.list()[0].what, What::Background(b.clone()));
        b.color = None;
        b.cover = 0.5;
        f.put(&What::Background(b), &[1, 2, 3, 4]).unwrap();
        let bytes = f.to_bytes().unwrap();
        assert_eq!(seen(&bytes, 0.1, 0.1), [255, 255, 255]);
        let half = seen(&bytes, 0.8, 0.5);
        assert!(half[0] == 255 && (120..=136).contains(&half[1]), "{half:?}");
        assert_eq!(f.remove(Kind::Background).unwrap(), 4);
        assert_eq!(seen(&f.to_bytes().unwrap(), 0.8, 0.5), [255, 255, 255]);
    }

    #[test]
    fn what_cannot_be_done_is_said() {
        let mut f = Furniture::open(&file(0)).unwrap();
        assert!(f.put(&What::Header(Band::default()), &[1]).is_err());
        assert!(f.put(&What::Header(header()), &[9]).is_err());
        assert!(f.put(&What::Header(header()), &[]).is_err());
        assert!(f.put(&What::Background(Back::default()), &[1]).is_err());
        let again = Back {
            picture: Some(Vec::new()),
            ..Back::default()
        };
        assert!(f.put(&What::Background(again), &[1]).is_err());
        assert!(f.list().is_empty());
    }
}
