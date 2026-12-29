//! Typing in a block of a PDF's text: the caret, what is selected, the looks
//! of the next letters and the steps to undo. Nothing here knows the window
//! or the PDF: [`super`] draws what comes out.

use std::ops::Range;

use hc_pdf::editor::{Align, Content, Look, Outcome, Restyle};

/// Which text is being changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    /// A block the page has, by its place in the page's list.
    Block(usize),
    /// New text, beginning at a point of the page (in parts of it).
    New((f32, f32)),
}

/// Where the caret goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Start,
    End,
}

/// What the last step was: letters typed one after the other are one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Letter,
    Space,
    Erase,
    Pull,
    Other,
}

#[derive(Debug, Clone)]
struct Snap {
    content: Content,
    caret: usize,
    anchor: usize,
    gone: bool,
}

/// A block of text that is open for typing.
#[derive(Debug)]
pub struct Typing {
    /// Its page, from 0.
    pub page: usize,
    pub what: What,
    /// The text the page had.
    was: Content,
    pub now: Content,
    pub caret: usize,
    pub anchor: usize,
    /// The block is deleted.
    pub gone: bool,
    /// Why its letters cannot be changed. It can be moved and deleted.
    pub locked: Option<String>,
    /// How it was drawn last.
    pub seen: Outcome,
    /// The look chosen for what is typed next.
    look: Option<Look>,
    back: Vec<Snap>,
    forth: Vec<Snap>,
    last: Option<Step>,
    /// Where the caret wants to be along the line while it goes up and down.
    goal: Option<f32>,
    /// The page's width and height in points.
    size: (f32, f32),
}

/// Steps kept for undo.
const STEPS: usize = 200;

/// Marks that stand on the letter before them: the caret passes both at once.
fn joins(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36f}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}'
        | '\u{670}' | '\u{6d6}'..='\u{6ed}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}')
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || joins(c)
}

/// A caret: its middle, the directions along and across its line, and how
/// tall it is.
type Frame = ((f32, f32), (f32, f32), (f32, f32), f32);

impl Typing {
    pub fn new(
        page: usize,
        what: What,
        content: Content,
        locked: Option<String>,
        size: (f32, f32),
    ) -> Typing {
        let end = content.len();
        Typing {
            page,
            what,
            was: content.clone(),
            now: content,
            caret: end,
            anchor: end,
            gone: false,
            locked,
            seen: Outcome::default(),
            look: None,
            back: Vec::new(),
            forth: Vec::new(),
            last: None,
            goal: None,
            size,
        }
    }

    /// Whether the page is to change.
    pub fn changed(&self) -> bool {
        match self.what {
            What::New(_) => !self.gone && !self.now.text().trim().is_empty(),
            What::Block(_) => self.gone || self.now != self.was,
        }
    }

    /// The page's width and height in points.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// The text to put on the page: none when the block is deleted.
    pub fn result(&self) -> Content {
        let mut content = self.now.clone();
        if self.gone {
            content.replace(0, content.len(), "", None);
            content.moved = (0.0, 0.0);
        }
        content
    }

    pub fn can_undo(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.forth.is_empty()
    }

