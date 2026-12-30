//! Keeping a change to a page's text without touching the rest of the page.
//!
//! The engine writes a page's whole drawing anew when text of it goes, and on
//! the way changes what it does not know: colours made of patterns or inks,
//! letters of a font that shares its name with another, the space between
//! letters. So it is only asked for the new text. Here the operators that drew
//! the old text are taken out of the drawing as the file has it, and the new
//! text is put after it.

use std::collections::{BTreeMap, HashMap};

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};
use pdfium_render::prelude::*;

use super::drawing::{Item, Kind, Matrix, Point, back, num, nums};
use super::things::{Sheet, each_reference, inside, names_in};
use super::tokens::{Piece, Reader};
use crate::{Document, Result};

type Range = (usize, usize);

/// An operator that shows text.
#[derive(Debug, Clone, PartialEq)]
struct Show {
    range: Range,
    /// What it does before it shows text: `T*`, and for `"` the room between
    /// words and letters.
    first: String,
    /// Its letters, as a `TJ` takes them.
    list: String,
    /// Its letters as the file has them, and the name of their font.
    codes: Vec<u8>,
    font: Vec<u8>,
    size: f64,
    rise: f64,
    /// What comes after is only seen through its letters.
    clips: bool,
    /// The step before its first letter, in thousandths.
    step: f64,
    /// The next one goes on where this one ends.
    joined: bool,
    /// Steps between this and the next one, which are operators of their own.
    steps: Vec<Range>,
}

/// The operators that show text, in order; those without letters draw
/// nothing. `None` when the drawing cannot be read.
fn shows(data: &[u8]) -> Option<Vec<Show>> {
    let mut out: Vec<Show> = Vec::new();
    let mut reader = Reader::new(data);
    let mut given: Vec<Piece> = Vec::new();
    let mut start = 0;
    let (mut size, mut rise, mut clips) = (0.0, 0.0, false);
    let mut font: Vec<u8> = Vec::new();
    let mut saved = Vec::new();
    // Whether the pen is where the last text left it.
    let mut after = false;
    let mut deep = 0_i32;
    while let Some((at, piece)) = reader.next() {
        if given.is_empty() {
            start = at;
        }
        let word = &data[at..reader.at];
        match word {
            b"<<" => deep += 1,
            b">>" => deep -= 1,
            _ => {}
        }
        if piece != Piece::Operator || deep > 0 || matches!(word, b"true" | b"false" | b"null") {
            given.push(piece);
            continue;
        }
        let number = |back: usize| match given.len().checked_sub(back).map(|i| &given[i]) {
            Some(Piece::Number(n)) => Some(f64::from(*n)),
            _ => None,
        };
        match word {
            b"q" => saved.push((size, rise, clips, font.clone())),
            b"Q" => {
                if let Some(was) = saved.pop() {
                    (size, rise, clips, font) = was;
                }
            }
            b"Tf" => {
                size = number(1)?;
                if let Some(Piece::Name(n)) = given.len().checked_sub(2).map(|i| &given[i]) {
                    font.clone_from(n);
                }
            }
            b"Ts" => rise = number(1)?,
            b"Tr" => clips = number(1)? >= 4.0,
            b"BT" | b"Td" | b"TD" | b"Tm" | b"T*" => after = false,
            b"ID" => reader.past_picture()?,
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                let first = match word {
                    b"'" => "T* ".to_string(),
                    b"\"" => format!("{} Tw {} Tc T* ", num(number(3)?), num(number(2)?)),
                    _ => String::new(),
                };
                let mut list = String::new();
                let mut codes = Vec::new();
                let mut step = 0.0;
                let mut letters = false;
                for piece in given.iter().skip(if word == b"\"" { 2 } else { 0 }) {
                    match piece {
                        Piece::Text(t) if !t.is_empty() => {
                            letters = true;
                            codes.extend_from_slice(t);
                            list.push('<');
                            list.extend(t.iter().map(|b| format!("{b:02X}")));
                            list.push('>');
                        }
                        Piece::Number(n) => {
                            if !letters {
                                step += f64::from(*n);
                            }
                            list.push_str(&format!("{} ", num(f64::from(*n))));
                        }
                        _ => {}
                    }
                }
                let range = (start, reader.at);
                if !first.is_empty() {
                    after = false;
                }
                if letters {
                    if after && let Some(last) = out.last_mut() {
                        last.joined = true;
                    }
                    after = true;
                    out.push(Show {
                        range,
                        first,
                        list,
                        codes,
                        font: font.clone(),
                        size,
                        rise,
                        clips,
                        step,
                        joined: false,
                        steps: Vec::new(),
                    });
                } else if after && let Some(last) = out.last_mut() {
                    last.steps.push(range);
                }
            }
            _ => {}
        }
        given.clear();
    }
    Some(out)
}

