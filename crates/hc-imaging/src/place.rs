//! Where a point of the photo lands on the finished page, and back.
//!
//! What a person erases is kept as shapes on the photo itself, so it stays
//! on the same marks whatever is done to the page afterwards: a turn, new
//! corners, a straightened line.

use image::RgbImage;

use crate::curve::Bend;
use crate::marks;
use crate::warp::{self, BothWays};

/// A shape on the photo, as points in photo pixels.
pub type Shape = Vec<[f32; 2]>;

/// Points put along each side of a box, so that it can bend with the page.
const SIDE: usize = 8;

/// Every move between the photo and the finished page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    /// Page to photo and photo to page, when the page was pulled flat.
    pub(crate) flat: Option<BothWays>,
    /// Size after flattening, in pixels.
    pub(crate) size: (u32, u32),
    /// Degrees the page was turned clockwise to level its lines.
    pub(crate) level: f32,
    /// The bend taken out of the lines.
    pub(crate) bend: Option<Bend>,
    /// Quarter turns clockwise.
    pub(crate) turns: u8,
    /// Mirrored left to right.
    pub(crate) flip: bool,
}

impl Place {
    /// The finished page's width and height.
    fn finished(&self) -> (f32, f32) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// The photo's point shown at `p` of the finished page.
    pub fn to_photo(&self, [mut x, mut y]: [f32; 2]) -> [f32; 2] {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if self.flip {
            x = self.finished().0 - x;
        }
        (x, y) = match self.turns % 4 {
            1 => (y, h - x),
            2 => (w - x, h - y),
            3 => (w - y, x),
            _ => (x, y),
        };
        if let Some(b) = &self.bend {
            y += b.shift(x, y, self.size);
        }
        [x, y] = warp::spin([x, y], self.level, self.size);
        match &self.flat {
            Some((back, _)) => {
                let (x, y) = warp::apply(back, x as f64, y as f64);
                [x as f32, y as f32]
            }
            None => [x, y],
        }
    }

    /// Where the photo's point `p` is on the finished page.
    pub fn to_page(&self, p: [f32; 2]) -> [f32; 2] {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let [mut x, mut y] = match &self.flat {
            Some((_, there)) => {
                let (x, y) = warp::apply(there, p[0] as f64, p[1] as f64);
                [x as f32, y as f32]
            }
            None => p,
        };
        [x, y] = warp::spin([x, y], -self.level, self.size);
        if let Some(b) = &self.bend {
            // The bend changes slowly down the page, so stepping towards
            // the answer settles quickly.
            let want = y;
            for _ in 0..30 {
                y = want - b.shift(x, y, self.size);
            }
        }
        (x, y) = match self.turns % 4 {
            1 => (h - y, x),
            2 => (w - x, h - y),
            3 => (y, w - x),
            _ => (x, y),
        };
        if self.flip {
            x = self.finished().0 - x;
        }
        [x, y]
    }

    /// The shape on the photo under a box (`[x, y, w, h]`, pixels) of the
    /// finished page.
    pub fn shape_under(&self, [x, y, w, h]: [f32; 4]) -> Shape {
        let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        (0..4)
            .flat_map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                (0..SIDE).map(move |k| {
                    let t = k as f32 / SIDE as f32;
                    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
                })
            })
            .map(|p| self.to_photo(p))
            .collect()
    }

    /// Paints what the photo's `shape` covers on the finished page with
    /// the paper around it.
    pub(crate) fn erase(&self, page: &mut RgbImage, shape: &Shape) {
        let points: Vec<[f32; 2]> = shape.iter().map(|&p| self.to_page(p)).collect();
        marks::erase_shape(page, &points);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Filter, Quad, Settings, scan};
    use image::Rgb;

    /// A page seen at an angle on a dark desk, one word on it.
    fn photo() -> (RgbImage, Quad) {
        let q = Quad([[130.0, 90.0], [690.0, 130.0], [650.0, 930.0], [90.0, 880.0]]);
        let mut img = RgbImage::from_pixel(800, 1000, Rgb([40, 40, 45]));
        let inside = |x: f32, y: f32| {
            (0..4).all(|i| {
                let (a, b) = (q.0[i], q.0[(i + 1) % 4]);
                (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]) >= 0.0
            })
        };
        for (x, y, p) in img.enumerate_pixels_mut() {
            if inside(x as f32, y as f32) {
                *p = Rgb([240, 238, 230]);
            }
        }
        for y in 300..330 {
            for x in 250..420 {
                if x % 9 < 6 {
                    img.put_pixel(x, y, Rgb([15, 15, 20]));
                }
            }
        }
        (img, q)
    }

    fn dark(img: &RgbImage) -> usize {
        // (the desk may show in a thin line at the very edge)
        let (w, h) = img.dimensions();
        img.enumerate_pixels()
            .filter(|(x, y, p)| p[0] < 110 && *x > 12 && *y > 12 && *x + 12 < w && *y + 12 < h)
            .count()
    }

    #[test]
    fn a_point_goes_to_the_page_and_back() {
        let (img, q) = photo();
        for turns in 0..4 {
            for flip in [false, true] {
                let done = scan(
                    &img,
                    &Settings {
                        corners: Some(q),
                        quarter_turns: turns,
                        flip,
                        ..Settings::default()
                    },
                );
                for p in [[200.0, 200.0], [335.0, 315.0], [600.0, 800.0]] {
                    let back = done.place.to_photo(done.place.to_page(p));
                    let gap = (back[0] - p[0]).hypot(back[1] - p[1]);
                    assert!(gap < 0.5, "{turns} {flip}: {p:?} came back as {back:?}");
                }
            }
        }
    }

    #[test]
    fn what_was_erased_stays_erased() {
        let (img, q) = photo();
        let mut s = Settings {
            corners: Some(q),
            curved: Some(false),
            filter: Filter::Original,
            ..Settings::default()
        };
        let before = scan(&img, &s);
        assert!(dark(&before.page.to_dynamic().to_rgb8()) > 1000);
        // a box dragged over the word on the finished page
        let a = before.place.to_page([244.0, 294.0]);
        let b = before.place.to_page([426.0, 336.0]);
        let area = [
            a[0] - 14.0,
            a[1] - 14.0,
            b[0] - a[0] + 28.0,
            b[1] - a[1] + 28.0,
        ];
        s.erase.push(before.place.shape_under(area));
        let gone = |s: &Settings, what: &str| {
            let left = dark(&scan(&img, s).page.to_dynamic().to_rgb8());
            assert_eq!(left, 0, "{what} brought it back");
        };
        gone(&s, "erasing");
        for turns in 1..4 {
            gone(
                &Settings {
                    quarter_turns: turns,
                    ..s.clone()
                },
                "a turn",
            );
        }
        gone(
            &Settings {
                flip: true,
                ..s.clone()
            },
            "mirroring",
        );
        gone(
            &Settings {
                corners: Some(Quad([
                    [200.0, 220.0],
                    [600.0, 230.0],
                    [590.0, 700.0],
                    [190.0, 690.0],
                ])),
                ..s.clone()
            },
            "a new crop",
        );
        gone(
            &Settings {
                straighten: false,
                ..s.clone()
            },
            "leaving the tilt",
        );
    }
}
