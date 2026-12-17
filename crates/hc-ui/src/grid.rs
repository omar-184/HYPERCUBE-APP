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

/// Rows and columns laid end to end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grid {
    /// Start of each column from the reading start, plus the end.
    cols: Vec<f32>,
    /// Top of each row, plus the bottom.
    rows: Vec<f32>,
    /// Columns run right to left.
    pub rtl: bool,
}

fn edges(sizes: &[f32]) -> Vec<f32> {
    let mut out = Vec::with_capacity(sizes.len() + 1);
    let mut at = 0.0;
    out.push(at);
    for s in sizes {
        at += s.max(0.0);
        out.push(at);
    }
    out
}

/// The index whose span holds `at` (skipping hidden ones).
fn index_at(edges: &[f32], at: f32) -> Option<usize> {
    if edges.len() < 2 || at < 0.0 || at >= *edges.last()? {
        return None;
    }
    // The last start not after `at`; hidden spans have no width.
    let i = edges.partition_point(|e| *e <= at);
    Some(i.saturating_sub(1).min(edges.len() - 2))
}

impl Grid {
    /// A grid with these column widths and row heights (0 hides one).
    pub fn new(widths: &[f32], heights: &[f32], rtl: bool) -> Self {
        Self {
            cols: edges(widths),
            rows: edges(heights),
            rtl,
        }
    }

    /// Total width.
    pub fn width(&self) -> f32 {
        self.cols.last().copied().unwrap_or(0.0)
    }

    /// Total height.
    pub fn height(&self) -> f32 {
        self.rows.last().copied().unwrap_or(0.0)
    }

    /// How many columns.
    pub fn col_count(&self) -> usize {
        self.cols.len().saturating_sub(1)
    }

    /// How many rows.
    pub fn row_count(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }

    /// Where a column is on screen (left edge, width).
    pub fn col_span(&self, col: usize) -> (f32, f32) {
        let Some((&a, &b)) = self.cols.get(col).zip(self.cols.get(col + 1)) else {
            return (0.0, 0.0);
        };
        if self.rtl {
            (self.width() - b, b - a)
        } else {
            (a, b - a)
        }
    }

    /// Where a row is (top, height).
    pub fn row_span(&self, row: usize) -> (f32, f32) {
        match self.rows.get(row).zip(self.rows.get(row + 1)) {
            Some((&a, &b)) => (a, b - a),
            None => (0.0, 0.0),
        }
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
        index_at(&self.cols, logical)
    }

    /// The row at a y position.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        index_at(&self.rows, y)
    }

    /// The rows and columns a view shows (with its top-left at `x`, `y`).
    pub fn visible(&self, x: f32, y: f32, w: f32, h: f32) -> (Range<usize>, Range<usize>) {
        let span = |edges: &[f32], from: f32, to: f32| -> Range<usize> {
            let n = edges.len().saturating_sub(1);
            let a = edges.partition_point(|e| *e <= from).saturating_sub(1);
            let b = edges.partition_point(|e| *e < to).min(n);
            a.min(n)..b.max(a.min(n))
        };
        let (from, to) = if self.rtl {
            (self.width() - x - w, self.width() - x)
        } else {
            (x, x + w)
        };
        (span(&self.rows, y, y + h), span(&self.cols, from, to))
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