/// Whether every text of a drawing ends.
fn whole(data: &[u8]) -> bool {
    let mut reader = Reader::new(data);
    let mut open = 0_i32;
    while let Some((at, piece)) = reader.next() {
        match &data[at..reader.at] {
            b"BT" if piece == Piece::Operator => open += 1,
            b"ET" if piece == Piece::Operator => open -= 1,
            _ => {}
        }
    }
    open == 0
}

/// A text object as the engine has it.
#[derive(Debug, Clone)]
struct Text {
    matrix: Matrix,
    size: f64,
}

/// A page that is ready to be changed: its file, and which operator draws
/// which object of the engine.
pub(crate) struct Ready {
    doc: lopdf::Document,
    pub page: usize,
    sheet: Sheet,
    shows: Vec<Show>,
    /// By the engine's number of an object.
    texts: HashMap<usize, (usize, Text)>,
    paths: HashMap<usize, usize>,
}

/// What became of the objects of a page.
#[derive(Debug, Default)]
pub(crate) struct Fates {
    pub gone: Vec<usize>,
    /// Moved on the page, right and up.
    pub moved: Vec<(usize, f32, f32)>,
    /// There is new text.
    pub new: bool,
}

/// The names of the page's fonts made different for the engine, which takes
/// two parts of one font for one. Gives back what they were.
fn apart(doc: &mut lopdf::Document, page: ObjectId) -> Vec<(ObjectId, Object)> {
    let Ok(fonts) = doc.get_page_fonts(page) else {
        return Vec::new();
    };
    let follow = |o: &Object| doc.dereference(o).map(|(_, o)| o.clone()).ok();
    let mut seen: Vec<(String, ObjectId)> = Vec::new();
    let mut new: Vec<(ObjectId, String)> = Vec::new();
    let resources = super::things::resources(doc, page);
    let Ok(list) = resources.get(b"Font").and_then(Object::as_dict) else {
        return Vec::new();
    };
    for name in fonts.keys() {
        let Ok(id) = list.get(name).and_then(Object::as_reference) else {
            continue;
        };
        let Some(Object::Dictionary(font)) = follow(&Object::Reference(id)) else {
            continue;
        };
        let text = |key: &[u8]| {
            let v = follow(font.get(key).ok()?)?;
            Some(String::from_utf8_lossy(v.as_name().ok()?).into_owned())
        };
        let (Some(kind), Some(base)) = (text(b"Subtype"), text(b"BaseFont")) else {
            continue;
        };
        if kind == "Type3" {
            continue;
        }
        // A font of many letters has its file in a part of its own.
        let part = (font.get(b"DescendantFonts").ok())
            .and_then(follow)
            .and_then(|l| l.as_array().ok()?.first().cloned());
        let part_id = part.as_ref().and_then(|p| p.as_reference().ok());
        let holds = match &part {
            Some(p) => follow(p).and_then(|p| p.as_dict().ok().cloned()),
            None => Some(font.clone()),
        };
        let inside = holds
            .and_then(|f| f.get(b"FontDescriptor").ok().and_then(follow))
            .and_then(|d| d.as_dict().ok().cloned())
            .is_some_and(|d| {
                [&b"FontFile"[..], b"FontFile2", b"FontFile3"]
                    .iter()
                    .any(|k| d.has(k))
            });
        if !inside {
            continue;
        }
        // The engine reads a name without the mark of a part.
        let plain = |n: &str| match n.as_bytes().get(6) {
            Some(b'+') if n.len() > 7 => n[7..].to_string(),
            _ => n.to_string(),
        };
        let mut now = base.clone();
        let mut n = 0;
        while (seen.iter()).any(|(s, other)| *s == plain(&now) && *other != id) {
            // Of two marks the engine takes the first off, if any.
            let mark = match base.get(..7) {
                Some(m) if n == 0 && m.ends_with('+') => m.to_string(),
                _ => tag(n),
            };
            now = format!("{mark}{mark}{}", plain(&base));
            n += 1;
        }
        seen.push((plain(&now), id));
        if now != base {
            new.extend(part_id.map(|part| (part, now.clone())));
            new.push((id, now));
        }
    }
    let mut was = Vec::new();
    for (id, name) in new {
        if let Ok(font) = doc.get_object_mut(id).and_then(Object::as_dict_mut)
            && let Ok(old) = font.get(b"BaseFont")
        {
            was.push((id, old.clone()));
            font.set("BaseFont", Object::Name(name.into_bytes()));
        }
    }
    was
}

