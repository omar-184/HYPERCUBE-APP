//! PDF engine: rendering, search, page operations, editing and writing.
//!
//! Rendering and reading use PDFium through `pdfium-render`, chosen in the
//! Phase 0 spike (`docs/spikes/pdf-engines.md`). PDFium is loaded at run time
//! from, in order: the folder in `HC_PDFIUM_DIR`, the folder of the running
//! program, then the system library path.
//!
//! A [`Document`] is not `Send`: open and use it on one thread (the app keeps
//! a worker thread for this). The PDFium library itself is shared.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hc_core::{ComponentInfo, Readiness};
use pdfium_render::prelude::*;

mod carry;
pub mod comments;
pub mod edit;
pub mod editor;
pub mod extract;
pub mod forms;
pub mod furniture;
pub mod hidden;
mod joined;
pub mod linearize;
pub mod links;
pub mod look;
pub mod markup;
mod mend;
mod once;
pub mod pages;
pub mod private;
pub mod ranges;
mod reading;
pub mod retype;
pub mod scan;
mod scrub;
pub mod secure;
pub mod signing;
pub mod structure;
mod tables;
pub mod textedit;
mod told;
pub mod typeset;
mod writing;

pub use joined::name_joined_shapes;
pub use writing::{arabic_font, can_write, missing_letters, signs_font};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-pdf",
        purpose: "open, render, search, edit and build PDF files",
        readiness: Readiness::Beta,
    }
}

/// What can go wrong in this crate.
#[derive(Debug)]
pub enum PdfError {
    /// PDFium could not be found or loaded; the text lists where it looked.
    Library(String),
    /// The file could not be opened as a PDF.
    Open(String),
    /// The page number is past the end of the document (pages count from 1).
    NoSuchPage {
        /// The page asked for.
        page: usize,
        /// How many pages the document has.
        pages: usize,
    },
    /// PDFium failed while drawing or writing.
    Render(String),
    /// The request cannot be done as asked; the text says why, for people.
    Invalid(String),
    /// The person stopped the job.
    Stopped,
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PdfError::Library(s) => write!(f, "the PDF reader is missing: {s}"),
            PdfError::Open(s) => write!(f, "the file could not be opened: {s}"),
            PdfError::NoSuchPage { page, pages } => {
                write!(f, "page {page} does not exist (the document has {pages})")
            }
            PdfError::Render(s) => f.write_str(s),
            PdfError::Invalid(s) => f.write_str(s),
            PdfError::Stopped => f.write_str("stopped"),
        }
    }
}

impl std::error::Error for PdfError {}

/// `done` of `total` pages are finished; fails when the job should stop.
pub(crate) fn step(done: usize, total: usize) -> Result<()> {
    hc_core::job::step(done, total).map_err(|_| PdfError::Stopped)
}

/// The letters of a text without spaces, to compare text read back from
/// a page (PDFium may add or drop spaces between Arabic words).
#[cfg(test)]
pub(crate) fn letters(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Result type of this crate.
pub type Result<T> = std::result::Result<T, PdfError>;

static PDFIUM: OnceLock<std::result::Result<Pdfium, String>> = OnceLock::new();

fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("HC_PDFIUM_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        dirs.push(dir);
    }
    dirs
}

fn pdfium() -> Result<&'static Pdfium> {
    PDFIUM
        .get_or_init(|| {
            let mut tried = Vec::new();
            for dir in candidate_dirs() {
                let path = Pdfium::pdfium_platform_library_name_at_path(&dir);
                match Pdfium::bind_to_library(&path) {
                    Ok(b) => return Ok(Pdfium::new(b)),
                    Err(_) => tried.push(path.display().to_string()),
                }
            }
            match Pdfium::bind_to_system_library() {
                Ok(b) => Ok(Pdfium::new(b)),
                Err(_) => {
                    tried.push("the system library path".into());
                    Err(format!("looked in {}", tried.join(", ")))
                }
            }
        })
        .as_ref()
        .map_err(|e| PdfError::Library(e.clone()))
}

