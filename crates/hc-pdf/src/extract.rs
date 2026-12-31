//! Getting things out of a PDF: its pictures, its text (plain or as
//! Markdown), and a clean copy of a damaged file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use pdfium_render::prelude::*;

use crate::reading::{Drawn, read, turns};
use crate::tables;
use crate::{Document, PdfError, Result};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// Re-reads a damaged file and writes a clean copy. PDFium rebuilds broken
/// cross-reference tables; lopdf then drops unused parts. When PDFium
/// cannot read the file at all, lopdf's own reader is tried.
pub fn repair(bytes: &[u8]) -> Result<Vec<u8>> {
    let first = match Document::from_bytes(bytes.to_vec()) {
        Ok(doc) if doc.page_count() > 0 => doc.to_bytes()?,
        Ok(_) => return Err(PdfError::Open("no pages could be recovered".into())),
        Err(pdfium) => {
            let mut doc = lopdf::Document::load_mem(bytes)
                .map_err(|_| PdfError::Open(format!("not even partly readable ({pdfium})")))?;
            let mut out = Vec::new();
            doc.save_to(&mut out).map_err(crate::told::working)?;
            // PDFium must be able to open what we hand back.
            Document::from_bytes(out.clone())?;
            out
        }
    };
    // A tidy pass; keep PDFium's output when lopdf can't read it.
    let Ok(mut doc) = lopdf::Document::load_mem(&first) else {
        return Ok(first);
    };
    if doc.is_encrypted() {
        return Ok(first);
    }
    doc.prune_objects();
    doc.renumber_objects();
    let mut out = Vec::new();
    if doc.save_to(&mut out).is_err() || Document::from_bytes(out.clone()).is_err() {
        return Ok(first);
    }
    Ok(out)
}

/// One line of page text with what it looks like.
#[derive(Debug, Clone)]
struct Line {
    text: String,
    size: f32,
    bold: bool,
    /// Distance from the top of the page to the line's baseline, in points.
    top: f32,
    /// Left and right ends of the line's ink, in points.
    left: f32,
    right: f32,
    /// The line has a wide gap inside it, like a table row.
    columns: bool,
    /// The line's pieces split at wide gaps, each with its left and right
    /// ends, in the order PDFium lists them.
    cells: Vec<(f32, f32, String)>,
}

/// A letter, space or line end of a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letter {
    /// The letter; line ends are `\n`.
    pub c: char,
    /// Left, top, right and bottom as fractions of the page as the reader
    /// sees it, from its top-left corner. Line ends and some spaces have no
    /// place of their own.
    pub area: Option<[f32; 4]>,
}

/// A scan has no more letters of its own than this.
const FEW_LETTERS: usize = 200;
/// The share of the page a scan's pictures cover.
const MOST_OF_THE_PAGE: f32 = 0.6;

/// What stands between the lines of a page, by its distance from the top.
#[derive(Debug, Clone)]
enum Extra {
    /// A table drawn with lines, its rows in reading order.
    Table(Vec<Vec<String>>),
    /// A picture, by the link it is given.
    Picture(String),
}

/// A page's text in reading order, with its tables and pictures.
#[derive(Debug, Clone, Default)]
struct Page {
    lines: Vec<Line>,
    extras: Vec<(f32, Extra)>,
}

/// A picture of a page, taken along into another kind of file.
#[derive(Debug, Clone)]
pub struct Picture {
    /// The file as it is to be saved: a JPEG or a PNG.
    pub data: Vec<u8>,
    /// How wide it is on the page, in points.
    pub width: f32,
}

/// A space PDFium made up (where it saw a gap) or found with no width
/// (next to a mark): kept only when the letters around it do not touch.
fn spurious_space(c: &PdfPageTextChar) -> bool {
    c.is_generated().unwrap_or(false)
        || c.loose_bounds()
            .is_ok_and(|b| b.right().value - b.left().value < 0.01)
}

/// The letters of a page. Two Arabic letters drawn as one shape (بر, لا)
/// come from PDFium the wrong way round, because it turns the whole line
/// about; here they are in the order they are read.
pub(crate) fn in_order<'a>(chars: &'a PdfPageTextChars<'a>) -> Vec<PdfPageTextChar<'a>> {
    let mut all: Vec<PdfPageTextChar> = chars.iter().collect();
    let places: Vec<Option<(f32, f32)>> = all
        .iter()
        .map(|c| {
            let ch = c.unicode_char()?;
            matches!(
                unicode_bidi::bidi_class(ch),
                unicode_bidi::BidiClass::AL
                    | unicode_bidi::BidiClass::R
                    | unicode_bidi::BidiClass::NSM
            )
            .then_some((c.origin_x().ok()?.value, c.origin_y().ok()?.value))
        })
        .collect();
    let mut from = 0;
    while from < all.len() {
        let mut to = from + 1;
        if let Some((x, y)) = places[from] {
            while to < all.len()
                && places[to].is_some_and(|(a, b)| (a - x).abs() < 0.01 && (b - y).abs() < 0.01)
            {
                to += 1;
            }
            // Shapes named by one code (ﻻ) come out right already.
            let as_is: String = all[from..to]
                .iter()
                .filter_map(|c| c.unicode_char())
                .collect();
            if crate::joined::one_code(&as_is).is_none() {
                all[from..to].reverse();
            }
        }
        from = to;
    }
    all
}

