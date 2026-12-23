//! Drawing on pages: page numbers and text watermarks; flattening forms
//! and comments; pictures to PDF and PDF to pictures.
//!
//! Positions are worked out in the page as the reader sees it, so numbers
//! land at the visible bottom of a page turned by 90, 180 or 270 degrees.

use std::path::Path;

use pdfium_render::prelude::*;

use crate::{Document, PageSize, PdfError, Result, pdfium};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// Where page numbers go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    /// Top left corner.
    TopLeft,
    /// Top middle.
    TopCenter,
    /// Top right corner.
    TopRight,
    /// Bottom left corner.
    BottomLeft,
    /// Bottom middle.
    BottomCenter,
    /// Bottom right corner.
    BottomRight,
}

impl Position {
    /// Reads `top-left`, `top`, `top-right`, `bottom-left`, `bottom` or `bottom-right`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "top-left" => Position::TopLeft,
            "top" | "top-center" => Position::TopCenter,
            "top-right" => Position::TopRight,
            "bottom-left" => Position::BottomLeft,
            "bottom" | "bottom-center" => Position::BottomCenter,
            "bottom-right" => Position::BottomRight,
            _ => return None,
        })
    }
}

/// How a page number is written. Digits are always Western (0-9), as in
/// the rest of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberFormat {
    /// "3"
    Plain,
    /// "3 / 12"
    OfTotal,
    /// "- 3 -"
    Dashes,
}

impl NumberFormat {
    /// Reads `plain`, `of-total` or `dashes`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "plain" => NumberFormat::Plain,
            "of-total" => NumberFormat::OfTotal,
            "dashes" => NumberFormat::Dashes,
            _ => return None,
        })
    }

    fn text(self, n: usize, total: usize) -> String {
        match self {
            NumberFormat::Plain => n.to_string(),
            NumberFormat::OfTotal => format!("{n} / {total}"),
            NumberFormat::Dashes => format!("- {n} -"),
        }
    }
}

/// Options for page numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Numbering {
    /// Where on the page.
    pub position: Position,
    /// How it is written.
    pub format: NumberFormat,
    /// Number given to the first numbered page.
    pub start: usize,
    /// Text size in points.
    pub size: f32,
    /// Distance from the page edge in points.
    pub margin: f32,
}

impl Default for Numbering {
    fn default() -> Self {
        Numbering {
            position: Position::BottomCenter,
            format: NumberFormat::Plain,
            start: 1,
            size: 10.0,
            margin: 28.0,
        }
    }
}

/// Options for a text watermark.
#[derive(Debug, Clone, PartialEq)]
pub struct Watermark {
    /// The text, in any mix of Latin and Arabic.
    pub text: String,
    /// Text size in points.
    pub size: f32,
    /// 0 (invisible) to 1 (solid).
    pub opacity: f32,
    /// Angle in degrees, counterclockwise.
    pub angle: f32,
    /// Colour as red, green, blue.
    pub color: [u8; 3],
}

impl Default for Watermark {
    fn default() -> Self {
        Watermark {
            text: String::new(),
            size: 60.0,
            opacity: 0.25,
            angle: 45.0,
            color: [200, 0, 0],
        }
    }
}

/// Options for a picture watermark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureMark {
    /// How much of the page's width or height the picture may fill, 0 to 1.
    pub share: f32,
    /// 0 (invisible) to 1 (solid).
    pub opacity: f32,
    /// Angle in degrees, counterclockwise.
    pub angle: f32,
}

impl Default for PictureMark {
    fn default() -> Self {
        PictureMark {
            share: 0.6,
            opacity: 0.25,
            angle: 0.0,
        }
    }
}

/// Whether the built-in PDF fonts can write `text`. They cover Latin
/// letters only; [`crate::can_write`] also counts the fonts the app carries.
pub fn standard_font_can_write(text: &str) -> bool {
    // Windows-1252 beyond Latin-1: quotes, dashes, bullet, euro and the like.
    const MORE: &str = "€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ";
    text.chars()
        .all(|c| (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) || MORE.contains(c))
}

/// The longest side of a watermark picture, in pixels.
const MARK_PIXELS: u32 = 1600;

