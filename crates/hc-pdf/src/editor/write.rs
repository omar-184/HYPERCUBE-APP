//! Writing changed text onto the page.

use std::collections::{BTreeSet, HashMap};

use pdfium_render::prelude::*;
use unicode_bidi::{BidiInfo, Level};

use super::content::{Align, Content, Look};
use super::exact::Fates;
use super::fonts::{self, Codes, File, Glyph};
use super::lay::{Laid, lay, place};
use super::page::{Block, Drawing, PageText, local, on_page};
use crate::edit::{Frame, standard_font_can_write};
use crate::textedit::Style;
use crate::{Document, PdfError, Result};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// Where the letters of some text come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    /// A font the page has, by the drawing that uses it.
    Own(usize),
    /// A font every PDF reader has.
    Known(Style),
    /// A font file, put into the PDF.
    File(usize),
}

/// Letters next to each other written with one font and look.
#[derive(Debug, Clone)]
struct Stretch {
    source: Source,
    look: usize,
    rtl: bool,
    /// The letters, by their numbers in the line, as they are read.
    letters: Vec<usize>,
    /// The width of each letter (own and known fonts), or the shapes.
    widths: Vec<f32>,
    shapes: Vec<Glyph>,
}

/// A line ready to be drawn: its stretches from the left, each letter's
/// place, and its width.
struct Set {
    letters: Vec<(char, usize)>,
    stretches: Vec<(f32, Stretch)>,
    places: Vec<(f32, f32)>,
    width: f32,
}

/// A line of the block as it now stands.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenLine {
    /// Its first letter in the text of the block.
    pub from: usize,
    /// The letter after its last one.
    pub to: usize,
    /// For each place between two letters, from `from` to `to`: a caret,
    /// as two points (x, y, x, y) in parts of the visible page, from its top
    /// left corner. The first point is the lower end.
    pub carets: Vec<[f32; 4]>,
    /// The other edge of each letter: where a letter ends that begins at the
    /// caret of the same number. It is the next caret, but not where the text
    /// changes direction.
    pub ends: Vec<[f32; 4]>,
}

/// The fonts the app carries, for letters that no other font has.
pub(crate) const STAND_INS: [&str; 2] = ["Noto Sans Arabic", "Hypercube Signs"];

/// How a changed block came out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    /// Its lines.
    pub lines: Vec<SeenLine>,
    /// Left, top, right and bottom of the block in parts of the page.
    pub bounds: [f32; 4],
    /// Fonts that could not write the text, and what was used instead.
    pub replaced: Vec<(String, String)>,
    /// The text now runs over what stands below it, or off the page.
    pub overflows: bool,
}

/// What happens to a line the page had.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fate {
    /// It stays, moved along and across.
    Moved(f32, f32),
    /// It is drawn anew where it was, moved along and across: an object of
    /// its letters is also part of a line that goes.
    Redrawn(f32, f32),
    Gone,
}

/// A page whose text is being changed.
///
/// [`Editing::show`] can be called for every key: each time, the page goes
/// back to how it was and takes the new text. Drop it to leave the page
/// alone, or [`Editing::finish`] to keep the last text.
pub struct Editing {
    text: PageText,
    page: PdfPage<'static>,
    number: usize,
    frame: Frame,
    /// The block being changed.
    block: usize,
    /// The page's objects that may have to go.
    handles: HashMap<usize, PdfPageObject<'static>>,
    away: BTreeSet<usize>,
    shifted: Vec<(usize, f32, f32)>,
    added: Vec<PdfPageObject<'static>>,
    /// A font of the page for each look, kept by an object that is on no page.
    fonts: Vec<(PdfFontToken, PdfPageTextObject<'static>)>,
    files: Vec<File>,
    codes: Vec<Codes>,
    named: HashMap<(String, bool, bool), Option<usize>>,
    measured: HashMap<(Source, char), f32>,
    /// The codes of letters in the fonts of the page, by look, as far as the
    /// text there tells them.
    spelled: HashMap<usize, HashMap<char, u32>>,
    /// Letters other pages have, by font; read when one is missing.
    elsewhere: Option<HashMap<String, HashMap<char, f32>>>,
    replaced: Vec<(String, String)>,
    /// What was written last, to be read back: line and letters.
    written: Vec<(f32, f32, f32, String)>,
}

impl Editing {
    /// Opens a page to change one of its blocks.
    pub(crate) fn open(
        doc: &Document,
        number: usize,
        text: PageText,
        page: PdfPage<'static>,
        block: usize,
    ) -> Result<Editing> {
        let mut page = page;
        page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let frame = Frame::of(&page)?;
        let mut handles = HashMap::new();
        for line in text.blocks.iter().flat_map(|b| &b.lines) {
            for &index in line.objects.iter().chain(&line.strokes) {
                if let std::collections::hash_map::Entry::Vacant(slot) = handles.entry(index) {
                    slot.insert(page.objects_mut().get(index).map_err(engine)?);
                }
            }
        }
        let mut fonts = Vec::new();
        for d in &text.drawings {
            let object = page.objects().get(d.object).map_err(engine)?;
            let own = object
                .as_text_object()
                .ok_or_else(|| PdfError::Invalid("the page changed while it was read".into()))?;
            let font = own.font();
            let token = font.token();
            let keeper = PdfPageTextObject::new(&doc.doc, " ", token, PdfPoints::new(1.0))
                .map_err(engine)?;
            fonts.push((token, keeper));
        }
        let spelled = spelled(doc, number, &text);
        Ok(Editing {
            spelled,
            text,
            page,
            number,
            frame,
            block,
            handles,
            away: BTreeSet::new(),
            shifted: Vec::new(),
            added: Vec::new(),
            fonts,
            files: Vec::new(),
            codes: Vec::new(),
            named: HashMap::new(),
            measured: HashMap::new(),
            elsewhere: None,
            replaced: Vec::new(),
            written: Vec::new(),
        })
    }

    /// The text as the page has it.
    pub fn content(&self) -> &Content {
        &self.text.blocks[self.block].content
    }

    /// Which page this is, counted from 1.
    pub fn page(&self) -> usize {
        self.number
    }

    /// Puts the page back as it was.
    fn restore(&mut self) -> Result<()> {
        for object in self.added.drain(..) {
            self.page
                .objects_mut()
                .remove_object(object)
                .map_err(engine)?;
        }
        for (index, x, y) in self.shifted.drain(..) {
            if let Some(o) = self.handles.get_mut(&index) {
                (o.translate(PdfPoints::new(-x), PdfPoints::new(-y))).map_err(engine)?;
            }
        }
        for index in std::mem::take(&mut self.away) {
            if let Some(o) = self.handles.remove(&index) {
                let back = self.page.objects_mut().add_object(o).map_err(engine)?;
                self.handles.insert(index, back);
            }
        }
        self.written.clear();
        self.replaced.clear();
        Ok(())
    }

