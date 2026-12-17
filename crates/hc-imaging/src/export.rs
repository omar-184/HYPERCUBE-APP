//! Getting pages ready for a PDF: their size on paper, a sensible
//! resolution, and compact encoding (JPEG for colour and grey, one bit per
//! pixel for black & white).

use image::{GrayImage, ImageEncoder, codecs::jpeg::JpegEncoder, imageops};

use crate::{Page, Scanned};

/// Resolution kept for colour and grey pages.
pub const COLOUR_DPI: f32 = 200.0;
/// Resolution kept for black & white pages (they stay sharp and small).
pub const BITS_DPI: f32 = 300.0;
/// JPEG quality for pages.
pub const QUALITY: u8 = 80;

/// A page's picture, encoded for a PDF.
#[derive(Clone, Debug)]
pub enum Encoded {
    /// A JPEG file's bytes.
    Jpeg {
        /// The JPEG file.
        data: Vec<u8>,
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
        /// One channel (grey) rather than three.
        grey: bool,
    },
    /// Rows of bits, each row padded to a whole byte; 1 is white.
    Bits {
        /// The packed rows.
        data: Vec<u8>,
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
    },
}

/// Page size in PDF points: the matched paper, or the page's own shape
/// with its long side as long as A4's.
pub fn page_points(s: &Scanned) -> (f32, f32) {
    if let Some(p) = s.paper {
        return p.points();
    }
    let (w, h) = s.page.size();
    let long = 297.0 * 72.0 / 25.4;
    let scale = long / w.max(h) as f32;
    (w as f32 * scale, h as f32 * scale)
}

/// Makes the page no sharper than needed for `points` of paper.
pub fn fit(page: &Page, points: (f32, f32)) -> Page {
    let dpi = match page {
        Page::Bits(_) => BITS_DPI,
        _ => COLOUR_DPI,
    };
    let (w, h) = page.size();
    let want_w = (points.0 / 72.0 * dpi).round() as u32;
    if w <= want_w || want_w == 0 {
        return page.clone();
    }
    let want_h = ((h as f32) * want_w as f32 / w as f32).round().max(1.0) as u32;
    let filter = imageops::FilterType::Triangle;
    match page {
        Page::Colour(i) => Page::Colour(imageops::resize(i, want_w, want_h, filter)),
        Page::Grey(i) => Page::Grey(imageops::resize(i, want_w, want_h, filter)),
        Page::Bits(i) => {
            let g = imageops::resize(i, want_w, want_h, filter);
            Page::Bits(GrayImage::from_fn(want_w, want_h, |x, y| {
                image::Luma([if g.get_pixel(x, y)[0] < 128 { 0 } else { 255 }])
            }))
        }
    }
}

/// The page as a JPEG file (black & white pages as grey).
pub fn jpeg(page: &Page, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let enc = JpegEncoder::new_with_quality(&mut out, quality);
    let res = match page {
        Page::Colour(i) => {
            enc.write_image(i, i.width(), i.height(), image::ExtendedColorType::Rgb8)
        }
        Page::Grey(i) | Page::Bits(i) => {
            enc.write_image(i, i.width(), i.height(), image::ExtendedColorType::L8)
        }
    };
    // Encoding into memory only fails on a zero-sized page.
    if res.is_err() {
        out.clear();
    }
    out
}

/// Encodes the page for a PDF.
pub fn encode(page: &Page) -> Encoded {
    let (width, height) = page.size();
    match page {
        Page::Bits(i) => {
            let row = width.div_ceil(8) as usize;
            let mut data = vec![0u8; row * height as usize];
            for (x, y, p) in i.enumerate_pixels() {
                if p[0] >= 128 {
                    data[y as usize * row + (x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
            Encoded::Bits {
                data,
                width,
                height,
            }
        }
        _ => Encoded::Jpeg {
            data: jpeg(page, QUALITY),
            width,
            height,
            grey: matches!(page, Page::Grey(_)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_pack_white_as_one() {
        let img = GrayImage::from_fn(10, 2, |x, _| image::Luma([if x < 3 { 0 } else { 255 }]));
        let Encoded::Bits { data, width, .. } = encode(&Page::Bits(img)) else {
            panic!("bits expected");
        };
        assert_eq!(width, 10);
        assert_eq!(
            data,
            vec![0b0001_1111, 0b1100_0000, 0b0001_1111, 0b1100_0000]
        );
    }

    #[test]
    fn big_pages_are_brought_down_to_the_resolution() {
        let page = Page::Colour(image::RgbImage::new(4000, 5656));
        let a4 = crate::Paper::A4.points();
        let fitted = fit(&page, a4);
        assert_eq!(fitted.size().0, (a4.0 / 72.0 * COLOUR_DPI).round() as u32);
        let small = Page::Colour(image::RgbImage::new(800, 1131));
        assert_eq!(fit(&small, a4).size(), (800, 1131));
    }
}
