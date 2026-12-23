//! Spreadsheet grid geometry: where each row and column sits, which cells a
//! view shows, and which cell a point is on. A right-to-left sheet starts
//! its first column at the right edge, so every position here is mirrored
//! for it.

use std::ops::Range;

/// Default column width in pixels (Excel's 8.43 characters).
pub const DEFAULT_WIDTH: f32 = 64.0;
/// Default row height in pixels (15 points).
pub const DEFAULT_HEIGHT: f32 = 20.0;

/// A column width in Excel characters as pixels.
pub fn width_px(chars: Option<f64>) -> f32 {
    match chars {
        None => DEFAULT_WIDTH,
        Some(w) if w <= 0.0 => 0.0,
        Some(w) => (w as f32 * 7.0 + 5.0).round(),
    }
}

/// A row height in points as pixels.
pub fn height_px(points: Option<f64>) -> f32 {
    points.map_or(DEFAULT_HEIGHT, |p| (p as f32 * 4.0 / 3.0).round())
}

/// Lines (rows, or columns) one after the other.
#[derive(Debug, Clone, Default, PartialEq)]
struct Axis {
    /// Where each starts.
    starts: Vec<f32>,
    /// The size of each; 0 for a hidden one.
    sizes: Vec<f32>,
    /// Where it all ends.
    end: f32,
    /// From these places on, counted without the gaps, everything lies so
    /// much farther.
    shifts: Vec<(f32, f32)>,
}

/// Gaps between lines: the first line after each, and where that starts.
/// The last number is where everything ends.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gaps {
    /// The lines that do not follow the one before, in their order.
    pub starts: Vec<(usize, f32)>,
    /// Where it all ends.
    pub end: f32,
}

impl Axis {
    fn new(sizes: &[f32], gaps: Option<&Gaps>) -> Self {
        let mut out = Self::default();
        let mut next = gaps.map_or(&[][..], |g| &g.starts).iter().peekable();
        let (mut at, mut plain) = (0.0f32, 0.0f32);
        for (i, size) in sizes.iter().enumerate() {
            if let Some((_, to)) = next.next_if(|g| g.0 == i) {
                at = to.max(at);
                out.shifts.push((plain, at - plain));
            }
            let size = size.max(0.0);
            out.starts.push(at);
            out.sizes.push(size);
            at += size;
            plain += size;
        }
        out.end = gaps.map_or(at, |g| g.end.max(at));
        out
    }

    fn span(&self, i: usize) -> Option<(f32, f32)> {
        Some((*self.starts.get(i)?, *self.sizes.get(i)?))
    }

    /// The line at a place (skipping hidden ones), or the one before the
    /// gap that is there.
    fn at(&self, at: f32) -> Option<usize> {
        if self.starts.is_empty() || at < 0.0 || at >= self.end {
            return None;
        }
        let i = self.starts.partition_point(|s| *s <= at);
        Some(i.saturating_sub(1))
    }

    /// The lines that show between two places.
    fn between(&self, from: f32, to: f32) -> Range<usize> {
        let n = self.starts.len();
        let a = self.starts.partition_point(|s| *s <= from);
        let b = self.starts.partition_point(|s| *s < to).min(n);
        let a = a.saturating_sub(1).min(n);
        a..b.max(a)
    }

    /// Where a place is, told as if there were no gaps.
    fn shown(&self, plain: f32) -> f32 {
        let i = self.shifts.partition_point(|s| s.0 <= plain);
        let shift = i.checked_sub(1).and_then(|i| self.shifts.get(i));
        plain + shift.map_or(0.0, |s| s.1)
    }

    /// The other way round; a place in a gap is where the gap is.
    fn plain(&self, shown: f32) -> f32 {
        let i = self.shifts.partition_point(|s| s.0 + s.1 <= shown);
        let shift = i.checked_sub(1).and_then(|i| self.shifts.get(i));
        let end = self.shifts.get(i).map_or(f32::MAX, |s| s.0);
        (shown - shift.map_or(0.0, |s| s.1)).min(end)
    }
}