    /// Draws the block with the text `now` instead of its own.
    pub fn show(&mut self, doc: &mut Document, now: &Content) -> Result<Outcome> {
        self.restore()?;
        let was = self.text.blocks[self.block].clone();
        let moved = self.moved(&was, now.moved);
        if let Some(why) = &was.locked {
            // It can be moved or deleted, not written.
            if now.is_empty() && now.moved == (0.0, 0.0) {
                self.apply(doc, &was, vec![Fate::Gone; was.lines.len()], Vec::new())?;
                return Ok(Outcome::default());
            }
            if !now.is_empty() {
                return Err(PdfError::Invalid(why.clone()));
            }
            let fates = vec![Fate::Moved(moved.0, moved.1); was.lines.len()];
            self.apply(doc, &was, fates, Vec::new())?;
            return Ok(Outcome {
                bounds: self.bounds(
                    &was,
                    was.start,
                    was.end,
                    was.first,
                    was.lines.last().map_or(was.first, |l| l.base),
                    moved,
                ),
                ..Outcome::default()
            });
        }
        // Every letter must have a font before anything is touched.
        let mut sets: HashMap<(usize, usize), f32> = HashMap::new();
        let mut trouble = None;
        let laid = lay(now, &was, &mut |from, to| {
            if let Some(w) = sets.get(&(from, to)) {
                return *w;
            }
            match self.set(doc, now, from, to, now.rtl, None) {
                Ok(set) => {
                    sets.insert((from, to), set.width);
                    set.width
                }
                Err(e) => {
                    trouble.get_or_insert(e);
                    0.0
                }
            }
        });
        if let Some(e) = trouble {
            return Err(e);
        }
        let edges = edges(&was, now);
        let realigned = now.align != was.content.align;
        let spread = |l: &Laid| now.align == Align::Justify && !l.last;
        let mut fates = vec![Fate::Gone; was.lines.len()];
        let mut drawn: Vec<(f32, f32, f32, Set)> = Vec::new();
        let mut lines: Vec<(Laid, Vec<(f32, f32)>)> = Vec::new();
        for l in laid {
            let set_before =
                |k: usize| was.content.align == Align::Justify && k + 1 < was.lines.len();
            let kept = l.old.filter(|&k| {
                // A spread line is only good for the width it was spread to.
                let resized = (now.width - was.content.width).abs() > 0.01;
                spread(&l) == set_before(k) && !(spread(&l) && resized)
            });
            if let Some(k) = kept {
                let line = &was.lines[k];
                let width = line.end - line.start;
                let along = if realigned || (now.width - was.content.width).abs() > 0.01 {
                    place(now.align, now.rtl, l.last, edges, width) - line.start
                } else {
                    0.0
                };
                let across = l.base - line.base;
                fates[k] = Fate::Moved(along + moved.0, across + moved.1);
                let places = (line.places.iter())
                    .map(|(a, b)| (a + along, b + along))
                    .collect();
                lines.push((l, places));
                continue;
            }
            let mut set = self.set(doc, now, l.from, l.to, now.rtl, None)?;
            let indent = match (l.first, now.align) {
                (true, Align::Left | Align::Justify | Align::Right) => now.indent,
                _ => 0.0,
            };
            let room = now.width - indent.max(0.0);
            if spread(&l) || set.width > room {
                self.stretch(now, &l, &mut set, room, spread(&l));
            }
            let mut x = place(now.align, now.rtl, l.last, edges, set.width);
            match (now.align, now.rtl) {
                (Align::Left | Align::Justify, false) => x += indent,
                (Align::Right | Align::Justify, true) => x -= indent,
                _ => {}
            }
            for p in &mut set.places {
                *p = (p.0 + x, p.1 + x);
            }
            lines.push((l.clone(), set.places.clone()));
            drawn.push((x + moved.0, l.base + moved.1, moved.0, set));
        }
        self.apply(
            doc,
            &was,
            fates,
            drawn.into_iter().map(|d| (now.clone(), d)).collect(),
        )?;
        Ok(self.outcome(&was, now, lines, moved))
    }

    /// How far the block moves along and across its lines.
    fn moved(&self, was: &Block, (x, y): (f32, f32)) -> (f32, f32) {
        let zero = self.frame.to_page(0.0, 0.0);
        let at = self.frame.to_page(x, -y);
        local(was.along, (at.0 - zero.0, at.1 - zero.1))
    }

    /// Carries out what happens to the block's lines, and draws the new
    /// ones: each with where it begins, its place, and its letters.
    #[allow(clippy::type_complexity)]
    fn apply(
        &mut self,
        doc: &mut Document,
        was: &Block,
        fates: Vec<Fate>,
        new: Vec<(Content, (f32, f32, f32, Set))>,
    ) -> Result<()> {
        // Every line of the page and what happens to it.
        let mut all: Vec<(usize, usize, Fate)> = Vec::new();
        for (b, block) in self.text.blocks.iter().enumerate() {
            let stays = vec![Fate::Moved(0.0, 0.0); block.lines.len()];
            let own = if b == self.block { &fates } else { &stays };
            all.extend(own.iter().enumerate().map(|(l, fate)| (b, l, *fate)));
        }
        // Objects that hold letters of lines with different fates go, and
        // the lines that stay are drawn anew.
        let mut away: BTreeSet<usize> = BTreeSet::new();
        loop {
            let mut fate_of: HashMap<usize, Fate> = HashMap::new();
            let before = away.len();
            for (b, l, fate) in &all {
                for &o in &self.text.blocks[*b].lines[*l].objects {
                    let first = *fate_of.entry(o).or_insert(*fate);
                    if first != *fate || !matches!(fate, Fate::Moved(..)) {
                        away.insert(o);
                    }
                }
            }
            for (b, l, fate) in &mut all {
                let line = &self.text.blocks[*b].lines[*l];
                if let Fate::Moved(x, y) = *fate
                    && line.objects.iter().any(|o| away.contains(o))
                {
                    *fate = Fate::Redrawn(x, y);
                }
            }
            if away.len() == before {
                break;
            }
        }
        // New objects first: the fonts of old ones must not go away.
        let mut objects: Vec<Made> = Vec::new();
        for &(b, l, fate) in &all {
            let Fate::Redrawn(x, y) = fate else { continue };
            let block = self.text.blocks[b].clone();
            if block.locked.is_some() {
                return Err(PdfError::Invalid(
                    "this text is drawn in one piece with other text that cannot be changed \
                     safely"
                        .into(),
                ));
            }
            let line = &block.lines[l];
            let set = self.set(
                doc,
                &block.content,
                line.from,
                line.to,
                block.content.rtl,
                Some(&line.places),
            )?;
            objects.extend(self.draw(
                doc,
                &block,
                &block.content,
                (x, line.base + y, x, set),
                false,
            )?);
        }
        for (content, line) in new {
            objects.extend(self.draw(doc, was, &content, line, true)?);
        }
        let objects = self.load_files(doc, objects)?;
        // The lines under and through letters go with them.
        for (b, l, fate) in &all {
            let line = &self.text.blocks[*b].lines[*l];
            match fate {
                Fate::Gone => away.extend(&line.strokes),
                Fate::Redrawn(..) => {
                    // Drawn anew too, with the letters.
                    away.extend(&line.strokes);
                }
                Fate::Moved(x, y) if *x != 0.0 || *y != 0.0 => {
                    let along = self.text.blocks[*b].along;
                    let (x, y) = on_page(along, (*x, *y));
                    for &o in line.objects.iter().chain(&line.strokes) {
                        if self.shifted.iter().any(|s| s.0 == o) {
                            continue;
                        }
                        if let Some(h) = self.handles.get_mut(&o) {
                            (h.translate(PdfPoints::new(x), PdfPoints::new(y))).map_err(engine)?;
                            self.shifted.push((o, x, y));
                        }
                    }
                }
                Fate::Moved(..) => {}
            }
        }
        for index in away {
            if let Some(o) = self.handles.remove(&index) {
                let o = self.page.objects_mut().remove_object(o).map_err(engine)?;
                self.handles.insert(index, o);
                self.away.insert(index);
            }
        }
        for o in objects {
            let o = self.page.objects_mut().add_object(o).map_err(engine)?;
            self.added.push(o);
        }
        Ok(())
    }