/// The letters of a page in the order they are read. PDFium turns a range
/// round after Arabic (12-16 comes out as 16-12), so each stretch of a line
/// that holds Arabic is read by where its letters stand.
fn as_read<'a>(chars: &'a PdfPageTextChars<'a>) -> Vec<PdfPageTextChar<'a>> {
    let mut out = Vec::new();
    let mut line: Vec<PdfPageTextChar> = Vec::new();
    let mut base = None;
    for c in in_order(chars) {
        let ends = matches!(c.unicode_char(), Some('\r' | '\n'));
        let at = c.origin_y().ok().map(|y| y.value);
        let size = c.scaled_font_size().value.max(1.0);
        let blank = c.unicode_char().is_none_or(char::is_whitespace);
        let moved =
            !blank && (base.zip(at)).is_some_and(|(b, a): (f32, f32)| (a - b).abs() > size * 0.6);
        if ends || moved {
            read_line(std::mem::take(&mut line), &mut out);
            base = None;
        }
        if ends {
            out.push(c);
            continue;
        }
        if !blank && base.is_none() {
            base = at;
        }
        line.push(c);
    }
    read_line(line, &mut out);
    out
}

/// Adds one line to `out`, its stretches of Arabic in reading order.
fn read_line<'a>(line: Vec<PdfPageTextChar<'a>>, out: &mut Vec<PdfPageTextChar<'a>>) {
    let turned = |c: &PdfPageTextChar| c.unicode_char().is_some_and(turns);
    if !line.iter().any(turned) {
        out.extend(line);
        return;
    }
    // The letters from the left; a wide gap ends a stretch, as between the
    // cells of a table.
    let mut seen: Vec<(usize, Drawn, f32)> = (line.iter().enumerate())
        .filter_map(|(order, c)| {
            let ch = c.unicode_char()?;
            if ch.is_whitespace() || ch == '\u{200B}' {
                return None;
            }
            let b = c.loose_bounds().ok()?;
            let letter = Drawn {
                c: ch,
                start: b.left().value,
                end: b.right().value,
                order,
            };
            Some((order, letter, c.scaled_font_size().value.max(1.0)))
        })
        .collect();
    seen.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    let mut stretch = vec![0; line.len()];
    let mut stretches: Vec<Vec<Drawn>> = Vec::new();
    let mut end = f32::MIN;
    let mut size = 1.0_f32;
    for (order, letter, own) in seen {
        size = size.max(own);
        if stretches.is_empty() || letter.start - end > own * 0.55 {
            stretches.push(Vec::new());
        }
        end = end.max(letter.end);
        stretch[order] = stretches.len() - 1;
        if let Some(last) = stretches.last_mut() {
            last.push(letter);
        }
    }
    // A space goes with the letter before it.
    let mut last = None;
    for (i, c) in line.iter().enumerate() {
        if c.unicode_char().is_some_and(|c| !c.is_whitespace()) {
            last = Some(stretch[i]);
        } else if let Some(last) = last {
            stretch[i] = last;
        }
    }
    let mut parts: Vec<Vec<(usize, PdfPageTextChar)>> = Vec::new();
    parts.resize_with(stretches.len().max(1), Vec::new);
    let mut turn: Vec<usize> = Vec::new();
    for (i, c) in line.into_iter().enumerate() {
        let at = stretch[i];
        if !turn.contains(&at) {
            turn.push(at);
        }
        parts[at].push((i, c));
    }
    for at in turn {
        let part = std::mem::take(&mut parts[at]);
        let reading = (part.iter().any(|(_, c)| turned(c)))
            .then(|| read(&stretches[at], size * 0.15))
            .flatten();
        let Some(reading) = reading else {
            out.extend(part.into_iter().map(|(_, c)| c));
            continue;
        };
        let (mut spaces, mut letters) = (Vec::new(), HashMap::new());
        for (i, c) in part {
            if c.unicode_char().is_some_and(|c| !c.is_whitespace()) {
                letters.insert(i, c);
            } else {
                spaces.push(c);
            }
        }
        for from in &reading.from {
            match from {
                Some(i) => out.extend(letters.remove(&stretches[at][*i].order)),
                None => out.extend(spaces.pop()),
            }
        }
        // What is left over ends the stretch.
        out.extend(spaces.pop());
    }
}

/// Whether `c` touches the letter before it, whose left and right ends
/// are `last`, on either side, so right-to-left runs count too.
fn touches(c: &PdfPageTextChar, last: Option<(f32, f32)>) -> bool {
    c.loose_bounds()
        .ok()
        .zip(last)
        .is_some_and(|(b, (pl, pr))| {
            let size = c.scaled_font_size().value.max(1.0);
            (b.left().value - pr).max(pl - b.right().value) < size * 0.1
        })
}

