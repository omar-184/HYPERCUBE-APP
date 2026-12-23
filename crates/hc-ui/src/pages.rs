//! Pages one below the other in a scrolling view: where each sits, which
//! are in view, and which one a point is on.

use std::ops::Range;

/// Pixels in a point at 100%.
pub const PX_PER_PT: f32 = 4.0 / 3.0;
/// Space around the pages and between them, in pixels.
pub const GAP: f32 = 16.0;
/// The line between two pages that run together, in pixels.
const SEAM: f32 = 1.0;
/// What shows above and below the text of pages that run together, in points.
const PAD: f32 = 6.0;

/// Pages laid out in a view, all in pixels.
#[derive(Debug, Clone, Default)]
pub struct Stack {
    /// Pixels to the point.
    scale: f32,
    /// Each page's left, top, width and height.
    pages: Vec<(f32, f32, f32, f32)>,
    /// The part of each page that shows, from its top; empty when all of
    /// every page does.
    bands: Vec<(f32, f32)>,
    width: f32,
    height: f32,
}

impl Stack {
    /// Lays out pages of `sizes` (points) at `zoom` in a view `view_w`
    /// pixels wide: narrower pages stand in its middle.
    pub fn new(sizes: &[(f32, f32)], zoom: f32, view_w: f32) -> Self {
        let scale = zoom * PX_PER_PT;
        let widest = sizes.iter().map(|s| s.0 * scale).fold(0.0, f32::max);
        let width = (widest + 2.0 * GAP).max(view_w);
        let mut y = GAP;
        let pages = sizes
            .iter()
            .map(|(w, h)| {
                let (w, h) = (w * scale, h * scale);
                let place = (((width - w) / 2.0).floor(), y.floor(), w, h);
                y += h + GAP;
                place
            })
            .collect();
        Self {
            scale,
            pages,
            bands: Vec::new(),
            width,
            height: y,
        }
    }

    /// Hides the margins between the pages, so that the text runs on over
    /// a thin line: `bodies` has the top and bottom of every page's text,
    /// in points. The first page keeps its top and the last its bottom.
    pub fn joined(mut self, bodies: &[(f32, f32)]) -> Self {
        let last = self.pages.len().saturating_sub(1);
        if last == 0 || bodies.len() != self.pages.len() {
            return self;
        }
        let mut y = GAP;
        for (i, (page, body)) in self.pages.iter_mut().zip(bodies).enumerate() {
            let tall = page.3;
            let top = match i {
                0 => 0.0,
                _ => ((body.0 - PAD) * self.scale).clamp(0.0, tall).floor(),
            };
            let end = match i {
                _ if i == last => tall,
                _ => ((body.1 + PAD) * self.scale).clamp(top, tall).floor(),
            };
            page.1 = y - top;
            self.bands.push((top, end));
            y += end - top + SEAM;
        }
        self.height = y - SEAM + GAP;
        self
    }

    /// The part of a page that shows, from its top.
    pub fn band(&self, page: usize) -> (f32, f32) {
        let whole = || (0.0, self.pages.get(page).map_or(0.0, |p| p.3));
        self.bands.get(page).copied().unwrap_or_else(whole)
    }

    /// Where the shown part of a page ends.
    fn end(&self, page: usize) -> f32 {
        self.pages[page].1 + self.band(page).1
    }