    fn outcome(
        &self,
        was: &Block,
        now: &Content,
        lines: Vec<(Laid, Vec<(f32, f32)>)>,
        moved: (f32, f32),
    ) -> Outcome {
        let mut out = Outcome {
            replaced: self.replaced.clone(),
            ..Outcome::default()
        };
        let mut start = f32::MAX;
        let mut end = f32::MIN;
        for (l, places) in &lines {
            let size = |i: usize| now.look_at(i).size;
            let big = (l.from..l.to.max(l.from + 1)).map(size).fold(1.0, f32::max);
            let mut ends: Vec<f32> = places.iter().map(|p| p.0).collect();
            let edge = places.last().map_or_else(
                || place(now.align, now.rtl, true, edges(was, now), 0.0),
                |p| p.1,
            );
            ends.push(edge);
            // The spaces a line ends with are not drawn, but typed.
            let mut at = edge;
            let step = if now.rtl { -0.25 } else { 0.25 };
            let typed = (l.to..l.next)
                .take_while(|&i| l.last && now.letters[i].c == ' ')
                .count();
            for i in l.to..l.to + typed {
                at += step * size(i);
                ends.push(at);
            }
            for p in places {
                start = start.min(p.0.min(p.1));
                end = end.max(p.0.max(p.1));
            }
            start = start.min(edge);
            end = end.max(edge);
            let post = |x: f32, tall: f32| {
                self.seen(
                    was,
                    (x + moved.0, l.base + moved.1 - 0.22 * tall),
                    (x + moved.0, l.base + moved.1 + 0.8 * tall),
                )
            };
            let carets: Vec<[f32; 4]> = (ends.iter().enumerate())
                .map(|(i, &x)| {
                    let near = (l.from + i).saturating_sub(1).max(l.from);
                    post(x, if l.to > l.from { size(near) } else { big })
                })
                .collect();
            let far = (places.iter().enumerate())
                .map(|(i, p)| post(p.1, size(l.from + i)))
                .chain(carets.iter().skip(places.len() + 1).copied())
                .collect();
            out.lines.push(SeenLine {
                from: l.from,
                to: l.from + ends.len() - 1,
                carets,
                ends: far,
            });
        }
        if lines.is_empty() {
            let x = place(now.align, now.rtl, true, edges(was, now), 0.0) + moved.0;
            let size = now.largest();
            out.lines.push(SeenLine {
                from: 0,
                to: 0,
                carets: vec![self.seen(
                    was,
                    (x, was.first + moved.1 - 0.22 * size),
                    (x, was.first + moved.1 + 0.8 * size),
                )],
                ends: Vec::new(),
            });
            (start, end) = (x - moved.0, x - moved.0 + size);
        }
        let low = lines.last().map_or(was.first, |(l, _)| l.base);
        out.bounds = self.bounds(
            was,
            start,
            end,
            lines.first().map_or(was.first, |(l, _)| l.base),
            low,
            moved,
        );
        out.overflows = self.overflows(was, now, (start, end), low, moved);
        out
    }

    fn seen(&self, was: &Block, a: (f32, f32), b: (f32, f32)) -> [f32; 4] {
        let (a, b) = (on_page(was.along, a), on_page(was.along, b));
        let one = |(x, y): (f32, f32)| {
            let [u, v, ..] = self.frame.seen([x, y, x, y]);
            (u, v)
        };
        let (a, b) = (one(a), one(b));
        [a.0, a.1, b.0, b.1]
    }

    fn bounds(
        &self,
        was: &Block,
        start: f32,
        end: f32,
        high: f32,
        low: f32,
        moved: (f32, f32),
    ) -> [f32; 4] {
        let size = was.content.largest();
        let a = self.seen(
            was,
            (start + moved.0, high + moved.1 + 0.85 * size),
            (end + moved.0, low + moved.1 - 0.25 * size),
        );
        let b = self.seen(
            was,
            (end + moved.0, high + moved.1 + 0.85 * size),
            (start + moved.0, low + moved.1 - 0.25 * size),
        );
        [
            a[0].min(a[2]).min(b[0]).min(b[2]),
            a[1].min(a[3]).min(b[1]).min(b[3]),
            a[0].max(a[2]).max(b[0]).max(b[2]),
            a[1].max(a[3]).max(b[1]).max(b[3]),
        ]
    }

    /// Whether the text now covers something it did not cover before.
    fn overflows(
        &self,
        was: &Block,
        now: &Content,
        (start, end): (f32, f32),
        low: f32,
        moved: (f32, f32),
    ) -> bool {
        let size = now.largest();
        let bottom = low + moved.1 - 0.25 * size;
        let (start, end) = (start + moved.0, end + moved.0);
        let old_low = was.lines.last().map_or(was.first, |l| l.base);
        let corner = self.seen(was, (start, bottom), (end, bottom));
        if corner.iter().any(|v| !(-0.002..=1.002).contains(v)) {
            return true;
        }
        let top = was.first + moved.1 + 0.5 * size;
        (self.text.blocks.iter().enumerate()).any(|(i, b)| {
            i != self.block
                && b.along == was.along
                && b.lines.iter().any(|l| {
                    let over = l.base + 0.7 * b.content.largest();
                    l.start < end
                        && l.end > start
                        && over > bottom
                        && l.base < top
                        // What it covered before does not count.
                        && (l.base < old_low || moved != (0.0, 0.0))
                })
        })
    }

