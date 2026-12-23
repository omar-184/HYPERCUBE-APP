//! Putting a file's pages in order by hand: the pages with their turns, the
//! one picked, and steps back.

/// The new order of a file's pages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arrangement {
    /// Each page (from 1) with its turn clockwise: 0, 90, 180 or 270.
    pages: Vec<(usize, i32)>,
    at: usize,
    past: Vec<(Vec<(usize, i32)>, usize)>,
    /// The last change was typed: the next typed one belongs to it.
    typing: bool,
}

impl Arrangement {
    /// The pages of a file of `count` pages as they are.
    pub fn new(count: usize) -> Self {
        Arrangement {
            pages: (1..=count).map(|p| (p, 0)).collect(),
            ..Self::default()
        }
    }

    /// The pages in their new order, each with its turn.
    pub fn pages(&self) -> &[(usize, i32)] {
        &self.pages
    }

    /// The place (from 0) of the page picked.
    pub fn at(&self) -> usize {
        self.at
    }

    /// Whether there is a step to take back.
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Picks the page at place `at`.
    pub fn pick(&mut self, at: usize) {
        if at < self.pages.len() {
            self.at = at;
        }
    }

    /// Takes a list that was typed; nothing changes for the same one.
    pub fn typed(&mut self, pages: Vec<(usize, i32)>) {
        if pages == self.pages || pages.is_empty() {
            return;
        }
        if !self.typing {
            self.keep();
        }
        self.typing = true;
        self.pages = pages;
        self.at = self.at.min(self.pages.len() - 1);
    }

    /// Moves the page at `from` into the gap before place `gap` (the number
    /// of pages for the end).
    pub fn move_to(&mut self, from: usize, gap: usize) {
        let gap = gap.min(self.pages.len());
        if from >= self.pages.len() || gap == from || gap == from + 1 {
            return;
        }
        self.keep();
        let page = self.pages.remove(from);
        // Taking the page out closes its own gap.
        self.at = if gap > from { gap - 1 } else { gap };
        self.pages.insert(self.at, page);
    }

    /// Moves the page picked one place earlier or later.
    pub fn step(&mut self, later: bool) {
        if later {
            self.move_to(self.at, self.at + 2);
        } else if self.at > 0 {
            self.move_to(self.at, self.at - 1);
        }
    }

    /// Turns the page picked by `degrees` clockwise.
    pub fn turn(&mut self, degrees: i32) {
        if self.pages.is_empty() {
            return;
        }
        self.keep();
        let turn = &mut self.pages[self.at].1;
        *turn = (*turn + degrees).rem_euclid(360);
    }

    /// Takes the page picked out. The last page stays: a file needs one.
    pub fn remove(&mut self) {
        if self.pages.len() < 2 {
            return;
        }
        self.keep();
        self.pages.remove(self.at);
        self.at = self.at.min(self.pages.len() - 1);
    }

    /// Takes the last change back.
    pub fn undo(&mut self) {
        if let Some((pages, at)) = self.past.pop() {
            self.pages = pages;
            self.at = at;
            self.typing = false;
        }
    }

    fn keep(&mut self) {
        self.typing = false;
        self.past.push((self.pages.clone(), self.at));
        if self.past.len() > 100 {
            self.past.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(a: &Arrangement) -> Vec<usize> {
        a.pages().iter().map(|p| p.0).collect()
    }

    #[test]
    fn pages_move_turn_and_go() {
        let mut a = Arrangement::new(4);
        a.move_to(0, 3);
        assert_eq!((order(&a), a.at()), (vec![2, 3, 1, 4], 2));
        a.move_to(3, 0);
        assert_eq!((order(&a), a.at()), (vec![4, 2, 3, 1], 0));
        // Dropped where it already is.
        a.move_to(1, 1);
        a.move_to(1, 2);
        assert_eq!(order(&a), [4, 2, 3, 1]);
        a.pick(1);
        a.turn(90);
        a.turn(-180);
        assert_eq!(a.pages()[1], (2, 270));
        a.remove();
        assert_eq!(order(&a), [4, 3, 1]);
        a.step(true);
        assert_eq!((order(&a), a.at()), (vec![4, 1, 3], 2));
        a.step(true);
        a.step(false);
        assert_eq!(order(&a), [4, 3, 1]);
        for _ in 0..7 {
            a.undo();
        }
        assert_eq!(a.pages(), Arrangement::new(4).pages());
        assert!(!a.can_undo());
    }

    #[test]
    fn typing_is_one_step_and_one_page_stays() {
        let mut a = Arrangement::new(3);
        a.pick(2);
        a.typed(vec![(2, 0)]);
        a.typed(vec![(2, 0), (1, 90)]);
        assert_eq!(a.at(), 0);
        a.undo();
        assert_eq!(order(&a), [1, 2, 3]);
        a.typed(vec![(3, 0)]);
        a.remove();
        assert_eq!(order(&a), [3]);
    }
}
