//! Marking up pages: overlaying another PDF, signing, blackening areas
//! (redaction), comments, and comparing two files.
//!
//! Places on a page are given as an [`Area`]: fractions of the page as the
//! reader sees it, measured from its top-left corner, so the same numbers
//! work on turned pages and in right-to-left interfaces alike.

use image::{DynamicImage, Rgba, RgbaImage};
use pdfium_render::prelude::*;

use crate::{Bitmap, Document, PdfError, Result, pdfium};

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// A box on a page, in fractions (0 to 1) of the page as the reader sees
/// it, from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// Page, from 1.
    pub page: usize,
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Area {
    /// The area clipped to the page; `None` when nothing of it is left.
    pub(crate) fn clipped(self) -> Option<Area> {
        let x0 = self.x.clamp(0.0, 1.0);
        let y0 = self.y.clamp(0.0, 1.0);
        let x1 = (self.x + self.w).clamp(0.0, 1.0);
        let y1 = (self.y + self.h).clamp(0.0, 1.0);
        (x1 > x0 && y1 > y0).then_some(Area {
            page: self.page,
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// Reads "PAGE:X,Y,W,H" with fractions or percentages ("2:10%,80%,30%,8%").
    pub fn parse(text: &str) -> std::result::Result<Area, String> {
        let bad = || format!("`{text}`: write an area as PAGE:X,Y,W,H, e.g. 1:0.6,0.85,0.3,0.08");
        let (page, rest) = text.split_once(':').ok_or_else(bad)?;
        let page: usize = page.trim().parse().map_err(|_| bad())?;
        let v: Vec<f32> = rest
            .split(',')
            .map(|s| {
                let s = s.trim();
                match s.strip_suffix('%') {
                    Some(p) => p.trim().parse::<f32>().map(|n| n / 100.0),
                    None => s.parse::<f32>(),
                }
            })
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| bad())?;
        match v.as_slice() {
            [x, y, w, h] if page > 0 && *w > 0.0 && *h > 0.0 => Ok(Area {
                page,
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            }),
            _ => Err(bad()),
        }
    }
}

/// The visible frame of a page: its box and its turn (as in `edit`).
pub(crate) struct Frame {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
    turn: i32,
}

impl Frame {
    /// A frame from a page box (left, bottom, width, height) and its turn
    /// in degrees (0, 90, 180 or 270).
    pub(crate) fn new(left: f32, bottom: f32, width: f32, height: f32, turn: i32) -> Frame {
        Frame {
            left,
            bottom,
            width,
            height,
            turn: turn.rem_euclid(360) / 90 * 90,
        }
    }

    /// The page's turn in degrees.
    pub(crate) fn turn(&self) -> i32 {
        self.turn
    }

    /// An area as [left, bottom, right, top] in page space.
    pub(crate) fn corners(&self, a: &Area) -> [f32; 4] {
        let (vw, vh) = self.visible();
        let (x0, y0) = self.to_page(a.x * vw, vh - (a.y + a.h) * vh);
        let (x1, y1) = self.to_page((a.x + a.w) * vw, vh - a.y * vh);
        [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
    }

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

    pub(crate) fn visible(&self) -> (f32, f32) {
        if self.turn % 180 == 0 {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        }
    }

    /// A visible point (from the bottom left) in page space.
    pub(crate) fn to_page(&self, u: f32, v: f32) -> (f32, f32) {
        let (dx, dy) = match self.turn {
            90 => (self.width - v, u),
            180 => (self.width - u, self.height - v),
            270 => (v, self.height - u),
            _ => (u, v),
        };
        (self.left + dx, self.bottom + dy)
    }

    /// An area as a rectangle in page space (for comments).
    fn rect(&self, a: &Area) -> PdfRect {
        let [l, b, r, t] = self.corners(a);
        PdfRect::new_from_values(b, l, t, r)
    }

    /// Places a written line inside `area`, upright for the reader: from
    /// the area's start edge (the right edge for right-to-left lines), or
    /// centred. `h` is the line's height above its baseline.
    pub(crate) fn place_line(
        &self,
        line: &mut crate::writing::Line,
        h: f32,
        a: &Area,
        centred: bool,
    ) -> Result<()> {
        let (vw, vh) = self.visible();
        let w = line.width;
        let u = if centred {
            (a.x + a.w / 2.0) * vw
        } else if line.rtl {
            (a.x + a.w) * vw - w / 2.0
        } else {
            a.x * vw + w / 2.0
        };
        let (x, y) = self.to_page(u, vh - (a.y + a.h / 2.0) * vh);
        line.centre_at(h, self.turn as f32, x, y)
    }

    /// Moves an object of size (w, h) drawn at the origin so that, as the
    /// reader sees it, it fills `area` upright.
    fn place(&self, obj: &mut PdfPageObject, w: f32, h: f32, a: &Area) -> Result<()> {
        let (vw, vh) = self.visible();
        let (u, v) = ((a.x + a.w / 2.0) * vw, vh - (a.y + a.h / 2.0) * vh);
        let (x, y) = self.to_page(u, v);
        obj.translate(PdfPoints::new(-w / 2.0), PdfPoints::new(-h / 2.0))
            .map_err(engine)?;
        obj.rotate_counter_clockwise_degrees(self.turn as f32)
            .map_err(engine)?;
        obj.translate(PdfPoints::new(x), PdfPoints::new(y))
            .map_err(engine)?;
        Ok(())
    }
}

/// Size, in points, of something `ratio` (width / height) wide fitted
/// inside the area, as the reader sees it.
fn fit(frame: &Frame, a: &Area, ratio: f32) -> (f32, f32) {
    let (vw, vh) = frame.visible();
    let (bw, bh) = (a.w * vw, a.h * vh);
    if bw / bh > ratio {
        (bh * ratio, bh)
    } else {
        (bw, bw / ratio)
    }
}

/// A kind of comment.
#[derive(Debug, Clone, PartialEq)]
pub enum Comment {
    /// A see-through yellow mark over the area.
    Highlight,
    /// A line under the area.
    Underline,
    /// A line through the area.
    StrikeOut,
    /// A rectangle around the area.
    Rectangle,
    /// A note icon at the area's top-left; the text opens in a pop-up.
    Note(String),
    /// Text written in a box, in any mix of Latin and Arabic.
    Text(String),
}

/// How [`Document::text_look`] lays text out.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Look {
    /// Text size; `None` to fit the box.
    pub size: Option<f32>,
    /// One line, in the middle of the box's height.
    pub one_line: bool,
    /// Where lines go side to side; `None` follows each line's direction.
    pub align: Option<Align>,
    /// A box drawn first: its fill and its edge colours, if any.
    pub frame: Option<(Option<PdfColor>, Option<PdfColor>)>,
    /// Degrees the page is turned for the reader (0, 90, 180 or 270), so
    /// the text reads upright.
    pub turn: i32,
}

/// Side-to-side placement of text in a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    /// Left for left-to-right text, right for right-to-left text.
    Start,
    Centre,
    /// The right side.
    End,
}

/// A comment found on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Page, from 1.
    pub page: usize,
    /// What kind ("Highlight", "Text", ...).
    pub kind: String,
    /// The comment's text, if it has one.
    pub text: String,
}

