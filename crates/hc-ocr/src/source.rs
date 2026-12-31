//! Where pages come from: picture files and PDF pages.

use std::path::Path;

use hc_imaging::ImagingError;
use hc_pdf::Document;
use hc_pdf::hidden::HiddenLine;

use crate::engine::{OcrError, Recognizer};
use crate::layout::Page;
use crate::numbers::numbers;

/// PDF pages are drawn at this many dots per inch for OCR.
pub const DPI: f32 = 300.0;

/// Longest side, in pixels, a PDF page is drawn at (keeps posters small).
const MAX_SIDE: f32 = 7000.0;

/// An RGB picture.
#[derive(Debug, Clone)]
pub struct Picture {
    /// `width * height * 3` bytes.
    pub rgb: Vec<u8>,
    /// Pixels.
    pub width: u32,
    /// Pixels.
    pub height: u32,
}

impl Picture {
    /// Open a JPG, PNG, TIFF, WebP or BMP file, turned the way its camera
    /// says (EXIF orientation).
    pub fn open(path: &Path) -> Result<Self, OcrError> {
        let rgb = hc_imaging::open(path).map_err(|e| match e {
            ImagingError::Open(e) | ImagingError::Save(e) => OcrError::Picture(e),
        })?;
        Ok(Self {
            width: rgb.width(),
            height: rgb.height(),
            rgb: rgb.into_raw(),
        })
    }

    /// One page of a PDF (counted from 1), drawn at [`DPI`].
    pub fn from_pdf(doc: &Document, page: usize) -> Result<Self, OcrError> {
        let size = doc
            .page_size(page)
            .map_err(|e| OcrError::Picture(e.to_string()))?;
        let scale = (DPI / 72.0).min(MAX_SIDE / size.width.max(size.height));
        let bmp = doc
            .render(page, (size.width * scale).round() as u32)
            .map_err(|e| OcrError::Picture(e.to_string()))?;
        let rgb = bmp
            .rgba
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        Ok(Self {
            rgb,
            width: bmp.width,
            height: bmp.height,
        })
    }

    /// Read it.
    pub fn read(&self, rec: &dyn Recognizer) -> Result<Page, OcrError> {
        crate::read_picture(rec, &self.rgb, self.width, self.height)
    }
}

/// Whether a PDF page is a picture of a page ([`Document::is_scan`]).
pub fn is_picture_page(doc: &Document, page: usize) -> bool {
    doc.is_scan(page).unwrap_or(false)
}

/// The invisible text layer for `page` as OCR read it, without what the
/// PDF page itself says there already (its page number, a stamp), which
/// would be found twice.
pub fn missing_lines(doc: &Document, number: usize, page: &Page) -> Vec<HiddenLine> {
    let own = own_letters(doc, number);
    let mut lines = hidden_lines(page);
    lines.retain(|l| !says(&own, &l.text, l.quad));
    lines
}