/// Rows and columns laid end to end, or on pages with gaps between them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grid {
    /// The columns, from the reading start.
    cols: Axis,
    /// The rows, from the top.
    rows: Axis,
    /// Columns run right to left.
    pub rtl: bool,
}

impl Grid {
    /// A grid with these column widths and row heights (0 hides one).
    pub fn new(widths: &[f32], heights: &[f32], rtl: bool) -> Self {
        Self {
            cols: Axis::new(widths, None),
            rows: Axis::new(heights, None),
            rtl,
        }
    }

    /// The same with gaps, as on sheets of paper lying side by side.
    pub fn with_gaps(widths: &[f32], heights: &[f32], rtl: bool, cols: &Gaps, rows: &Gaps) -> Self {
        Self {
            cols: Axis::new(widths, Some(cols)),
            rows: Axis::new(heights, Some(rows)),
            rtl,
        }
    }

    /// Where a point is seen that was told from the reading start as if
    /// there were no gaps. Still from the reading start.
    pub fn shown(&self, x: f32, y: f32) -> (f32, f32) {
        (self.cols.shown(x), self.rows.shown(y))
    }

    /// The other way round.
    pub fn plain(&self, x: f32, y: f32) -> (f32, f32) {
        (self.cols.plain(x), self.rows.plain(y))
    }

    /// Total width.
    pub fn width(&self) -> f32 {
        self.cols.end
    }

    /// Total height.
    pub fn height(&self) -> f32 {
        self.rows.end
    }

    /// How many columns.
    pub fn col_count(&self) -> usize {
        self.cols.starts.len()
    }

    /// How many rows.
    pub fn row_count(&self) -> usize {
        self.rows.starts.len()
    }

    /// Where a column is on screen (left edge, width).
    pub fn col_span(&self, col: usize) -> (f32, f32) {
        let Some((at, size)) = self.cols.span(col) else {
            return (0.0, 0.0);
        };
        if self.rtl {
            (self.width() - at - size, size)
        } else {
            (at, size)
        }
    }

    /// Where a row is (top, height).
    pub fn row_span(&self, row: usize) -> (f32, f32) {
        self.rows.span(row).unwrap_or_default()
    }

    /// The block covering columns `c0..=c1` and rows `r0..=r1` (x, y, w, h).
    pub fn area(&self, r0: usize, c0: usize, r1: usize, c1: usize) -> (f32, f32, f32, f32) {
        let (x0, w0) = self.col_span(c0);
        let (x1, w1) = self.col_span(c1);
        let (y0, _) = self.row_span(r0);
        let (y1, h1) = self.row_span(r1);
        let left = x0.min(x1);
        let right = (x0 + w0).max(x1 + w1);
        (left, y0, right - left, y1 + h1 - y0)
    }

    /// The column at an x position on screen.
    pub fn col_at(&self, x: f32) -> Option<usize> {
        let logical = if self.rtl { self.width() - x } else { x };
        // On the far edge of a right-to-left column, count it as inside.
        let logical = if self.rtl { logical - 0.001 } else { logical };
        self.cols.at(logical)
    }

