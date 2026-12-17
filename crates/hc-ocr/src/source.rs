//! Where pages come from: picture files and PDF pages.

use std::path::Path;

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
        use image::ImageDecoder;
        let bad = |e: image::ImageError| OcrError::Picture(format!("{}: {e}", path.display()));
        let mut dec = image::ImageReader::open(path)
            .map_err(|e| OcrError::Picture(format!("{}: {e}", path.display())))?
            .with_guessed_format()
            .map_err(|e| OcrError::Picture(format!("{}: {e}", path.display())))?
            .into_decoder()
            .map_err(bad)?;
        let turn = dec.orientation().map_err(bad)?;
        let mut img = image::DynamicImage::from_decoder(dec).map_err(bad)?;
        img.apply_orientation(turn);
        let rgb = img.to_rgb8();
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

/// Whether a PDF page has no text of its own: a picture of a page.
pub fn is_picture_page(doc: &Document, page: usize) -> bool {
    doc.page_text(page)
        .map(|t| t.trim().is_empty())
        .unwrap_or(false)
}

/// The page's lines as an invisible text layer, in fractions of the page.
pub fn hidden_lines(page: &Page) -> Vec<HiddenLine> {
    let (w, h) = (page.width.max(1.0), page.height.max(1.0));
    page.lines
        .iter()
        .map(|l| HiddenLine {
            text: l.text.clone(),
            quad: l.quad.map(|[x, y]| [x / w, y / h]),
        })
        .collect()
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
        doc.add_hidden_text(p, &hidden_lines(&page))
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