/// A mark of six letters for a part of a font.
fn tag(n: usize) -> String {
    let letter = |v: usize| char::from(b'A' + (v % 26) as u8);
    format!("HCX{}{}{}+", letter(n / 676), letter(n / 26), letter(n))
}

fn names_back(doc: &mut lopdf::Document, was: &[(ObjectId, Object)]) {
    for (id, name) in was {
        if let Ok(font) = doc.get_object_mut(*id).and_then(Object::as_dict_mut) {
            font.set("BaseFont", name.clone());
        }
    }
}

/// Whether two parts are the same, wherever they stand in their files.
fn alike(a: Option<&Object>, b: Option<&Object>) -> bool {
    match (a, b) {
        (Some(Object::Stream(a)), Some(Object::Stream(b))) => {
            a.dict == b.dict && a.content == b.content
        }
        (a, b) => a == b,
    }
}

impl Ready {
    /// Readies a page. Gives the file the engine is to open, too; `None` when
    /// what the engine finds on the page is not what is read here.
    pub fn open(bytes: &[u8], page: usize) -> Result<Option<(Document, Ready)>> {
        let mut doc = crate::mend::open(bytes)?;
        if doc.is_encrypted() {
            return Ok(None);
        }
        let Ok(sheet) = Sheet::read(&doc, page) else {
            return Ok(None);
        };
        // The drawing ends in the state it began in, so that what comes after
        // it is where it should be.
        let data = sheet.drawing.with(Vec::new(), b"");
        let Ok(sheet) = sheet.put(&mut doc, data) else {
            return Ok(None);
        };
        let was = apart(&mut doc, sheet.id);
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(crate::told::working)?;
        names_back(&mut doc, &was);
        let engine = Document::from_bytes(out)?;
        let Some(shows) = shows(&sheet.drawing.data) else {
            return Ok(None);
        };
        let mut ready = Ready {
            doc,
            page,
            sheet,
            shows,
            texts: HashMap::new(),
            paths: HashMap::new(),
        };
        let same = ready.compare(&engine)?;
        Ok(same.then_some((engine, ready)))
    }

    /// Finds the operator of each of the engine's objects. False when there
    /// are more of one than of the other, or they are not alike.
    fn compare(&mut self, engine: &Document) -> Result<bool> {
        let page = engine.page(self.page)?;
        let drawn: Vec<usize> = (self.sheet.drawing.items.iter().enumerate())
            .filter(|(_, i)| i.kind == Kind::Path && !i.lines.is_empty())
            .map(|(n, _)| n)
            .collect();
        let (mut texts, mut paths) = (0, 0);
        for (index, object) in page.objects().iter().enumerate() {
            if let Some(t) = object.as_text_object() {
                let m = object.matrix().map_err(crate::told::working)?;
                let matrix = [m.a(), m.b(), m.c(), m.d(), m.e(), m.f()].map(f64::from);
                let size = f64::from(t.unscaled_font_size().value);
                let Some(show) = self.shows.get(texts) else {
                    return Ok(false);
                };
                if (show.size.abs() - size.abs()).abs() > 1e-3 * size.abs().max(1.0) {
                    return Ok(false);
                }
                self.texts.insert(index, (texts, Text { matrix, size }));
                texts += 1;
            } else if object.as_path_object().is_some() {
                let Some(item) = drawn.get(paths) else {
                    return Ok(false);
                };
                self.paths.insert(index, *item);
                paths += 1;
            }
        }
        Ok(texts == self.shows.len() && paths == drawn.len())
    }

    /// The font of a text object, and the codes of its letters where it is
    /// known how long one is.
    pub fn codes(&self) -> HashMap<usize, (Vec<u8>, Vec<u32>)> {
        let long = super::spacing::codes(&self.doc, self.sheet.id);
        (self.texts.iter())
            .filter_map(|(index, (n, _))| {
                let show = &self.shows[*n];
                let codes = (show.codes.chunks(*long.get(&show.font)?))
                    .map(|c| c.iter().fold(0, |v, b| v << 8 | u32::from(*b)))
                    .collect();
                Some((*index, (show.font.clone(), codes)))
            })
            .collect()
    }

    /// The step on the page from `a` to `b`, along the text of `a` and
    /// across, in the numbers of its size.
    fn step(a: &Text, d: Point) -> Option<Point> {
        let m = back(&[a.matrix[0], a.matrix[1], a.matrix[2], a.matrix[3], 0.0, 0.0])?;
        Some([d[0] * m[0] + d[1] * m[2], d[0] * m[1] + d[1] * m[3]])
    }