/// Where the letters of the PDF page itself are: their middles, in parts of
/// the page.
pub(crate) fn own_letters(doc: &Document, number: usize) -> Vec<(f32, f32)> {
    (doc.letters(number).unwrap_or_default().iter())
        .filter(|l| !l.c.is_whitespace())
        .filter_map(|l| l.area)
        .map(|a| ((a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0))
        .collect()
}

/// Whether the page's own letters stand where `text` was read.
pub(crate) fn says(own: &[(f32, f32)], text: &str, quad: [[f32; 2]; 4]) -> bool {
    let (xs, ys) = (quad.map(|p| p[0]), quad.map(|p| p[1]));
    let low = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
    let high = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
    let letters = text.chars().filter(|c| !c.is_whitespace()).count();
    let there = (own.iter())
        .filter(|&&(x, y)| x > low(xs) && x < high(xs) && y > low(ys) && y < high(ys))
        .count();
    there * 2 >= letters.max(1)
}

/// Pages tilted by less than this many degrees get upright hidden words.
const SLIGHT_TILT: f32 = 10.0;

/// The page's lines as an invisible text layer, in fractions of the page
/// and in reading order.
///
/// On a slightly tilted page each word is laid upright in its own place:
/// PDF readers take a tilted line apart letter by letter ("T e s t").
pub fn hidden_lines(page: &Page) -> Vec<HiddenLine> {
    let (w, h) = (page.width.max(1.0), page.height.max(1.0));
    let tilted = page.turn != 0.0 && page.turn.abs() < SLIGHT_TILT;
    let mut out = Vec::new();
    for i in page.reading_order() {
        let l = &page.lines[i];
        let whole = l.words.len() == l.text.split_whitespace().count();
        if !tilted || !whole || l.words.is_empty() {
            out.push(HiddenLine {
                text: l.text.clone(),
                quad: l.quad.map(|[x, y]| [x / w, y / h]),
            });
            continue;
        }
        // The line's own height, and its middle under each word.
        let [a, b, c, d] = l.quad;
        let tall = (d[0] - a[0]).hypot(d[1] - a[1]);
        let from = [(a[0] + d[0]) / 2.0, (a[1] + d[1]) / 2.0];
        let to = [(b[0] + c[0]) / 2.0, (b[1] + c[1]) / 2.0];
        let slope = (to[1] - from[1]) / (to[0] - from[0]).abs().max(1.0);
        for word in &l.words {
            let [x0, _, x1, _] = word.bbox;
            let y = from[1] + slope * ((x0 + x1) / 2.0 - from[0]);
            let (top, bottom) = ((y - tall / 2.0) / h, (y + tall / 2.0) / h);
            // Boxes of neighbours touch; readers need to see a gap.
            let gap = (0.12 * tall).min((x1 - x0) / 4.0);
            let (left, right) = ((x0 + gap) / w, (x1 - gap) / w);
            out.push(HiddenLine {
                text: word.text.clone(),
                quad: [[left, top], [right, top], [right, bottom], [left, bottom]],
            });
        }
    }
    out
}

/// What happened to one page of a PDF.
#[derive(Debug, Clone, PartialEq)]
pub enum PageResult {
    /// The page already had text; it was left alone.
    HadText,
    /// The page was read.
    Read(Page),
}

/// Make the picture pages of `doc` searchable: each page without text is
/// read and gets an invisible text layer. `pages` counts from 1; `step` is
/// told each page as it starts (page, done so far, total) and returns
/// false to stop; pages already read keep their text.
pub fn make_searchable(
    rec: &dyn Recognizer,
    doc: &mut Document,
    pages: &[usize],
    step: &mut dyn FnMut(usize, usize, usize) -> bool,
) -> Result<Vec<(usize, PageResult)>, OcrError> {
    let mut out = Vec::new();
    for (i, &p) in pages.iter().enumerate() {
        if !step(p, i, pages.len()) {
            break;
        }
        if !is_picture_page(doc, p) {
            out.push((p, PageResult::HadText));
            continue;
        }
        let page = Picture::from_pdf(doc, p)?.read(rec)?;
        let lines = missing_lines(doc, p, &page);
        doc.add_hidden_text(p, &lines)
            .map_err(|e| OcrError::Engine(e.to_string()))?;
        out.push((p, PageResult::Read(page)));
    }
    Ok(out)
}

/// Read pages of a PDF: pages with their own text are read by OCR too
/// when `all` is set, otherwise only picture pages are.
pub fn read_pdf(
    rec: &dyn Recognizer,
    doc: &Document,
    pages: &[usize],
    all: bool,
    step: &mut dyn FnMut(usize, usize, usize) -> bool,
) -> Result<Vec<(usize, PageResult)>, OcrError> {
    let mut out = Vec::new();
    for (i, &p) in pages.iter().enumerate() {
        if !step(p, i, pages.len()) {
            break;
        }
        if !all && !is_picture_page(doc, p) {
            out.push((p, PageResult::HadText));
            continue;
        }
        out.push((p, PageResult::Read(Picture::from_pdf(doc, p)?.read(rec)?)));
    }
    Ok(out)
}

/// The note put at the top of exported OCR text until its numbers are
/// checked, in the first page's language.
pub fn not_checked_note(pages: &[&Page]) -> Option<String> {
    let all: Vec<_> = pages.iter().flat_map(|p| numbers(p)).collect();
    if all.is_empty() {
        return None;
    }
    let flagged = all.iter().filter(|n| !n.flags.is_empty()).count();
    let rtl = pages.first().is_some_and(|p| p.rtl);
    Some(if rtl {
        format!(
            "الأرقام لم تُراجع: قرأ التعرّف الضوئي {} رقمًا، منها {} تحتاج إلى مراجعة.",
            all.len(),
            flagged
        )
    } else {
        format!(
            "Numbers not checked: OCR read {} numbers; {} of them should be checked.",
            all.len(),
            flagged
        )
    })
}