    /// Sets the letters of a line one after the other, from 0. With
    /// `places`, each word stands where it did.
    fn set(
        &mut self,
        doc: &mut Document,
        content: &Content,
        from: usize,
        to: usize,
        rtl: bool,
        places: Option<&[(f32, f32)]>,
    ) -> Result<Set> {
        let letters: Vec<(char, usize)> = content.letters[from..to]
            .iter()
            .map(|l| (l.c, l.look))
            .collect();
        let text: String = letters.iter().map(|l| l.0).collect();
        let mut stretches: Vec<Stretch> = Vec::new();
        let info = BidiInfo::new(&text, Some(if rtl { Level::rtl() } else { Level::ltr() }));
        if let Some(para) = info.paragraphs.first() {
            let (levels, runs) = info.visual_runs(para, para.range.clone());
            for run in runs {
                let right = levels[run.start].is_rtl();
                let first = text[..run.start].chars().count();
                let count = text[run].chars().count();
                let mut own =
                    self.stretches(doc, content, &letters, first, first + count, right)?;
                if right {
                    own.reverse();
                }
                stretches.extend(own);
            }
        }
        let mut out = vec![(0.0, 0.0); letters.len()];
        let mut x = 0.0;
        let mut placed = Vec::new();
        for mut s in stretches {
            let size = content.looks[s.look].size;
            if let Some(places) = places {
                let low = |i: &usize| places[*i].0.min(places[*i].1);
                x = s.letters.iter().map(low).fold(f32::MAX, f32::min);
            }
            let begin = x;
            if let Source::File(file) = s.source {
                let text: String = s.letters.iter().map(|&i| letters[i].0).collect();
                let file = self.files[file].clone();
                let face = file.face().ok_or_else(|| {
                    PdfError::Invalid(format!("the font {} cannot be read", file.family))
                })?;
                s.shapes = fonts::shape(&face, &text, s.rtl);
                for g in &mut s.shapes {
                    g.at *= size;
                    g.advance *= size;
                }
                for g in &s.shapes {
                    let n = g.letters.chars().count();
                    let each = g.advance / n.max(1) as f32;
                    for k in 0..n {
                        let left = x + each * if s.rtl { n - 1 - k } else { k } as f32;
                        let i = s.letters[g.first + k];
                        out[i] = if s.rtl {
                            (left + each, left)
                        } else {
                            (left, left + each)
                        };
                    }
                    x += g.advance;
                }
            } else {
                for &i in &s.letters {
                    let c = letters[i].0;
                    let w = self.width(doc, s.source, c)? * size;
                    if let Some(places) = places {
                        x = places[i].0.min(places[i].1);
                    }
                    s.widths.push(x - begin);
                    out[i] = (x, x + w);
                    x += w;
                }
            }
            placed.push((begin, s));
        }
        if let Some(places) = places {
            out.copy_from_slice(places);
        }
        Ok(Set {
            letters,
            stretches: placed,
            places: out,
            width: x,
        })
    }

    /// Spreads the words of a line to `room`, or squeezes them into it.
    fn stretch(&self, content: &Content, l: &Laid, set: &mut Set, room: f32, spread: bool) {
        let spaces: Vec<usize> = (l.from..l.to)
            .filter(|&i| content.letters[i].c == ' ')
            .map(|i| i - l.from)
            .collect();
        let over = room - set.width;
        if spaces.is_empty() || (over > 0.0 && !spread) {
            return;
        }
        let size = content.largest();
        let more = (over / spaces.len() as f32).max(-0.12 * size);
        // How far something that begins at `x` goes.
        let shift = {
            let mut at: Vec<f32> = spaces
                .iter()
                .map(|&i| {
                    let (a, b) = set.places[i];
                    a.min(b)
                })
                .collect();
            at.sort_by(f32::total_cmp);
            move |x: f32| at.iter().filter(|&&s| s < x - 0.001).count() as f32 * more
        };
        for (begin, s) in &mut set.stretches {
            let old = *begin;
            *begin += shift(old);
            for w in &mut s.widths {
                *w = old + *w + shift(old + *w) - *begin;
            }
            for g in &mut s.shapes {
                g.at = old + g.at + shift(old + g.at) - *begin;
            }
        }
        for (i, p) in set.places.iter_mut().enumerate() {
            let low = p.0.min(p.1);
            let by = shift(low);
            let wide = if spaces.contains(&i) { more } else { 0.0 };
            *p = if p.0 <= p.1 {
                (p.0 + by, p.1 + by + wide)
            } else {
                (p.0 + by + wide, p.1 + by)
            };
        }
        set.width += more * spaces.len() as f32;
    }

    /// Finds a font for each word of a run, and joins words that share it.
    fn stretches(
        &mut self,
        doc: &Document,
        content: &Content,
        letters: &[(char, usize)],
        from: usize,
        to: usize,
        rtl: bool,
    ) -> Result<Vec<Stretch>> {
        let mut out: Vec<Stretch> = Vec::new();
        let mut push = |source, look, i| match out.last_mut() {
            Some(s) if s.source == source && s.look == look => s.letters.push(i),
            _ => out.push(Stretch {
                source,
                look,
                rtl,
                letters: vec![i],
                widths: Vec::new(),
                shapes: Vec::new(),
            }),
        };
        let mut last: Option<(Source, usize)> = None;
        let mut at = from;
        while at < to {
            let (c, look) = letters[at];
            if c == ' ' {
                // A space goes with the word before it.
                let source = match last {
                    Some((s, l)) if l == look => s,
                    _ => {
                        let next = letters[at..to].iter().find(|l| l.0 != ' ');
                        let any = if rtl { ' ' } else { 'a' };
                        let near = next.filter(|n| n.1 == look).map_or(any, |n| n.0);
                        self.source(doc, &content.looks[look], &[near], rtl)
                            .or_else(|| self.source(doc, &content.looks[look], &[any], rtl))
                            .unwrap_or(Source::Known(PLAIN))
                    }
                };
                push(source, look, at);
                last = Some((source, look));
                at += 1;
                continue;
            }
            let end = (at..to)
                .find(|&i| letters[i].0 == ' ' || letters[i].1 != look)
                .unwrap_or(to);
            let word: Vec<char> = letters[at..end].iter().map(|l| l.0).collect();
            let style = content.looks[look].clone();
            if let Some(source) = self.source(doc, &style, &word, rtl) {
                for i in at..end {
                    push(source, look, i);
                }
                last = Some((source, look));
            } else {
                for (i, &c) in (at..end).zip(&word) {
                    let one = self
                        .source(doc, &style, &[c], rtl)
                        .ok_or_else(|| crate::writing::cannot_write(&c.to_string()))?;
                    push(one, look, i);
                    last = Some((one, look));
                }
            }
            at = end;
        }
        Ok(out)
    }

    /// The first font that has all of `letters`.
    fn source(
        &mut self,
        doc: &Document,
        look: &Look,
        letters: &[char],
        rtl: bool,
    ) -> Option<Source> {
        let simple = !rtl && !letters.iter().any(|&c| joins(c));
        if simple {
            let mut own: Vec<usize> = look.from.into_iter().collect();
            own.extend(0..self.text.drawings.len());
            // The engine does not write letters that are drawings themselves,
            // which have no name.
            own.retain(|&d| {
                if self.text.drawings[d].font.is_empty() {
                    return false;
                }
                let of = &self.text.looks[d];
                of.font == look.font && of.bold == look.bold && of.italic == look.italic
            });
            let has_all = |me: &Editing| {
                own.iter()
                    .copied()
                    .find(|&d| letters.iter().all(|&c| me.has(d, c)))
            };
            if let Some(d) = has_all(self) {
                return Some(Source::Own(d));
            }
            // The font in the file has the letters of every page.
            if !own.is_empty() && self.elsewhere.is_none() {
                self.elsewhere = Some(self.other_pages(doc));
                if let Some(d) = has_all(self) {
                    return Some(Source::Own(d));
                }
            }
        }
        let style = style_of(look, &self.text.drawings);
        let known = simple && letters.iter().all(|&c| latin(c));
        let plain = fonts::plain_name(&look.font);
        // Fonts every reader has need no file.
        if known && matches!(plain.as_str(), "helvetica" | "times" | "courier") {
            return Some(Source::Known(style));
        }
        let key = (look.font.clone(), look.bold, look.italic);
        let named = match self.named.get(&key) {
            Some(n) => *n,
            None => {
                let file = fonts::on_this_computer(&look.font, look.bold, look.italic);
                let n = file.map(|f| self.file(f));
                self.named.insert(key, n);
                n
            }
        };
        if let Some(n) = named
            && self.covers(n, letters)
        {
            let family = self.files[n].family.clone();
            if fonts::plain_name(&family) != plain && letters.iter().any(|c| c.is_alphabetic()) {
                self.note(look, &family);
            }
            return Some(Source::File(n));
        }
        if known {
            self.note(look, style.name());
            return Some(Source::Known(style));
        }
        for (data, family) in [
            (crate::arabic_font(), STAND_INS[0]),
            (crate::signs_font(), STAND_INS[1]),
        ] {
            let key = (family.to_string(), false, false);
            let n = match self.named.get(&key).copied().flatten() {
                Some(n) => n,
                None => {
                    let n = self.file(File::carried(data, family));
                    self.named.insert(key, Some(n));
                    n
                }
            };
            if self.covers(n, letters) {
                if letters.iter().any(|c| c.is_alphabetic()) {
                    self.note(look, family);
                }
                return Some(Source::File(n));
            }
        }
        None
    }

