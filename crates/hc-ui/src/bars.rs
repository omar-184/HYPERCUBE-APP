//! The viewer's edge bars. The document fills the window; a bar shows while
//! the pointer is at its edge or over the bar, or while it is pinned. Touch
//! screens have no pointer to rest at an edge: there each bar has a handle.

/// A screen edge with a bar. Start and end follow the reading direction:
/// start is left in English and right in Arabic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// The toolbar.
    Top,
    /// Page thumbnails.
    Start,
    /// Tools for this file.
    End,
}

fn index(edge: Edge) -> usize {
    match edge {
        Edge::Top => 0,
        Edge::Start => 1,
        Edge::End => 2,
    }
}

/// Which bars show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bars {
    pinned: [bool; 3],
    hot: [bool; 3],
}

impl Bars {
    /// Whether a bar is on screen.
    pub fn visible(&self, edge: Edge) -> bool {
        self.pinned[index(edge)] || self.hot[index(edge)]
    }

    /// Whether a bar is pinned open.
    pub fn pinned(&self, edge: Edge) -> bool {
        self.pinned[index(edge)]
    }

    /// The pointer reached the edge strip or the bar (`true`), or left both (`false`).
    pub fn hover(&mut self, edge: Edge, inside: bool) {
        self.hot[index(edge)] = inside;
    }

    /// Pins a bar open, or unpins it.
    pub fn toggle_pin(&mut self, edge: Edge) {
        let i = index(edge);
        self.pinned[i] = !self.pinned[i];
        if !self.pinned[i] {
            self.hot[i] = false;
        }
    }

    /// Esc: the first press hides every bar that is not pinned; when none is
    /// showing that way, it unpins them all for a clean full-screen page.
    pub fn escape(&mut self) {
        if self.hot.iter().zip(self.pinned).any(|(&h, p)| h && !p) {
            self.hot = [false; 3];
        } else {
            self.pinned = [false; 3];
            self.hot = [false; 3];
        }
    }

    /// A tap on a bar's handle (touch screens): opens that bar, or closes it.
    /// The toolbar opens pinned, so the page moves down instead of hiding
    /// under it. The side menus lie over the page, one at a time.
    pub fn tap_handle(&mut self, edge: Edge) {
        let i = index(edge);
        if self.visible(edge) {
            self.pinned[i] = false;
            self.hot[i] = false;
        } else if edge == Edge::Top {
            self.pinned[i] = true;
        } else {
            self.hot = [false; 3];
            self.hot[i] = true;
        }
    }

    /// A tap beside an open menu (touch screens): closes what is not pinned.
    /// It never opens anything.
    pub fn tap_outside(&mut self) {
        self.hot = [false; 3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [Edge; 3] = [Edge::Top, Edge::Start, Edge::End];

    #[test]
    fn everything_starts_hidden() {
        let bars = Bars::default();
        assert!(EDGES.iter().all(|&e| !bars.visible(e)));
    }

    #[test]
    fn hover_shows_and_leaving_hides() {
        let mut bars = Bars::default();
        bars.hover(Edge::Start, true);
        assert!(bars.visible(Edge::Start) && !bars.visible(Edge::Top));
        bars.hover(Edge::Start, false);
        assert!(!bars.visible(Edge::Start));
    }

    #[test]
    fn pinned_bar_stays_after_leaving() {
        let mut bars = Bars::default();
        bars.hover(Edge::Top, true);
        bars.toggle_pin(Edge::Top);
        bars.hover(Edge::Top, false);
        assert!(bars.visible(Edge::Top) && bars.pinned(Edge::Top));
        bars.toggle_pin(Edge::Top);
        assert!(!bars.visible(Edge::Top));
    }

    #[test]
    fn escape_hides_then_unpins() {
        let mut bars = Bars::default();
        bars.toggle_pin(Edge::Top);
        bars.hover(Edge::End, true);
        bars.escape();
        assert!(bars.visible(Edge::Top) && !bars.visible(Edge::End));
        bars.escape();
        assert!(EDGES.iter().all(|&e| !bars.visible(e)));
    }

    #[test]
    fn a_tap_on_the_page_opens_nothing() {
        let mut bars = Bars::default();
        bars.tap_outside();
        assert!(EDGES.iter().all(|&e| !bars.visible(e)));
    }

    #[test]
    fn a_handle_opens_and_closes_only_its_own_bar() {
        for edge in EDGES {
            let mut bars = Bars::default();
            bars.tap_handle(edge);
            assert!(EDGES.iter().all(|&e| bars.visible(e) == (e == edge)));
            bars.tap_handle(edge);
            assert!(EDGES.iter().all(|&e| !bars.visible(e)));
        }
    }

    #[test]
    fn side_menus_open_one_at_a_time() {
        let mut bars = Bars::default();
        bars.tap_handle(Edge::Top);
        bars.tap_handle(Edge::Start);
        bars.tap_handle(Edge::End);
        assert!(!bars.visible(Edge::Start) && bars.visible(Edge::End));
        assert!(bars.visible(Edge::Top));
    }

    #[test]
    fn a_tap_outside_leaves_pinned_bars() {
        let mut bars = Bars::default();
        bars.tap_handle(Edge::Top);
        bars.tap_handle(Edge::Start);
        bars.toggle_pin(Edge::Start);
        bars.tap_handle(Edge::End);
        bars.tap_outside();
        assert!(bars.visible(Edge::Top) && bars.visible(Edge::Start));
        assert!(!bars.visible(Edge::End));
        bars.tap_handle(Edge::Start);
        assert!(!bars.visible(Edge::Start));
    }
}