/// Loads PDFium, or says why it cannot be loaded.
pub fn check() -> Result<()> {
    pdfium().map(|_| ())
}

/// Whether PDFium can be loaded on this machine.
pub fn available() -> bool {
    pdfium().is_ok()
}

/// Size of a page in PDF points (1/72 inch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    /// Width in points.
    pub width: f32,
    /// Height in points.
    pub height: f32,
}

/// A drawn page: 8-bit RGBA pixels, row by row from the top.
#[derive(Debug, Clone)]
pub struct Bitmap {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// An open PDF file.
///
/// Page tools live in [`pages`]; page lists such as "1-3, 5" in [`ranges`].
pub struct Document {
    doc: PdfDocument<'static>,
    /// The fonts the app carries, each once something was written with it.
    carried: [std::cell::Cell<Option<PdfFontToken>>; 2],
    /// Letters a laid-out document had that no font here can write.
    missing: Vec<char>,
    /// The headings of a laid-out document.
    headings: Vec<typeset::PlacedHeading>,
    /// The page that is ready for a change to its text.
    ready: Option<Box<editor::exact::Ready>>,
}

impl From<PdfDocument<'static>> for Document {
    fn from(doc: PdfDocument<'static>) -> Self {
        Document {
            doc,
            carried: Default::default(),
            missing: Vec::new(),
            headings: Vec::new(),
            ready: None,
        }
    }
}

impl Document {
    /// Letters that no font here can write, met while this document was
    /// laid out from text. Each is shown as an empty box (□).
    pub fn missing_letters(&self) -> &[char] {
        &self.missing
    }

    /// Opens a PDF from a file.
    pub fn open(path: &Path) -> Result<Self> {
        let doc = pdfium()?
            .load_pdf_from_file(path, None)
            .map_err(crate::told::opening)?;
        Ok(Self::from(doc))
    }

    /// Opens a password-protected PDF file.
    pub fn open_with_password(path: &Path, password: &str) -> Result<Self> {
        let doc = pdfium()?
            .load_pdf_from_file(path, Some(password))
            .map_err(crate::told::opening)?;
        Ok(Self::from(doc))
    }

    /// Opens a password-protected PDF held in memory.
    pub fn from_bytes_with_password(bytes: Vec<u8>, password: &str) -> Result<Self> {
        let doc = pdfium()?
            .load_pdf_from_byte_vec(bytes, Some(password))
            .map_err(crate::told::opening)?;
        Ok(Self::from(doc))
    }

    /// Opens a PDF held in memory.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let doc = pdfium()?
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(crate::told::opening)?;
        Ok(Self::from(doc))
    }

    /// Makes a new document of blank pages of the given sizes (used by tests
    /// and, later, by the tools that build PDFs).
    pub fn blank(pages: &[PageSize]) -> Result<Self> {
        let mut doc = pdfium()?.create_new_pdf().map_err(crate::told::working)?;
        for size in pages {
            doc.pages_mut()
                .create_page_at_end(PdfPagePaperSize::Custom(
                    PdfPoints::new(size.width),
                    PdfPoints::new(size.height),
                ))
                .map_err(crate::told::working)?;
        }
        Ok(Self::from(doc))
    }

    /// Number of pages.
    pub fn page_count(&self) -> usize {
        usize::try_from(self.doc.pages().len()).unwrap_or(0)
    }

    /// The document's title from its metadata, if it has one.
    pub fn title(&self) -> Option<String> {
        self.doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Title)
            .map(|t| t.value().trim().to_string())
            .filter(|t| !t.is_empty())
    }

    fn page(&self, page: usize) -> Result<PdfPage<'static>> {
        let pages = self.page_count();
        if page == 0 || page > pages {
            return Err(PdfError::NoSuchPage { page, pages });
        }
        let index = i32::try_from(page - 1).map_err(|_| PdfError::NoSuchPage { page, pages })?;
        self.doc.pages().get(index).map_err(crate::told::working)
    }

    /// Size of a page (pages count from 1).
    pub fn page_size(&self, page: usize) -> Result<PageSize> {
        let p = self.page(page)?;
        Ok(PageSize {
            width: p.width().value,
            height: p.height().value,
        })
    }

    /// Draws a page (pages count from 1) at the given width in pixels,
    /// keeping its proportions, with form fields and annotations.
    pub fn render(&self, page: usize, width: u32) -> Result<Bitmap> {
        draw(&self.page(page)?, width)
    }

    /// A page's text as the PDF engine lists it, with nothing put right:
    /// what a search in Chrome or Edge goes through. For checking files;
    /// [`Document::page_text`] is the text to show.
    pub fn engine_text(&self, page: usize) -> Result<String> {
        let page = self.page(page)?;
        let text = page.text().map_err(crate::told::working)?;
        Ok(text.all())
    }

    /// Writes the document to bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.doc.save_to_bytes().map_err(crate::told::working)
    }
}

