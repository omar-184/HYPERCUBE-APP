//! Getting things out of a PDF: its pictures, its text (plain or as
//! Markdown), and a clean copy of a damaged file.

use std::path::{Path, PathBuf};

use pdfium_render::prelude::*;

use crate::{Document, PdfError, Result};

fn engine(e: PdfiumError) -> PdfError {
    PdfError::Render(e.to_string())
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
            doc.save_to(&mut out)
                .map_err(|e| PdfError::Render(e.to_string()))?;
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

/// A space PDFium made up (where it saw a gap) or found with no width
/// (next to a mark): kept only when the letters around it do not touch.
fn spurious_space(c: &PdfPageTextChar) -> bool {
    c.is_generated().unwrap_or(false)
        || c.loose_bounds()
            .is_ok_and(|b| b.right().value - b.left().value < 0.01)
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
        std::fs::create_dir_all(folder).map_err(|e| PdfError::Render(e.to_string()))?;
        let mut written = Vec::new();
        for &n in pages {
            let page = self.page(n)?;
            let mut count = 0;
            for object in page.objects().iter() {
                collect_images(&object, &mut |img| {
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
        let p = self.page(page)?;
        let text = p.text().map_err(engine)?;
        let mut out = String::new();
        let mut last_box: Option<(f32, f32)> = None;
        let mut pending_space = false;
        for c in text.chars().iter() {
            let Some(ch) = c.unicode_char() else { continue };
            // Zero-width spaces stand for marks drawn apart from their
            // letter (see `writing`); they are not text.
            if ch == '\u{200B}' {
                continue;
            }
            if ch == '\r' || ch == '\n' {
                pending_space = false;
                last_box = None;
                out.push(ch);
                continue;
            }
            if ch.is_whitespace() && spurious_space(&c) {
                pending_space = true;
                continue;
            }
            if std::mem::take(&mut pending_space) && !touches(&c, last_box) {
                out.push(' ');
            }
            if !ch.is_whitespace()
                && let Ok(b) = c.loose_bounds()
            {
                last_box = Some((b.left().value, b.right().value));
            }
            out.push(ch);
        }
        Ok(out.replace("\r\n", "\n").replace('\r', "\n"))
    }

    /// The text of the given pages, pages separated by a form feed.
    pub fn text(&self, pages: &[usize]) -> Result<String> {
        let mut out = Vec::new();
        for &n in pages {
            out.push(self.page_text(n)?);
        }
        Ok(out.join("\n\u{000C}\n"))
    }

    fn lines(&self, page: usize) -> Result<Vec<Line>> {
        let p = self.page(page)?;
        let height = p.height().value;
        let text = p.text().map_err(engine)?;
        let mut lines = Vec::new();
        let mut current = String::new();
        let (mut sizes, mut bold, mut chars, mut top) = (0.0f32, 0usize, 0usize, None::<f32>);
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
                         chars: &mut usize,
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
            if !t.is_empty() && *chars > 0 {
                lines.push(Line {
                    text: t.to_string(),
                    size: *sizes / *chars as f32,
                    bold: *bold * 2 > *chars,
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
            *chars = 0;
            *top = None;
            *left = f32::MAX;
            *right = f32::MIN;
            *columns = false;
        };
        for c in text.chars().iter() {
            let Some(ch) = c.unicode_char() else { continue };
            if ch == '\n' || ch == '\r' {
                flush(
                    &mut current,
                    &mut sizes,
                    &mut bold,
                    &mut chars,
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
                let gap = last_box.is_some_and(|(pl, pr)| (l - pr).max(pl - r) > size * 1.5);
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
                chars += 1;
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
            &mut chars,
            &mut top,
            &mut left,
            &mut right,
            &mut columns,
            &mut cells,
            &mut cell,
        );
        Ok(lines)
    }

    /// The text of the given pages as Markdown: headings guessed from font
    /// size, lines joined into paragraphs, bullets kept as list items.
    pub fn to_markdown(&self, pages: &[usize]) -> Result<String> {
        let mut all = Vec::new();
        for &n in pages {
            all.push(self.lines(n)?);
        }
        Ok(markdown(&all))
    }

    /// A page's text as rows of cells for a spreadsheet: each line is a
    /// row, pieces split at wide gaps are cells, and cells are put in
    /// columns by where they start across the page. Columns run in the
    /// page's reading direction, so on a mostly right-to-left page the
    /// first column is the right-most one.
    pub fn table(&self, page: usize) -> Result<Vec<Vec<String>>> {
        Ok(grid(&self.lines(page)?))
    }
}

/// Puts lines' cells in shared columns (see [`Document::table`]).
fn grid(lines: &[Line]) -> Vec<Vec<String>> {
    let rtl = {
        let (mut r, mut l) = (0usize, 0usize);
        for line in lines {
            for ch in line.text.chars() {
                match unicode_bidi::bidi_class(ch) {
                    unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => r += 1,
                    unicode_bidi::BidiClass::L => l += 1,
                    _ => {}
                }
            }
        }
        r > l
    };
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
    rows
}

fn collect_images(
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

fn save_image(img: &PdfPageImageObject, base: &Path) -> Result<Option<PathBuf>> {
    let filters: Vec<String> = img.filters().iter().map(|f| f.name().to_string()).collect();
    let cmyk = matches!(img.color_space(), Ok(PdfColorSpace::DeviceCMYK));
    if filters.len() == 1 && filters[0] == "DCTDecode" && !cmyk {
        let data = img.get_raw_image_data().map_err(engine)?;
        if image::guess_format(&data).is_ok_and(|f| f == image::ImageFormat::Jpeg) {
            let path = base.with_extension("jpg");
            hc_core::files::write(&path, data).map_err(|e| PdfError::Render(e.to_string()))?;
            return Ok(Some(path));
        }
    }
    let Ok(picture) = img.get_raw_image() else {
        // Pictures PDFium cannot decode (JBIG2 and the like) are skipped.
        return Ok(None);
    };
    let path = base.with_extension("png");
    picture
        .save_with_format(&path, image::ImageFormat::Png)
        .map_err(|e| PdfError::Render(e.to_string()))?;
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

fn markdown(pages: &[Vec<Line>]) -> String {
    // The body size is the size most characters have.
    let mut sizes: Vec<(i32, usize)> = Vec::new();
    for line in pages.iter().flatten() {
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
    for (i, lines) in pages.iter().enumerate() {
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
        for line in lines {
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
        assert_eq!(markdown(&[page]), "Row 1: 12.0  \nRow 2: 12.1  \nx\n");
        let row = |t: &str, top: f32| Line {
            columns: true,
            ..line(t, 10.0, top)
        };
        let table = vec![
            row("Hb   12.0   g/dL", 100.0),
            row("Na   140   mmol/L", 112.0),
        ];
        assert_eq!(
            markdown(&[table]),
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
        let md = markdown(&[page]);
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