/// Points of a drawn signature, each stroke a list of (x, y) in fractions
/// of the drawing box.
pub type Strokes = Vec<Vec<(f32, f32)>>;

/// Draws strokes as black ink on a transparent picture `width` pixels wide
/// (height from `ratio` = width / height), with round pen ends.
pub fn draw_strokes(strokes: &Strokes, width: u32, ratio: f32) -> RgbaImage {
    let width = width.clamp(16, 4000);
    let height = ((width as f32 / ratio.max(0.05)).round() as u32).clamp(8, 4000);
    let mut img = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 0]));
    let pen = (width as f32 / 160.0).max(1.5);
    let mut dot = |cx: f32, cy: f32| {
        let r = pen;
        let (x0, x1) = ((cx - r - 1.0).max(0.0) as u32, (cx + r + 1.0) as u32);
        let (y0, y1) = ((cy - r - 1.0).max(0.0) as u32, (cy + r + 1.0) as u32);
        for y in y0..=y1.min(height - 1) {
            for x in x0..=x1.min(width - 1) {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                // Soft edge, one pixel wide.
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let px = img.get_pixel_mut(x, y);
                    let a = (cover * 255.0) as u8;
                    if a > px[3] {
                        *px = Rgba([10, 20, 60, a]);
                    }
                }
            }
        }
    };
    for stroke in strokes {
        let pts: Vec<(f32, f32)> = stroke
            .iter()
            .map(|&(x, y)| (x * width as f32, y * height as f32))
            .collect();
        if let [only] = pts.as_slice() {
            dot(only.0, only.1);
        }
        for pair in pts.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let steps = ((bx - ax).hypot(by - ay) / (pen * 0.4)).ceil().max(1.0) as usize;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                dot(ax + (bx - ax) * t, ay + (by - ay) * t);
            }
        }
    }
    img
}

