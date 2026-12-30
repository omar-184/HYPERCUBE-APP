//! Editing the text drawn on pages: replacing words, writing a new line in
//! place of an old one, and adding text.
//!
//! A page's text is a set of pieces, each drawn with one font at one size.
//! Pieces close together on one line form a *run*; columns of a table stay
//! separate runs, so changing one cell never moves another. A changed run
//! keeps its place, size, direction and colour. It keeps its font when the
//! new text only uses letters the old run already had; otherwise it is
//! written with the closest built-in font (sans, serif or fixed width,
//! bold or not); Arabic is written with the bundled Arabic font, joined.
//!
//! A run that holds Arabic is read by where its letters stand (see
//! `reading`), and keeps the side it begins at: a line that reads right to
//! left grows to the left.

use pdfium_render::prelude::*;

use crate::edit::standard_font_can_write;
use crate::extract::in_order;
use crate::markup::{Area, Frame};
use crate::reading::{Drawn, Reading, read, turns};
use crate::{Document, PdfError, Result};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// One piece of text on a page: a stretch of one drawn text object
/// without wide gaps (an object that lays out a whole table row gives
/// one piece per cell).
#[derive(Debug, Clone)]
struct Piece {
    /// The object's index on the page.
    index: usize,
    /// Which stretch of the object, from 0.
    part: usize,
    text: String,
    /// Where the first letter sits on the baseline, in page space.
    origin: (f32, f32),
    matrix: PdfMatrix,
    size: f32,
    /// Extent along the writing direction.
    start: f32,
    end: f32,
    /// Position across lines (along the "up" direction).
    line: f32,
    /// Bounding box in page space: left, bottom, right, top.
    rect: [f32; 4],
    style: Style,
    color: PdfColor,
    /// The letters, matching `text` one for one (spaces included).
    glyphs: Vec<Glyph>,
}

/// One letter of a piece.
#[derive(Debug, Clone, Copy)]
struct Glyph {
    c: char,
    /// Its place on the baseline, in page space.
    origin: (f32, f32),
    /// The middle of its box, in page space.
    centre: (f32, f32),
    /// Extent along the writing direction.
    start: f32,
    end: f32,
    /// Its place in the order the page lists its letters.
    order: usize,
}

/// A change to a page's text: the pieces that go, and what is written
/// in their place (with the look of the given piece, at the given place).
struct Edit {
    parts: Vec<(usize, usize)>,
    writes: Vec<Write>,
}

/// Text to be written with the look of a piece.
struct Write {
    look: Piece,
    text: String,
    /// For a line that holds Arabic: its direction, and where it ends on
    /// the right (along the writing). Others begin where the piece does.
    held: Option<(bool, f32)>,
}

impl Write {
    fn new(look: &Piece, text: String) -> Write {
        Write {
            look: look.clone(),
            text,
            held: None,
        }
    }

    /// `text` in place of `run`, which reads in the direction `rtl`.
    fn held(run: &[Piece], text: String, rtl: bool) -> Write {
        // The most common look of the run, not that of a stray sign.
        let look = run
            .iter()
            .max_by_key(|p| p.glyphs.len())
            .expect("runs are never empty");
        let mut look = look.clone();
        let start = run.iter().map(|p| p.start).fold(f32::MAX, f32::min);
        let along = unit(look.matrix.a(), look.matrix.b());
        let o = look.origin;
        let back = start - (o.0 * along.0 + o.1 * along.1);
        look.origin = (o.0 + along.0 * back, o.1 + along.1 * back);
        look.start = start;
        Write {
            look,
            text,
            held: Some((rtl, run.iter().map(|p| p.end).fold(f32::MIN, f32::max))),
        }
    }
}