    /// Takes objects out of the drawing or moves them.
    fn parts(&self, fates: &Fates) -> Option<Vec<(Range, Vec<u8>)>> {
        let drawing = &self.sheet.drawing;
        let mut by_show: Vec<Option<&Text>> = vec![None; self.shows.len()];
        for (n, text) in self.texts.values() {
            by_show[*n] = Some(text);
        }
        let mut out: Vec<(Range, Vec<u8>)> = Vec::new();
        for index in &fates.gone {
            if let Some(&(n, ref text)) = self.texts.get(index) {
                let show = &self.shows[n];
                if show.clips {
                    return None;
                }
                let mut new = show.first.clone();
                if show.joined {
                    // The next text begins where it did.
                    let (next, to) = (&self.shows[n + 1], by_show[n + 1]?);
                    let d = [to.matrix[4] - text.matrix[4], to.matrix[5] - text.matrix[5]];
                    let [along, across] = Self::step(text, d)?;
                    if (across - (next.rise - show.rise)).abs() > 0.02 * text.size.abs().max(0.5) {
                        return None;
                    }
                    // Both have a step before their first letter.
                    let step =
                        show.step - along * 1000.0 / show.size - next.step * next.size / show.size;
                    if !step.is_finite() {
                        return None;
                    }
                    new.push_str(&format!("[{}] TJ", num(step)));
                    out.extend(show.steps.iter().map(|r| (*r, Vec::new())));
                }
                out.push((show.range, new.into_bytes()));
            } else if let Some(&n) = self.paths.get(index) {
                let item = &drawing.items[n];
                out.push((item.range, drawing.rest(item)));
            }
        }
        for (index, x, y) in (fates.moved.iter()).filter(|m| !fates.gone.contains(&m.0)) {
            let d = [f64::from(*x), f64::from(*y)];
            if let Some(&(n, ref text)) = self.texts.get(index) {
                let show = &self.shows[n];
                let [along, across] = Self::step(text, d)?;
                let step = along * 1000.0 / show.size;
                if !step.is_finite() {
                    return None;
                }
                let new = format!(
                    "{}[{}] TJ {} Ts [{}] TJ {} Ts [{}] TJ",
                    show.first,
                    num(-step),
                    num(show.rise + across),
                    show.list,
                    num(show.rise),
                    num(step),
                );
                out.push((show.range, new.into_bytes()));
            } else if let Some(&n) = self.paths.get(index) {
                out.push(self.path(&drawing.items[n], d)?);
            }
        }
        Some(out)
    }

    fn path(&self, item: &Item, d: Point) -> Option<(Range, Vec<u8>)> {
        let m = item.state().matrix;
        let m = back(&[m[0], m[1], m[2], m[3], 0.0, 0.0])?;
        let by = [d[0] * m[0] + d[1] * m[2], d[0] * m[1] + d[1] * m[3]];
        let mut new = format!("q 1 0 0 1 {}cm ", nums(&by)).into_bytes();
        if item.stuck {
            return None;
        }
        new.extend(self.sheet.drawing.own(item));
        new.extend(b" Q");
        new.extend(self.sheet.drawing.rest(item));
        Some((item.range, new))
    }

    /// The file with the changes. `engine` has the page with the new text,
    /// written by the engine. `None` when a change cannot be made this way.
    pub fn write(mut self, engine: &Document, fates: &Fates) -> Result<Option<Vec<u8>>> {
        let Some(parts) = self.parts(fates) else {
            return Ok(None);
        };
        let mut last = Vec::new();
        if fates.new {
            let Some(form) = self.new_text(engine)? else {
                return Ok(None);
            };
            last = inside(&self.doc, &form, &mut self.sheet.resources)?;
        }
        let data = self.sheet.drawing.with(parts, &last);
        self.sheet.put(&mut self.doc, data)?;
        let mut out = Vec::new();
        self.doc.save_to(&mut out).map_err(crate::told::working)?;
        Ok(Some(out))
    }