fn is_bold(c: &PdfPageTextChar) -> bool {
    let weight = matches!(
        c.font_weight(),
        Some(
            PdfFontWeight::Weight600
                | PdfFontWeight::Weight700Bold
                | PdfFontWeight::Weight800
                | PdfFontWeight::Weight900
        )
    );
    weight || c.font_is_bold_reenforced() || c.font_name().to_lowercase().contains("bold")
}

impl Document {
    /// Saves the pictures drawn on the given pages (from 1) into `folder`,
    /// named `stem p3-1.png`, `stem p3-2.jpg`, ... JPEG pictures are copied
    /// byte for byte; others are saved as PNG. Returns the files written.
    pub fn save_images(&self, pages: &[usize], folder: &Path, stem: &str) -> Result<Vec<PathBuf>> {
        std::fs::create_dir_all(folder).map_err(crate::told::working)?;
        let papers = crate::retype::papers(&self.to_bytes()?)?;
        let mut written = Vec::new();
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let page = self.page(n)?;
            let mut count = 0;
            for object in page.objects().iter() {
                collect_images(&object, &mut |img| {
                    if is_paper(img, &papers) {
                        return Ok(());
                    }
                    count += 1;
                    let base = folder.join(format!("{stem} p{n}-{count}"));
                    if let Some(path) = save_image(img, &base)? {
                        written.push(path);
                    }
                    Ok(())
                })?;
            }
        }
        Ok(written)
    }

    /// The text of a page (from 1), in reading order as PDFium finds it.
    pub fn page_text(&self, page: usize) -> Result<String> {
        Ok(self.letters(page)?.iter().map(|l| l.c).collect())
    }

    /// The letters of a page (from 1) in reading order, each with its place
    /// on the page as the reader sees it.
    pub fn letters(&self, page: usize) -> Result<Vec<Letter>> {
        let p = self.page(page)?;
        let frame = crate::edit::Frame::of(&p)?;
        let text = p.text().map_err(engine)?;
        let chars = text.chars();
        let mut out: Vec<Letter> = Vec::new();
        let bare = |c| Letter { c, area: None };
        let mut last_box: Option<(f32, f32)> = None;
        let mut pending_space = false;
        let mut returned = false;
        for c in as_read(&chars) {
            let Some(ch) = c.unicode_char() else { continue };
            // Zero-width spaces stand for marks drawn apart from their
            // letter (see `writing`); they are not text.
            if ch == '\u{200B}' {
                continue;
            }
            if ch == '\r' || ch == '\n' {
                pending_space = false;
                last_box = None;
                // "\r\n" is one line end.
                if !(ch == '\n' && std::mem::take(&mut returned)) {
                    out.push(bare('\n'));
                }
                returned = ch == '\r';
                continue;
            }
            returned = false;
            if ch.is_whitespace() && spurious_space(&c) {
                pending_space = true;
                continue;
            }
            if std::mem::take(&mut pending_space) && !touches(&c, last_box) {
                out.push(bare(' '));
            }
            let mut area = None;
            if let Ok(b) = c.loose_bounds() {
                let (left, right) = (b.left().value, b.right().value);
                if !ch.is_whitespace() {
                    last_box = Some((left, right));
                }
                area = Some(frame.seen([left, b.bottom().value, right, b.top().value]));
            }
            out.push(Letter { c: ch, area });
        }
        Ok(out)
    }

    /// The text whose letters lie inside `[x, y, w, h]`, fractions of the
    /// page as the reader sees it from its top-left corner.
    pub fn text_inside(&self, page: usize, [x, y, w, h]: [f32; 4]) -> Result<String> {
        let mut out = String::new();
        // The space or line end passed since the last letter taken.
        let mut gap: Option<char> = None;
        for l in self.letters(page)? {
            let inside = l.area.is_some_and(|[x0, y0, x1, y1]| {
                let (u, v) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                u >= x && u <= x + w && v >= y && v <= y + h
            });
            if l.c.is_whitespace() {
                gap = if l.c == '\n' {
                    Some('\n')
                } else {
                    gap.or(Some(' '))
                };
            } else if inside {
                if let Some(g) = gap.take().filter(|_| !out.is_empty()) {
                    out.push(g);
                }
                out.push(l.c);
            }
        }
        Ok(out)
    }

    /// Whether a page is a scan: it has no text of its own, or a picture
    /// covers most of it and there is no more text than a page number, a
    /// stamp or the line some scanners print. A page with an invisible text
    /// layer was read already, and an empty page is none.
    pub fn is_scan(&self, page: usize) -> Result<bool> {
        let letters = self.letters(page)?;
        let count = letters.iter().filter(|l| !l.c.is_whitespace()).count();
        if count == 0 {
            // A page with nothing on it has nothing to read.
            return Ok(!self.page(page)?.objects().is_empty());
        }
        if count > FEW_LETTERS {
            return Ok(false);
        }
        let p = self.page(page)?;
        let frame = crate::edit::Frame::of(&p)?;
        let mut covered = 0f32;
        for object in p.objects().iter() {
            if let Some(t) = object.as_text_object()
                && t.render_mode() == PdfPageTextRenderMode::Invisible
            {
                return Ok(false);
            }
            if object.as_image_object().is_some()
                && let Ok(b) = object.bounds()
            {
                let [x0, y0, x1, y1] = frame
                    .seen([
                        b.left().value,
                        b.bottom().value,
                        b.right().value,
                        b.top().value,
                    ])
                    .map(|v| v.clamp(0.0, 1.0));
                // Some scanners cut the page into strips.
                covered += (x1 - x0) * (y1 - y0);
            }
        }
        Ok(covered >= MOST_OF_THE_PAGE)
    }

    /// The text of the given pages, pages separated by a form feed.
    pub fn text(&self, pages: &[usize]) -> Result<String> {
        let mut out = Vec::new();
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            out.push(self.page_text(n)?);
        }
        Ok(out.join("\n\u{000C}\n"))
    }

    /// The lines of a page and the tables drawn on it; what stands in a
    /// table is not among the lines.
    fn read(&self, page: usize) -> Result<Page> {
        let p = self.page(page)?;
        let height = p.height().value;
        let text = p.text().map_err(engine)?;
        let chars = text.chars();
        let letters: Vec<tables::Letter> = as_read(&chars)
            .into_iter()
            .filter_map(|c| {
                let ch = c.unicode_char().filter(|&ch| ch != '\u{200B}')?;
                let b = c.loose_bounds().ok()?;
                Some(tables::Letter {
                    ch,
                    left: b.left().value,
                    right: b.right().value,
                    base: c.origin_y().ok()?.value,
                    size: c.scaled_font_size().value.max(1.0),
                    made_up: spurious_space(&c),
                })
            })
            .collect();
        let mut ruled = tables::find(&p);
        let mut extras = Vec::new();
        ruled.retain(|t| {
            let Some(mut rows) = t.rows(&letters) else {
                return false;
            };
            // An Arabic table begins at the right.
            if right_to_left(rows.iter().flatten().flat_map(|c| c.chars())) {
                rows.iter_mut().for_each(|r| r.reverse());
            }
            extras.push((height - t.top(), Extra::Table(rows)));
            true
        });
        let in_table = |c: &PdfPageTextChar| {
            !ruled.is_empty()
                && c.loose_bounds()
                    .ok()
                    .zip(c.origin_y().ok())
                    .is_some_and(|(b, y)| {
                        let l = tables::Letter {
                            ch: ' ',
                            left: b.left().value,
                            right: b.right().value,
                            base: y.value,
                            size: c.scaled_font_size().value.max(1.0),
                            made_up: false,
                        };
                        ruled.iter().any(|t| t.holds(&l))
                    })
        };
        let mut lines = Vec::new();
        let mut current = String::new();
        let (mut sizes, mut bold, mut count, mut top) = (0.0f32, 0usize, 0usize, None::<f32>);
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        let mut columns = false;
        let mut last_right: Option<f32> = None;
        let mut last_box: Option<(f32, f32)> = None;
        let mut pending_space = false;
        let mut cells: Vec<(f32, f32, String)> = Vec::new();
        let mut cell = (f32::MAX, f32::MIN, String::new());
        let mut flush = |current: &mut String,
                         sizes: &mut f32,
                         bold: &mut usize,
                         count: &mut usize,
                         top: &mut Option<f32>,
                         left: &mut f32,
                         right: &mut f32,
                         columns: &mut bool,
                         cells: &mut Vec<(f32, f32, String)>,
                         cell: &mut (f32, f32, String)| {
            if !cell.2.trim().is_empty() {
                cells.push((cell.0, cell.1, cell.2.trim().to_string()));
            }
            *cell = (f32::MAX, f32::MIN, String::new());
            let t = current.trim();
            if !t.is_empty() && *count > 0 {
                lines.push(Line {
                    text: t.to_string(),
                    size: *sizes / *count as f32,
                    bold: *bold * 2 > *count,
                    top: top.unwrap_or(0.0),
                    left: if *left == f32::MAX { 0.0 } else { *left },
                    right: if *right == f32::MIN { 0.0 } else { *right },
                    columns: *columns,
                    cells: std::mem::take(cells),
                });
            }
            cells.clear();
            current.clear();
            *sizes = 0.0;
            *bold = 0;
            *count = 0;
            *top = None;
            *left = f32::MAX;
            *right = f32::MIN;
            *columns = false;
        };
        for c in as_read(&chars) {
            let Some(ch) = c.unicode_char() else { continue };
            if ch == '\n' || ch == '\r' {
                flush(
                    &mut current,
                    &mut sizes,
                    &mut bold,
                    &mut count,
                    &mut top,
                    &mut left,
                    &mut right,
                    &mut columns,
                    &mut cells,
                    &mut cell,
                );
                last_right = None;
                last_box = None;
                pending_space = false;
                continue;
            }
            // Zero-width spaces stand for marks drawn apart from their
            // letter (see `writing`); they are not text.
            if ch == '\u{200B}' {
                continue;
            }
            if in_table(&c) {
                continue;
            }
            if ch.is_whitespace() && spurious_space(&c) {
                pending_space = true;
                continue;
            }
            if std::mem::take(&mut pending_space) && !touches(&c, last_box) {
                cell.2.push(' ');
                current.push(' ');
            }
            if !ch.is_whitespace()
                && let Ok(b) = c.loose_bounds()
            {
                let size = c.scaled_font_size().value.max(1.0);
                let (l, r) = (b.left().value, b.right().value);
                // A wide gap either way splits the cell, so right-to-left
                // runs split too.
                // Small gaps are kept as cells only where a column of them
                // runs down the page (see `align`).
                let gap = last_box.is_some_and(|(pl, pr)| (l - pr).max(pl - r) > size * 0.6);
                if gap && !cell.2.trim().is_empty() {
                    cells.push((cell.0, cell.1, cell.2.trim().to_string()));
                    cell = (f32::MAX, f32::MIN, String::new());
                }
                cell.0 = cell.0.min(l);
                cell.1 = cell.1.max(r);
                last_box = Some((l, r));
            }
            cell.2.push(ch);
            current.push(ch);
            if !ch.is_whitespace() {
                sizes += c.scaled_font_size().value;
                count += 1;
                if is_bold(&c) {
                    bold += 1;
                }
                if top.is_none()
                    && let Ok(y) = c.origin_y()
                {
                    top = Some(height - y.value);
                }
                if let Ok(b) = c.loose_bounds() {
                    let size = c.scaled_font_size().value.max(1.0);
                    if last_right.is_some_and(|r| b.left().value - r > size * 1.5) {
                        columns = true;
                    }
                    last_right = Some(b.right().value);
                    left = left.min(b.left().value);
                    right = right.max(b.right().value);
                }
            }
        }
        flush(
            &mut current,
            &mut sizes,
            &mut bold,
            &mut count,
            &mut top,
            &mut left,
            &mut right,
            &mut columns,
            &mut cells,
            &mut cell,
        );
        align(&mut lines);
        Ok(Page { lines, extras })
    }

    /// The text of the given pages as Markdown: headings guessed from font
    /// size, lines joined into paragraphs, bullets kept as list items and
    /// tables as tables.
    pub fn to_markdown(&self, pages: &[usize]) -> Result<String> {
        let mut all = Vec::new();
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            all.push(self.read(n)?);
        }
        Ok(markdown(&all))
    }

    /// Like [`Document::to_markdown`], with the pages' pictures: each is
    /// linked in the text by its number, from 0, as `picture-0`.
    pub fn to_markdown_with_pictures(&self, pages: &[usize]) -> Result<(String, Vec<Picture>)> {
        let mut all = Vec::new();
        let papers = crate::retype::papers(&self.to_bytes()?)?;
        let mut pictures = Vec::new();
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let mut read = self.read(n)?;
            let page = self.page(n)?;
            let height = page.height().value;
            for object in page.objects().iter() {
                collect_images(&object, &mut |img| {
                    let Ok(b) = img.bounds() else { return Ok(()) };
                    let (w, h) = (
                        b.right().value - b.left().value,
                        b.top().value - b.bottom().value,
                    );
                    // Dots and lines are not pictures.
                    if w < 12.0 || h < 12.0 || is_paper(img, &papers) {
                        return Ok(());
                    }
                    if let Some((data, _)) = image_file(img)? {
                        let link = format!("picture-{}", pictures.len());
                        read.extras
                            .push((height - b.top().value, Extra::Picture(link)));
                        pictures.push(Picture { data, width: w });
                    }
                    Ok(())
                })?;
            }
            all.push(read);
        }
        Ok((markdown(&all), pictures))
    }

    /// A page's text as rows of cells for a spreadsheet: each line is a
    /// row, pieces split at wide gaps are cells, and cells are put in
    /// columns by where they start across the page. Columns run in the
    /// page's reading direction, so on a mostly right-to-left page the
    /// first column is the right-most one.
    pub fn table(&self, page: usize) -> Result<Vec<Vec<String>>> {
        let page = self.read(page)?;
        let mut rows: Vec<(f32, Vec<Vec<String>>)> = grid(&page.lines)
            .into_iter()
            .zip(&page.lines)
            .filter(|(row, _)| !row.is_empty())
            .map(|(row, line)| (line.top, vec![row]))
            .collect();
        for (top, extra) in page.extras {
            let Extra::Table(table) = extra else { continue };
            let at = rows
                .iter()
                .position(|(t, _)| *t > top)
                .unwrap_or(rows.len());
            rows.insert(at, (top, table));
        }
        Ok(rows.into_iter().flat_map(|(_, r)| r).collect())
    }
}