    /// The letters of the pages around this one, by font.
    fn other_pages(&self, doc: &Document) -> HashMap<String, HashMap<char, f32>> {
        let mut out: HashMap<String, HashMap<char, f32>> = HashMap::new();
        let mut pages: Vec<usize> = (1..=doc.page_count())
            .filter(|&p| p != self.number)
            .collect();
        pages.sort_by_key(|p| p.abs_diff(self.number));
        for number in pages.into_iter().take(12) {
            let Ok(text) = doc.page(number).and_then(|p| PageText::read(&p)) else {
                continue;
            };
            for (font, widths) in text.widths {
                if self.text.widths.contains_key(&font) {
                    let known = out.entry(font).or_default();
                    for (c, w) in widths {
                        known.entry(c).or_insert(w);
                    }
                }
            }
        }
        out
    }

    fn note(&mut self, look: &Look, instead: &str) {
        let pair = (look.font.clone(), instead.to_string());
        if pair.0 != pair.1 && !self.replaced.contains(&pair) {
            self.replaced.push(pair);
        }
    }

    fn file(&mut self, file: File) -> usize {
        self.files.push(file);
        self.codes.push(Codes::default());
        self.files.len() - 1
    }

    fn covers(&self, file: usize, letters: &[char]) -> bool {
        let file = &self.files[file];
        file.face()
            .is_some_and(|f| letters.iter().all(|&c| f.glyph_index(c).is_some()))
    }

    /// Whether a font of the page has a letter.
    fn has(&self, drawing: usize, c: char) -> bool {
        let d = &self.text.drawings[drawing];
        let in_list = |list: &HashMap<String, HashMap<char, f32>>| {
            list.get(&d.font).is_some_and(|w| w.contains_key(&c))
        };
        in_list(&self.text.widths)
            || (!d.inside && latin(c) && !symbols(&d.font))
            || self.elsewhere.as_ref().is_some_and(in_list)
    }

    /// Whether spaces can be written in a font of the page; else words are
    /// only set apart.
    fn has_space(&self, drawing: usize) -> bool {
        self.has(drawing, ' ')
    }

    /// How far the pen moves after a letter, in sizes.
    fn width(&mut self, doc: &mut Document, source: Source, c: char) -> Result<f32> {
        if let Some(w) = self.measured.get(&(source, c)) {
            return Ok(*w);
        }
        let token = match source {
            Source::Own(d) => {
                let of = &self.text.drawings[d];
                let seen = (self.text.widths.get(&of.font))
                    .and_then(|w| w.get(&c))
                    .or_else(|| self.elsewhere.as_ref()?.get(&of.font)?.get(&c));
                let spread = of.spread;
                if let Some(w) = seen {
                    let w = w + spread;
                    self.measured.insert((source, c), w);
                    return Ok(w);
                }
                if c == ' ' && of.inside {
                    return Ok(0.25 + spread);
                }
                self.fonts[d].0
            }
            Source::Known(style) => style.token(&mut doc.doc),
            Source::File(_) => return Ok(0.0),
        };
        let w = doc.advance(&c.to_string(), token, 100.0)? / 100.0;
        self.measured.insert((source, c), w);
        Ok(w)
    }

    /// Makes the objects of a line. `check` notes it for reading back.
    fn draw(
        &mut self,
        doc: &mut Document,
        was: &Block,
        content: &Content,
        (x, base, shift, set): (f32, f32, f32, Set),
        check: bool,
    ) -> Result<Vec<Made>> {
        let mut out = Vec::new();
        for (begin, s) in &set.stretches {
            let look = &content.looks[s.look];
            let at = on_page(was.along, (x + begin, base + look.rise));
            let turn = [was.along.0, was.along.1, -was.along.1, was.along.0];
            let from = look.from.map(|d| self.text.drawings[d].clone());
            let alpha = from.as_ref().map_or(255, |d| d.color.alpha());
            let [r, g, b] = look.color;
            let color = PdfColor::new(r, g, b, alpha);
            if let Source::File(file) = s.source {
                // Drawn once the font's letters are all known.
                let shapes = (s.shapes.iter())
                    .map(|g| {
                        let mut g = g.clone();
                        if s.rtl {
                            g.letters = g.letters.chars().map(turned).collect();
                        }
                        (self.codes[file].code(&g), g.at)
                    })
                    .collect();
                out.push(Made::Later {
                    file,
                    shapes,
                    size: look.size,
                    color,
                    matrix: [turn[0], turn[1], turn[2], turn[3], at.0, at.1],
                });
                continue;
            }
            let (token, unscaled, matrix, own) = match s.source {
                Source::Own(d) => {
                    let of = self.text.drawings[d].clone();
                    // The same shape of letters at another size.
                    let by = look.size / (of.unscaled * of.scale());
                    let m = of.matrix.map(|v| v * by);
                    (self.fonts[d].0, of.unscaled, m, Some(of))
                }
                Source::Known(style) => (style.token(&mut doc.doc), look.size, turn, None),
                Source::File(_) => unreachable!("handled above"),
            };
            let scale = (matrix[0].powi(2) + matrix[1].powi(2)).sqrt().max(1e-4);
            let blank = !matches!(s.source, Source::Own(d) if !self.has_space(d));
            let mut text = String::new();
            let mut offsets = Vec::new();
            for (&i, &w) in s.letters.iter().zip(&s.widths) {
                let c = set.letters[i].0;
                if c == ' ' && !blank {
                    continue;
                }
                text.push(c);
                offsets.push(w / scale);
            }
            if text.trim().is_empty() {
                continue;
            }
            let mut t = PdfPageTextObject::new(&doc.doc, &text, token, PdfPoints::new(unscaled))
                .map_err(engine)?;
            // The engine does not find every letter in every font; the page
            // tells how it wrote those it has.
            if let Source::Own(d) = s.source
                && let Some(known) = self.spelled.get(&d)
                && let Some(codes) = (text.chars())
                    .map(|c| known.get(&c).copied())
                    .collect::<Option<Vec<u32>>>()
            {
                t.set_charcodes(&codes).map_err(engine)?;
            }
            let lead = offsets[0];
            if offsets.len() > 1 {
                let rest: Vec<f32> = offsets[1..].iter().map(|o| o - lead).collect();
                t.set_positions(&rest).map_err(engine)?;
            }
            t.set_fill_color(color).map_err(engine)?;
            if let Some(d) = own
                && let Some((stroke, wide)) = d.stroke
            {
                t.set_render_mode(d.mode).map_err(engine)?;
                t.set_stroke_color(stroke).map_err(engine)?;
                t.set_stroke_width(PdfPoints::new(wide)).map_err(engine)?;
            }
            let along = (matrix[0] * lead, matrix[1] * lead);
            let mut o = PdfPageObject::from(t);
            o.apply_matrix(PdfMatrix::new(
                matrix[0],
                matrix[1],
                matrix[2],
                matrix[3],
                at.0 + along.0,
                at.1 + along.1,
            ))
            .map_err(engine)?;
            out.push(Made::Object(o));
        }
        out.extend(self.strokes(doc, was, content, (base, shift), &set)?);
        if check {
            let mut letters: Vec<(f32, char)> = (set.places.iter().enumerate())
                .map(|(i, p)| (p.0, set.letters[i].0))
                .filter(|l| l.1 != ' ')
                .collect();
            letters.sort_by(|a, b| a.0.total_cmp(&b.0));
            let turn = was.along.1.atan2(was.along.0).to_degrees();
            self.written.push((
                turn,
                base,
                content.largest(),
                letters.into_iter().map(|l| l.1).collect(),
            ));
        }
        Ok(out)
    }

