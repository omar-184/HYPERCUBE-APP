//! A PDF made of scanned pages: one picture filling each page.
//!
//! Pictures are written as they come, without being decoded again: JPEG
//! files go in as they are, and black & white pages go in at one bit per
//! pixel, compressed. That keeps a scan small and sharp.

use lopdf::{Dictionary, Object, Stream, dictionary};

use crate::structure::write;
use crate::{PdfError, Result};

/// A page's picture, ready to place.
#[derive(Clone, Debug)]
pub enum ScanPicture {
    /// A JPEG file.
    Jpeg {
        /// The file's bytes.
        data: Vec<u8>,
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
        /// Grey (one channel) rather than colour.
        grey: bool,
    },
    /// Rows of bits, each padded to a whole byte; 1 is white.
    Bits {
        /// The packed rows.
        data: Vec<u8>,
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
    },
}

/// One page of a scan.
#[derive(Clone, Debug)]
pub struct ScanPage {
    /// The picture, stretched over the whole page.
    pub picture: ScanPicture,
    /// Page width in points.
    pub width: f32,
    /// Page height in points.
    pub height: f32,
}

/// Writes the pages as a new PDF.
pub fn scan_pdf(pages: &[ScanPage]) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Err(PdfError::Render("no pages to write".into()));
    }
    let mut doc = lopdf::Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for page in pages {
        let image = match &page.picture {
            ScanPicture::Jpeg {
                data,
                width,
                height,
                grey,
            } => {
                let space = if *grey { "DeviceGray" } else { "DeviceRGB" };
                Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => i64::from(*width),
                        "Height" => i64::from(*height),
                        "ColorSpace" => space,
                        "BitsPerComponent" => 8,
                        "Filter" => "DCTDecode",
                    },
                    data.clone(),
                )
            }
            ScanPicture::Bits {
                data,
                width,
                height,
            } => {
                let mut s = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => i64::from(*width),
                        "Height" => i64::from(*height),
                        "ColorSpace" => "DeviceGray",
                        "BitsPerComponent" => 1,
                    },
                    data.clone(),
                );
                // Flate; a page of text shrinks to a few tens of kilobytes.
                s.compress().map_err(|e| PdfError::Render(e.to_string()))?;
                s
            }
        };
        let image_id = doc.add_object(image);
        let draw = format!(
            "q {:.2} 0 0 {:.2} 0 0 cm /Im0 Do Q",
            page.width, page.height
        );
        let mut content = Stream::new(Dictionary::new(), draw.into_bytes());
        content
            .compress()
            .map_err(|e| PdfError::Render(e.to_string()))?;
        let content_id = doc.add_object(content);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(page.width), Object::Real(page.height)],
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => image_id },
            },
            "Contents" => content_id,
        });
        kids.push(Object::Reference(page_id));
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count,
        }),
    );
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog);
    write(&mut doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    #[test]
    fn pages_read_back_with_their_pictures() {
        let mut jpeg = Vec::new();
        let img =
            image::RgbImage::from_fn(60, 80, |x, _| image::Rgb([if x < 30 { 0 } else { 255 }; 3]));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&img)
            .unwrap();
        // 16 by 2 bits: left half black, right half white.
        let bits = vec![0x00, 0xFF, 0x00, 0xFF];
        let pdf = scan_pdf(&[
            ScanPage {
                picture: ScanPicture::Jpeg {
                    data: jpeg,
                    width: 60,
                    height: 80,
                    grey: false,
                },
                width: 300.0,
                height: 400.0,
            },
            ScanPage {
                picture: ScanPicture::Bits {
                    data: bits,
                    width: 16,
                    height: 2,
                },
                width: 160.0,
                height: 20.0,
            },
        ])
        .unwrap();
        let doc = Document::from_bytes(pdf).unwrap();
        assert_eq!(doc.page_count(), 2);
        let size = doc.page_size(2).unwrap();
        assert!(
            (size.width - 160.0).abs() < 0.5 && (size.height - 20.0).abs() < 0.5,
            "{size:?}"
        );
        let bmp = doc.render(2, 160).unwrap();
        let px = |x: usize| bmp.rgba[(10 * bmp.width as usize + x) * 4];
        assert!(
            px(20) < 60 && px(140) > 200,
            "left {} right {}",
            px(20),
            px(140)
        );
        let bmp = doc.render(1, 300).unwrap();
        let px = |x: usize| bmp.rgba[(200 * bmp.width as usize + x) * 4];
        assert!(px(50) < 60 && px(250) > 200);
    }
}