/// Reads a run that holds letters written right to left. None for any
/// other run; an error when its order cannot be told for certain.
fn read_run(run: &[Piece]) -> Option<Result<(Reading, Vec<Glyph>)>> {
    let glyphs: Vec<Glyph> = run
        .iter()
        .flat_map(|p| p.glyphs.iter().filter(|g| g.c != ' ').copied())
        .collect();
    if !glyphs.iter().any(|g| turns(g.c)) {
        return None;
    }
    let drawn: Vec<Drawn> = glyphs
        .iter()
        .map(|g| Drawn {
            c: g.c,
            start: g.start,
            end: g.end,
            order: g.order,
        })
        .collect();
    let size = run.iter().map(|p| p.size).fold(0.0, f32::max);
    Some(match read(&drawn, 0.15 * size) {
        Some(reading) => Ok((reading, glyphs)),
        None => Err(PdfError::Invalid(
            "this line mixes Arabic and other text in a way that cannot be changed safely".into(),
        )),
    })
}

/// The built-in font closest to a piece's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Style {
    pub(crate) serif: bool,
    pub(crate) fixed: bool,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
}

impl Style {
    pub(crate) fn of(font: &PdfFont) -> Style {
        let name = font.name().to_lowercase();
        Style {
            serif: font.is_serif()
                || name.contains("times")
                || (name.contains("serif") && !name.contains("sans")),
            fixed: font.is_fixed_pitch() || name.contains("courier") || name.contains("mono"),
            bold: font.is_bold_reenforced() || name.contains("bold") || name.contains("black"),
            italic: font.is_italic() || name.contains("italic") || name.contains("oblique"),
        }
    }

    /// The name of the font, as people know it.
    pub(crate) fn name(self) -> &'static str {
        match (self.fixed, self.serif) {
            (true, _) => "Courier",
            (false, true) => "Times",
            _ => "Helvetica",
        }
    }

    pub(crate) fn token(self, doc: &mut PdfDocument) -> PdfFontToken {
        let fonts = doc.fonts_mut();
        match (self.fixed, self.serif, self.bold, self.italic) {
            (true, _, false, false) => fonts.courier(),
            (true, _, true, false) => fonts.courier_bold(),
            (true, _, false, true) => fonts.courier_oblique(),
            (true, _, true, true) => fonts.courier_bold_oblique(),
            (false, true, false, false) => fonts.times_roman(),
            (false, true, true, false) => fonts.times_bold(),
            (false, true, false, true) => fonts.times_italic(),
            (false, true, true, true) => fonts.times_bold_italic(),
            (false, false, false, false) => fonts.helvetica(),
            (false, false, true, false) => fonts.helvetica_bold(),
            (false, false, false, true) => fonts.helvetica_oblique(),
            (false, false, true, true) => fonts.helvetica_bold_oblique(),
        }
    }
}

fn unit(x: f32, y: f32) -> (f32, f32) {
    let n = (x * x + y * y).sqrt();
    if n > 1e-6 { (x / n, y / n) } else { (1.0, 0.0) }
}