    /// The letters picked, first to last.
    pub fn picked(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn letters(&self) -> Vec<char> {
        self.now.text().chars().collect()
    }

    fn snap(&self) -> Snap {
        Snap {
            content: self.now.clone(),
            caret: self.caret,
            anchor: self.anchor,
            gone: self.gone,
        }
    }

    fn step(&mut self, step: Step) {
        let goes_on = match step {
            Step::Letter | Step::Erase | Step::Pull => self.last == Some(step),
            // A space ends the word it follows, and belongs to it.
            Step::Space => matches!(self.last, Some(Step::Letter | Step::Space)),
            Step::Other => false,
        };
        if !goes_on {
            self.back.push(self.snap());
            if self.back.len() > STEPS {
                self.back.remove(0);
            }
        }
        self.forth.clear();
        self.last = Some(step);
        self.goal = None;
    }

    fn take(&mut self, s: Snap) {
        self.now = s.content;
        self.caret = s.caret;
        self.anchor = s.anchor;
        self.gone = s.gone;
        self.last = None;
        self.look = None;
        self.goal = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.back.pop() else {
            return false;
        };
        self.forth.push(self.snap());
        self.take(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.forth.pop() else {
            return false;
        };
        self.back.push(self.snap());
        self.take(s);
        true
    }

    /// Puts `text` in place of what is picked.
    pub fn write(&mut self, text: &str) {
        let one = text.chars().count() == 1;
        let picked = self.picked();
        self.step(match text.chars().next() {
            Some(c) if one && picked.is_empty() && c.is_whitespace() => Step::Space,
            Some(_) if one && picked.is_empty() => Step::Letter,
            _ => Step::Other,
        });
        let look = self.look.take();
        self.caret = (self.now).replace(picked.start, picked.end, text, look.as_ref());
        self.anchor = self.caret;
    }

    /// Takes away what is picked, or the letter (or word) beside the caret.
    pub fn erase(&mut self, before: bool, word: bool) {
        let mut range = self.picked();
        if range.is_empty() {
            let to = match (before, word) {
                (true, true) => self.word_before(self.caret),
                (false, true) => self.word_after(self.caret),
                // One mark at a time goes from behind.
                (true, false) => self.caret.saturating_sub(1),
                (false, false) => self.beside(self.caret, true),
            };
            range = self.caret.min(to)..self.caret.max(to);
            if range.is_empty() {
                return;
            }
            self.step(Step::Erase);
        } else {
            self.step(Step::Other);
        }
        // What is typed next looks like what went.
        self.look = Some(self.now.look_at(range.start).clone());
        self.now.replace(range.start, range.end, "", None);
        self.caret = range.start;
        self.anchor = range.start;
    }

    /// The look at the caret or of what is picked.
    pub fn look(&self) -> Look {
        let picked = self.picked();
        match &self.look {
            Some(look) if picked.is_empty() => look.clone(),
            _ => self.now.look_of(picked.start, picked.end),
        }
    }

    pub fn all(&self, test: impl Fn(&Look) -> bool) -> bool {
        let picked = self.picked();
        match &self.look {
            Some(look) if picked.is_empty() => test(look),
            _ => self.now.all(picked.start, picked.end, test),
        }
    }

    /// Changes the look of what is picked, or of what is typed next.
    pub fn restyle(&mut self, change: &Restyle) {
        let picked = self.picked();
        if picked.is_empty() && !self.now.is_empty() {
            self.look = Some(self.look().with(change));
            return;
        }
        self.step(Step::Other);
        self.look = None;
        self.now.restyle(picked.start, picked.end, change);
    }

    pub fn set_align(&mut self, align: Align) {
        self.step(Step::Other);
        self.now.align = align;
    }

    /// The space between lines, in heights of the letters.
    pub fn set_spacing(&mut self, lines: f32) {
        self.step(Step::Other);
        self.now.leading = self.largest() * 1.2 * lines;
    }

    fn largest(&self) -> f32 {
        (0..self.now.len().max(1))
            .map(|i| self.now.look_at(i).size)
            .fold(1.0, f32::max)
    }

    pub fn spacing(&self) -> f32 {
        self.now.leading / (self.largest() * 1.2)
    }

    /// Turns the reading direction of the block; its lines then begin at the
    /// other edge.
    pub fn set_rtl(&mut self, rtl: bool) {
        self.step(Step::Other);
        if self.now.rtl != rtl {
            self.now.align = match self.now.align {
                Align::Left => Align::Right,
                Align::Right => Align::Left,
                same => same,
            };
        }
        self.now.rtl = rtl;
    }

    pub fn delete(&mut self) {
        self.step(Step::Other);
        self.gone = true;
    }

    /// Moves the block, in parts of the page. One pull is one step.
    pub fn pull(&mut self, x: f32, y: f32) {
        self.step(Step::Pull);
        self.now.moved.0 += x * self.size.0;
        self.now.moved.1 += y * self.size.1;
    }

    /// Makes the lines longer or shorter, in parts of the page.
    pub fn widen(&mut self, by: f32) {
        self.step(Step::Pull);
        self.now.width = (self.now.width + by * self.size.0).max(24.0);
    }

    /// The pull has ended; the next is a step of its own.
    pub fn let_go(&mut self) {
        self.last = None;
    }

    pub fn pick(&mut self, from: usize, to: usize) {
        self.anchor = from.min(self.now.len());
        self.caret = to.min(self.now.len());
        self.last = None;
        self.look = None;
        self.goal = None;
    }

    /// The place one letter on, over the marks on it.
    fn beside(&self, at: usize, on: bool) -> usize {
        let letters = self.letters();
        if on {
            let mut to = (at + 1).min(letters.len());
            while to < letters.len() && joins(letters[to]) {
                to += 1;
            }
            to
        } else {
            let mut to = at.saturating_sub(1);
            while to > 0 && letters.get(to).is_some_and(|c| joins(*c)) {
                to -= 1;
            }
            to
        }
    }

    fn word_after(&self, at: usize) -> usize {
        let l = self.letters();
        let mut i = at;
        if i < l.len() && !l[i].is_whitespace() {
            let kind = in_word(l[i]);
            while i < l.len() && !l[i].is_whitespace() && in_word(l[i]) == kind {
                i += 1;
            }
        }
        while i < l.len() && l[i].is_whitespace() {
            i += 1;
        }
        i
    }

    fn word_before(&self, at: usize) -> usize {
        let l = self.letters();
        let mut i = at;
        while i > 0 && l[i - 1].is_whitespace() {
            i -= 1;
        }
        if i > 0 {
            let kind = in_word(l[i - 1]);
            while i > 0 && !l[i - 1].is_whitespace() && in_word(l[i - 1]) == kind {
                i -= 1;
            }
        }
        i
    }

    /// The word around a place.
    pub fn pick_word(&mut self, at: usize) {
        let l = self.letters();
        let near = if at < l.len() && in_word(l[at]) {
            at
        } else {
            at.saturating_sub(1)
        };
        let Some(kind) = l.get(near).map(|c| in_word(*c)) else {
            return;
        };
        let same = |c: &char| in_word(*c) == kind && c.is_whitespace() == l[near].is_whitespace();
        let from = near - l[..near].iter().rev().take_while(|c| same(c)).count();
        let to = near + l[near..].iter().take_while(|c| same(c)).count();
        self.pick(from, to);
    }

    fn line_of(&self, at: usize) -> Option<usize> {
        let lines = &self.seen.lines;
        lines
            .iter()
            .position(|l| l.from <= at && at <= l.to)
            // Between two lines stands the space that was not drawn.
            .or_else(|| lines.iter().rposition(|l| l.to < at))
            .or(if lines.is_empty() { None } else { Some(0) })
    }

    /// Where the caret stands: two points in parts of the page, the lower
    /// end first.
    pub fn caret_at(&self, at: usize) -> Option<[f32; 4]> {
        let l = &self.seen.lines[self.line_of(at)?];
        let i = at.clamp(l.from, l.to) - l.from;
        l.carets.get(i).or(l.carets.last()).copied()
    }

    /// The frame of a caret, in points.
    fn frame(&self, c: [f32; 4]) -> Frame {
        let (w, h) = self.size;
        let (x0, y0, x1, y1) = (c[0] * w, c[1] * h, c[2] * w, c[3] * h);
        let tall = (x1 - x0).hypot(y1 - y0).max(0.01);
        let up = ((x1 - x0) / tall, (y1 - y0) / tall);
        (((x0 + x1) / 2.0, (y0 + y1) / 2.0), (-up.1, up.0), up, tall)
    }

    /// The place nearest to a point, in parts of the page.
    pub fn nearest(&self, x: f32, y: f32) -> usize {
        let (x, y) = (x * self.size.0, y * self.size.1);
        let mut best = (f32::MAX, f32::MAX, self.now.len());
        for l in &self.seen.lines {
            let Some(first) = l.carets.first() else {
                continue;
            };
            let (mid, _, up, tall) = self.frame(*first);
            let off = ((x - mid.0) * up.0 + (y - mid.1) * up.1).abs();
            let off = (off - tall / 2.0).max(0.0);
            for (i, c) in l.carets.iter().enumerate() {
                let (mid, along, ..) = self.frame(*c);
                let far = ((x - mid.0) * along.0 + (y - mid.1) * along.1).abs();
                if off < best.0 - 0.01 || (off < best.0 + 0.01 && far < best.1) {
                    best = (off, far, l.from + i);
                }
            }
        }
        best.2.min(self.now.len())
    }

    pub fn go(&mut self, go: Go, extend: bool) {
        let picked = self.picked();
        // The arrows follow the page: in Arabic, left goes on.
        let on = match go {
            Go::Left | Go::WordLeft => self.now.rtl,
            _ => !self.now.rtl,
        };
        let goal = self.goal;
        let to = match go {
            Go::Left | Go::Right if !picked.is_empty() && !extend => {
                if on {
                    picked.end
                } else {
                    picked.start
                }
            }
            Go::Left | Go::Right => self.beside(self.caret, on),
            Go::WordLeft | Go::WordRight if on => self.word_after(self.caret),
            Go::WordLeft | Go::WordRight => self.word_before(self.caret),
            Go::LineStart | Go::LineEnd => match self.line_of(self.caret) {
                Some(l) if go == Go::LineStart => self.seen.lines[l].from,
                Some(l) => self.seen.lines[l].to,
                None => self.caret,
            },
            Go::Start => 0,
            Go::End => self.now.len(),
            Go::Up | Go::Down => self.beyond(go == Go::Down),
        };
        let goal = match go {
            Go::Up | Go::Down => self.goal.or(goal),
            _ => None,
        };
        self.caret = to.min(self.now.len());
        if !extend {
            self.anchor = self.caret;
        }
        self.last = None;
        self.look = None;
        self.goal = goal;
    }

    /// The place above or below the caret.
    fn beyond(&mut self, down: bool) -> usize {
        let (Some(line), Some(c)) = (self.line_of(self.caret), self.caret_at(self.caret)) else {
            return self.caret;
        };
        let (mid, along, ..) = self.frame(c);
        let goal = self.goal.unwrap_or(mid.0 * along.0 + mid.1 * along.1);
        self.goal = Some(goal);
        let next = if down {
            line + 1
        } else {
            match line.checked_sub(1) {
                Some(n) => n,
                None => return 0,
            }
        };
        let Some(l) = self.seen.lines.get(next) else {
            return self.now.len();
        };
        let far = |c: &[f32; 4]| {
            let (mid, ..) = self.frame(*c);
            (mid.0 * along.0 + mid.1 * along.1 - goal).abs()
        };
        (l.carets.iter().enumerate())
            .min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
            .map_or(self.caret, |(i, _)| l.from + i)
    }

    /// What lies under the picked letters: four corners each, in parts of
    /// the page.
    pub fn washes(&self) -> Vec<[f32; 8]> {
        let picked = self.picked();
        let mut out = Vec::new();
        for l in &self.seen.lines {
            let from = picked.start.max(l.from);
            let to = picked.end.min(l.to);
            // Letters that follow each other are one piece, so that no seam
            // shows between them.
            let mut piece: Option<([f32; 4], [f32; 4])> = None;
            for i in from..to {
                let (Some(a), Some(b)) = (l.carets.get(i - l.from), l.ends.get(i - l.from)) else {
                    continue;
                };
                piece = Some(match piece {
                    Some((start, end))
                        if (end[0] - a[0]).abs() + (end[1] - a[1]).abs() < 0.0015 =>
                    {
                        (start, *b)
                    }
                    Some((start, end)) => {
                        out.push(quad(start, end));
                        (*a, *b)
                    }
                    None => (*a, *b),
                });
            }
            if let Some((start, end)) = piece {
                out.push(quad(start, end));
            }
        }
        out
    }
}

fn quad(a: [f32; 4], b: [f32; 4]) -> [f32; 8] {
    [a[0], a[1], a[2], a[3], b[2], b[3], b[0], b[1]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_pdf::editor::SeenLine;

    /// A block of 10-point letters, each a hundredth of the page wide, in
    /// lines of `wide` letters.
    fn typing(text: &str, wide: usize, rtl: bool) -> Typing {
        let mut content = Content::new(Look::plain(10.0), 200.0);
        content.replace(0, 0, text, None);
        content.rtl = rtl;
        let mut t = Typing::new(0, What::Block(0), content, None, (100.0, 100.0));
        let n = t.now.len();
        t.seen.lines = (0..n.max(1))
            .step_by(wide)
            .enumerate()
            .map(|(k, from)| {
                let to = (from + wide - 1).min(n);
                let y = 0.2 + k as f32 * 0.1;
                let at = |i: usize| {
                    let x = i as f32 * 0.01;
                    let x = if rtl { 0.9 - x } else { 0.1 + x };
                    [x, y, x, y - 0.08]
                };
                SeenLine {
                    from,
                    to,
                    carets: (0..=to - from).map(at).collect(),
                    ends: (1..=to - from).map(at).collect(),
                }
            })
            .collect();
        t
    }

    #[test]
    fn a_word_typed_is_one_step_to_undo() {
        let mut t = typing("one", 50, false);
        for c in [" ", "t", "w", "o"] {
            t.write(c);
        }
        assert_eq!(t.now.text(), "one two");
        assert!(t.undo());
        assert_eq!(t.now.text(), "one ");
        assert!(t.undo());
        assert_eq!(t.now.text(), "one");
        assert!(!t.undo() && !t.changed());
        assert!(t.redo() && t.redo() && !t.redo());
        assert_eq!((t.now.text().as_str(), t.caret), ("one two", 7));
    }

    #[test]
    fn typing_replaces_what_is_picked_and_keeps_its_look() {
        let mut t = typing("take 5 mg now", 50, false);
        t.pick_word(6);
        assert_eq!(t.picked(), 5..6);
        t.restyle(&Restyle {
            bold: Some(true),
            ..Restyle::default()
        });
        t.write("7");
        t.write("5");
        assert_eq!(t.now.text(), "take 75 mg now");
        assert!(t.now.all(5, 7, |l| l.bold) && !t.now.look_at(8).bold);
        t.erase(true, false);
        t.erase(true, false);
        t.write("9");
        assert!(t.now.look_at(5).bold, "it looks like what went");
    }

    #[test]
    fn a_look_chosen_at_the_caret_is_for_what_comes() {
        let mut t = typing("one", 50, false);
        t.restyle(&Restyle {
            italic: Some(true),
            ..Restyle::default()
        });
        assert!(t.all(|l| l.italic) && !t.can_undo());
        t.write("x");
        assert!(t.now.look_at(3).italic && !t.now.look_at(0).italic);
    }

    #[test]
    fn the_caret_goes_over_words_lines_and_marks() {
        let mut t = typing("aaa bbb-cc ddd", 5, false);
        t.pick(0, 0);
        t.go(Go::WordRight, false);
        assert_eq!(t.caret, 4);
        t.go(Go::Down, false);
        assert_eq!(t.caret, 9);
        t.go(Go::LineStart, false);
        assert_eq!(t.caret, 5);
        t.go(Go::Down, true);
        assert_eq!(t.picked(), 5..10);
        t.go(Go::Left, false);
        assert_eq!(t.caret, 5, "to the start of what was picked");
        t.go(Go::Up, false);
        t.go(Go::Up, false);
        assert_eq!(t.caret, 0);
        t.go(Go::End, false);
        t.erase(true, true);
        assert_eq!(t.now.text(), "aaa bbb-cc ");
        // The vowel sign stands on its letter.
        let mut t = typing("\u{628}\u{64e}\u{62a}", 50, true);
        t.pick(0, 0);
        t.go(Go::Left, false);
        assert_eq!(t.caret, 2, "in Arabic, left goes on");
        t.go(Go::Right, false);
        assert_eq!(t.caret, 0);
    }

    #[test]
    fn a_point_finds_its_letter_and_picks_are_whole_pieces() {
        let t = typing("abcdefgh", 5, false);
        assert_eq!(t.nearest(0.131, 0.15), 3);
        assert_eq!(t.nearest(0.9, 0.31), 8, "beyond the end of a line");
        let mut t = typing("abcdefgh", 50, true);
        assert_eq!(t.nearest(0.868, 0.15), 3);
        t.pick(1, 4);
        let w = t.washes();
        assert_eq!(w.len(), 1);
        assert!((w[0][0] - 0.89).abs() < 1e-4 && (w[0][6] - 0.86).abs() < 1e-4);
    }

    #[test]
    fn a_block_moves_and_goes_in_one_step_each() {
        let mut t = typing("abc", 50, false);
        t.pull(0.1, 0.0);
        t.pull(0.1, 0.05);
        t.let_go();
        assert!((t.now.moved.0 - 20.0).abs() < 0.01 && t.changed());
        t.delete();
        assert!(t.result().is_empty() && t.result().moved == (0.0, 0.0));
        t.undo();
        assert!(!t.gone && t.now.moved.0 > 19.0);
        t.undo();
        assert!(!t.changed());
    }
}
