//! Editing the text drawn on pages: replacing words, writing a new line in
//! place of an old one, and adding text.
//!
//! A page's text is a set of pieces, each drawn with one font at one size.
//! Pieces close together on one line form a *run*; columns of a table stay
//! separate runs, so changing one cell never moves another. A changed run
//! keeps its place, size, direction and colour. It keeps its font when the
//! new text only uses letters the old run already had; otherwise it is
//! written with the closest built-in font (sans, serif or fixed width,
//! bold or not). Built-in fonts write Latin letters only in this beta.

use pdfium_render::prelude::*;

use crate::edit::standard_font_can_write;
use crate::markup::{Area, Frame};
use crate::{Document, PdfError, Result};

fn engine(e: PdfiumError) -> PdfError {
    PdfError::Render(e.to_string())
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
}

/// The built-in font closest to a piece's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    serif: bool,
    fixed: bool,
    bold: bool,
    italic: bool,
}

impl Style {
    fn of(font: &PdfFont) -> Style {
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

    fn token(self, doc: &mut PdfDocument) -> PdfFontToken {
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
            }
        };
        let mut parts: Vec<Piece> = Vec::new();
        if let Ok(chars) = text_page.chars_for_object(t) {
            for ch in chars.iter() {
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
                let start = [rect[0], rect[2]]
                    .iter()
                    .flat_map(|&x| {
                        [
                            x * along.0 + rect[1] * along.1,
                            x * along.0 + rect[3] * along.1,
                        ]
                    })
                    .fold(f32::MAX, f32::min);
                // Spaces only show as gaps: a gap of about one space is
                // a word break, a wider one starts a new piece (a column).
                if c.is_whitespace() {
                    continue;
                }
                match parts.last_mut() {
                    Some(last) if start - last.end < 0.55 * size => {
                        if start - last.end > 0.15 * size {
                            last.text.push(' ');
                        }
                        last.text.push(c);
                        let r = &mut last.rect;
                        *r = [
                            r[0].min(rect[0]),
                            r[1].min(rect[1]),
                            r[2].max(rect[2]),
                            r[3].max(rect[3]),
                        ];
                        let grown = piece(last.part, last.text.clone(), last.origin, *r);
                        *last = grown;
                    }
                    _ => {
                        let n = parts.len();
                        parts.push(piece(n, c.to_string(), (ox.value, oy.value), rect));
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

impl Document {
    /// Rewrites runs of one page with new text (`all` is every piece of
    /// the page). A run that is a whole object by itself, whose new text
    /// uses only letters it already had, keeps its font. Otherwise each
    /// object the edits touch is removed and its pieces are written again
    /// with a built-in font, each at its own place: the edited runs with
    /// their new text, the other pieces as they were.
    fn rewrite(
        &mut self,
        page: usize,
        all: &[Piece],
        edits: &[(Vec<Piece>, String)],
    ) -> Result<()> {
        let mut pg = self.page(page)?;
        let parts_of = |index: usize| all.iter().filter(move |p| p.index == index);
        let mut redo: Vec<&(Vec<Piece>, String)> = Vec::new();
        for edit in edits {
            let (run, text) = edit;
            let whole_object = run.len() == 1 && parts_of(run[0].index).count() == 1;
            let same_font = whole_object
                && !text.is_empty()
                && text.chars().all(|c| c == ' ' || run[0].text.contains(c))
                && standard_font_can_write(text);
            if same_font {
                let mut obj = pg.objects().get(run[0].index).map_err(engine)?;
                if let Some(t) = obj.as_text_object_mut() {
                    t.set_text(text).map_err(engine)?;
                    continue;
                }
            }
            redo.push(edit);
        }
        let mut touched: Vec<usize> = redo
            .iter()
            .flat_map(|(run, _)| run.iter().map(|p| p.index))
            .collect();
        touched.sort_unstable();
        touched.dedup();
        // What to write: (piece whose place and look it takes, text).
        let mut writes: Vec<(&Piece, &str)> = Vec::new();
        for p in all.iter().filter(|p| touched.contains(&p.index)) {
            let edit = redo
                .iter()
                .find(|(run, _)| run.iter().any(|q| q.index == p.index && q.part == p.part));
            match edit {
                Some((run, text)) if run[0].index == p.index && run[0].part == p.part => {
                    writes.push((p, text.as_str()));
                }
                Some(_) => {}
                None => writes.push((p, p.text.as_str())),
            }
        }
        if writes
            .iter()
            .any(|(_, text)| !standard_font_can_write(text))
        {
            return Err(PdfError::Render(
                "this text has letters the built-in fonts cannot write (Arabic and others); \
                 editing them comes with Arabic text support in a later beta"
                    .into(),
            ));
        }
        // Remove from the highest index down so the others stay valid.
        for &i in touched.iter().rev() {
            pg.objects_mut().remove_object_at_index(i).map_err(engine)?;
        }
        for (p, text) in writes {
            if text.is_empty() {
                continue;
            }
            let font = p.style.token(&mut self.doc);
            // The object's matrix carries direction and scale; the place
            // is the piece's first letter.
            let m = p.matrix;
            let scale = (m.a().powi(2) + m.b().powi(2)).sqrt().max(1e-3);
            let mut obj = PdfPageObject::from(
                PdfPageTextObject::new(&self.doc, text, font, PdfPoints::new(p.size / scale))
                    .map_err(engine)?,
            );
            if let Some(t) = obj.as_text_object_mut() {
                t.set_fill_color(p.color).map_err(engine)?;
            }
            obj.apply_matrix(PdfMatrix::new(
                m.a(),
                m.b(),
                m.c(),
                m.d(),
                p.origin.0,
                p.origin.1,
            ))
            .map_err(engine)?;
            pg.objects_mut().add_object(obj).map_err(engine)?;
        }
        Ok(())
    }

    /// Replaces every `old` with `new` in the text of the given pages.
    /// Returns how many runs changed.
    pub fn replace_text(&mut self, pages: &[usize], old: &str, new: &str) -> Result<usize> {
        if old.trim().is_empty() {
            return Err(PdfError::Render("type the text to find".into()));
        }
        let mut changed = 0;
        for &page in pages {
            let all = pieces(&self.page(page)?)?;
            let edits: Vec<(Vec<Piece>, String)> = runs(all.clone())
                .into_iter()
                .filter_map(|run| {
                    let text = run_text(&run);
                    text.contains(old).then(|| (run, text.replace(old, new)))
                })
                .collect();
            changed += edits.len();
            self.rewrite(page, &all, &edits)?;
        }
        Ok(changed)
    }

    /// Writes `text` in place of the text inside `area` (each piece whose
    /// middle is in it), keeping the first piece's place and size. Empty
    /// text deletes what is there.
    pub fn retype(&mut self, area: Area, text: &str) -> Result<()> {
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Render("the area is off the page".into()))?;
        let page = self.page(area.page)?;
        let [l, b, r, t] = Frame::of(&page)?.corners(&area);
        let all = pieces(&page)?;
        let mut inside: Vec<Piece> = all
            .iter()
            .filter(|p| {
                let (cx, cy) = ((p.rect[0] + p.rect[2]) / 2.0, (p.rect[1] + p.rect[3]) / 2.0);
                (l..=r).contains(&cx) && (b..=t).contains(&cy)
            })
            .cloned()
            .collect();
        if inside.is_empty() {
            return Err(PdfError::Render(
                "there is no text inside the box; use Add text to write new text".into(),
            ));
        }
        // Reading order: top line first, then along the line.
        inside = runs(inside).into_iter().flatten().collect();
        self.rewrite(area.page, &all, &[(inside, text.trim().to_string())])
    }

    /// Writes new text inside `area`, as large as fits (one line).
    pub fn add_text(&mut self, area: Area, text: &str, color: [u8; 3]) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(PdfError::Render("type the text to add".into()));
        }
        if !standard_font_can_write(text) {
            return Err(PdfError::Render(
                "added text takes Latin letters in this beta; Arabic comes with Arabic text support"
                    .into(),
            ));
        }
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Render("the area is off the page".into()))?;
        let font = self.doc.fonts_mut().helvetica();
        let mut page = self.page(area.page)?;
        let frame = Frame::of(&page)?;
        let (vw, vh) = frame.visible();
        let probe = page
            .objects_mut()
            .create_text_object(
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                text,
                font,
                PdfPoints::new(100.0),
            )
            .map_err(engine)?;
        let pw = probe.width().map_err(engine)?.value.max(1.0);
        page.objects_mut().remove_object(probe).map_err(engine)?;
        // Font size from the box height (cap height about 0.7 of size),
        // shrunk if the line would be wider than the box.
        let size = (area.h * vh / 1.2)
            .min(100.0 * area.w * vw / pw)
            .clamp(4.0, 400.0);
        let mut obj = PdfPageObject::from(
            PdfPageTextObject::new(&self.doc, text, font, PdfPoints::new(size)).map_err(engine)?,
        );
        if let Some(t) = obj.as_text_object_mut() {
            t.set_fill_color(PdfColor::new(color[0], color[1], color[2], 255))
                .map_err(engine)?;
        }
        let (w, h) = (pw * size / 100.0, size * 0.7);
        frame.place_left(&mut obj, w, h, &area)?;
        page.objects_mut().add_object(obj).map_err(engine)?;
        Ok(())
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
