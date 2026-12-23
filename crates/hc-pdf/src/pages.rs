//! Page tools: merge, select (extract, remove, organize, sort, split),
//! rotate, crop, pages per sheet, change page size and blank pages.
//!
//! Every tool that changes the page list builds a new [`Document`] and leaves
//! the source untouched, so the app can always "save as a copy".

use std::path::Path;

use pdfium_render::prelude::*;

use crate::{Document, PageSize, PdfError, Result, carry, pdfium};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// Standard paper sizes, portrait, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paper {
    /// 297 x 420 mm.
    A3,
    /// 210 x 297 mm.
    A4,
    /// 148 x 210 mm.
    A5,
    /// 8.5 x 11 in.
    Letter,
    /// 8.5 x 14 in.
    Legal,
}

impl Paper {
    /// Reads `a3`, `a4`, `a5`, `letter` or `legal`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_lowercase().as_str() {
            "a3" => Some(Paper::A3),
            "a4" => Some(Paper::A4),
            "a5" => Some(Paper::A5),
            "letter" => Some(Paper::Letter),
            "legal" => Some(Paper::Legal),
            _ => None,
        }
    }

    /// Portrait size in points.
    pub fn size(self) -> PageSize {
        let (width, height) = match self {
            Paper::A3 => (841.89, 1190.55),
            Paper::A4 => (595.28, 841.89),
            Paper::A5 => (419.53, 595.28),
            Paper::Letter => (612.0, 792.0),
            Paper::Legal => (612.0, 1008.0),
        };
        PageSize { width, height }
    }
}

impl PageSize {
    /// The same size turned on its side (width and height swapped).
    pub fn landscape(self) -> Self {
        PageSize {
            width: self.width.max(self.height),
            height: self.width.min(self.height),
        }
    }
}

/// Margins in points, for cropping.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Margins {
    /// Top margin.
    pub top: f32,
    /// Right margin.
    pub right: f32,
    /// Bottom margin.
    pub bottom: f32,
    /// Left margin.
    pub left: f32,
}

