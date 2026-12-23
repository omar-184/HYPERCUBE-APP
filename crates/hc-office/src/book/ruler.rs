//! The rulers beside sheets of paper, and the page's margins, which are
//! dragged on them.

use serde_json::json;

use super::{Book, Paging, Paper};
use crate::Result;

pub(super) const RULER: &str = "view.ruler";

/// Said where rulers have nothing to measure.
pub(super) const NO_PAPER: &str = "The ruler shows only in Page Layout";

/// What must stay for the cells between two margins, in inches.
const LEAST: f32 = 0.5;

/// A distance from an edge of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Margin {
    /// The side where the sheet starts: on a right-to-left sheet the page is
    /// mirrored, and this side is seen at the right.
    Left,
    /// The side where it ends.
    Right,
    /// Above the cells.
    Top,
    /// Below them.
    Bottom,
    /// Above the words at the page's head.
    Header,
    /// Below those at its foot.
    Footer,
}

impl Margin {
    /// All of them, as the file has them.
    pub const ALL: [Self; 6] = [
        Self::Left,
        Self::Right,
        Self::Top,
        Self::Bottom,
        Self::Header,
        Self::Footer,
    ];

    fn key(self) -> &'static str {
        ["left", "right", "top", "bottom", "header", "footer"][self as usize]
    }

    /// Its name in the panel.
    pub fn name(self) -> &'static str {
        [
            "Left margin",
            "Right margin",
            "Top margin",
            "Bottom margin",
            "Header margin",
            "Footer margin",
        ][self as usize]
    }

    /// On the ruler above the sheet; the others are on the one beside it.
    pub fn across(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// It counts from the page's far edge.
    fn far(self) -> bool {
        matches!(self, Self::Right | Self::Bottom | Self::Footer)
    }
}

impl Paper {
    /// Where a margin ends on its page, from the page's left or top.
    pub fn margin_at(&self, m: Margin) -> f32 {
        let (page, wide) = (self.length(m), self.grid.margins[m as usize] as f32);
        if m.far() { page - wide } else { wide }
    }

    fn length(&self, m: Margin) -> f32 {
        if m.across() { self.size.0 } else { self.size.1 }
    }

    /// Paper as it is sold in America, where rulers count inches.
    pub fn in_inches(&self) -> bool {
        let (w, h) = self.grid.paper_pt;
        let (short, long) = (w.min(h).round() as i32, w.max(h).round() as i32);
        matches!(
            (short, long),
            (612, 792 | 1008) | (792, 1224) | (522, 756) | (396, 612)
        )
    }

    /// The length of an inch on the paper, where cells keep their size.
    pub fn inch(&self) -> f32 {
        self.size.0 / (self.grid.paper_pt.0 / 72.0).max(0.1)
    }
}

impl Book {
    /// Whether rulers stand beside the sheet: on paper, unless they were
    /// turned off.
    pub fn ruler(&self) -> bool {
        self.paging() == Paging::Paper && !self.s.hide_ruler
    }

    /// A margin of the sheet in view, in inches.
    pub fn margin(&self, m: Margin) -> f32 {
        let all = &self.sheet().print.margins;
        let own = all.get(m as usize).copied();
        own.filter(|v| v.is_finite()).unwrap_or(0.5)
    }

    /// The margin that ends at a place on its page, in inches: on the page,
    /// with room for cells, and with the head and foot inside the margins
    /// above and below.
    pub fn margin_for(&self, paper: &Paper, m: Margin, at: f32) -> f32 {
        let (inch, page) = (paper.inch(), paper.length(m));
        let asked = if m.far() { page - at } else { at } / inch;
        let page = page / inch;
        let (least, most) = match m {
            Margin::Left => (0.0, page - self.margin(Margin::Right) - LEAST),
            Margin::Right => (0.0, page - self.margin(Margin::Left) - LEAST),
            Margin::Top => (
                self.margin(Margin::Header),
                page - self.margin(Margin::Bottom) - LEAST,
            ),
            Margin::Bottom => (
                self.margin(Margin::Footer),
                page - self.margin(Margin::Top) - LEAST,
            ),
            Margin::Header => (0.0, self.margin(Margin::Top)),
            Margin::Footer => (0.0, self.margin(Margin::Bottom)),
        };
        let most = most.max(0.0);
        let asked = if asked.is_finite() { asked } else { 0.0 };
        (asked.clamp(least.min(most), most) * 100.0).round() / 100.0
    }

    /// Sets a margin of the sheet in view, in inches.
    pub fn set_margin(&mut self, m: Margin, inches: f32) -> Result<()> {
        // As it is read, without the rest of a rounded number.
        let inches = (f64::from(inches) * 100.0).round() / 100.0;
        let told = json!({ "margins": { m.key(): inches } });
        self.run("pageLayout.pageSetup", told)
            .map(|_| ())
            .map_err(crate::tools::plainly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_are_set_on_the_ruler() {
        let mut b = Book::blank(false);
        assert!(!b.ruler());
        assert_eq!(b.tool_off(RULER).as_deref(), Some(NO_PAPER));
        b.use_tool("view.pageLayout", &[]).unwrap();
        assert!(b.ruler() && b.tool_off(RULER).is_none());

        let paper = b.paper(100, 20).unwrap();
        for m in Margin::ALL {
            // Where a margin is now gives what it is now.
            let same = b.margin_for(&paper, m, paper.margin_at(m));
            assert!((same - b.margin(m)).abs() < 0.011, "{m:?} {same}");
        }
        let inches = b.margin_for(&paper, Margin::Left, 2.0 * paper.inch());
        assert_eq!(inches, 2.0);
        b.set_margin(Margin::Left, inches).unwrap();
        assert_eq!(b.margin(Margin::Left), 2.0);
        b.act("undo").unwrap();
        assert_ne!(b.margin(Margin::Left), 2.0);

        // Never off the page, over the other side, or past the head.
        assert_eq!(b.margin_for(&paper, Margin::Left, -50.0), 0.0);
        let wide = b.margin_for(&paper, Margin::Left, 1.0e6);
        let page = paper.size.0 / paper.inch();
        assert!((wide + b.margin(Margin::Right) + LEAST - page).abs() < 0.02);
        assert_eq!(
            b.margin_for(&paper, Margin::Top, 0.0),
            b.margin(Margin::Header)
        );
        assert_eq!(
            b.margin_for(&paper, Margin::Footer, 0.0),
            b.margin(Margin::Bottom)
        );
        assert_eq!(b.margin_for(&paper, Margin::Top, f32::NAN), 0.3);
    }

    #[test]
    fn it_can_be_put_away() {
        let mut b = Book::blank(true);
        b.use_tool("view.pageLayout", &[]).unwrap();
        b.use_tool(RULER, &[("on".into(), "no".into())]).unwrap();
        assert!(!b.ruler());
        b.use_tool(RULER, &[]).unwrap();
        assert!(b.ruler());
        // American paper is measured in inches, other paper in centimetres.
        for (name, inches) in [("Letter", true), ("A4", false)] {
            b.use_tool("pageLayout.pageSetup", &[("paper".into(), name.into())])
                .unwrap();
            assert_eq!(b.paper(9, 9).unwrap().in_inches(), inches, "{name}");
        }
    }
}