    /// Draws the lines under and through letters.
    fn strokes(
        &self,
        doc: &Document,
        was: &Block,
        content: &Content,
        (base, shift): (f32, f32),
        set: &Set,
    ) -> Result<Vec<Made>> {
        let mut out = Vec::new();
        for under in [true, false] {
            let has = |look: &Look| if under { look.underline } else { look.strike };
            let mut spans: Vec<(f32, f32, usize)> = (set.places.iter().zip(&set.letters))
                .filter(|(_, l)| has(&content.looks[l.1]))
                .map(|(p, l)| (p.0.min(p.1), p.0.max(p.1), l.1))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut joined: Vec<(f32, f32, usize)> = Vec::new();
            for s in spans {
                let look = &content.looks[s.2];
                match joined.last_mut() {
                    Some(l)
                        if s.0 - l.1 < 0.1 * look.size
                            && content.looks[l.2].color == look.color
                            && content.looks[l.2].size == look.size =>
                    {
                        l.1 = l.1.max(s.1);
                    }
                    _ => joined.push(s),
                }
            }
            for (from, to, look) in joined {
                let look = &content.looks[look];
                let thick = 0.06 * look.size;
                let middle = base + look.rise + if under { -0.12 } else { 0.28 } * look.size;
                let [r, g, b] = look.color;
                let rect = PdfRect::new_from_values(
                    middle - thick / 2.0,
                    from + shift,
                    middle + thick / 2.0,
                    to + shift,
                );
                let path = PdfPagePathObject::new_rect(
                    &doc.doc,
                    rect,
                    None,
                    None,
                    Some(PdfColor::new(r, g, b, 255)),
                )
                .map_err(engine)?;
                let mut o = PdfPageObject::from(path);
                let (x, y) = was.along;
                o.apply_matrix(PdfMatrix::new(x, y, -y, x, 0.0, 0.0))
                    .map_err(engine)?;
                out.push(Made::Object(o));
            }
        }
        Ok(out)
    }

    /// Puts the font files into the document, each with the letters used,
    /// and makes the text that waited for them.
    fn load_files(
        &mut self,
        doc: &mut Document,
        made: Vec<Made>,
    ) -> Result<Vec<PdfPageObject<'static>>> {
        let mut tokens: HashMap<usize, PdfFontToken> = HashMap::new();
        for m in &made {
            if let Made::Later { file, .. } = m
                && !tokens.contains_key(file)
            {
                let (font, names, shapes) = self.codes[*file].finish(&self.files[*file])?;
                let token = (doc.doc.fonts_mut())
                    .load_cid_type2_from_bytes(&font, &names, &shapes)
                    .map_err(engine)?;
                tokens.insert(*file, token);
            }
        }
        let mut out = Vec::new();
        for m in made {
            match m {
                Made::Object(o) => out.push(o),
                Made::Later {
                    file,
                    shapes,
                    size,
                    color,
                    matrix: [a, b, c, d, x, y],
                } => {
                    let Some(lead) = shapes.first().map(|s| s.1) else {
                        continue;
                    };
                    let size = PdfPoints::new(size);
                    let mut t = PdfPageTextObject::new(&doc.doc, " ", tokens[&file], size)
                        .map_err(engine)?;
                    let codes: Vec<u32> = shapes.iter().map(|s| s.0).collect();
                    t.set_charcodes(&codes).map_err(engine)?;
                    if codes.len() > 1 {
                        let rest: Vec<f32> = shapes[1..].iter().map(|s| s.1 - lead).collect();
                        t.set_positions(&rest).map_err(engine)?;
                    }
                    t.set_fill_color(color).map_err(engine)?;
                    let mut o = PdfPageObject::from(t);
                    o.apply_matrix(PdfMatrix::new(a, b, c, d, x + a * lead, y + b * lead))
                        .map_err(engine)?;
                    out.push(o);
                }
            }
        }
        Ok(out)
    }

    /// Where the block and its underlines are on the page as it was: left,
    /// top, right and bottom in parts of it.
    fn edges_seen(&self) -> [f32; 4] {
        let was = &self.text.blocks[self.block];
        let last = was.lines.last().map_or(was.first, |l| l.base);
        self.bounds(was, was.start, was.end, was.first, last, (0.0, 0.0))
    }

    /// Draws the page as it now stands, at a width in pixels.
    pub fn render(&self, width: u32) -> Result<crate::Bitmap> {
        crate::draw(&self.page, width)
    }

    /// Keeps the text shown last: writes it into the document and reads it
    /// back. False when the page does not read as it should.
    fn keep(mut self, doc: &mut Document) -> Result<bool> {
        self.page.regenerate_content().map_err(engine)?;
        let fates = Fates {
            gone: self.away.iter().copied().collect(),
            moved: std::mem::take(&mut self.shifted),
            new: !self.added.is_empty(),
        };
        let written = std::mem::take(&mut self.written);
        let number = self.number;
        drop(self);
        if let Some(ready) = doc.ready.take().filter(|r| r.page == number) {
            // Otherwise the engine has written the page.
            match ready.write(doc, &fates)? {
                Some(bytes) => *doc = Document::from_bytes(bytes)?,
                None => return Err(PdfError::Invalid(ELSEWHERE.into())),
            }
        }
        if written.is_empty() {
            return Ok(true);
        }
        let page = doc.page(number)?;
        let found = PageText::read(&page)?;
        Ok(written.iter().all(|(turn, base, size, letters)| {
            let near = |m: &&super::page::Mark| {
                (m.spot.turn - turn).abs() < 1.5 && (m.spot.line - base).abs() < 0.62 * size
            };
            let mut there = plain(found.marks.iter().filter(near).map(|m| m.c));
            plain(letters.chars())
                .into_iter()
                .all(|c| match there.iter().position(|t| *t == c) {
                    Some(i) => {
                        there.swap_remove(i);
                        true
                    }
                    None => false,
                })
        }))
    }
}

const ELSEWHERE: &str = "something else on the page would change with this text, so nothing was \
                         changed";

/// How wide a page is drawn, in dots, to see that the rest of it is the same.
const LOOK: u32 = 1000;