/// Whether most letters are written from the right.
fn right_to_left(text: impl Iterator<Item = char>) -> bool {
    let (mut r, mut l) = (0usize, 0usize);
    for ch in text {
        match unicode_bidi::bidi_class(ch) {
            unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => r += 1,
            unicode_bidi::BidiClass::L => l += 1,
            _ => {}
        }
    }
    r > l
}

/// Joins again what was split at a small gap, unless the same gap runs
/// through at least three lines in a row: then it parts two columns.
fn align(lines: &mut [Line]) {
    let mut from = 0;
    while from < lines.len() {
        let mut to = from;
        while to < lines.len() && lines[to].cells.len() > 1 {
            to += 1;
        }
        let run = &mut lines[from..to];
        let mut taken: Vec<(f32, f32)> = run
            .iter()
            .flat_map(|l| l.cells.iter().map(|c| (c.0, c.1)))
            .collect();
        taken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut spans: Vec<(f32, f32)> = Vec::new();
        for (l, r) in taken {
            match spans.last_mut() {
                Some(last) if l <= last.1 => last.1 = last.1.max(r),
                _ => spans.push((l, r)),
            }
        }
        let shared = run.len() >= 3;
        for line in run {
            let wide = line.size * 1.5;
            let mut cells: Vec<(f32, f32, String)> = Vec::new();
            for cell in std::mem::take(&mut line.cells) {
                let column =
                    |c: &(f32, f32, String)| spans.iter().position(|s| s.0 <= c.0 && c.1 <= s.1);
                match cells.last_mut() {
                    Some(last)
                        if (cell.0 - last.1).max(last.0 - cell.1) <= wide
                            && !(shared && column(last) != column(&cell)) =>
                    {
                        last.0 = last.0.min(cell.0);
                        last.1 = last.1.max(cell.1);
                        last.2.push(' ');
                        last.2.push_str(&cell.2);
                    }
                    _ => cells.push(cell),
                }
            }
            line.columns |= cells.len() > 1;
            line.cells = cells;
        }
        from = to + 1;
    }
}