fn pieces(page: &PdfPage) -> Result<Vec<Piece>> {
    let text_page = page.text().map_err(engine)?;
    let mut out = Vec::new();
    for (index, obj) in page.objects().iter().enumerate() {
        let Some(t) = obj.as_text_object() else {
            continue;
        };
        let whole = t.text();
        if whole.trim().is_empty() {
            continue;
        }
        let matrix = obj.matrix().map_err(engine)?;
        let size = t.scaled_font_size().value.max(1.0);
        let along = unit(matrix.a(), matrix.b());
        let up = (-along.1, along.0);
        let font = t.font();
        let style = Style::of(&font);
        let color = obj.fill_color().unwrap_or(PdfColor::BLACK);
        let piece = |part, text: String, origin: (f32, f32), rect: [f32; 4]| {
            let proj: Vec<f32> = [
                (rect[0], rect[1]),
                (rect[2], rect[1]),
                (rect[0], rect[3]),
                (rect[2], rect[3]),
            ]
            .iter()
            .map(|(x, y)| x * along.0 + y * along.1)
            .collect();
            Piece {
                index,
                part,
                text,
                origin,
                matrix,
                size,
                start: proj.iter().copied().fold(f32::MAX, f32::min),
                end: proj.iter().copied().fold(f32::MIN, f32::max),
                line: origin.0 * up.0 + origin.1 * up.1,
                rect,
                style,
                color,
                glyphs: Vec::new(),
            }
        };
        let mut parts: Vec<Piece> = Vec::new();
        // PDFium lists a line's letters right to left when the line
        // holds Arabic, even letters of a Latin object; here they stand in
        // the order they are drawn, and `read_run` reads Arabic.
        let mut letters = Vec::new();
        if let Ok(chars) = text_page.chars_for_object(t) {
            // The places in the page's list, for letters whose order
            // `in_order` puts right.
            let listed: Vec<usize> = chars.iter().map(|c| c.index()).collect();
            for (ch, order) in in_order(&chars).into_iter().zip(listed) {
                if ch.is_generated().unwrap_or(false) {
                    continue;
                }
                let Some(c) = ch.unicode_char() else { continue };
                let Ok((ox, oy)) = ch.origin() else { continue };
                let Ok(b) = ch.loose_bounds() else { continue };
                let rect = [
                    b.left().value,
                    b.bottom().value,
                    b.right().value,
                    b.top().value,
                ];
                let ends = [rect[0], rect[2]].into_iter().flat_map(|x| {
                    [
                        x * along.0 + rect[1] * along.1,
                        x * along.0 + rect[3] * along.1,
                    ]
                });
                let start = ends.clone().fold(f32::MAX, f32::min);
                let end = ends.fold(f32::MIN, f32::max);
                // Spaces only show as gaps: a gap of about one space is
                // a word break, a wider one starts a new piece (a column).
                if c.is_whitespace() {
                    continue;
                }
                letters.push((c, (ox.value, oy.value), rect, (start, end), order));
            }
        }
        letters.sort_by(|a, b| a.3.0.total_cmp(&b.3.0));
        {
            for (c, (ox, oy), rect, (start, end), order) in letters {
                let glyph = Glyph {
                    c,
                    origin: (ox, oy),
                    centre: ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0),
                    start,
                    end,
                    order,
                };
                match parts.last_mut() {
                    Some(last) if start - last.end < 0.55 * size => {
                        let mut glyphs = std::mem::take(&mut last.glyphs);
                        if start - last.end > 0.15 * size {
                            last.text.push(' ');
                            glyphs.push(Glyph { c: ' ', ..glyph });
                        }
                        last.text.push(c);
                        glyphs.push(glyph);
                        let r = &mut last.rect;
                        *r = [
                            r[0].min(rect[0]),
                            r[1].min(rect[1]),
                            r[2].max(rect[2]),
                            r[3].max(rect[3]),
                        ];
                        let mut grown = piece(last.part, last.text.clone(), last.origin, *r);
                        grown.glyphs = glyphs;
                        *last = grown;
                    }
                    _ => {
                        let n = parts.len();
                        let mut first = piece(n, c.to_string(), (ox, oy), rect);
                        first.glyphs.push(glyph);
                        parts.push(first);
                    }
                }
            }
        }
        if parts.is_empty() {
            let r = obj.bounds().map_err(engine)?.to_rect();
            let rect = [
                r.left().value,
                r.bottom().value,
                r.right().value,
                r.top().value,
            ];
            parts.push(piece(0, whole, (matrix.e(), matrix.f()), rect));
        }
        for p in &mut parts {
            let trimmed = p.text.trim_end().len();
            p.text.truncate(trimmed);
            let kept = p.text.chars().count();
            p.glyphs.truncate(kept);
        }
        out.extend(parts);
    }
    Ok(out)
}