    /// How many pages from the first are so.
    fn count(&self, so: impl Fn(usize) -> bool) -> usize {
        let (mut from, mut to) = (0, self.pages.len());
        while from < to {
            let middle = from.midpoint(to);
            if so(middle) {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        from
    }

    /// The zoom at which pages of `sizes` fill a view `view_w` wide.
    pub fn fit(sizes: &[(f32, f32)], view_w: f32) -> f32 {
        let widest = sizes.iter().map(|s| s.0 * PX_PER_PT).fold(1.0, f32::max);
        ((view_w - 2.0 * GAP) / widest).clamp(0.25, 4.0)
    }

    /// Pixels to the point.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The whole width, never less than the view's.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The whole height.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Where a page sits: left, top, width, height. When the margins are
    /// hidden that is the whole page still, over the ones beside it.
    pub fn page(&self, page: usize) -> Option<(f32, f32, f32, f32)> {
        self.pages.get(page).copied()
    }

    /// The page a point is on (the nearest one, off the pages) and the
    /// place on it in points.
    pub fn locate(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        let gap = if self.bands.is_empty() { GAP } else { SEAM };
        let page = self
            .count(|p| self.end(p) + gap / 2.0 < y)
            .min(self.pages.len().checked_sub(1)?);
        let (px, py, ..) = self.pages[page];
        Some((page, (x - px) / self.scale, (y - py) / self.scale))
    }

    /// A rectangle on a page (points) as seen in the view's content.
    pub fn place(&self, page: usize, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let (px, py, ..) = self.page(page).unwrap_or_default();
        (
            px + x * self.scale,
            py + y * self.scale,
            w * self.scale,
            h * self.scale,
        )
    }

    /// The pages seen between `y` and `y + h`.
    pub fn visible(&self, y: f32, h: f32) -> Range<usize> {
        let first = self.count(|p| self.end(p) < y);
        let last = self.count(|p| self.pages[p].1 + self.band(p).0 < y + h);
        first..last.max(first)
    }

    /// A scroll kept between the first and last place `view` can show.
    pub fn within(&self, to: (f32, f32), view: (f32, f32, f32, f32)) -> (f32, f32) {
        (
            to.0.clamp(0.0, (self.width - view.2).max(0.0)),
            to.1.clamp(0.0, (self.height - view.3).max(0.0)),
        )
    }

    /// The scroll (x, y) that brings a rectangle of the content into the
    /// view (x, y, w, h), moving no more than needed.
    pub fn reveal(&self, at: (f32, f32, f32, f32), view: (f32, f32, f32, f32)) -> (f32, f32) {
        (
            reveal_along(at.0, at.2, view.0, view.2, self.width),
            reveal_along(at.1, at.3, view.1, view.3, self.height),
        )
    }
}

/// Along one side: where a view of `room` pixels at `view` goes to show the
/// stretch of `size` at `from`, in a content `all` long.
pub(crate) fn reveal_along(from: f32, size: f32, view: f32, room: f32, all: f32) -> f32 {
    const EDGE: f32 = 24.0;
    let edge = EDGE.min(room / 4.0);
    let to = if from - edge < view {
        from - edge
    } else if from + size + edge > view + room {
        from + size + edge - room
    } else {
        view
    };
    to.clamp(0.0, (all - room).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (595.0, 842.0);

    #[test]
    fn pages_stand_in_the_middle_one_below_the_other() {
        let s = Stack::new(&[A4, A4, (842.0, 595.0)], 0.75, 1000.0);
        assert_eq!(s.scale(), 1.0);
        assert_eq!(s.page(0), Some((202.0, 16.0, 595.0, 842.0)));
        assert_eq!(s.page(1).unwrap().1, 874.0);
        assert_eq!(s.width(), 1000.0);
        // A view narrower than the pages scrolls sideways.
        assert_eq!(Stack::new(&[A4], 0.75, 300.0).width(), 627.0);
        assert_eq!(s.visible(0.0, 500.0), 0..1);
        assert_eq!(s.visible(800.0, 500.0), 0..2);
        assert_eq!(s.visible(1800.0, 500.0), 2..3);
        assert_eq!(Stack::new(&[], 1.0, 100.0).visible(0.0, 50.0), 0..0);
    }

    #[test]
    fn a_point_is_found_on_its_page_and_back() {
        let s = Stack::new(&[A4, A4], 1.5, 1000.0);
        let (x, y, w, h) = s.place(1, 72.0, 100.0, 10.0, 12.0);
        assert_eq!((w, h), (20.0, 24.0));
        let (page, px, py) = s.locate(x, y).unwrap();
        assert_eq!(page, 1);
        assert!((px - 72.0).abs() < 0.01 && (py - 100.0).abs() < 0.01);
        assert_eq!(s.locate(0.0, -50.0).unwrap().0, 0);
        assert_eq!(s.locate(0.0, 1e6).unwrap().0, 1);
        assert_eq!(Stack::default().locate(0.0, 0.0), None);
    }

    #[test]
    fn pages_run_together_without_their_margins() {
        let body = (72.0, 770.0);
        let s = Stack::new(&[A4, A4, A4], 0.75, 1000.0).joined(&[body; 3]);
        assert_eq!(s.band(0), (0.0, 776.0));
        assert_eq!(s.band(1), (66.0, 776.0));
        assert_eq!(s.band(2), (66.0, 842.0));
        // The second page's text begins just under the first one's.
        let (_, end, ..) = s.place(0, 0.0, 776.0, 0.0, 0.0);
        let (_, top, ..) = s.place(1, 0.0, 66.0, 0.0, 0.0);
        assert_eq!(top - end, 1.0);
        assert_eq!(s.locate(300.0, end - 2.0).unwrap().0, 0);
        assert_eq!(s.locate(300.0, top + 2.0).unwrap().0, 1);
        assert_eq!(s.visible(top + 5.0, 100.0), 1..2);
        assert_eq!(s.height(), 16.0 + 776.0 + 710.0 + 776.0 + 2.0 + 16.0);
        // One page alone stays whole.
        let one = Stack::new(&[A4], 0.75, 1000.0).joined(&[body]);
        assert_eq!(one.band(0), (0.0, 842.0));
    }

    #[test]
    fn fitting_and_revealing() {
        let zoom = Stack::fit(&[A4], 1000.0);
        let s = Stack::new(&[A4], zoom, 1000.0);
        assert!((s.page(0).unwrap().2 - 968.0).abs() < 0.1);
        let view = (0.0, 100.0, 1000.0, 400.0);
        // In view: nothing moves. Below or above it: just enough.
        assert_eq!(s.reveal((500.0, 300.0, 1.0, 20.0), view), (0.0, 100.0));
        assert_eq!(s.reveal((500.0, 600.0, 1.0, 20.0), view), (0.0, 244.0));
        assert_eq!(s.reveal((500.0, 50.0, 1.0, 20.0), view), (0.0, 26.0));
        assert_eq!(s.within((361.0, 9999.0), view).0, 0.0);
        assert_eq!(s.within((0.0, 9999.0), view).1, s.height() - 400.0);
        assert_eq!(s.reveal((500.0, 5.0, 1.0, 20.0), view), (0.0, 0.0));
    }
}
