//! Where a slide sits in the view while it is edited: in the middle, as
//! large as fits or at the zoom picked, and how places on the screen and
//! on the slide belong together.

use crate::pages::reveal_along;

/// Free space kept around the slide.
const EDGE: f32 = 20.0;
/// Screen pixels to the point at 100 %.
const FULL: f32 = 96.0 / 72.0;

/// A slide laid out in the view. Lengths are screen pixels, places on the
/// slide points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// Left, top, width and height of the slide in what the view scrolls.
    pub slide: (f32, f32, f32, f32),
    /// The size of all that the view scrolls.
    pub content: (f32, f32),
    /// Screen pixels to the point.
    pub scale: f32,
}

impl Stage {
    /// Lays a slide of `size` points out in a view of `room` pixels, at
    /// `zoom` (1 is 100 %), or as large as fits.
    pub fn new(size: (f32, f32), room: (f32, f32), zoom: Option<f32>) -> Self {
        let (w, h) = (size.0.max(1.0), size.1.max(1.0));
        let scale = match zoom {
            Some(z) => z * FULL,
            None => {
                let across = (room.0 - 2.0 * EDGE) / w;
                let down = (room.1 - 2.0 * EDGE) / h;
                across.min(down).max(0.05)
            }
        };
        let (w, h) = (w * scale, h * scale);
        let content = (
            room.0.max((w + 2.0 * EDGE).floor()),
            room.1.max((h + 2.0 * EDGE).floor()),
        );
        Self {
            slide: ((content.0 - w) / 2.0, (content.1 - h) / 2.0, w, h),
            content,
            scale,
        }
    }

    /// The zoom, 1 for 100 %.
    pub fn zoom(&self) -> f32 {
        self.scale / FULL
    }

    /// The place on the slide under a place in the view's content.
    pub fn on_slide(&self, x: f32, y: f32) -> (f32, f32) {
        (
            (x - self.slide.0) / self.scale,
            (y - self.slide.1) / self.scale,
        )
    }

    /// Where a place on the slide is in the view's content.
    pub fn on_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (self.slide.0 + x * self.scale, self.slide.1 + y * self.scale)
    }

    /// Where the view (left, top, width, height) goes to show `at`, a box
    /// in the content; where it is when that shows already.
    pub fn reveal(&self, at: (f32, f32, f32, f32), view: (f32, f32, f32, f32)) -> (f32, f32) {
        (
            reveal_along(at.0, at.2, view.0, view.2, self.content.0),
            reveal_along(at.1, at.3, view.1, view.3, self.content.1),
        )
    }

    /// The view's place kept inside the content.
    pub fn within(&self, view: (f32, f32, f32, f32)) -> (f32, f32) {
        (
            view.0.clamp(0.0, (self.content.0 - view.2).max(0.0)),
            view.1.clamp(0.0, (self.content.1 - view.3).max(0.0)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (f32, f32) = (960.0, 540.0);

    #[test]
    fn a_slide_fits_the_view_and_stands_in_its_middle() {
        let s = Stage::new(WIDE, (1000.0, 800.0), None);
        assert_eq!(s.slide, (20.0, 130.0, 960.0, 540.0));
        assert_eq!(s.content, (1000.0, 800.0));
        let tall = Stage::new(WIDE, (400.0, 120.0), None);
        assert!((tall.slide.3 - 80.0).abs() < 0.01);
    }

    #[test]
    fn places_go_to_the_slide_and_back() {
        let s = Stage::new(WIDE, (500.0, 400.0), Some(1.5));
        assert_eq!(s.zoom(), 1.5);
        assert!(s.content.0 > 1900.0);
        let (x, y) = s.on_screen(100.0, 50.0);
        let (a, b) = s.on_slide(x, y);
        assert!((a - 100.0).abs() < 0.01 && (b - 50.0).abs() < 0.01);
    }

    #[test]
    fn the_view_follows_and_stays_inside() {
        let s = Stage::new(WIDE, (500.0, 400.0), Some(1.0));
        let view = (0.0, 0.0, 500.0, 400.0);
        assert_eq!(s.reveal((100.0, 100.0, 2.0, 20.0), view), (0.0, 0.0));
        assert!(s.reveal((900.0, 100.0, 2.0, 20.0), view).0 > 400.0);
        assert_eq!(
            s.within((9999.0, -5.0, 500.0, 400.0)),
            (s.content.0 - 500.0, 0.0)
        );
    }

    #[test]
    fn a_view_without_room_is_no_trouble() {
        let s = Stage::new(WIDE, (0.0, 0.0), None);
        assert!(s.scale > 0.0 && s.slide.2 > 0.0);
    }
}