/// An empty page of `size` with the watermark picture in its middle.
fn picture_sheet(img: &image::DynamicImage, size: PageSize, mark: PictureMark) -> Result<Document> {
    let mut doc = pdfium()?.create_new_pdf().map_err(engine)?;
    let mut page = doc
        .pages_mut()
        .create_page_at_end(PdfPagePaperSize::Custom(
            PdfPoints::new(size.width),
            PdfPoints::new(size.height),
        ))
        .map_err(engine)?;
    let (iw, ih) = (img.width().max(1) as f32, img.height().max(1) as f32);
    let (sin, cos) = mark.angle.to_radians().sin_cos();
    // The turned picture's outline has to fit its share of the page.
    let (tw, th) = (
        iw * cos.abs() + ih * sin.abs(),
        iw * sin.abs() + ih * cos.abs(),
    );
    let share = mark.share.clamp(0.02, 1.0);
    let scale = (size.width * share / tw).min(size.height * share / th);
    let (w, h) = (iw * scale, ih * scale);
    let mut obj = PdfPageObject::from(
        PdfPageImageObject::new_with_size(&doc, img, PdfPoints::new(w), PdfPoints::new(h))
            .map_err(engine)?,
    );
    obj.translate(PdfPoints::new(-w / 2.0), PdfPoints::new(-h / 2.0))
        .map_err(engine)?;
    obj.rotate_counter_clockwise_degrees(mark.angle)
        .map_err(engine)?;
    obj.translate(
        PdfPoints::new(size.width / 2.0),
        PdfPoints::new(size.height / 2.0),
    )
    .map_err(engine)?;
    page.objects_mut().add_object(obj).map_err(engine)?;
    drop(page);
    Ok(Document::from(doc))
}

/// Reads a picture file the way up it was taken: phones store a photo as
/// the camera lay and note the turn beside it.
pub(crate) fn upright(data: &[u8]) -> image::ImageResult<image::DynamicImage> {
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()?
        .into_decoder()?;
    let turn = turn_of(&mut decoder);
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// Width and height of a picture file the way up it was taken, and whether
/// it is stored turned.
pub(crate) fn upright_size(data: &[u8]) -> image::ImageResult<((u32, u32), bool)> {
    use image::metadata::Orientation as O;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = image::ImageDecoder::dimensions(&decoder);
    let turn = turn_of(&mut decoder);
    let on_its_side = matches!(
        turn,
        O::Rotate90 | O::Rotate270 | O::Rotate90FlipH | O::Rotate270FlipH
    );
    let size = if on_its_side { (h, w) } else { (w, h) };
    Ok((size, turn != O::NoTransforms))
}

fn turn_of(decoder: &mut impl image::ImageDecoder) -> image::metadata::Orientation {
    decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms)
}

/// The visible frame of a page: its box and its turn.
pub(crate) struct Frame {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
    pub(crate) turn: i32,
}

impl Frame {
    pub(crate) fn of(page: &PdfPage) -> Result<Frame> {
        let bounds = page
            .boundaries()
            .crop()
            .or_else(|_| page.boundaries().media())
            .map_err(engine)?
            .bounds;
        let turn = match page.rotation().map_err(engine)? {
            PdfPageRenderRotation::None => 0,
            PdfPageRenderRotation::Degrees90 => 90,
            PdfPageRenderRotation::Degrees180 => 180,
            PdfPageRenderRotation::Degrees270 => 270,
        };
        Ok(Frame {
            left: bounds.left().value,
            bottom: bounds.bottom().value,
            width: bounds.width().value,
            height: bounds.height().value,
            turn,
        })
    }

    /// Size as the reader sees it.
    pub(crate) fn visible(&self) -> (f32, f32) {
        if self.turn % 180 == 0 {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        }
    }

    /// A point as the reader sees it (from the bottom left) in page space.
    pub(crate) fn to_page(&self, u: f32, v: f32) -> (f32, f32) {
        let (dx, dy) = match self.turn {
            90 => (self.width - v, u),
            180 => (self.width - u, self.height - v),
            270 => (v, self.height - u),
            _ => (u, v),
        };
        (self.left + dx, self.bottom + dy)
    }