/// Splits pieces into runs: same direction, same line, small gaps.
fn runs(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    let dir = |p: &Piece| unit(p.matrix.a(), p.matrix.b());
    pieces.sort_by(|a, b| {
        b.line
            .partial_cmp(&a.line)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let mut out: Vec<Vec<Piece>> = Vec::new();
    for p in pieces {
        let joined = out.iter_mut().find(|run| {
            let last = run.last().expect("runs are never empty");
            let (da, db) = (dir(last), dir(&p));
            (da.0 - db.0).abs() < 0.01
                && (da.1 - db.1).abs() < 0.01
                && (last.line - p.line).abs() < 0.3 * last.size.min(p.size)
                && p.start - last.end < 0.55 * last.size.max(p.size)
                && p.start > last.start
        });
        match joined {
            Some(run) => run.push(p),
            None => out.push(vec![p]),
        }
    }
    out
}

/// A run's text, with a space where the gap between pieces looks like one.
fn run_text(run: &[Piece]) -> String {
    let mut text = String::new();
    for (i, p) in run.iter().enumerate() {
        if i > 0 {
            let prev = &run[i - 1];
            let gap = p.start - prev.end;
            if gap > 0.2 * p.size && !text.ends_with(' ') && !p.text.starts_with(' ') {
                text.push(' ');
            }
        }
        text.push_str(&p.text);
    }
    text
}

/// `text` with every `old` replaced, or `None` when it has none.
fn replaced(text: &str, old: &str, new: &str, whole: bool) -> Option<String> {
    let mut out = String::new();
    let mut from = 0;
    let mut found = false;
    while let Some(at) = text[from..].find(old).map(|i| from + i) {
        let end = at + old.len();
        let alone = !whole || stands_alone(&text[..at], old, &text[end..]);
        out.push_str(&text[from..at]);
        out.push_str(if alone { new } else { old });
        found |= alone;
        from = end;
    }
    out.push_str(&text[from..]);
    found.then_some(out)
}

/// Whether `word`, between `before` and `after`, is not part of a longer
/// word or number.
fn stands_alone(before: &str, word: &str, after: &str) -> bool {
    /// `near` lists the letters going away from the word.
    fn joined(edge: Option<char>, near: &mut dyn Iterator<Item = char>) -> bool {
        let (Some(edge), Some(next)) = (edge, near.next()) else {
            return false;
        };
        if !edge.is_alphanumeric() {
            return false;
        }
        // 13.5, 1,000 and 12/2026 are one number each.
        next.is_alphanumeric()
            || (edge.is_numeric()
                && matches!(next, '.' | ',' | '/' | '٫' | '٬')
                && near.next().is_some_and(char::is_numeric))
    }
    !joined(word.chars().next(), &mut before.chars().rev())
        && !joined(word.chars().next_back(), &mut after.chars())
}

impl Document {
    /// Applies edits to one page (`all` is every piece of the page). An
    /// edit that rewrites a whole object in place, with only letters it
    /// already had, keeps the object and its font. Otherwise each object
    /// the edits touch is removed and written again with a built-in font,
    /// piece by piece at their own places: the edits' new text, and the
    /// object's other pieces as they were.
    fn rewrite(&mut self, page: usize, all: &[Piece], edits: Vec<Edit>) -> Result<()> {
        let mut pg = self.page(page)?;
        let parts_of = |index: usize| all.iter().filter(move |p| p.index == index).count();
        let mut redo: Vec<Edit> = Vec::new();
        let mut in_place_edits: Vec<Edit> = Vec::new();
        for edit in edits {
            if let ([(index, _)], [write]) = (edit.parts.as_slice(), edit.writes.as_slice()) {
                let (piece, text) = (&write.look, &write.text);
                let in_place = write.held.is_none()
                    && parts_of(*index) == 1
                    && piece.index == *index
                    && piece.origin
                        == all
                            .iter()
                            .find(|p| p.index == *index)
                            .map_or((0.0, 0.0), |p| p.origin)
                    && !text.is_empty()
                    && text.chars().all(|c| c == ' ' || piece.text.contains(c))
                    && standard_font_can_write(text);
                if in_place {
                    let mut obj = pg.objects().get(*index).map_err(engine)?;
                    if let Some(t) = obj.as_text_object_mut() {
                        t.set_text(text).map_err(engine)?;
                        in_place_edits.push(edit);
                        continue;
                    }
                }
            }
            redo.push(edit);
        }
        if !in_place_edits.is_empty() {
            // Without this the page keeps its old drawing in the file.
            pg.regenerate_content().map_err(engine)?;
            // A font can hold a letter for one use and not write it for
            // another: what does not read back as asked is written anew.
            let now = pieces(&pg)?;
            let plain = |t: &str| t.split_whitespace().collect::<String>();
            for edit in in_place_edits {
                let (index, _) = edit.parts[0];
                let reads: String = now
                    .iter()
                    .filter(|p| p.index == index)
                    .map(|p| plain(&p.text))
                    .collect();
                if reads != plain(&edit.writes[0].text) {
                    redo.push(edit);
                }
            }
        }
        let mut touched: Vec<usize> = redo
            .iter()
            .flat_map(|e| e.parts.iter().map(|&(i, _)| i))
            .collect();
        touched.sort_unstable();
        touched.dedup();
        let edited = |p: &Piece| redo.iter().any(|e| e.parts.contains(&(p.index, p.part)));
        let mut writes = Vec::new();
        for p in all
            .iter()
            .filter(|p| touched.contains(&p.index) && !edited(p))
        {
            writes.push(match read_run(std::slice::from_ref(p)) {
                Some(read) => {
                    let (reading, _) = read?;
                    Write::held(std::slice::from_ref(p), reading.text, reading.rtl)
                }
                None => Write::new(p, p.text.clone()),
            });
        }
        for e in redo {
            writes.extend(e.writes);
        }
        if let Some(w) = (writes.iter()).find(|w| !crate::writing::can_write(&w.text)) {
            return Err(crate::writing::cannot_write(&w.text));
        }
        // How far a line may reach: the page's margins, taken as equal.
        let level = |p: &Piece| unit(p.matrix.a(), p.matrix.b()).0 > 0.999;
        let wide = pg.width().value;
        let turned = pg
            .rotation()
            .is_ok_and(|r| r != PdfPageRenderRotation::None);
        let first = (all.iter().filter(|p| level(p)))
            .map(|p| p.start)
            .fold(wide, f32::min);
        let last = (all.iter().filter(|p| level(p)))
            .map(|p| p.end)
            .fold(0.0, f32::max);
        let (first, last) = (first.min(wide - last), last.max(wide - first));
        // Remove from the highest index down so the others stay valid.
        for &i in touched.iter().rev() {
            pg.objects_mut().remove_object_at_index(i).map_err(engine)?;
        }
        for w in writes {
            let (p, text) = (w.look, w.text);
            if text.trim().is_empty() {
                continue;
            }
            let font = p.style.token(&mut self.doc);
            // The object's matrix carries direction and scale; the place
            // is the piece's first letter.
            let m = p.matrix;
            let scale = (m.a().powi(2) + m.b().powi(2)).sqrt().max(1e-3);
            let base = w.held.map(|(rtl, _)| rtl);
            let size = p.size / scale;
            let mut line = self.write_line_in(&mut pg, &text, base, size, font, p.color)?;
            let mut width = line.width * scale;
            // A line that grew past the margin is drawn a little narrower.
            let mut squeeze = 1.0;
            if level(&p) && !turned {
                let room = match w.held {
                    Some((true, end)) => end - first,
                    _ => last - p.start,
                };
                if room > 0.0 && width > room + 0.5 {
                    squeeze = (room / width).max(0.6);
                    width *= squeeze;
                }
            }
            let mut at = p.origin;
            if let Some((true, end)) = w.held {
                let along = unit(m.a(), m.b());
                let back = end - width - p.start;
                at = (at.0 + along.0 * back, at.1 + along.1 * back);
            }
            let (a, b) = (m.a() * squeeze, m.b() * squeeze);
            let place = PdfMatrix::new(a, b, m.c(), m.d(), at.0, at.1);
            line.each(|o| o.apply_matrix(place))?;
        }
        Ok(())
    }

    /// Replaces every `old` with `new` in the text of the given pages.
    /// With `whole`, only where `old` stands alone: not inside a longer
    /// word or number (the 1 of 13.5). Returns how many runs changed.
    pub fn replace_text(
        &mut self,
        pages: &[usize],
        old: &str,
        new: &str,
        whole: bool,
    ) -> Result<usize> {
        if old.trim().is_empty() {
            return Err(PdfError::Invalid("type the text to find".into()));
        }
        self.hold_pages(pages)?;
        let mut changed = 0;
        for &page in pages {
            let all = pieces(&self.page(page)?)?;
            let mut edits: Vec<Edit> = Vec::new();
            for run in runs(all.clone()) {
                let write = match read_run(&run) {
                    Some(Ok((reading, _))) => replaced(&reading.text, old, new, whole)
                        .map(|text| Write::held(&run, text, reading.rtl)),
                    // Only a line that would be changed has to be certain.
                    Some(Err(e)) => {
                        let mut listed: Vec<Glyph> =
                            run.iter().flat_map(|p| p.glyphs.clone()).collect();
                        listed.sort_by_key(|g| g.order);
                        let plain: String = listed.iter().map(|g| g.c).collect();
                        if plain.replace(' ', "").contains(&old.replace(' ', "")) {
                            return Err(e);
                        }
                        None
                    }
                    None => replaced(&run_text(&run), old, new, whole)
                        .map(|text| Write::new(&run[0], text)),
                };
                if let Some(write) = write {
                    edits.push(Edit {
                        parts: run.iter().map(|p| (p.index, p.part)).collect(),
                        writes: vec![write],
                    });
                }
            }
            changed += edits.len();
            self.rewrite(page, &all, edits)?;
        }
        Ok(changed)
    }

    /// Writes `text` in place of the letters inside `area`; the rest of
    /// the line around them stays. Empty text deletes them.
    pub fn retype(&mut self, area: Area, text: &str) -> Result<()> {
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Invalid("the area is off the page".into()))?;
        self.hold_pages(&[area.page])?;
        let page = self.page(area.page)?;
        let [l, b, r, t] = Frame::of(&page)?.corners(&area);
        let inside = |(x, y): (f32, f32)| (l..=r).contains(&x) && (b..=t).contains(&y);
        let all = pieces(&page)?;
        // A line that holds Arabic is read as a whole, and the letters from
        // the first to the last one inside the box make way for the text.
        for run in runs(all.clone()) {
            let hit = |g: &Glyph| g.c != ' ' && inside(g.centre);
            if !run.iter().any(|p| p.glyphs.iter().any(hit)) {
                continue;
            }
            let Some(read) = read_run(&run) else { continue };
            let (reading, glyphs) = read?;
            let hits: Vec<usize> = (reading.from.iter().enumerate())
                .filter(|(_, g)| g.is_some_and(|g| hit(&glyphs[g])))
                .map(|(i, _)| i)
                .collect();
            let (Some(&from), Some(&to)) = (hits.first(), hits.last()) else {
                continue;
            };
            let letters: Vec<char> = reading.text.chars().collect();
            let before: String = letters[..from].iter().collect();
            let after: String = letters[to + 1..].iter().collect();
            let line = format!("{before}{}{after}", text.trim());
            // A line of its own takes the direction of its new text.
            let rtl = if before.is_empty() && after.is_empty() {
                (line.chars().find(|c| c.is_alphabetic())).map_or(reading.rtl, turns)
            } else {
                reading.rtl
            };
            let edit = Edit {
                parts: run.iter().map(|p| (p.index, p.part)).collect(),
                writes: vec![Write::held(&run, line, rtl)],
            };
            return self.rewrite(area.page, &all, vec![edit]);
        }
        let touched: Vec<Piece> = runs(
            all.iter()
                .filter(|p| {
                    if p.glyphs.is_empty() {
                        inside(((p.rect[0] + p.rect[2]) / 2.0, (p.rect[1] + p.rect[3]) / 2.0))
                    } else {
                        p.glyphs.iter().any(|g| g.c != ' ' && inside(g.centre))
                    }
                })
                .cloned()
                .collect(),
        )
        .into_iter()
        .flatten()
        .collect();
        let (Some(first), Some(last)) = (touched.first(), touched.last()) else {
            return Err(PdfError::Invalid(
                "there is no text inside the box; use Add text to write new text".into(),
            ));
        };
        // Letters before the first inside letter, and after the last one.
        let span = |p: &Piece| -> Option<(usize, usize)> {
            let hits: Vec<usize> = p
                .glyphs
                .iter()
                .enumerate()
                .filter(|(_, g)| g.c != ' ' && inside(g.centre))
                .map(|(i, _)| i)
                .collect();
            Some((*hits.first()?, *hits.last()?))
        };
        let text_of = |p: &Piece, from: usize, to: usize| -> String {
            p.glyphs[from.min(to)..to].iter().map(|g| g.c).collect()
        };
        let before = span(first).map_or(String::new(), |(i, _)| text_of(first, 0, i));
        let after_from = span(last).map_or(last.glyphs.len(), |(_, j)| j + 1);
        let after = text_of(last, after_from, last.glyphs.len());
        let new = text.trim();
        let mut writes = Vec::new();
        if touched.len() == 1 {
            writes.push(Write::new(first, format!("{before}{new}{after}")));
        } else {
            writes.push(Write::new(first, format!("{before}{new}")));
            let rest = after.trim_start();
            if let Some(g) = last.glyphs[after_from..].iter().find(|g| g.c != ' ') {
                let mut tail = last.clone();
                tail.origin = g.origin;
                writes.push(Write::new(&tail, rest.to_string()));
            }
        }
        let edit = Edit {
            parts: touched.iter().map(|p| (p.index, p.part)).collect(),
            writes,
        };
        self.rewrite(area.page, &all, vec![edit])
    }

    /// Writes new text inside `area`, as large as fits (one line), from
    /// the start edge the text's direction gives.
    pub fn add_text(&mut self, area: Area, text: &str, color: [u8; 3]) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(PdfError::Invalid("type the text to add".into()));
        }
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Invalid("the area is off the page".into()))?;
        let font = self.doc.fonts_mut().helvetica();
        let color = PdfColor::new(color[0], color[1], color[2], 255);
        let mut page = self.page(area.page)?;
        let frame = Frame::of(&page)?;
        let (vw, vh) = frame.visible();
        let probe = self.write_line(&mut page, text, 100.0, font, color)?;
        let pw = probe.width.max(1.0);
        for o in probe.objects {
            page.objects_mut().remove_object(o).map_err(engine)?;
        }
        // Font size from the box height, shrunk if the line is too wide.
        let size = (area.h * vh / 1.2)
            .min(100.0 * area.w * vw / pw)
            .clamp(4.0, 400.0);
        let mut line = self.write_line(&mut page, text, size, font, color)?;
        frame.place_line(&mut line, size * 0.7, &area, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(text: &str, start: f32, end: f32, line: f32) -> Piece {
        Piece {
            index: 0,
            part: 0,
            text: text.into(),
            origin: (start, line),
            matrix: PdfMatrix::new(1.0, 0.0, 0.0, 1.0, start, line),
            size: 10.0,
            start,
            end,
            line,
            rect: [start, line, end, line + 10.0],
            style: Style {
                serif: false,
                fixed: false,
                bold: false,
                italic: false,
            },
            color: PdfColor::BLACK,
            glyphs: Vec::new(),
        }
    }

    #[test]
    fn columns_stay_separate_runs() {
        let found = runs(vec![
            piece("ref 13.0-17.0", 200.0, 260.0, 700.0),
            piece("Haemoglobin", 50.0, 110.0, 700.0),
            piece("12.0", 113.0, 130.0, 700.0),
            piece("Next line", 50.0, 100.0, 680.0),
        ]);
        let texts: Vec<String> = found.iter().map(|r| run_text(r)).collect();
        assert_eq!(texts, ["Haemoglobin 12.0", "ref 13.0-17.0", "Next line"]);
    }
}