/// Puts lines' cells in shared columns (see [`Document::table`]): a row for
/// each line, empty for a line that went into the row of its neighbour.
fn grid(lines: &[Line]) -> Vec<Vec<String>> {
    let rtl = right_to_left(lines.iter().flat_map(|l| l.text.chars()));
    // Columns are the page's spans that cells of table-like lines cover:
    // cells that overlap side to side share a column.
    let mut spans: Vec<(f32, f32)> = lines
        .iter()
        .filter(|l| l.cells.len() > 1)
        .flat_map(|l| l.cells.iter().map(|c| (c.0, c.1)))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut columns: Vec<(f32, f32)> = Vec::new();
    for (l, r) in spans {
        match columns.last_mut() {
            Some(last) if l <= last.1 => last.1 = last.1.max(r),
            _ => columns.push((l, r)),
        }
    }
    if rtl {
        columns.reverse();
    }
    let start = |c: &(f32, f32, String)| if rtl { -c.1 } else { c.0 };
    let clean = |t: &str| t.replace('\u{200B}', "").trim().to_string();
    let mut rows = Vec::new();
    for line in lines {
        if line.cells.len() <= 1 {
            rows.push(vec![clean(&line.text)]);
            continue;
        }
        let mut cells = line.cells.clone();
        cells.sort_by(|a, b| start(a).total_cmp(&start(b)));
        let mut row: Vec<String> = Vec::new();
        for c in &cells {
            // The column this cell overlaps most, never one before the
            // cell to its reading-order side.
            let overlap = |&(l, r): &(f32, f32)| (r.min(c.1) - l.max(c.0)).max(0.0);
            let col = columns
                .iter()
                .enumerate()
                .max_by(|a, b| overlap(a.1).total_cmp(&overlap(b.1)))
                .map(|(i, _)| i)
                .unwrap_or(0)
                .max(row.len().saturating_sub(1));
            let col = if col < row.len() && !row[col].is_empty() {
                row.len()
            } else {
                col
            };
            if row.len() <= col {
                row.resize(col + 1, String::new());
            }
            row[col] = clean(&c.2);
        }
        rows.push(row);
    }
    // A name on two lines with its result between them: the result's line
    // has no name, and the name's lines are nearer than lines of text are.
    let name = |i: usize, rows: &[Vec<String>]| {
        lines[i].cells.len() <= 1
            && rows[i].len() == 1
            && columns
                .first()
                .is_some_and(|c| lines[i].left < c.1 && lines[i].right > c.0)
    };
    for i in 0..rows.len() {
        if rows[i].len() < 2 || !rows[i][0].is_empty() {
            continue;
        }
        let near: Vec<usize> = (i.saturating_sub(2)..(i + 3).min(rows.len()))
            .filter(|&j| {
                j != i
                    && name(j, &rows)
                    && (lines[j].top - lines[i].top).abs() < lines[i].size * 0.95
            })
            .collect();
        let words: Vec<String> = near
            .iter()
            .map(|&j| std::mem::take(&mut rows[j]).concat())
            .collect();
        rows[i][0] = words.join(" ");
    }
    rows
}