    /// A box in page space (left, bottom, right, top) as the reader sees
    /// it: left, top, right and bottom as fractions of the visible page,
    /// from its top-left corner.
    pub(crate) fn seen(&self, [x0, y0, x1, y1]: [f32; 4]) -> [f32; 4] {
        let (vw, vh) = self.visible();
        let at = |x: f32, y: f32| {
            let (dx, dy) = (x - self.left, y - self.bottom);
            let (u, v) = match self.turn {
                90 => (dy, self.width - dx),
                180 => (self.width - dx, self.height - dy),
                270 => (self.height - dy, dx),
                _ => (dx, dy),
            };
            (u / vw.max(1.0), 1.0 - v / vh.max(1.0))
        };
        let ((a, b), (c, d)) = (at(x0, y0), at(x1, y1));
        [a.min(c), b.min(d), a.max(c), b.max(d)]
    }
}

/// Places `text` so that, as the reader sees it, it is turned `angle`
/// degrees and its middle is at visible point (u, v).
fn place_text(
    page: &mut PdfPage,
    font: PdfFontToken,
    text: &str,
    size: f32,
    color: PdfColor,
    anchor: impl Fn(f32, f32) -> (f32, f32),
    angle: f32,
) -> Result<()> {
    let frame = Frame::of(page)?;
    let mut obj = page
        .objects_mut()
        .create_text_object(
            PdfPoints::ZERO,
            PdfPoints::ZERO,
            text,
            font,
            PdfPoints::new(size),
        )
        .map_err(engine)?;
    let w = obj.width().map_err(engine)?.value;
    let h = obj.height().map_err(engine)?.value;
    let (u, v) = anchor(w, h);
    let (x, y) = frame.to_page(u, v);
    obj.set_fill_color(color).map_err(engine)?;
    obj.translate(PdfPoints::new(-w / 2.0), PdfPoints::new(-h / 2.0))
        .map_err(engine)?;
    obj.rotate_counter_clockwise_degrees(angle + frame.turn as f32)
        .map_err(engine)?;
    obj.translate(PdfPoints::new(x), PdfPoints::new(y))
        .map_err(engine)?;
    Ok(())
}

