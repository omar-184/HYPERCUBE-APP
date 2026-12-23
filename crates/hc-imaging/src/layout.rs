//! Putting scanned pages on paper: an ID card's front and back on one A4
//! page at their real size.

use image::{GrayImage, Luma, Rgb, RgbImage, imageops};

use crate::export::COLOUR_DPI;
use crate::warp::Paper;
use crate::{Page, Quad, Scanned};

fn px(mm: f32) -> u32 {
    (mm / 25.4 * COLOUR_DPI).round() as u32
}

/// The card lying across, at the card's real size (fitted inside it if
/// its shape is a little off).
fn card(page: &Page) -> RgbImage {
    let mut img = page.to_dynamic().to_rgb8();
    if img.height() > img.width() {
        img = imageops::rotate90(&img);
    }
    let (cw, ch) = (px(Paper::ID_CARD.width_mm), px(Paper::ID_CARD.height_mm));
    let k = (cw as f32 / img.width() as f32).min(ch as f32 / img.height() as f32);
    let (w, h) = (
        ((img.width() as f32 * k).round() as u32).clamp(1, cw),
        ((img.height() as f32 * k).round() as u32).clamp(1, ch),
    );
    imageops::resize(&img, w, h, imageops::FilterType::CatmullRom)
}

/// The front (and the back, if given) of an ID card, each at its real
/// size (85.6 × 54 mm), one above the other on a white A4 page. Grey and
/// black & white sides give a grey page.
pub fn id_card(front: &Page, back: Option<&Page>) -> Scanned {
    let (sw, sh) = (px(Paper::A4.width_mm), px(Paper::A4.height_mm));
    let mut sheet = RgbImage::from_pixel(sw, sh, Rgb([255, 255, 255]));
    let sides: Vec<&Page> = std::iter::once(front).chain(back).collect();
    // Upper card centred on the first third, lower on the second.
    for (i, side) in sides.iter().enumerate() {
        let c = card(side);
        let x = (sw - c.width()) / 2;
        let centre = sh * (i as u32 + 1) / 3;
        let y = centre.saturating_sub(c.height() / 2);
        imageops::replace(&mut sheet, &c, x as i64, y as i64);
    }
    let colour = sides.iter().any(|p| matches!(p, Page::Colour(_)));
    let page = if colour {
        Page::Colour(sheet)
    } else {
        Page::Grey(GrayImage::from_fn(sw, sh, |x, y| {
            Luma([sheet.get_pixel(x, y)[0]])
        }))
    };
    Scanned {
        page,
        corners: Quad::whole(sw, sh),
        whole: false,
        paper: Some(Paper::A4),
        tilt: 0.0,
        curved: false,
        place: crate::Place::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_at_real_size_on_a4() {
        // A tall photo of a card (turned) and a wide one.
        let front = Page::Colour(RgbImage::from_pixel(400, 640, Rgb([200, 30, 30])));
        let back = Page::Grey(GrayImage::from_pixel(1300, 820, Luma([90])));
        let done = id_card(&front, Some(&back));
        assert_eq!(done.paper, Some(Paper::A4));
        let Page::Colour(sheet) = &done.page else {
            panic!("a colour side gives a colour page")
        };
        assert_eq!(sheet.dimensions(), (1654, 2339));
        // 85.6 mm across at 200 dpi is 674 px: measure the red card's row.
        let row = sheet.height() / 3;
        let red = (0..sheet.width())
            .filter(|&x| sheet.get_pixel(x, row)[1] < 100)
            .count();
        assert!((red as i32 - 674).abs() <= 2, "{red}");
        // The back sits on the second third.
        assert_eq!(
            sheet.get_pixel(sheet.width() / 2, sheet.height() * 2 / 3)[0],
            90
        );
        assert_eq!(sheet.get_pixel(5, 5)[0], 255);
        // Grey sides only give a grey page.
        assert!(matches!(id_card(&back, None).page, Page::Grey(_)));
    }
}