/// Rows as a Markdown table, the first as its head.
fn markdown_table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..columns {
            let cell = row.get(c).map_or("", String::as_str);
            out.push_str(&format!(" {} |", cell.replace('|', "\\|")));
        }
        out.push('\n');
        if i == 0 {
            out.push('|');
            out.push_str(&"---|".repeat(columns));
            out.push('\n');
        }
    }
    out
}

/// Whether a picture is paper painted over a scan.
fn is_paper(img: &PdfPageImageObject, papers: &HashSet<Vec<u8>>) -> bool {
    !papers.is_empty() && (img.get_raw_image_data()).is_ok_and(|d| papers.contains(&d))
}

pub(crate) fn collect_images(
    object: &PdfPageObject,
    found: &mut dyn FnMut(&PdfPageImageObject) -> Result<()>,
) -> Result<()> {
    if let Some(img) = object.as_image_object() {
        found(img)?;
    } else if let Some(form) = object.as_x_object_form_object() {
        for inner in form.iter() {
            collect_images(&inner, found)?;
        }
    }
    Ok(())
}

/// A picture as a file, and the ending of its name. JPEG pictures stay as
/// they are; None for one that cannot be decoded (JBIG2 and the like).
pub(crate) fn image_file(img: &PdfPageImageObject) -> Result<Option<(Vec<u8>, &'static str)>> {
    let filters: Vec<String> = img.filters().iter().map(|f| f.name().to_string()).collect();
    let cmyk = matches!(img.color_space(), Ok(PdfColorSpace::DeviceCMYK));
    if filters.len() == 1 && filters[0] == "DCTDecode" && !cmyk {
        let data = img.get_raw_image_data().map_err(engine)?;
        if image::guess_format(&data).is_ok_and(|f| f == image::ImageFormat::Jpeg) {
            return Ok(Some((data, "jpg")));
        }
    }
    let Ok(picture) = img.get_raw_image() else {
        return Ok(None);
    };
    let mut out = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(crate::told::working)?;
    Ok(Some((out.into_inner(), "png")))
}