    /// The text the engine put after everything else, as a form, with what
    /// it names taken into the file.
    fn new_text(&mut self, engine: &Document) -> Result<Option<Stream>> {
        let mut from = crate::mend::open(&engine.to_bytes()?)?;
        let id = super::things::page_id(&from, self.page)?;
        let Some(last) = from.get_page_contents(id).last().copied() else {
            return Ok(None);
        };
        let Ok(stream) = from.get_object(last).and_then(Object::as_stream) else {
            return Ok(None);
        };
        let data = if stream.dict.has(b"Filter") {
            stream
                .decompressed_content()
                .map_err(crate::told::working)?
        } else {
            stream.content.clone()
        };
        // The engine stops in the middle of what it cannot write.
        if shows(&data).is_none() || !data.trim_ascii_end().ends_with(b"Q") || !whole(&data) {
            return Ok(None);
        }
        // The names the fonts had.
        let ours: Vec<(ObjectId, Object)> = (self.doc.objects.iter())
            .filter_map(|(id, o)| {
                let name = o.as_dict().ok()?.get(b"BaseFont").ok()?;
                Some((*id, name.clone()))
            })
            .collect();
        let marked: Vec<(ObjectId, Object)> = ours
            .into_iter()
            .filter(|(id, name)| {
                let there = (from.get_object(*id).and_then(Object::as_dict).ok())
                    .and_then(|d| d.get(b"BaseFont").ok())
                    .and_then(|n| n.as_name().ok());
                let plain = |n: &[u8]| n.rsplit(|b| *b == b'+').next().map(<[u8]>::to_vec);
                there.is_some_and(|t| name.as_name().is_ok_and(|n| plain(n) == plain(t)))
            })
            .collect();
        names_back(&mut from, &marked);

        let used = names_in(&data);
        let mut own = Dictionary::new();
        for (kind, list) in super::things::resources(&from, id).iter() {
            let Ok(list) = list.as_dict() else { continue };
            let mut keep = Dictionary::new();
            for (name, what) in list.iter().filter(|(n, _)| used.contains(*n)) {
                keep.set(name.clone(), what.clone());
            }
            own.set(kind.clone(), keep);
        }
        let mut own = Object::Dictionary(own);
        self.take(&from, &mut own);
        let form = dictionary! { "Resources" => own };
        Ok(Some(Stream::new(form, data)))
    }

    /// Takes everything an object points to into the file, where it is not
    /// there already.
    fn take(&mut self, from: &lopdf::Document, what: &mut Object) {
        let points = |o: &Object| {
            let mut out = Vec::new();
            each_reference(&mut o.clone(), &mut |id| out.push(*id));
            out
        };
        // Everything it leads to, and what of that the file has not.
        let mut leads: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();
        let mut wanted = points(what);
        while let Some(id) = wanted.pop() {
            if let Some(object) = from.objects.get(&id)
                && !leads.contains_key(&id)
            {
                let to = points(object);
                wanted.extend(&to);
                leads.insert(id, to);
            }
        }
        let mut new: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        for id in leads.keys() {
            if !alike(self.doc.objects.get(id), from.objects.get(id)) {
                new.insert(*id, self.doc.new_object_id());
            }
        }
        // What leads to something new is new as well.
        loop {
            let more: Vec<ObjectId> = (leads.iter())
                .filter(|(id, to)| !new.contains_key(id) && to.iter().any(|t| new.contains_key(t)))
                .map(|(id, _)| *id)
                .collect();
            if more.is_empty() {
                break;
            }
            for id in more {
                new.insert(id, self.doc.new_object_id());
            }
        }
        let rename = |id: &mut ObjectId| *id = new.get(id).copied().unwrap_or(*id);
        each_reference(what, &mut |id| rename(id));
        for (id, to) in &new {
            let mut own = from.objects[id].clone();
            each_reference(&mut own, &mut |id| rename(id));
            self.doc.objects.insert(*to, own);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_operators_that_show_text_are_found() {
        let data = b"BT /F1 12 Tf 2 Ts 0 0 Td (Left) Tj [-900] TJ [(Ri) 20 (ght)] TJ \
            T* () Tj (Next) Tj 1 2 (Own) \" 7 Tr <41> Tj ET q (BT) Tj Q";
        let got = shows(data).unwrap();
        let codes: Vec<&[u8]> = got.iter().map(|s| &s.codes[..]).collect();
        assert_eq!(
            codes,
            [&b"Left"[..], b"Right", b"Next", b"Own", b"A", b"BT"]
        );
        assert_eq!(got[0].steps.len(), 1);
        assert_eq!(got[1].list, "<5269>20 <676874>");
        assert_eq!((got[0].size, got[0].rise), (12.0, 2.0));
        let joined: Vec<bool> = got.iter().map(|s| s.joined).collect();
        assert_eq!(joined, [true, false, false, true, true, false]);
        assert!(got[4].clips && !got[3].clips);
        assert!(got[3].first.ends_with("T* "));
        assert!(whole(data) && !whole(b"BT (ET) Tj Q"));
    }
}