impl Margins {
    /// The reader's margins on the unturned page, for a page shown turned
    /// `turn` degrees clockwise.
    fn on_paper(self, turn: i32) -> Self {
        let Self {
            top,
            right,
            bottom,
            left,
        } = self;
        let (top, right, bottom, left) = match turn {
            90 => (right, bottom, left, top),
            180 => (bottom, left, top, right),
            270 => (left, top, right, bottom),
            _ => (top, right, bottom, left),
        };
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

impl Document {
    fn empty() -> Result<Self> {
        let doc = pdfium()?.create_new_pdf().map_err(engine)?;
        Ok(Self::from(doc))
    }

    fn check(&self, pages: &[usize]) -> Result<()> {
        let count = self.page_count();
        match pages.iter().find(|&&p| p == 0 || p > count) {
            Some(&page) => Err(PdfError::NoSuchPage { page, pages: count }),
            None => Ok(()),
        }
    }

    /// Writes the document to a file.
    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = self.to_bytes()?;
        hc_core::files::write(path, bytes).map_err(crate::told::working)
    }

    /// A new document holding the given pages (counted from 1) in the order
    /// given; pages may repeat. Extract, remove, organize, sort and split are
    /// all built on this.
    pub fn select(&self, pages: &[usize]) -> Result<Document> {
        self.check(pages)?;
        let whole = [self.to_bytes()?];
        match carry::Sources::read(&whole) {
            Ok(from) if from.counts() == [self.page_count()] => self.carried(&from, pages),
            _ => self.bare(pages),
        }
    }

    /// The pages with their bookmarks, links and fields.
    fn carried(&self, from: &carry::Sources, pages: &[usize]) -> Result<Document> {
        let plan: Vec<_> = pages.iter().map(|&p| (0, p)).collect();
        match from.build(&plan).and_then(Document::from_bytes) {
            Ok(out) if out.page_count() == pages.len() => Ok(out),
            _ => self.bare(pages),
        }
    }

    /// The pages alone, copied by PDFium: for files it can read and lopdf
    /// cannot.
    fn bare(&self, pages: &[usize]) -> Result<Document> {
        let mut out = Document::empty()?;
        for (at, &page) in pages.iter().enumerate() {
            let from = PdfPageIndex::try_from(page - 1).map_err(crate::told::working)?;
            let to = PdfPageIndex::try_from(at).map_err(crate::told::working)?;
            out.doc
                .pages_mut()
                .copy_page_range_from_document(&self.doc, from..=from, to)
                .map_err(engine)?;
        }
        Ok(out)
    }

    /// Every page except the given ones.
    pub fn remove(&self, pages: &[usize]) -> Result<Document> {
        self.check(pages)?;
        let keep = crate::ranges::complement(pages, self.page_count());
        if keep.is_empty() {
            return Err(PdfError::Render("this would remove every page".into()));
        }
        self.select(&keep)
    }

    /// Splits into parts of the given page lists.
    pub fn split(&self, parts: &[Vec<usize>]) -> Result<Vec<Document>> {
        for part in parts {
            self.check(part)?;
        }
        // Read once, not once for each part.
        let whole = [self.to_bytes()?];
        match carry::Sources::read(&whole) {
            Ok(from) if from.counts() == [self.page_count()] => {
                parts.iter().map(|p| self.carried(&from, p)).collect()
            }
            _ => parts.iter().map(|p| self.bare(p)).collect(),
        }
    }

    /// Joins documents, one after another, with their bookmarks, links and
    /// form fields (a field whose name is taken gets a number after it).
    pub fn merge(docs: &[&Document]) -> Result<Document> {
        let counts: Vec<usize> = docs.iter().map(|d| d.page_count()).collect();
        let files = docs
            .iter()
            .map(|d| d.to_bytes())
            .collect::<Result<Vec<_>>>()?;
        let joined = carry::Sources::read(&files).and_then(|from| {
            if from.counts() != counts {
                return Err(PdfError::Render("some pages could not be read".into()));
            }
            let plan: Vec<_> = (counts.iter().enumerate())
                .flat_map(|(i, &n)| (1..=n).map(move |p| (i, p)))
                .collect();
            Document::from_bytes(from.build(&plan)?)
        });
        let mut out = match joined {
            Ok(out) if out.page_count() == counts.iter().sum::<usize>() => out,
            _ => {
                let mut out = Document::empty()?;
                for d in docs {
                    out.doc.pages_mut().append(&d.doc).map_err(engine)?;
                }
                out
            }
        };
        for d in docs {
            for c in &d.missing {
                if !out.missing.contains(c) {
                    out.missing.push(*c);
                }
            }
        }
        Ok(out)
    }

    /// Turns pages by `degrees` clockwise (a multiple of 90; negative turns
    /// the other way), on top of any turn they already have.
    pub fn rotate(&mut self, pages: &[usize], degrees: i32) -> Result<()> {
        if degrees % 90 != 0 {
            return Err(PdfError::Render(format!(
                "{degrees}° is not a multiple of 90"
            )));
        }
        self.check(pages)?;
        for &page in pages {
            let index = PdfPageIndex::try_from(page - 1).map_err(crate::told::working)?;
            let mut p = self.doc.pages().get(index).map_err(engine)?;
            let old = match p.rotation().map_err(engine)? {
                PdfPageRenderRotation::None => 0,
                PdfPageRenderRotation::Degrees90 => 90,
                PdfPageRenderRotation::Degrees180 => 180,
                PdfPageRenderRotation::Degrees270 => 270,
            };
            p.set_rotation(match (old + degrees).rem_euclid(360) {
                90 => PdfPageRenderRotation::Degrees90,
                180 => PdfPageRenderRotation::Degrees180,
                270 => PdfPageRenderRotation::Degrees270,
                _ => PdfPageRenderRotation::None,
            });
        }
        Ok(())
    }

    /// A copy with these pages in this order, each turned by its degrees
    /// clockwise (see [`crate::ranges::parse_turned`]).
    pub fn arrange(&self, pages: &[(usize, i32)]) -> Result<Document> {
        let mut out = self.select(&pages.iter().map(|p| p.0).collect::<Vec<_>>())?;
        for turn in [90, 180, 270] {
            let turned: Vec<usize> = (1..=pages.len())
                .filter(|&at| pages[at - 1].1.rem_euclid(360) == turn)
                .collect();
            if !turned.is_empty() {
                out.rotate(&turned, turn)?;
            }
        }
        Ok(out)
    }

    /// Shows all of a page that was cropped: margins count from there.
    pub fn uncrop(&mut self, page: usize) -> Result<()> {
        self.check(&[page])?;
        let index = PdfPageIndex::try_from(page - 1).map_err(crate::told::working)?;
        let mut p = self.doc.pages().get(index).map_err(engine)?;
        let media = p.boundaries().media().map_err(engine)?.bounds;
        p.boundaries_mut().set_crop(media).map_err(engine)
    }

    /// The page's turn in degrees clockwise: 0, 90, 180 or 270.
    pub fn rotation(&self, page: usize) -> Result<i32> {
        Ok(match self.page(page)?.rotation().map_err(engine)? {
            PdfPageRenderRotation::None => 0,
            PdfPageRenderRotation::Degrees90 => 90,
            PdfPageRenderRotation::Degrees180 => 180,
            PdfPageRenderRotation::Degrees270 => 270,
        })
    }

    /// Crops pages by margins from the page's full (media) box. The margins
    /// are the reader's: "top" is the top of the page as it is shown, turned
    /// or not. Cropping hides the edges; the content stays in the file.
    pub fn crop(&mut self, pages: &[usize], margins: Margins) -> Result<()> {
        self.check(pages)?;
        for &page in pages {
            let index = PdfPageIndex::try_from(page - 1).map_err(crate::told::working)?;
            let mut p = self.doc.pages().get(index).map_err(engine)?;
            let media = p.boundaries().media().map_err(engine)?.bounds;
            let margins = margins.on_paper(self.rotation(page)?);
            let left = media.left().value + margins.left;
            let right = media.right().value - margins.right;
            let bottom = media.bottom().value + margins.bottom;
            let top = media.top().value - margins.top;
            if right - left < 36.0 || top - bottom < 36.0 {
                return Err(PdfError::Render(format!(
                    "the margins leave less than half an inch of page {page}"
                )));
            }
            p.boundaries_mut()
                .set_crop(PdfRect::new_from_values(bottom, left, top, right))
                .map_err(engine)?;
        }
        Ok(())
    }

    /// Puts `per_sheet` pages (2, 4, 6, 9 or 16) on each sheet of `paper`.
    /// 2 and 6 use the paper on its side. `from_right`: the first page of
    /// each row sits on the right, as in Arabic books.
    pub fn pages_per_sheet(
        &self,
        per_sheet: u8,
        paper: PageSize,
        from_right: bool,
    ) -> Result<Document> {
        let (rows, cols, sideways) = match per_sheet {
            2 => (1, 2, true),
            4 => (2, 2, false),
            6 => (2, 3, true),
            9 => (3, 3, false),
            16 => (4, 4, false),
            n => {
                return Err(PdfError::Render(format!(
                    "{n} pages per sheet is not offered (2, 4, 6, 9 or 16)"
                )));
            }
        };
        let paper = if sideways { paper.landscape() } else { paper };
        self.tile(rows, cols, paper, from_right)
    }

    /// Puts every page on paper of a new size, scaled to fit and centred.
    /// Each page keeps its orientation: landscape pages get the paper on its
    /// side. Links, notes and fields move with it.
    pub fn resize(&self, paper: PageSize) -> Result<Document> {
        let out = self.select(&(1..=self.page_count()).collect::<Vec<_>>())?;
        let count = out.page_count();
        let mut fits = Vec::new();
        for page in 1..=count {
            let turned = out.rotation(page)? % 180 != 0;
            let index = PdfPageIndex::try_from(page - 1).map_err(crate::told::working)?;
            let mut p = out.doc.pages().get(index).map_err(engine)?;
            let media = p.boundaries().media().map_err(engine)?.bounds;
            let (w, h) = (media.width().value, media.height().value);
            // Target in the page's own (unturned) frame.
            let visible_landscape = if turned { h > w } else { w > h };
            let target = if visible_landscape {
                paper.landscape()
            } else {
                PageSize {
                    width: paper.width.min(paper.height),
                    height: paper.width.max(paper.height),
                }
            };
            let (tw, th) = if turned {
                (target.height, target.width)
            } else {
                (target.width, target.height)
            };
            let scale = (tw / w).min(th / h);
            let dx = (tw - w * scale) / 2.0 - media.left().value * scale;
            let dy = (th - h * scale) / 2.0 - media.bottom().value * scale;
            fits.push((scale, dx, dy));
            let sheet = PdfRect::new_from_values(0.0, 0.0, th, tw);
            // PDFium refuses to transform a page with no content; nothing to move then.
            if !p.objects().is_empty() {
                p.transform_with_clip(scale, 0.0, 0.0, scale, dx, dy, sheet)
                    .map_err(engine)?;
                // Moving the content makes the library close the page and open
                // it again, but its edges still point to the closed one:
                // setting them there writes into freed memory. Take it anew.
                drop(p);
                p = out.doc.pages().get(index).map_err(engine)?;
            }
            p.boundaries_mut().set_media(sheet).map_err(engine)?;
            p.boundaries_mut().set_crop(sheet).map_err(engine)?;
        }
        match carry::fit_notes(&out.to_bytes()?, &fits) {
            Ok(bytes) => Document::from_bytes(bytes),
            Err(_) => Ok(out),
        }
    }

    fn tile(&self, rows: u8, cols: u8, paper: PageSize, from_right: bool) -> Result<Document> {
        let source = self.to_bytes()?;
        let mut pages: Vec<usize> = (1..=self.page_count()).collect();
        let mut gaps = 0;
        let row = usize::from(cols);
        if from_right {
            pages.chunks_mut(row).for_each(<[usize]>::reverse);
            // A last row that is not full starts at the right edge too.
            gaps = (row - pages.len() % row) % row;
        }
        let full = pages.len() / row * row;
        let mut flat = self.select(&pages)?;
        for _ in 0..gaps {
            flat.insert_blank(full, paper)?;
        }
        // PDFium puts only a page's own drawing on the sheet: what is
        // written in fields and notes becomes part of that first.
        for i in 0..flat.doc.pages().len() {
            let mut page = flat.doc.pages_mut().get(i).map_err(engine)?;
            if !page.annotations().is_empty() {
                page.flatten().map_err(engine)?;
            }
        }
        let bytes = flat
            .doc
            .pages()
            .tile_into_new_document(
                rows,
                cols,
                PdfPagePaperSize::Custom(PdfPoints::new(paper.width), PdfPoints::new(paper.height)),
            )
            .map_err(engine)?
            .save_to_bytes()
            .map_err(engine)?;
        let sheets = usize::from(rows) * usize::from(cols);
        Document::from_bytes(described(bytes, &source, sheets))
    }

    /// Inserts a blank page after page `after` (0 puts it first).
    pub fn insert_blank(&mut self, after: usize, size: PageSize) -> Result<()> {
        let count = self.page_count();
        if after > count {
            return Err(PdfError::NoSuchPage {
                page: after,
                pages: count,
            });
        }
        let at = PdfPageIndex::try_from(after).map_err(crate::told::working)?;
        self.doc
            .pages_mut()
            .create_page_at_index(
                PdfPagePaperSize::Custom(PdfPoints::new(size.width), PdfPoints::new(size.height)),
                at,
            )
            .map_err(engine)?;
        Ok(())
    }
}

/// `sheets` with the title and bookmarks of the file its pages came from,
/// `each` pages on every sheet; what cannot be carried over is left.
fn described(sheets: Vec<u8>, source: &[u8], each: usize) -> Vec<u8> {
    use crate::{secure, structure};
    let mut out = sheets;
    let mut marks = structure::bookmarks(source).unwrap_or_default();
    marks.retain(|m| m.page > 0);
    if !marks.is_empty() {
        for m in &mut marks {
            m.page = (m.page - 1) / each + 1;
        }
        out = structure::set_bookmarks(&out, &marks).unwrap_or(out);
    }
    let info = secure::metadata(source).unwrap_or_default();
    let info: Vec<(&str, &str)> = info
        .iter()
        .filter(|(name, _)| secure::FIELDS.contains(&name.as_str()))
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    if !info.is_empty() {
        out = secure::set_metadata(&out, &info).unwrap_or(out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sized(widths: &[f32]) -> Document {
        let sizes: Vec<PageSize> = widths
            .iter()
            .map(|&w| PageSize {
                width: w,
                height: 800.0,
            })
            .collect();
        Document::blank(&sizes).expect("PDFium is available for tests")
    }

    fn widths(d: &Document) -> Vec<f32> {
        (1..=d.page_count())
            .map(|p| d.page_size(p).unwrap().width)
            .collect()
    }

    #[test]
    fn select_keeps_order_and_repeats() {
        let d = sized(&[100.0, 200.0, 300.0]);
        let out = d.select(&[3, 1, 3]).unwrap();
        assert_eq!(widths(&out), vec![300.0, 100.0, 300.0]);
        assert!(d.select(&[4]).is_err());
    }

    #[test]
    fn remove_and_split() {
        let d = sized(&[100.0, 200.0, 300.0]);
        assert_eq!(widths(&d.remove(&[2]).unwrap()), vec![100.0, 300.0]);
        assert!(d.remove(&[1, 2, 3]).is_err());
        let parts = d.split(&crate::ranges::chunks(3, 2)).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(widths(&parts[1]), vec![300.0]);
    }

    #[test]
    fn merge_joins_in_order_and_survives_saving() {
        let a = sized(&[100.0]);
        let b = sized(&[200.0, 300.0]);
        let m = Document::merge(&[&a, &b]).unwrap();
        let again = Document::from_bytes(m.to_bytes().unwrap()).unwrap();
        assert_eq!(widths(&again), vec![100.0, 200.0, 300.0]);
    }

    #[test]
    fn rotate_adds_to_the_current_turn() {
        let mut d = sized(&[100.0, 200.0]);
        d.rotate(&[1], 90).unwrap();
        d.rotate(&[1], 270).unwrap();
        d.rotate(&[2], -90).unwrap();
        let again = Document::from_bytes(d.to_bytes().unwrap()).unwrap();
        assert_eq!(again.rotation(1).unwrap(), 0);
        assert_eq!(again.rotation(2).unwrap(), 270);
        assert!(d.rotate(&[1], 45).is_err());
    }

    #[test]
    fn crop_takes_the_side_the_reader_sees() {
        if !crate::available() {
            return;
        }
        for turn in [0, 90, 180, 270] {
            let mut d = Document::blank(&[PageSize {
                width: 300.0,
                height: 400.0,
            }])
            .unwrap();
            d.rotate(&[1], turn).unwrap();
            let (w, h) = (
                d.page_size(1).unwrap().width,
                d.page_size(1).unwrap().height,
            );
            // A number at the reader's top, taken away by the crop.
            let number = crate::edit::Numbering {
                position: crate::edit::Position::TopLeft,
                ..Default::default()
            };
            d.number_pages(&[1], number).unwrap();
            let ink = |d: &Document| {
                let b = d.render(1, 300).unwrap();
                b.rgba.chunks_exact(4).filter(|p| p[0] < 128).count()
            };
            assert!(ink(&d) > 0, "{turn}");
            let top = Margins {
                top: 72.0,
                ..Default::default()
            };
            d.crop(&[1], top).unwrap();
            assert_eq!(ink(&d), 0, "{turn}");
            let now = d.page_size(1).unwrap();
            assert!((now.width - w).abs() < 0.5 && (now.height - h + 72.0).abs() < 0.5);
        }
    }

    #[test]
    fn crop_shrinks_the_visible_page() {
        let mut d = sized(&[400.0]);
        let m = Margins {
            top: 100.0,
            right: 50.0,
            bottom: 100.0,
            left: 50.0,
        };
        d.crop(&[1], m).unwrap();
        let again = Document::from_bytes(d.to_bytes().unwrap()).unwrap();
        assert_eq!(
            again.page_size(1).unwrap(),
            PageSize {
                width: 300.0,
                height: 600.0
            }
        );
        let too_much = Margins {
            left: 390.0,
            ..Margins::default()
        };
        assert!(d.crop(&[1], too_much).is_err());
    }

    #[test]
    fn pages_per_sheet_and_resize() {
        let d = sized(&[595.0; 5]);
        let a4 = Paper::A4.size();
        let four = d.pages_per_sheet(4, a4, false).unwrap();
        assert_eq!(four.page_count(), 2);
        // Three pages, from the right: 2 1 | _ 3.
        let mut three = Document::blank(&[a4, a4, a4]).unwrap();
        three
            .number_pages(&[1, 2, 3], crate::edit::Numbering::default())
            .unwrap();
        let right = three.pages_per_sheet(2, a4, true).unwrap();
        assert_eq!(right.page_count(), 2);
        let (first, last) = (right.page_text(1).unwrap(), right.page_text(2).unwrap());
        assert!(
            first.find('2').unwrap() < first.find('1').unwrap(),
            "{first}"
        );
        assert!(last.contains('3'), "{last}");
        let two = d.pages_per_sheet(2, a4, false).unwrap();
        assert_eq!(two.page_count(), 3);
        assert!(two.page_size(1).unwrap().width > two.page_size(1).unwrap().height);
        assert!(d.pages_per_sheet(3, a4, false).is_err());
        let letter = d.resize(Paper::Letter.size()).unwrap();
        assert_eq!(letter.page_count(), 5);
        assert_eq!(
            letter.page_size(1).unwrap(),
            PageSize {
                width: 612.0,
                height: 792.0
            }
        );
    }

    #[test]
    fn insert_blank_page() {
        let mut d = sized(&[100.0, 200.0]);
        d.insert_blank(
            1,
            PageSize {
                width: 50.0,
                height: 50.0,
            },
        )
        .unwrap();
        assert_eq!(widths(&d), vec![100.0, 50.0, 200.0]);
        assert!(d.insert_blank(9, Paper::A4.size()).is_err());
    }
}