/// Fits strokes drawn on a pad `ratio` times as wide as tall to their own
/// outline (with a little room for the pen), returning the new strokes and
/// the outline's ratio; `None` when nothing was drawn.
pub fn trim_strokes(strokes: &Strokes, ratio: f32) -> Option<(Strokes, f32)> {
    let points = strokes.iter().flatten();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x0 > x1 {
        return None;
    }
    let ratio = ratio.max(0.05);
    // Room for the pen, in pad heights, on every side.
    let pad = 0.04;
    let (w, h) = ((x1 - x0) * ratio + 2.0 * pad, (y1 - y0) + 2.0 * pad);
    let out = strokes
        .iter()
        .map(|s| {
            s.iter()
                .map(|&(x, y)| (((x - x0) * ratio + pad) / w, (y - y0 + pad) / h))
                .collect()
        })
        .collect();
    Some((out, w / h))
}

impl Document {
    /// Draws page `stamp_page` of `stamp` on the given pages, scaled to fit
    /// each page and centred. With `under`, it goes beneath the page's own
    /// drawing (a letterhead); otherwise on top (a stamp).
    pub fn overlay(
        &mut self,
        stamp: &Document,
        stamp_page: usize,
        pages: &[usize],
        under: bool,
    ) -> Result<()> {
        let size = stamp.page_size(stamp_page)?;
        // `objects_mut` hands out the document's own lifetime, which
        // copying into another document needs; nothing is changed.
        let mut source = stamp.page(stamp_page)?;
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let mut page = self.page(n)?;
            let frame = Frame::of(&page)?;
            let mut obj = source
                .objects_mut()
                .copy_into_x_object_form_object(&mut self.doc)
                .map_err(engine)?;
            let (vw, vh) = frame.visible();
            let scale = (vw / size.width).min(vh / size.height);
            obj.scale(scale, scale).map_err(engine)?;
            let whole = Area {
                page: n,
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            };
            frame.place(&mut obj, size.width * scale, size.height * scale, &whole)?;
            if under {
                page.objects_mut()
                    .insert_object_at_index(0, obj)
                    .map_err(engine)?;
            } else {
                page.objects_mut().add_object(obj).map_err(engine)?;
            }
        }
        drop(source);
        if pages.len() > 1 {
            self.keep_once()?;
        }
        Ok(())
    }

    /// Places a picture (a signature, a stamp) inside `area`, keeping its
    /// proportions.
    pub fn place_image(&mut self, picture: &DynamicImage, area: Area) -> Result<()> {
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Invalid("the area is off the page".into()))?;
        let mut page = self.page(area.page)?;
        let frame = Frame::of(&page)?;
        let ratio = picture.width() as f32 / picture.height().max(1) as f32;
        let (w, h) = fit(&frame, &area, ratio);
        let img = PdfPageImageObject::new_with_size(
            &self.doc,
            picture,
            PdfPoints::new(w),
            PdfPoints::new(h),
        )
        .map_err(engine)?;
        let mut obj = PdfPageObject::from(img);
        frame.place(&mut obj, w, h, &area)?;
        page.objects_mut().add_object(obj).map_err(engine)?;
        Ok(())
    }

    /// Places a picture file (PNG, JPEG, ...) inside `area`.
    pub fn place_image_file(&mut self, file: &std::path::Path, area: Area) -> Result<()> {
        let picture = std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|data| crate::edit::upright(&data).map_err(|e| e.to_string()))
            .map_err(|e| PdfError::Open(format!("{}: {e}", file.display())))?;
        self.place_image(&picture, area)
    }

    /// Places a drawn signature inside `area`, keeping its shape. The
    /// strokes are fractions of the drawing pad, which was `ratio` times as
    /// wide as tall; the ink is trimmed to its own outline first.
    pub fn place_strokes(&mut self, strokes: &Strokes, ratio: f32, area: Area) -> Result<()> {
        let (trimmed, ratio) = trim_strokes(strokes, ratio)
            .ok_or_else(|| PdfError::Invalid("draw a signature first".into()))?;
        let picture = DynamicImage::ImageRgba8(draw_strokes(&trimmed, 900, ratio));
        self.place_image(&picture, area)
    }

    /// Writes a typed signature inside `area`, as large as fits: Latin
    /// letters in a handwriting-like italic, Arabic in the bundled font.
    pub fn place_typed_signature(&mut self, name: &str, area: Area) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PdfError::Invalid("type a name to sign with".into()));
        }
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Invalid("the area is off the page".into()))?;
        let font = self.doc.fonts_mut().times_italic();
        let color = PdfColor::new(10, 20, 60, 255);
        let mut page = self.page(area.page)?;
        let frame = Frame::of(&page)?;
        let (vw, vh) = frame.visible();
        // Measure at 100 points, then size to fit the box.
        let probe = self.write_line(&mut page, name, 100.0, font, color)?;
        let pw = probe.width.max(1.0);
        for o in probe.objects {
            page.objects_mut().remove_object(o).map_err(engine)?;
        }
        let size = (100.0 * area.w * vw / pw)
            .min(area.h * vh / 1.1)
            .clamp(4.0, 400.0);
        let mut line = self.write_line(&mut page, name, size, font, color)?;
        frame.place_line(&mut line, size * 0.7, &area, true)
    }

    /// Blackens the areas so that nothing under them survives: each page
    /// with an area is redrawn as a picture at `dpi` with black boxes
    /// burned in, then replaces the original page. Text elsewhere on those
    /// pages can no longer be selected; other pages are untouched.
    ///
    /// What the rest of the file says about those pages goes too: their
    /// form values, the words of their bookmarks, the title and author,
    /// and the tag tree.
    pub fn redact(&mut self, areas: &[Area], dpi: u32) -> Result<usize> {
        let mut pages: Vec<usize> = areas.iter().map(|a| a.page).collect();
        pages.sort_unstable();
        pages.dedup();
        let dpi = dpi.clamp(72, 600);
        if pages.is_empty() {
            return Ok(0);
        }
        let gone = crate::scrub::page_ids(self, &pages)?;
        let mut hidden = String::new();
        for a in areas.iter().filter_map(|a| a.clipped()) {
            let page = self.page(a.page)?;
            let under = Frame::of(&page)?.rect(&a);
            hidden.push_str(&page.text().map_err(engine)?.inside_rect(under));
            hidden.push('\n');
        }
        for &n in &pages {
            let size = self.page_size(n)?;
            let turned = self.rotation(n)? % 180 != 0;
            let (vw, vh) = if turned {
                (size.height, size.width)
            } else {
                (size.width, size.height)
            };
            let px = (vw / 72.0 * dpi as f32).round() as u32;
            let Bitmap {
                width,
                height,
                mut rgba,
            } = self.render(n, px)?;
            for a in areas
                .iter()
                .filter(|a| a.page == n)
                .filter_map(|a| a.clipped())
            {
                let (x0, y0) = ((a.x * width as f32) as u32, (a.y * height as f32) as u32);
                let x1 = ((a.x + a.w) * width as f32).ceil().min(width as f32) as u32;
                let y1 = ((a.y + a.h) * height as f32).ceil().min(height as f32) as u32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = ((y * width + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
                    }
                }
            }
            let picture = DynamicImage::ImageRgba8(
                RgbaImage::from_raw(width, height, rgba)
                    .ok_or_else(|| PdfError::Render("bad page picture".into()))?,
            )
            .to_rgb8();
            let index = i32::try_from(n - 1).map_err(|_| PdfError::NoSuchPage {
                page: n,
                pages: self.page_count(),
            })?;
            let mut fresh = self
                .doc
                .pages_mut()
                .create_page_at_index(
                    PdfPagePaperSize::Custom(PdfPoints::new(vw), PdfPoints::new(vh)),
                    index,
                )
                .map_err(engine)?;
            fresh
                .objects_mut()
                .create_image_object(
                    PdfPoints::ZERO,
                    PdfPoints::ZERO,
                    &DynamicImage::ImageRgb8(picture),
                    Some(PdfPoints::new(vw)),
                    Some(PdfPoints::new(vh)),
                )
                .map_err(engine)?;
            drop(fresh);
            self.doc
                .pages()
                .get(index + 1)
                .map_err(engine)?
                .delete()
                .map_err(engine)?;
        }
        let clean = crate::scrub::scrub(self.to_bytes()?, &gone, &hidden)?;
        *self = Document::from_bytes(clean)?;
        Ok(pages.len())
    }

    /// Adds a comment over `area`.
    pub fn comment(&mut self, area: Area, comment: &Comment, color: [u8; 3]) -> Result<()> {
        let area = area
            .clipped()
            .ok_or_else(|| PdfError::Invalid("the area is off the page".into()))?;
        let mut page = self.page(area.page)?;
        let frame = Frame::of(&page)?;
        let rect = frame.rect(&area);
        let [r, g, b] = color;
        // Readers expect top-left, top-right, bottom-left, bottom-right.
        let (l, t, r_, b_) = (
            rect.left().value,
            rect.top().value,
            rect.right().value,
            rect.bottom().value,
        );
        let quad = PdfQuadPoints::new_from_values(l, t, r_, t, l, b_, r_, b_);
        let notes = page.annotations_mut();
        match comment {
            Comment::Highlight => {
                let mut a = notes.create_highlight_annotation().map_err(engine)?;
                a.set_bounds(rect).map_err(engine)?;
                a.attachment_points_mut()
                    .create_attachment_point_at_end(quad)
                    .map_err(engine)?;
                a.set_stroke_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
            Comment::Underline => {
                let mut a = notes.create_underline_annotation().map_err(engine)?;
                a.set_bounds(rect).map_err(engine)?;
                a.attachment_points_mut()
                    .create_attachment_point_at_end(quad)
                    .map_err(engine)?;
                a.set_stroke_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
            Comment::StrikeOut => {
                let mut a = notes.create_strikeout_annotation().map_err(engine)?;
                a.set_bounds(rect).map_err(engine)?;
                a.attachment_points_mut()
                    .create_attachment_point_at_end(quad)
                    .map_err(engine)?;
                a.set_stroke_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
            Comment::Rectangle => {
                let mut a = notes.create_square_annotation().map_err(engine)?;
                a.set_bounds(rect).map_err(engine)?;
                a.set_stroke_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
            Comment::Note(text) => {
                let mut a = notes.create_text_annotation(text).map_err(engine)?;
                let (x, y) = (rect.left().value, rect.top().value);
                a.set_bounds(PdfRect::new_from_values(y - 20.0, x, y, x + 20.0))
                    .map_err(engine)?;
                a.set_fill_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
            Comment::Text(text) if !crate::edit::standard_font_can_write(text) => {
                // Readers draw a text box with a built-in font, which has
                // no Arabic; this one is drawn here, joined, and kept.
                drop(page);
                let look = Look {
                    turn: frame.turn,
                    ..Look::default()
                };
                return self.drawn_text_box(
                    area.page,
                    rect,
                    text,
                    PdfColor::new(r, g, b, 255),
                    look,
                );
            }
            Comment::Text(text) => {
                let mut a = notes.create_free_text_annotation(text).map_err(engine)?;
                a.set_bounds(rect).map_err(engine)?;
                a.set_stroke_color(PdfColor::new(r, g, b, 255))
                    .map_err(engine)?;
            }
        }
        Ok(())
    }

    /// Draws `text` inside `rect` of `page` (from 1) as the appearance of a
    /// new stamp annotation, wrapped and made smaller until it fits, lines
    /// that read right to left set to the right. Returns the mark left in
    /// the annotation's author entry (`/T`) to find it by.
    pub(crate) fn text_look(
        &mut self,
        page: usize,
        rect: PdfRect,
        text: &str,
        color: PdfColor,
        look: Look,
    ) -> Result<String> {
        const PAD: f32 = 3.0;
        let latin = self.doc.fonts_mut().helvetica();
        // Laid out in the box as the reader sees it (turned with the page),
        // from its bottom-left corner, then turned onto the page.
        let turn = look.turn.rem_euclid(360);
        let (bw, bh) = if turn == 90 || turn == 270 {
            (rect.height().value, rect.width().value)
        } else {
            (rect.width().value, rect.height().value)
        };
        let (w, h) = (bw - 2.0 * PAD, bh - 2.0 * PAD);
        let mut size = look.size.unwrap_or(if look.one_line {
            (h * 0.75).min(12.0)
        } else {
            12.0
        });
        let lines = loop {
            let lines = if look.one_line {
                vec![text.lines().collect::<Vec<_>>().join(" ")]
            } else {
                self.wrap(text, size, latin, w)?
            };
            let fits = if look.one_line {
                self.measure(&lines[0], size, latin)? <= w
            } else {
                lines.len() as f32 * size * 1.2 <= h
            };
            if fits || look.size.is_some() || size <= if look.one_line { 4.0 } else { 6.0 } {
                break lines;
            }
            size -= 0.5;
        };
        let mut built = Vec::new();
        if let Some((fill, edge)) = look.frame
            && (fill.is_some() || edge.is_some())
        {
            // The edge is drawn inside the box, a point wide.
            let inner = PdfRect::new_from_values(0.5, 0.5, bh - 0.5, bw - 0.5);
            let path = PdfPagePathObject::new_rect(
                &self.doc,
                inner,
                edge,
                edge.map(|_| PdfPoints::new(1.0)),
                fill,
            )
            .map_err(engine)?;
            built.push(PdfPageObject::from(path));
        }
        for (i, l) in lines.iter().enumerate() {
            if l.is_empty() {
                continue;
            }
            let mut line = self.build_line(l, size, latin, color)?;
            let x = match look.align {
                Some(Align::Centre) => (bw - line.width) / 2.0,
                Some(Align::End) => bw - PAD - line.width,
                Some(Align::Start) if !line.rtl => PAD,
                _ if line.rtl => bw - PAD - line.width,
                _ => PAD,
            };
            let y = if look.one_line {
                (bh - size * 0.7) / 2.0
            } else {
                bh - PAD - size * 0.95 - i as f32 * size * 1.2
            };
            line.each(|o| o.translate(PdfPoints::new(x), PdfPoints::new(y)))?;
            built.extend(line.objects);
        }
        let (tx, ty) = match turn {
            90 => (rect.right().value, rect.bottom().value),
            180 => (rect.right().value, rect.top().value),
            270 => (rect.left().value, rect.top().value),
            _ => (rect.left().value, rect.bottom().value),
        };
        for o in &mut built {
            if turn != 0 {
                o.rotate_counter_clockwise_degrees(turn as f32)
                    .map_err(engine)?;
            }
            o.translate(PdfPoints::new(tx), PdfPoints::new(ty))
                .map_err(engine)?;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("hc-text-{}-{n}", std::process::id());
        let mut pg = self.page(page)?;
        let mut a = pg
            .annotations_mut()
            .create_stamp_annotation()
            .map_err(engine)?;
        a.set_bounds(rect).map_err(engine)?;
        a.set_contents(text).map_err(engine)?;
        // Marked by its author entry until the file is tidied after.
        a.set_creator(&name).map_err(engine)?;
        for o in built {
            a.objects_mut().add_object(o).map_err(engine)?;
        }
        Ok(name)
    }

    /// A text box comment drawn here (see [`Document::text_look`]): made as
    /// a stamp, which can hold drawn letters, then turned into a text box.
    fn drawn_text_box(
        &mut self,
        page: usize,
        rect: PdfRect,
        text: &str,
        color: PdfColor,
        look: Look,
    ) -> Result<()> {
        let name = self.text_look(page, rect, text, color, look)?;
        let bytes = self.to_bytes()?;
        let mut doc = crate::structure::load(&bytes)?;
        let ids: Vec<lopdf::ObjectId> = doc
            .objects
            .iter()
            .filter(|(_, o)| {
                o.as_dict()
                    .ok()
                    .and_then(|d| d.get(b"T").ok())
                    .and_then(|n| n.as_str().ok())
                    .is_some_and(|n| n == name.as_bytes())
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Ok(d) = doc.get_object_mut(id).and_then(lopdf::Object::as_dict_mut) {
                d.set("Subtype", lopdf::Object::Name(b"FreeText".to_vec()));
                d.set("DA", lopdf::Object::string_literal("/Helv 12 Tf 0 g"));
                d.remove(b"Name");
                d.remove(b"T");
            }
        }
        *self = Document::from_bytes(crate::structure::write(&mut doc)?)?;
        Ok(())
    }

    /// The comments on the given pages.
    pub fn comments(&self, pages: &[usize]) -> Result<Vec<Found>> {
        let mut out = Vec::new();
        for (i, &n) in pages.iter().enumerate() {
            crate::step(i, pages.len())?;
            let page = self.page(n)?;
            for a in page.annotations().iter() {
                let kind = format!("{:?}", a.annotation_type());
                if matches!(kind.as_str(), "Popup" | "Link" | "Widget" | "XfaWidget") {
                    continue;
                }
                out.push(Found {
                    page: n,
                    kind,
                    text: a.contents().unwrap_or_default(),
                });
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------- compare

/// What [`compare`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// Pages (from 1) that look different, whose text differs, or that
    /// exist in only one file.
    pub changed: Vec<usize>,
    /// Lines of text in the first file and not the second ("- ...") and the
    /// other way round ("+ ..."), per page.
    pub text: Vec<(usize, Vec<String>)>,
}

/// Width in pixels pages are drawn at for comparing: enough for a full
/// stop and a comma to differ.
const COMPARE_WIDTH: u32 = 1800;
/// Size of the squares changes are counted in.
const CELL: u32 = 24;
/// How much darker or lighter a pixel must be than everything next to its
/// place on the other page to count as changed.
const TELLING: u32 = 70;

/// Line differences between two texts, as "- old" and "+ new" lines.
pub fn text_changes(a: &str, b: &str) -> Vec<String> {
    let a: Vec<&str> = a.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let b: Vec<&str> = b.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    // Longest common subsequence of lines.
    let (n, m) = (a.len(), b.len());
    let mut len = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[i][j] = if a[i] == b[j] {
                len[i + 1][j + 1] + 1
            } else {
                len[i + 1][j].max(len[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || len[i][j + 1] >= len[i + 1][j]) {
            out.push(format!("+ {}", b[j]));
            j += 1;
        } else {
            out.push(format!("- {}", a[i]));
            i += 1;
        }
    }
    out
}

fn luma(p: [u8; 4]) -> u32 {
    (p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10
}

fn blank_bitmap(width: u32, height: u32) -> Bitmap {
    Bitmap {
        width,
        height,
        rgba: vec![255; (width * height * 4) as usize],
    }
}

/// Puts two drawn pages side by side, with changed squares outlined in red
/// on both. Returns the picture and whether anything changed.
fn side_by_side(a: &Bitmap, b: &Bitmap) -> (RgbaImage, bool) {
    let gap = 48;
    let height = a.height.max(b.height);
    let mut out =
        RgbaImage::from_pixel(a.width + gap + b.width, height, Rgba([230, 230, 235, 255]));
    let pixel = |bm: &Bitmap, x: u32, y: u32| -> [u8; 4] {
        if x < bm.width && y < bm.height {
            let i = ((y * bm.width + x) * 4) as usize;
            [bm.rgba[i], bm.rgba[i + 1], bm.rgba[i + 2], 255]
        } else {
            [255, 255, 255, 255]
        }
    };
    for y in 0..a.height {
        for x in 0..a.width {
            out.put_pixel(x, y, Rgba(pixel(a, x, y)));
        }
    }
    for y in 0..b.height {
        for x in 0..b.width {
            out.put_pixel(a.width + gap + x, y, Rgba(pixel(b, x, y)));
        }
    }
    let width = a.width.max(b.width);
    let mut changed = false;
    // A pixel is new when nothing within one pixel of its place on the
    // other page is as dark (or as light): the same text drawn a little
    // differently (smoothing, half a pixel over) is not a change, but one
    // digit for another is.
    let shade = |bm: &Bitmap| -> Vec<u8> {
        (0..width * height)
            .map(|i| luma(pixel(bm, i % width, i / width)) as u8)
            .collect()
    };
    let (la, lb) = (shade(a), shade(b));
    let new_in = |from: &[u8], other: &[u8], x: u32, y: u32| {
        let v = from[(y * width + x) as usize] as u32;
        if v.abs_diff(other[(y * width + x) as usize] as u32) <= TELLING {
            return false;
        }
        let (mut least, mut most) = (255u32, 0u32);
        for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let o = other[(ny * width + nx) as usize] as u32;
                (least, most) = (least.min(o), most.max(o));
            }
        }
        v + TELLING < least || v > most + TELLING
    };
    for cy in (0..height).step_by(CELL as usize) {
        for cx in (0..width).step_by(CELL as usize) {
            let mut new = 0;
            for y in cy..(cy + CELL).min(height) {
                for x in cx..(cx + CELL).min(width) {
                    if new_in(&la, &lb, x, y) || new_in(&lb, &la, x, y) {
                        new += 1;
                    }
                }
            }
            if new < 3 {
                continue;
            }
            changed = true;
            for offset in [0, a.width + gap] {
                for y in cy..(cy + CELL).min(height) {
                    for x in cx..(cx + CELL).min(width) {
                        let edge = y < cy + 2
                            || x < cx + 2
                            || y + 2 >= (cy + CELL).min(height)
                            || x + 2 >= (cx + CELL).min(width);
                        let p = out.get_pixel_mut(offset + x, y);
                        if edge {
                            *p = Rgba([230, 30, 30, 255]);
                        } else {
                            // Tint the inside pink.
                            p[1] = (p[1] as u16 * 3 / 4) as u8;
                            p[2] = (p[2] as u16 * 3 / 4) as u8;
                        }
                    }
                }
            }
        }
    }
    (out, changed)
}

/// Compares two files page by page. The result is a PDF with one sheet per
/// page: the first file on the left, the second on the right, changed
/// areas outlined in red on both; plus the text lines that differ.
pub fn compare(a: &Document, b: &Document) -> Result<(Document, Comparison)> {
    let pages = a.page_count().max(b.page_count());
    let mut out = pdfium()?.create_new_pdf().map_err(engine)?;
    let mut result = Comparison {
        changed: Vec::new(),
        text: Vec::new(),
    };
    for n in 1..=pages {
        crate::step(n - 1, pages)?;
        let draw = |d: &Document| -> Result<Option<Bitmap>> {
            if n <= d.page_count() {
                d.render(n, COMPARE_WIDTH).map(Some)
            } else {
                Ok(None)
            }
        };
        let (pa, pb) = (draw(a)?, draw(b)?);
        let missing = pa.is_none() || pb.is_none();
        let height = pa
            .as_ref()
            .or(pb.as_ref())
            .map_or(COMPARE_WIDTH * 4 / 3, |p| p.height);
        let pa = pa.unwrap_or_else(|| blank_bitmap(COMPARE_WIDTH, height));
        let pb = pb.unwrap_or_else(|| blank_bitmap(COMPARE_WIDTH, height));
        let (sheet, changed) = side_by_side(&pa, &pb);
        let text_of = |d: &Document| {
            if n <= d.page_count() {
                d.page_text(n).unwrap_or_default()
            } else {
                String::new()
            }
        };
        let lines = text_changes(&text_of(a), &text_of(b));
        if changed || missing || !lines.is_empty() {
            result.changed.push(n);
        }
        if !lines.is_empty() {
            result.text.push((n, lines));
        }
        // Kept at half the pixels, half a point each: the two pages side by
        // side at about their own size.
        let sheet = image::imageops::thumbnail(&sheet, sheet.width() / 2, sheet.height() / 2);
        let (w, h) = (sheet.width() as f32 * 0.5, sheet.height() as f32 * 0.5);
        let mut page = out
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::Custom(
                PdfPoints::new(w),
                PdfPoints::new(h),
            ))
            .map_err(engine)?;
        page.objects_mut()
            .create_image_object(
                PdfPoints::ZERO,
                PdfPoints::ZERO,
                &DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(sheet).to_rgb8()),
                Some(PdfPoints::new(w)),
                Some(PdfPoints::new(h)),
            )
            .map_err(engine)?;
    }
    Ok((Document::from(out), result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_parse_and_clip() {
        let a = Area::parse("2:10%,80%,30%,8%").unwrap();
        assert_eq!(a.page, 2);
        assert!((a.x - 0.1).abs() < 1e-6 && (a.h - 0.08).abs() < 1e-6);
        assert!(Area::parse("0:0,0,1,1").is_err());
        assert!(Area::parse("1:0,0,1").is_err());
        let c = Area {
            page: 1,
            x: 0.9,
            y: -0.1,
            w: 0.5,
            h: 0.3,
        }
        .clipped()
        .unwrap();
        assert!((c.w - 0.1).abs() < 1e-6 && (c.y - 0.0).abs() < 1e-6 && (c.h - 0.2).abs() < 1e-6);
        assert!(
            Area {
                page: 1,
                x: 2.0,
                y: 0.0,
                w: 1.0,
                h: 1.0
            }
            .clipped()
            .is_none()
        );
    }

    #[test]
    fn text_changes_list_removed_and_added_lines() {
        let a = "Title\nHb 12.0\nNa 140\n";
        let b = "Title\nHb 12.5\nNa 140\nK 4.1\n";
        assert_eq!(
            text_changes(a, b),
            vec!["+ Hb 12.5", "- Hb 12.0", "+ K 4.1"]
        );
        assert!(text_changes("same", "same").is_empty());
    }

    #[test]
    fn strokes_are_trimmed_to_their_ink() {
        let s: Strokes = vec![vec![(0.4, 0.4), (0.6, 0.6)]];
        let (t, r) = trim_strokes(&s, 3.0).unwrap();
        // 0.2 of a 3:1 pad is 0.6 heights wide, 0.2 tall, plus the pen room.
        assert!((r - (0.68 / 0.28)).abs() < 1e-3, "{r}");
        assert!(t[0][0].0 > 0.0 && t[0][1].0 < 1.0);
        assert!(trim_strokes(&vec![vec![]], 3.0).is_none());
    }

    #[test]
    fn strokes_draw_ink() {
        let strokes: Strokes = vec![vec![(0.1, 0.5), (0.9, 0.5)], vec![(0.5, 0.2)]];
        let img = draw_strokes(&strokes, 400, 4.0);
        assert_eq!((img.width(), img.height()), (400, 100));
        assert!(img.get_pixel(200, 50)[3] > 200);
        assert_eq!(img.get_pixel(200, 5)[3], 0);
        assert!(img.get_pixel(200, 20)[3] > 200, "the dot");
    }
}
