//! The viewer's edge bars. The document fills the window; a bar shows while
//! the pointer is at its edge or over the bar, or while it is pinned.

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

const EDGES: [Edge; 3] = [Edge::Top, Edge::Start, Edge::End];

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

    /// A tap in the middle of the page on a touch screen: shows every bar,
    /// or hides them all if any shows.
    pub fn tap(&mut self) {
        let any = EDGES.iter().any(|&e| self.visible(e));
        self.pinned = [!any; 3];
        self.hot = [false; 3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn tap_toggles_all() {
        let mut bars = Bars::default();
        bars.tap();
        assert!(EDGES.iter().all(|&e| bars.visible(e)));
        bars.tap();
        assert!(EDGES.iter().all(|&e| !bars.visible(e)));
    }
}