/// Wraps each page's existing drawing in a saved graphics state ("q ... Q"),
/// so that drawing added afterwards starts from a clean state. Many PDF
/// makers leave the coordinate system moved or scaled at the end of a page,
/// which would push stamps, numbers and signatures out of place.
fn isolate_contents(bytes: &[u8]) -> Result<Vec<u8>> {
    use lopdf::{Object, Stream, dictionary};
    let mut doc = lopdf::Document::load_mem(bytes).map_err(crate::told::opening)?;
    let open = doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
    let close = doc.add_object(Stream::new(dictionary! {}, b"\nQ\n".to_vec()));
    for (_, page_id) in doc.get_pages() {
        let Ok(page) = doc.get_dictionary(page_id) else {
            continue;
        };
        let mut parts = match page.get(b"Contents") {
            Ok(Object::Reference(id)) => vec![Object::Reference(*id)],
            Ok(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        if parts.first() == Some(&Object::Reference(open)) {
            continue;
        }
        parts.insert(0, Object::Reference(open));
        parts.push(Object::Reference(close));
        if let Ok(page) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
            page.set("Contents", Object::Array(parts));
        }
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(crate::told::working)?;
    Ok(out)
}

impl Document {
    fn page_mut(&self, page: usize) -> Result<PdfPage<'_>> {
        self.page(page)
    }

    /// Readies the pages for new drawing (see [`isolate_contents`]).
    pub(crate) fn prepare_to_draw(&mut self) -> Result<()> {
        let bytes = isolate_contents(&self.to_bytes()?)?;
        *self = Document::from_bytes(bytes)?;
        Ok(())
    }

    /// Writes page numbers on the given pages (counted from 1). The first
    /// page in the list gets `start`, the next `start + 1`, and so on.
    pub fn number_pages(&mut self, pages: &[usize], n: Numbering) -> Result<()> {
        self.prepare_to_draw()?;
        let font = self.doc.fonts_mut().helvetica();
        let total = n.start + pages.len() - 1;
        for (i, &page) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let mut p = self.page_mut(page)?;
            // Written once at the end: rebuilding the page after every small
            // step took minutes on long files.
            p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            let frame = Frame::of(&p)?;
            let (vw, vh) = frame.visible();
            let text = n.format.text(n.start + i, total);
            let m = n.margin;
            let pos = n.position;
            place_text(
                &mut p,
                font,
                &text,
                n.size,
                PdfColor::new(0, 0, 0, 255),
                move |w, h| {
                    let u = match pos {
                        Position::TopLeft | Position::BottomLeft => m + w / 2.0,
                        Position::TopCenter | Position::BottomCenter => vw / 2.0,
                        Position::TopRight | Position::BottomRight => vw - m - w / 2.0,
                    };
                    let v = match pos {
                        Position::TopLeft | Position::TopCenter | Position::TopRight => {
                            vh - m - h / 2.0
                        }
                        _ => m + h / 2.0,
                    };
                    (u, v)
                },
                0.0,
            )?;
            p.regenerate_content().map_err(engine)?;
        }
        Ok(())
    }

    /// Draws a text watermark across the middle of the given pages.
    pub fn watermark(&mut self, pages: &[usize], mark: &Watermark) -> Result<()> {
        if mark.text.trim().is_empty() {
            return Err(PdfError::Render("the watermark text is empty".into()));
        }
        if !crate::writing::can_write(&mark.text) {
            return Err(crate::writing::cannot_write(&mark.text));
        }
        self.prepare_to_draw()?;
        let font = self.doc.fonts_mut().helvetica_bold();
        let alpha = (mark.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let [r, g, b] = mark.color;
        for (i, &page) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let mut p = self.page(page)?;
            p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            let frame = Frame::of(&p)?;
            let (vw, vh) = frame.visible();
            let (x, y) = frame.to_page(vw / 2.0, vh / 2.0);
            let mut line = self.write_line(
                &mut p,
                mark.text.trim(),
                mark.size,
                font,
                PdfColor::new(r, g, b, alpha),
            )?;
            line.centre_at(mark.size * 0.7, mark.angle + frame.turn as f32, x, y)?;
            p.regenerate_content().map_err(engine)?;
        }
        Ok(())
    }

    /// Puts a picture (a logo) in the middle of every page in `pages`,
    /// showing through.
    pub fn watermark_picture(
        &mut self,
        pages: &[usize],
        picture: &Path,
        mark: PictureMark,
    ) -> Result<()> {
        let mut img = std::fs::read(picture)
            .map_err(|e| e.to_string())
            .and_then(|data| upright(&data).map_err(|e| e.to_string()))
            .map_err(|e| PdfError::Open(format!("{}: {e}", picture.display())))?;
        // A photo's full size would only make the file heavy.
        if img.width().max(img.height()) > MARK_PIXELS {
            img = img.thumbnail(MARK_PIXELS, MARK_PIXELS);
        }
        let mut img = img.to_rgba8();
        let opacity = mark.opacity.clamp(0.0, 1.0);
        for p in img.pixels_mut() {
            p.0[3] = (f32::from(p.0[3]) * opacity).round() as u8;
        }
        let img = image::DynamicImage::ImageRgba8(img);
        // Pages of one size share one sheet with the picture on it.
        let mut sizes: Vec<(PageSize, Vec<usize>)> = Vec::new();
        for &page in pages {
            let size = self.page_size(page)?;
            match sizes.iter_mut().find(|(s, _)| {
                (s.width - size.width).abs() < 1.0 && (s.height - size.height).abs() < 1.0
            }) {
                Some((_, same)) => same.push(page),
                None => sizes.push((size, vec![page])),
            }
        }
        for (size, same) in sizes {
            let sheet = picture_sheet(&img, size, mark)?;
            self.overlay(&sheet, 1, &same, false)?;
        }
        Ok(())
    }

    /// Merges form fields and comments into the page content, so they can
    /// no longer be changed and print the same everywhere.
    pub fn flatten(&mut self, pages: &[usize]) -> Result<()> {
        for (i, &page) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            self.page_mut(page)?.flatten().map_err(engine)?;
        }
        Ok(())
    }

    /// Makes a PDF with one picture per page. With `paper`, each picture is
    /// fitted inside the paper (turned to match the picture) with `margin`
    /// points around it; without, each page is the picture's own size at
    /// 96 pixels per inch.
    pub fn from_images(files: &[&Path], paper: Option<PageSize>, margin: f32) -> Result<Document> {
        if files.is_empty() {
            return Err(PdfError::Render("no pictures given".into()));
        }
        let mut doc = pdfium()?.create_new_pdf().map_err(engine)?;
        for (i, file) in files.iter().enumerate() {
            crate::step(i, files.len())?;
            let img = std::fs::read(file)
                .map_err(|e| e.to_string())
                .and_then(|data| upright(&data).map_err(|e| e.to_string()))
                .map_err(|e| PdfError::Open(format!("{}: {e}", file.display())))?;
            let (pw, ph) = (img.width() as f32 * 0.75, img.height() as f32 * 0.75);
            let (sheet, x, y, w, h) = match paper {
                None => (
                    PageSize {
                        width: pw,
                        height: ph,
                    },
                    0.0,
                    0.0,
                    pw,
                    ph,
                ),
                Some(p) => {
                    let sheet = if pw > ph {
                        p.landscape()
                    } else {
                        PageSize {
                            width: p.width.min(p.height),
                            height: p.width.max(p.height),
                        }
                    };
                    let room_w = (sheet.width - 2.0 * margin).max(36.0);
                    let room_h = (sheet.height - 2.0 * margin).max(36.0);
                    let scale = (room_w / pw).min(room_h / ph);
                    let (w, h) = (pw * scale, ph * scale);
                    (
                        sheet,
                        (sheet.width - w) / 2.0,
                        (sheet.height - h) / 2.0,
                        w,
                        h,
                    )
                }
            };
            let mut page = doc
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::Custom(
                    PdfPoints::new(sheet.width),
                    PdfPoints::new(sheet.height),
                ))
                .map_err(engine)?;
            page.objects_mut()
                .create_image_object(
                    PdfPoints::new(x),
                    PdfPoints::new(y),
                    &img,
                    Some(PdfPoints::new(w)),
                    Some(PdfPoints::new(h)),
                )
                .map_err(engine)?;
        }
        Ok(Document::from(doc))
    }

    /// Draws a page at `dpi` dots per inch and saves it as PNG, or as JPEG
    /// when the file name ends in .jpg or .jpeg.
    pub fn page_to_image(&self, page: usize, dpi: u32, out: &Path) -> Result<(u32, u32)> {
        let size = self.page_size(page)?;
        let width = (size.width * dpi.clamp(36, 600) as f32 / 72.0).round() as u32;
        let bmp = self.render(page, width)?;
        let jpeg = out
            .extension()
            .is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg"));
        if jpeg {
            let rgb = image::RgbaImage::from_raw(bmp.width, bmp.height, bmp.rgba.clone())
                .map(|i| image::DynamicImage::ImageRgba8(i).to_rgb8())
                .ok_or_else(|| PdfError::Render("bad bitmap".into()))?;
            rgb.save(out).map_err(crate::told::working)?;
        } else {
            bmp.save_png(out)?;
        }
        Ok((bmp.width, bmp.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a4(pages: usize) -> Document {
        let size = PageSize {
            width: 595.0,
            height: 842.0,
        };
        Document::blank(&vec![size; pages]).unwrap()
    }

    /// Fraction of dark pixels in a box of a drawn page (0..1 of width/height).
    fn ink(doc: &Document, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) -> usize {
        let b = doc.render(page, 300).unwrap();
        let mut n = 0;
        for y in (y0 * b.height as f32) as u32..(y1 * b.height as f32) as u32 {
            for x in (x0 * b.width as f32) as u32..(x1 * b.width as f32) as u32 {
                let i = ((y * b.width + x) * 4) as usize;
                if b.rgba[i] < 200 || b.rgba[i + 1] < 200 {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn a_turned_page_gets_the_dots_asked_for() {
        if !crate::available() {
            return;
        }
        let mut doc = a4(1);
        doc.rotate(&[1], 90).unwrap();
        let dir = std::env::temp_dir().join(format!("hc-pdf-dpi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = doc.page_to_image(1, 144, &dir.join("p.png")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((w, h), (1684, 1190));
    }

    /// A JPEG 40 wide and 20 high whose left half is black, noted as
    /// "turn a quarter clockwise": upright it is 20 by 40, black on top.
    fn phone_photo() -> Vec<u8> {
        let img = image::RgbImage::from_fn(40, 20, |x, _| {
            image::Rgb(if x < 20 { [0; 3] } else { [255; 3] })
        });
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&img)
            .unwrap();
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut out = jpeg[..2].to_vec();
        out.extend([0xFF, 0xE1]);
        out.extend((exif.len() as u16 + 2).to_be_bytes());
        out.extend(exif);
        out.extend(&jpeg[2..]);
        out
    }

    #[test]
    fn phone_photos_stand_upright() {
        if !crate::available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("hc-upright-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("photo.jpg");
        std::fs::write(&photo, phone_photo()).unwrap();
        let alone = Document::from_images(&[&photo], None, 0.0).unwrap();
        let size = alone.page_size(1).unwrap();
        assert_eq!((size.width, size.height), (15.0, 30.0));
        let bmp = alone.render(1, 20).unwrap();
        let grey = |x: u32, y: u32| bmp.rgba[((y * bmp.width + x) * 4) as usize];
        assert!(grey(10, 5) < 60 && grey(10, 35) > 200);
        // The same in a document with pictures.
        let block = hc_core::flow::Block::Picture {
            source: "photo.jpg".into(),
            alt: String::new(),
        };
        let layout = crate::typeset::Layout::default();
        let doc = Document::typeset(&[block], &layout, Some(&dir)).unwrap();
        let page = doc.page(1).unwrap();
        let b = page.objects().iter().next().unwrap().bounds().unwrap();
        assert!(b.height().value > 1.8 * b.width().value, "{b:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn page_numbers_land_at_the_visible_bottom() {
        let mut d = a4(3);
        d.rotate(&[2], 90).unwrap();
        d.number_pages(&[1, 2, 3], Numbering::default()).unwrap();
        let d = Document::from_bytes(d.to_bytes().unwrap()).unwrap();
        for page in 1..=3 {
            assert!(ink(&d, page, 0.3, 0.85, 0.7, 1.0) > 0, "page {page} bottom");
            assert_eq!(
                ink(&d, page, 0.0, 0.0, 1.0, 0.8),
                0,
                "page {page} elsewhere"
            );
        }
    }

    #[test]
    fn watermark_draws_in_the_middle_in_any_language() {
        let mut d = a4(1);
        let mark = Watermark {
            text: "COPY".into(),
            ..Watermark::default()
        };
        d.watermark(&[1], &mark).unwrap();
        assert!(ink(&d, 1, 0.3, 0.3, 0.7, 0.7) > 0);
        assert_eq!(ink(&d, 1, 0.0, 0.0, 1.0, 0.15), 0);
        let arabic = Watermark {
            text: "سري للغاية".into(),
            ..Watermark::default()
        };
        let mut d = a4(1);
        d.watermark(&[1], &arabic).unwrap();
        let mut d = Document::from_bytes(d.to_bytes().unwrap()).unwrap();
        assert!(ink(&d, 1, 0.3, 0.3, 0.7, 0.7) > 0);
        let got = crate::letters(&d.page_text(1).unwrap());
        assert!(got.contains("سريللغاية"), "{got:?}");
        let chinese = Watermark {
            text: "你好".into(),
            ..Watermark::default()
        };
        assert!(d.watermark(&[1], &chinese).is_err());
    }

    #[test]
    fn pictures_to_pdf_and_back() {
        let dir = std::env::temp_dir().join(format!("hc-pdf-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wide = dir.join("wide.png");
        image::RgbImage::from_pixel(400, 200, image::Rgb([0, 0, 255]))
            .save(&wide)
            .unwrap();
        let tall = dir.join("tall.jpg");
        image::RgbImage::from_pixel(100, 300, image::Rgb([0, 255, 0]))
            .save(&tall)
            .unwrap();

        let own = Document::from_images(&[&wide, &tall], None, 0.0).unwrap();
        assert_eq!(
            own.page_size(1).unwrap(),
            PageSize {
                width: 300.0,
                height: 150.0
            }
        );
        let fitted =
            Document::from_images(&[&wide, &tall], Some(crate::pages::Paper::A4.size()), 36.0)
                .unwrap();
        let first = fitted.page_size(1).unwrap();
        assert!(
            first.width > first.height,
            "wide picture gets a landscape page"
        );
        assert!(fitted.page_size(2).unwrap().height > 800.0);

        let out = dir.join("p1.jpg");
        let (w, h) = own.page_to_image(1, 144, &out).unwrap();
        assert_eq!((w, h), (600, 300));
        let back = image::open(&out).unwrap().to_rgb8();
        let px = back.get_pixel(300, 150);
        assert!(px[2] > 200 && px[0] < 60, "{px:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flatten_runs_on_plain_pages() {
        let mut d = a4(2);
        d.flatten(&[1, 2]).unwrap();
        assert_eq!(
            Document::from_bytes(d.to_bytes().unwrap())
                .unwrap()
                .page_count(),
            2
        );
    }
}