fn save_image(img: &PdfPageImageObject, base: &Path) -> Result<Option<PathBuf>> {
    let Some((data, ext)) = image_file(img)? else {
        return Ok(None);
    };
    let path = hc_core::files::unused(&base.with_extension(ext));
    hc_core::files::write(&path, data).map_err(crate::told::working)?;
    Ok(Some(path))
}

fn bullet(text: &str) -> Option<&str> {
    for mark in ['•', '◦', '▪', '‣', '·', '–', '-', '*'] {
        if let Some(rest) = text.strip_prefix(mark)
            && rest.starts_with(char::is_whitespace)
        {
            return Some(rest.trim_start());
        }
    }
    None
}

/// Lines that end a sentence don't make headings.
fn ends_sentence(text: &str) -> bool {
    text.ends_with(['.', ',', ';', ':', '،', '؛'])
}

fn markdown(pages: &[Page]) -> String {
    // The body size is the size most characters have.
    let mut sizes: Vec<(i32, usize)> = Vec::new();
    for line in pages.iter().flat_map(|p| &p.lines) {
        let key = (line.size * 2.0).round() as i32;
        let weight = line.text.chars().count();
        match sizes.iter_mut().find(|(k, _)| *k == key) {
            Some((_, w)) => *w += weight,
            None => sizes.push((key, weight)),
        }
    }
    let body = sizes
        .iter()
        .max_by_key(|(_, w)| *w)
        .map(|(k, _)| *k as f32 / 2.0)
        .unwrap_or(10.0)
        .max(1.0);
    let mut out = String::new();
    let mut paragraph = String::new();
    let end_paragraph = |out: &mut String, paragraph: &mut String| {
        if !paragraph.is_empty() {
            out.push_str(paragraph.trim());
            out.push_str("\n\n");
            paragraph.clear();
        }
    };
    for (i, page) in pages.iter().enumerate() {
        let lines = &page.lines;
        let mut extras = page.extras.clone();
        extras.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut extras = extras.into_iter().peekable();
        let show = |out: &mut String, extra: Extra| {
            match extra {
                Extra::Table(rows) => out.push_str(&markdown_table(&rows)),
                Extra::Picture(link) => out.push_str(&format!("![]({link})\n")),
            }
            out.push('\n');
        };
        if i > 0 {
            end_paragraph(&mut out, &mut paragraph);
        }
        // A line that stops well before the text's far edge ended on purpose
        // (a table row, an address); only lines that run to the edge wrap.
        let edge_left = lines.iter().map(|l| l.left).fold(f32::MAX, f32::min);
        let edge_right = lines.iter().map(|l| l.right).fold(f32::MIN, f32::max);
        let full = |l: &Line| {
            let width = edge_right - edge_left;
            width <= 0.0 || (l.right - l.left) >= width * 0.8
        };
        let mut previous: Option<&Line> = None;
        let mut next = 0;
        while let Some(line) = lines.get(next) {
            while let Some((_, extra)) = extras.next_if(|(top, _)| *top < line.top) {
                end_paragraph(&mut out, &mut paragraph);
                show(&mut out, extra);
                previous = None;
            }
            // Three lines or more in columns are a table without lines.
            let rows = lines[next..]
                .iter()
                .take_while(|l| l.cells.len() > 1)
                .count();
            if rows >= 3 {
                end_paragraph(&mut out, &mut paragraph);
                show(&mut out, Extra::Table(grid(&lines[next..next + rows])));
                previous = None;
                next += rows;
                continue;
            }
            next += 1;
            let ratio = line.size / body;
            let short = line.text.chars().count() < 90 && !ends_sentence(&line.text);
            let heading = if ratio >= 1.6 {
                Some("#")
            } else if ratio >= 1.3 {
                Some("##")
            } else if (ratio >= 1.12 || (line.bold && ratio >= 0.95)) && short {
                Some("###")
            } else {
                None
            };
            if let Some(level) = heading {
                end_paragraph(&mut out, &mut paragraph);
                out.push_str(&format!("{level} {}\n\n", line.text));
                previous = None;
                continue;
            }
            if let Some(item) = bullet(&line.text) {
                if paragraph.starts_with("- ") {
                    // One list item after another: no blank line between.
                    out.push_str(paragraph.trim());
                    out.push('\n');
                    paragraph.clear();
                } else {
                    end_paragraph(&mut out, &mut paragraph);
                }
                paragraph.push_str("- ");
                paragraph.push_str(item);
                previous = Some(line);
                continue;
            }
            let gap = previous.map(|p| line.top - p.top);
            let new_paragraph = match gap {
                None => true,
                Some(g) => g > line.size.max(1.0) * 1.9 || g < 0.0,
            };
            if new_paragraph {
                end_paragraph(&mut out, &mut paragraph);
            } else if line.columns
                // A wrapped sentence goes on in lower case; a new row or
                // entry starts with a capital (scripts without case join).
                || line.text.starts_with(char::is_uppercase)
                || previous.is_some_and(|p| p.columns || !full(p))
            {
                // Keep the line break (Markdown's two-space hard break).
                paragraph.push_str("  \n");
            } else if paragraph.ends_with('-') && !paragraph.ends_with(" -") {
                // A word broken across lines.
                paragraph.pop();
            } else {
                paragraph.push(' ');
            }
            paragraph.push_str(&line.text);
            previous = Some(line);
        }
        for (_, extra) in extras {
            end_paragraph(&mut out, &mut paragraph);
            show(&mut out, extra);
        }
    }
    end_paragraph(&mut out, &mut paragraph);
    out.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, size: f32, top: f32) -> Line {
        Line {
            text: text.into(),
            size,
            bold: false,
            top,
            left: 50.0,
            right: 500.0,
            columns: false,
            cells: Vec::new(),
        }
    }

    #[test]
    fn short_lines_keep_their_breaks() {
        let short = |t: &str, top: f32| Line {
            right: 250.0,
            ..line(t, 10.0, top)
        };
        let page = vec![
            short("Row 1: 12.0", 100.0),
            short("Row 2: 12.1", 112.0),
            line("x", 10.0, 124.0),
        ];
        assert_eq!(
            markdown(&[Page {
                lines: page,
                extras: Vec::new()
            }]),
            "Row 1: 12.0  \nRow 2: 12.1  \nx\n"
        );
        let row = |t: &str, top: f32| Line {
            columns: true,
            ..line(t, 10.0, top)
        };
        let table = vec![
            row("Hb   12.0   g/dL", 100.0),
            row("Na   140   mmol/L", 112.0),
        ];
        assert_eq!(
            markdown(&[Page {
                lines: table,
                extras: Vec::new()
            }]),
            "Hb   12.0   g/dL  \nNa   140   mmol/L\n"
        );
    }

    #[test]
    fn markdown_guesses_headings_paragraphs_and_lists() {
        let page = vec![
            line("Annual report", 24.0, 60.0),
            line("This is the first line of a", 10.0, 100.0),
            line("paragraph that goes on.", 10.0, 112.0),
            line("Results", 14.0, 140.0),
            line("• one", 10.0, 160.0),
            line("• two", 10.0, 172.0),
            line("A new para-", 10.0, 200.0),
            line("graph here.", 10.0, 212.0),
        ];
        let md = markdown(&[Page {
            lines: page,
            extras: Vec::new(),
        }]);
        assert_eq!(
            md,
            "# Annual report\n\nThis is the first line of a paragraph that goes on.\n\n\
             ## Results\n\n- one\n- two\n\nA new paragraph here.\n"
        );
    }

    #[test]
    fn bullets_need_a_space() {
        assert_eq!(bullet("• item"), Some("item"));
        assert_eq!(bullet("-5 degrees"), None);
        assert_eq!(bullet("plain"), None);
    }
}