/// Draws a page at a width in pixels, with its forms and comments.
fn draw(page: &PdfPage, width: u32) -> Result<Bitmap> {
    let width = i32::try_from(width.clamp(16, 8000)).unwrap_or(8000);
    let config = PdfRenderConfig::new()
        .set_target_width(width)
        .render_form_data(true)
        .render_annotations(true);
    let bitmap = page
        .render_with_config(&config)
        .map_err(crate::told::working)?;
    let rgba = bitmap.as_image().map_err(crate::told::working)?.to_rgba8();
    Ok(Bitmap {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

impl Bitmap {
    /// Writes the bitmap as a PNG file.
    pub fn save_png(&self, path: &Path) -> Result<()> {
        image::save_buffer(
            path,
            &self.rgba,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(crate::told::working)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: PageSize = PageSize {
        width: 595.0,
        height: 842.0,
    };
    const LANDSCAPE: PageSize = PageSize {
        width: 842.0,
        height: 595.0,
    };

    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }

    // PDFium is a run-time library: CI downloads it and sets HC_PDFIUM_DIR.
    fn needs_pdfium() {
        assert!(
            available(),
            "PDFium not found; set HC_PDFIUM_DIR to the folder holding it ({})",
            pdfium().err().map(|e| e.to_string()).unwrap_or_default()
        );
    }

    #[test]
    fn blank_document_round_trips_through_bytes() {
        needs_pdfium();
        let doc = Document::blank(&[A4, LANDSCAPE, A4]).unwrap();
        let again = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
        assert_eq!(again.page_count(), 3);
        let size = again.page_size(2).unwrap();
        assert!((size.width - 842.0).abs() < 0.5 && (size.height - 595.0).abs() < 0.5);
    }

    #[test]
    fn render_keeps_proportions_and_paints_white() {
        needs_pdfium();
        let doc = Document::blank(&[A4]).unwrap();
        let bmp = doc.render(1, 300).unwrap();
        assert_eq!(bmp.width, 300);
        assert_eq!(bmp.height, (300.0_f32 * 842.0 / 595.0).round() as u32);
        assert_eq!(bmp.rgba.len(), (bmp.width * bmp.height * 4) as usize);
        assert!(bmp.rgba.chunks(4).all(|px| px[..3] == [255, 255, 255]));
    }

    #[test]
    fn pages_count_from_one() {
        needs_pdfium();
        let doc = Document::blank(&[A4]).unwrap();
        assert!(matches!(
            doc.render(0, 100),
            Err(PdfError::NoSuchPage { page: 0, pages: 1 })
        ));
        assert!(matches!(
            doc.page_size(2),
            Err(PdfError::NoSuchPage { page: 2, pages: 1 })
        ));
    }

    #[test]
    fn garbage_is_not_a_pdf() {
        needs_pdfium();
        assert!(matches!(
            Document::from_bytes(b"not a pdf".to_vec()),
            Err(PdfError::Open(_))
        ));
    }
}

#[cfg(test)]
mod structure_tests;