/// Whether two pictures of a page are the same but for some areas (left, top,
/// right and bottom in parts of the page).
fn same_around(a: &crate::Bitmap, b: &crate::Bitmap, areas: &[[f32; 4]]) -> bool {
    if (a.width, a.height) != (b.width, b.height) {
        return false;
    }
    let (w, h) = (a.width as usize, a.height as usize);
    // Letters reach a little out of their lines.
    let near = 0.006 * w as f32;
    let areas: Vec<[f32; 4]> = (areas.iter())
        .map(|[l, t, r, b]| {
            let (w, h) = (w as f32, h as f32);
            [l * w - near, t * h - near, r * w + near, b * h + near]
        })
        .collect();
    let mut other = 0;
    for (p, (a, b)) in a.rgba.chunks(4).zip(b.rgba.chunks(4)).enumerate() {
        if a == b {
            continue;
        }
        let far: i32 = (0..3)
            .map(|c| (i32::from(a[c]) - i32::from(b[c])).abs())
            .sum();
        let (x, y) = ((p % w) as f32, (p / w) as f32);
        let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x <= r[2] && y <= r[3];
        if far > 240 && !areas.iter().any(inside) {
            other += 1;
        }
    }
    other <= 12
}

/// How each look's font writes the letters the page has in it.
fn spelled(doc: &Document, page: usize, text: &PageText) -> HashMap<usize, HashMap<char, u32>> {
    let Some(ready) = doc.ready.as_ref().filter(|r| r.page == page) else {
        return HashMap::new();
    };
    let codes = ready.codes();
    let mut letters: HashMap<usize, Vec<(f32, char)>> = HashMap::new();
    let mut font_of: HashMap<usize, &[u8]> = HashMap::new();
    for m in &text.marks {
        // The codes stand as they are drawn, from the left. The order of
        // reading is another one beside Arabic: "HC-0042" may come as "0042-HC".
        let left = m.spot.start.min(m.spot.end);
        letters.entry(m.object).or_default().push((left, m.c));
        if let Some((font, _)) = codes.get(&m.object) {
            font_of.insert(m.look, font);
        }
    }
    (letters.values_mut()).for_each(|l| l.sort_by(|a, b| a.0.total_cmp(&b.0)));
    // The spaces are not among the letters. The code of a font's space is the
    // one that is there as often as letters are missing, most of the time.
    let mut votes: HashMap<&[u8], HashMap<u32, usize>> = HashMap::new();
    for (object, letters) in &letters {
        let Some((font, codes)) = codes.get(object) else {
            continue;
        };
        let Some(spaces) = codes.len().checked_sub(letters.len()).filter(|n| *n > 0) else {
            continue;
        };
        let once: std::collections::BTreeSet<u32> = codes.iter().copied().collect();
        for code in once {
            if codes.iter().filter(|c| **c == code).count() == spaces {
                *votes.entry(font).or_default().entry(code).or_default() += 1;
            }
        }
    }
    let blank = |font: &[u8]| {
        let votes = votes.get(font)?;
        let most = votes.values().max()?;
        let mut first: Vec<u32> = (votes.iter())
            .filter(|(_, n)| *n == most)
            .map(|(c, _)| *c)
            .collect();
        first.sort_unstable();
        match first[..] {
            [one] => Some(one),
            _ => [32, 3].into_iter().find(|c| first.contains(c)),
        }
    };
    // A letter with two codes is left to the engine; so is one that changes
    // its shape beside others.
    let mut by_font: HashMap<&[u8], HashMap<char, Option<u32>>> = HashMap::new();
    for (object, letters) in &letters {
        let Some((font, codes)) = codes.get(object) else {
            continue;
        };
        let blank = blank(font);
        let written: Vec<u32> = (codes.iter().copied())
            .filter(|c| Some(*c) != blank)
            .collect();
        if written.len() != letters.len() {
            continue;
        }
        let known = by_font.entry(font).or_default();
        if let Some(b) = blank {
            known.insert(' ', Some(b));
        }
        for (code, (_, c)) in written.into_iter().zip(letters) {
            let had = known.entry(*c).or_insert(Some(code));
            if *had != Some(code) || joins(*c) {
                *had = None;
            }
        }
    }
    (font_of.into_iter())
        .filter_map(|(look, font)| {
            let known = by_font.get(font)?;
            Some((
                look,
                known
                    .iter()
                    .filter_map(|(c, n)| Some((*c, (*n)?)))
                    .collect(),
            ))
        })
        .collect()
}

/// Letters for comparing: joined shapes and signs with two codes are one, and
/// a bracket is itself both ways round, as the engine turns some of those that
/// stand between Arabic and Latin words.
fn plain(letters: impl Iterator<Item = char>) -> Vec<char> {
    use unicode_normalization::UnicodeNormalization;
    letters
        .nfkc()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200b}'..='\u{200f}'))
        .map(|c| match c {
            '\u{ad}' | '\u{2010}' | '\u{2011}' => '-',
            c => c.min(turned(c)),
        })
        .collect()
}

/// Something to put on the page.
enum Made {
    Object(PdfPageObject<'static>),
    /// Text in a font that goes into the file once its letters are known:
    /// codes and where they stand.
    Later {
        file: usize,
        shapes: Vec<(u32, f32)>,
        size: f32,
        color: PdfColor,
        matrix: [f32; 6],
    },
}

const PLAIN: Style = Style {
    serif: false,
    fixed: false,
    bold: false,
    italic: false,
};

/// The font every reader has that is closest to a look.
fn style_of(look: &Look, drawings: &[Drawing]) -> Style {
    let name = look.font.to_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| name.contains(n));
    let from = look.from.map(|d| drawings[d].style);
    Style {
        serif: from.is_some_and(|s| s.serif)
            || has(&["times", "serif", "georgia", "garamond", "cambria", "roman"])
                && !name.contains("sans"),
        fixed: from.is_some_and(|s| s.fixed) || has(&["courier", "mono", "consolas"]),
        bold: look.bold,
        italic: look.italic,
    }
}

fn latin(c: char) -> bool {
    let mut b = [0; 4];
    standard_font_can_write(c.encode_utf8(&mut b))
}

/// Letters whose shape depends on the letters beside them.
fn joins(c: char) -> bool {
    use unicode_bidi::BidiClass::{AL, NSM, R};
    matches!(unicode_bidi::bidi_class(c), R | AL | NSM)
        || matches!(u32::from(c), 0x0900..=0x0DFF | 0x0E00..=0x0FFF | 0x1780..=0x17FF)
}

/// Signs that turn round from right to left. A file names them as they are
/// drawn, and readers turn them back.
pub(crate) fn turned(c: char) -> char {
    const PAIRS: [(char, char); 8] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('«', '»'),
        ('‹', '›'),
        ('≤', '≥'),
        ('⟨', '⟩'),
    ];
    (PAIRS.iter())
        .find_map(|&(a, b)| match c {
            _ if c == a => Some(b),
            _ if c == b => Some(a),
            _ => None,
        })
        .unwrap_or(c)
}

/// Fonts whose letters are pictures.
fn symbols(font: &str) -> bool {
    let name = font.to_lowercase();
    name.contains("symbol") || name.contains("dingbat")
}