    /// The row at a y position.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        self.rows.at(y)
    }

    /// The rows and columns a view shows (with its top-left at `x`, `y`).
    pub fn visible(&self, x: f32, y: f32, w: f32, h: f32) -> (Range<usize>, Range<usize>) {
        let (from, to) = if self.rtl {
            (self.width() - x - w, self.width() - x)
        } else {
            (x, x + w)
        };
        (self.rows.between(y, y + h), self.cols.between(from, to))
    }

    /// The scroll position (x, y of the view's top-left) that brings a cell
    /// into a view of size `w` × `h` at `x`, `y`, moving as little as
    /// possible.
    pub fn reveal(&self, row: usize, col: usize, view: (f32, f32, f32, f32)) -> (f32, f32) {
        let (vx, vy, vw, vh) = view;
        let (cx, cw) = self.col_span(col);
        let (cy, ch) = self.row_span(row);
        let x = if cx < vx {
            cx
        } else if cx + cw > vx + vw {
            (cx + cw - vw).min(cx)
        } else {
            vx
        };
        let y = if cy < vy {
            cy
        } else if cy + ch > vy + vh {
            (cy + ch - vh).min(cy)
        } else {
            vy
        };
        (x.max(0.0), y.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_found_both_ways() {
        let g = Grid::new(&[50.0, 0.0, 100.0], &[20.0, 20.0, 30.0], false);
        assert_eq!(g.width(), 150.0);
        assert_eq!(g.col_span(2), (50.0, 100.0));
        assert_eq!(g.col_at(10.0), Some(0));
        assert_eq!(g.col_at(60.0), Some(2), "the hidden column is skipped");
        assert_eq!(g.col_at(150.0), None);
        assert_eq!(g.row_at(45.0), Some(2));
        let (rows, cols) = g.visible(40.0, 25.0, 20.0, 10.0);
        assert_eq!((rows, cols), (1..2, 0..3));

        let r = Grid::new(&[50.0, 0.0, 100.0], &[20.0], true);
        assert_eq!(r.col_span(0), (100.0, 50.0), "first column on the right");
        assert_eq!(r.col_at(120.0), Some(0));
        assert_eq!(r.col_at(10.0), Some(2));
        assert_eq!(r.visible(0.0, 0.0, 60.0, 10.0).1, 2..3);
        assert_eq!(r.area(0, 0, 0, 2), (0.0, 0.0, 150.0, 20.0));
    }

    #[test]
    fn pages_lie_apart() {
        // Two pages of two columns and two rows.
        let cols = Gaps {
            starts: vec![(0, 20.0), (2, 200.0)],
            end: 400.0,
        };
        let rows = Gaps {
            starts: vec![(0, 10.0), (2, 100.0)],
            end: 200.0,
        };
        let sizes = ([50.0; 4], [20.0; 4]);
        let g = Grid::with_gaps(&sizes.0, &sizes.1, false, &cols, &rows);
        assert_eq!((g.width(), g.height()), (400.0, 200.0));
        assert_eq!(g.col_span(1), (70.0, 50.0));
        assert_eq!(g.col_span(2), (200.0, 50.0));
        assert_eq!(g.col_at(150.0), Some(1), "the gap is the last one's");
        assert_eq!(g.row_at(105.0), Some(2));
        assert_eq!(g.area(1, 1, 2, 2), (70.0, 30.0, 180.0, 90.0));
        assert_eq!(g.visible(130.0, 0.0, 80.0, 90.0), (0..2, 1..3));
        assert_eq!(g.shown(100.0, 45.0), (200.0, 105.0));
        assert_eq!(g.shown(99.0, 0.0), (119.0, 10.0));
        assert_eq!(g.plain(200.0, 105.0), (100.0, 45.0));
        assert_eq!(g.plain(150.0, 60.0), (100.0, 40.0), "held to the gap");

        let r = Grid::with_gaps(&sizes.0, &sizes.1, true, &cols, &rows);
        assert_eq!(r.col_span(0), (330.0, 50.0));
        assert_eq!(r.col_at(340.0), Some(0));
    }

    #[test]
    fn revealing_scrolls_only_as_needed() {
        let g = Grid::new(&[100.0; 10], &[20.0; 100], false);
        let view = (0.0, 0.0, 250.0, 100.0);
        assert_eq!(g.reveal(2, 1, view), (0.0, 0.0));
        assert_eq!(g.reveal(10, 3, view), (150.0, 120.0));
        assert_eq!(g.reveal(0, 0, (300.0, 200.0, 250.0, 100.0)), (0.0, 0.0));
        assert_eq!(width_px(Some(8.43)), 64.0);
        assert_eq!(height_px(Some(15.0)), 20.0);
    }
}