/// Between which places the lines of a changed block stand.
fn edges(was: &Block, now: &Content) -> (f32, f32) {
    match (was.content.align, was.content.rtl) {
        (Align::Right, _) | (Align::Justify, true) => (was.end - now.width, was.end),
        (Align::Center, _) => {
            let middle = (was.start + was.end) / 2.0;
            (middle - now.width / 2.0, middle + now.width / 2.0)
        }
        _ => (was.start, was.start + now.width),
    }
}

/// A block of the page, as an interface shows it before it is changed.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    /// Left, top, right and bottom in parts of the visible page.
    pub bounds: [f32; 4],
    /// Its text and how it is set.
    pub content: Content,
    /// Why its text cannot be changed; it can still be moved and deleted.
    pub locked: Option<String>,
}

impl Document {
    /// The blocks of text on a page, from the top. Their order is the same
    /// each time, until the page changes.
    pub fn text_blocks(&self, page: usize) -> Result<Vec<TextBlock>> {
        let p = self.page(page)?;
        let text = PageText::read(&p)?;
        if text.blocks.is_empty() {
            return Ok(Vec::new());
        }
        let editing = Editing::open(self, page, text, p, 0)?;
        Ok((editing.text.blocks.iter())
            .map(|b| TextBlock {
                bounds: editing.bounds(
                    b,
                    b.lines.iter().map(|l| l.start).fold(f32::MAX, f32::min),
                    b.lines.iter().map(|l| l.end).fold(f32::MIN, f32::max),
                    b.first,
                    b.lines.last().map_or(b.first, |l| l.base),
                    (0.0, 0.0),
                ),
                content: b.content.clone(),
                locked: b.locked.clone(),
            })
            .collect())
    }

    /// Opens a block of [`Document::text_blocks`] to change it. The document
    /// itself is to be thrown away afterwards: what is kept is written with
    /// [`Document::write_block`] into a fresh one.
    pub fn edit_block(&self, page: usize, block: usize) -> Result<Editing> {
        let p = self.page(page)?;
        let text = PageText::read(&p)?;
        if block >= text.blocks.len() {
            return Err(PdfError::Invalid(format!(
                "page {page} has {} blocks of text",
                text.blocks.len()
            )));
        }
        Editing::open(self, page, text, p, block)
    }

    /// Opens a new, empty block whose first line begins under the point
    /// `at` (parts of the visible page from its top left corner).
    pub fn new_block(&self, page: usize, at: (f32, f32), content: &Content) -> Result<Editing> {
        let p = self.page(page)?;
        let mut text = PageText::read(&p)?;
        let frame = Frame::of(&p)?;
        let (w, h) = frame.visible();
        let (x, y) = (at.0 * w, (1.0 - at.1) * h);
        let from = frame.to_page(x, y);
        let to = frame.to_page(x + 1.0, y);
        let along = ((to.0 - from.0).round(), (to.1 - from.1).round());
        let (start, top) = local(along, from);
        let mut empty = content.clone();
        empty.letters.clear();
        empty.moved = (0.0, 0.0);
        text.blocks.push(Block {
            start,
            end: start + content.width,
            first: top - 0.85 * content.largest(),
            content: empty,
            lines: Vec::new(),
            along,
            locked: None,
        });
        let last = text.blocks.len() - 1;
        Editing::open(self, page, text, p, last)
    }

    /// Writes a changed block into the document for good. Refuses when the
    /// page does not read as asked afterwards; the document is then not to
    /// be saved.
    pub fn write_block(&mut self, page: usize, block: usize, content: &Content) -> Result<Outcome> {
        self.write_with(page, content, |doc| doc.edit_block(page, block))
    }

    /// Writes a new block (see [`Document::new_block`]).
    pub fn write_new(&mut self, page: usize, at: (f32, f32), content: &Content) -> Result<Outcome> {
        self.write_with(page, content, |doc| doc.new_block(page, at, content))
    }

    /// Puts `with` in place of `what` on the given pages (counted from 1),
    /// and says how many there were and which fonts could not write it. With
    /// `whole`, words and numbers that only contain `what` are left.
    pub fn replace_everywhere(
        &mut self,
        pages: &[usize],
        what: &str,
        with: &str,
        case: bool,
        whole: bool,
    ) -> Result<(usize, Vec<(String, String)>)> {
        let mut count = 0;
        let mut replaced: Vec<(String, String)> = Vec::new();
        for (i, &page) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let mut blocks = self.text_blocks(page)?;
            for at in 0..blocks.len() {
                let Some(block) = blocks.get(at).filter(|b| b.locked.is_none()) else {
                    continue;
                };
                let mut content = block.content.clone();
                let found = content.replace_all(what, with, case, whole);
                if found == 0 {
                    continue;
                }
                let out = self.write_block(page, at, &content)?;
                count += found;
                for r in out.replaced {
                    if !replaced.contains(&r) {
                        replaced.push(r);
                    }
                }
                blocks = self.text_blocks(page)?;
            }
        }
        Ok((count, replaced))
    }

    /// Puts `with` in place of the one `what` that begins nearest to the
    /// point `at` (parts of the visible page from its top left corner).
    /// Nothing when the page's text there does not have it.
    pub fn replace_near(
        &mut self,
        page: usize,
        at: (f32, f32),
        what: &str,
        with: &str,
        case: bool,
    ) -> Result<Option<Outcome>> {
        let mut nearest: Option<(f32, usize, Content)> = None;
        for (i, block) in self.text_blocks(page)?.iter().enumerate() {
            let [left, top, right, bottom] = block.bounds;
            let beside = |v: f32, a: f32, b: f32| (a - v).max(v - b).max(0.0);
            if beside(at.0, left, right) > 0.02 || beside(at.1, top, bottom) > 0.02 {
                continue;
            }
            let found = block.content.find_all(what, case, false);
            if block.locked.is_some() || found.is_empty() {
                continue;
            }
            let mut looking = self.edit_block(page, i)?;
            let seen = looking.show(self, &block.content)?;
            for (from, to) in found {
                let Some(c) = (seen.lines.iter())
                    .find(|l| l.from <= from && from <= l.to)
                    .map(|l| l.carets[from - l.from])
                else {
                    continue;
                };
                let far = (c[0] - at.0).abs() + 3.0 * ((c[1] + c[3]) / 2.0 - at.1).abs();
                if nearest.as_ref().is_none_or(|n| far < n.0) {
                    let mut content = block.content.clone();
                    content.replace(from, to, with, None);
                    nearest = Some((far, i, content));
                }
            }
        }
        match nearest {
            Some((_, block, content)) => self.write_block(page, block, &content).map(Some),
            None => Ok(None),
        }
    }

    fn write_with(
        &mut self,
        page: usize,
        content: &Content,
        open: impl Fn(&Document) -> Result<Editing>,
    ) -> Result<Outcome> {
        let before = self.render(page, LOOK)?;
        self.hold_page(page)?;
        let mut editing = open(self)?;
        let was = editing.edges_seen();
        let out = editing.show(self, content)?;
        if editing.keep(self)? {
            let after = self.render(page, LOOK)?;
            if !same_around(&before, &after, &[was, out.bounds]) {
                return Err(PdfError::Invalid(ELSEWHERE.into()));
            }
            return Ok(out);
        }
        Err(PdfError::Invalid(
            "the changed text does not read back as it was typed, so nothing was changed".into(),
        ))
    }
}
