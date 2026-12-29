//! The text of one block as it is being edited: letters, their looks, and
//! how the lines are set. Nothing here knows about PDF files, so an
//! interface can hold it, change it and take changes back.

/// How the lines of a block are set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// Lines begin on one edge, at the left.
    #[default]
    Left,
    /// Each line in the middle.
    Center,
    /// Lines end on one edge, at the right.
    Right,
    /// Both edges straight.
    Justify,
}

/// How letters look.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The font family, without "Bold" or "Italic".
    pub font: String,
    /// Size in points, as seen on the page.
    pub size: f32,
    /// Red, green, blue.
    pub color: [u8; 3],
    /// Heavy letters.
    pub bold: bool,
    /// Slanted letters.
    pub italic: bool,
    /// A line under the letters.
    pub underline: bool,
    /// A line through the letters.
    pub strike: bool,
    /// How far above the line the letters stand, in points (superscripts).
    pub rise: f32,
    /// The look on the page this one comes from, whose font is kept as long
    /// as it can write the letters.
    pub(crate) from: Option<usize>,
}

impl Look {
    /// A plain look: Helvetica in black.
    pub fn plain(size: f32) -> Look {
        Look {
            font: "Helvetica".into(),
            size,
            color: [0; 3],
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            rise: 0.0,
            from: None,
        }
    }

    /// This look with a change.
    pub fn with(&self, change: &Restyle) -> Look {
        changed(self, change)
    }
}

/// A change to the look of some letters; what is `None` stays.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Restyle {
    /// Another font family.
    pub font: Option<String>,
    /// Another size in points.
    pub size: Option<f32>,
    /// Another colour.
    pub color: Option<[u8; 3]>,
    /// Bold or not.
    pub bold: Option<bool>,
    /// Italic or not.
    pub italic: Option<bool>,
    /// Underlined or not.
    pub underline: Option<bool>,
    /// Struck through or not.
    pub strike: Option<bool>,
}

/// One letter of a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Letter {
    pub c: char,
    /// Its look, an index into [`Content::looks`].
    pub look: usize,
    /// Its place in the text the page had; none for what was typed.
    pub was: Option<usize>,
}

/// The text of one block and how it is set.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub(crate) letters: Vec<Letter>,
    pub(crate) looks: Vec<Look>,
    /// How the lines are set.
    pub align: Align,
    /// From one line to the next, in points.
    pub leading: f32,
    /// How wide lines may get, in points.
    pub width: f32,
    /// Whether the block reads right to left.
    pub rtl: bool,
    /// How far the block was moved to the right and down, in points, as
    /// the reader sees the page.
    pub moved: (f32, f32),
    /// How far the first line begins after the others.
    pub(crate) indent: f32,
}

impl Content {
    /// An empty block of the given look.
    pub fn new(look: Look, width: f32) -> Content {
        Content {
            letters: Vec::new(),
            leading: look.size * 1.2,
            looks: vec![look],
            align: Align::Left,
            width,
            rtl: false,
            moved: (0.0, 0.0),
            indent: 0.0,
        }
    }

    /// The text.
    pub fn text(&self) -> String {
        self.letters.iter().map(|l| l.c).collect()
    }

    /// Whether the text reads right to left: its first letter with a
    /// direction says so.
    pub fn reads_rtl(&self) -> bool {
        use unicode_bidi::BidiClass::{AL, L, R};
        (self.letters.iter())
            .map(|l| unicode_bidi::bidi_class(l.c))
            .find(|b| matches!(b, L | R | AL))
            .is_some_and(|b| b != L)
    }

    /// How many letters the text has.
    pub fn len(&self) -> usize {
        self.letters.len()
    }

    /// Whether there is no text.
    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    /// The text between two places.
    pub fn slice(&self, from: usize, to: usize) -> String {
        let to = to.min(self.len());
        self.letters[from.min(to)..to].iter().map(|l| l.c).collect()
    }

    /// The look of the letter at `at`; at the end, that of the last one.
    pub fn look_at(&self, at: usize) -> &Look {
        let i = self
            .letters
            .get(at)
            .or(self.letters.last())
            .map_or(0, |l| l.look);
        &self.looks[i]
    }

    /// The look typed letters take at `at`: that of the letter before.
    pub fn look_for_typing(&self, at: usize) -> &Look {
        self.look_at(at.saturating_sub(1))
    }

    fn look_index(&mut self, look: Look) -> usize {
        self.looks
            .iter()
            .position(|l| *l == look)
            .unwrap_or_else(|| {
                self.looks.push(look);
                self.looks.len() - 1
            })
    }

    /// Puts `text` in place of the letters between two places, in the look
    /// of the letter before (or the first one replaced), or in `look`.
    /// Returns the place after the new text.
    pub fn replace(&mut self, from: usize, to: usize, text: &str, look: Option<&Look>) -> usize {
        let to = to.min(self.len());
        let from = from.min(to);
        let look = match look {
            Some(l) => self.look_index(l.clone()),
            None if to > from => self.letters[from].look,
            None => {
                let near = from.checked_sub(1).unwrap_or(from);
                self.letters.get(near).map_or(0, |l| l.look)
            }
        };
        let new: Vec<Letter> = text
            .chars()
            .filter(|&c| c == '\n' || !c.is_control())
            .map(|c| Letter {
                c: if c == '\t' { ' ' } else { c },
                look,
                was: None,
            })
            .collect();
        let end = from + new.len();
        self.letters.splice(from..to, new);
        end
    }

    /// Makes the whole text `text`, keeping the letters both have at the
    /// beginning and at the end as they are.
    pub fn set_text(&mut self, text: &str) {
        let new: Vec<char> = text.chars().collect();
        let old: Vec<char> = self.letters.iter().map(|l| l.c).collect();
        let shorter = new.len().min(old.len());
        let head = (0..shorter).take_while(|&i| new[i] == old[i]).count();
        let tail = (0..shorter - head)
            .take_while(|&i| new[new.len() - 1 - i] == old[old.len() - 1 - i])
            .count();
        let middle: String = new[head..new.len() - tail].iter().collect();
        self.replace(head, old.len() - tail, &middle, None);
    }

    /// Changes the look of the letters between two places. When that is the
    /// whole block, the space between lines grows with the size.
    pub fn restyle(&mut self, from: usize, to: usize, change: &Restyle) {
        let to = to.min(self.len());
        let whole = from == 0 && to == self.len();
        let before = self.largest();
        for i in from..to {
            let look = changed(&self.looks[self.letters[i].look], change);
            self.letters[i].look = self.look_index(look);
        }
        if self.is_empty() {
            self.looks[0] = changed(&self.looks[0], change);
        }
        let after = self.largest();
        if whole && before > 0.0 && (after - before).abs() > 0.01 {
            self.leading *= after / before;
        }
    }

    /// The look between two places, with what differs taken from the first
    /// letter.
    pub fn look_of(&self, from: usize, to: usize) -> Look {
        if to > from {
            self.look_at(from).clone()
        } else {
            self.look_for_typing(from).clone()
        }
    }

    /// Whether `test` holds for the look of every letter between two places
    /// (or of what would be typed there).
    pub fn all(&self, from: usize, to: usize, test: impl Fn(&Look) -> bool) -> bool {
        if to <= from {
            return test(self.look_for_typing(from));
        }
        self.letters[from.min(self.len())..to.min(self.len())]
            .iter()
            .all(|l| test(&self.looks[l.look]))
    }

    /// Finds `what` from `from` on. Without `case`, capitals do not matter.
    pub fn find(&self, what: &str, from: usize, case: bool) -> Option<(usize, usize)> {
        let same = |a: char, b: char| {
            a == b
                || (!case && a.to_lowercase().eq(b.to_lowercase()))
                || (a.is_whitespace() && b.is_whitespace())
        };
        let what: Vec<char> = what.chars().collect();
        if what.is_empty() {
            return None;
        }
        (from..(self.len() + 1).saturating_sub(what.len()))
            .find(|&at| {
                what.iter()
                    .zip(&self.letters[at..])
                    .all(|(&w, l)| same(w, l.c))
            })
            .map(|at| (at, at + what.len()))
    }

    /// Every place where `what` is, from the first on. With `whole`, only
    /// where it is not a part of a longer word or number.
    pub fn find_all(&self, what: &str, case: bool, whole: bool) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut at = 0;
        while let Some((from, to)) = self.find(what, at, case) {
            if whole && !self.stands_alone(from, to) {
                at = from + 1;
                continue;
            }
            out.push((from, to));
            at = to;
        }
        out
    }

    fn stands_alone(&self, from: usize, to: usize) -> bool {
        let c = |i: usize| self.letters.get(i).map(|l| l.c);
        let word = |i: Option<usize>| i.and_then(c).is_some_and(char::is_alphanumeric);
        let digit = |i: Option<usize>| i.and_then(c).is_some_and(char::is_numeric);
        let point = |i: Option<usize>| i.and_then(c).is_some_and(|c| ".,٫٬".contains(c));
        let (before, after) = (from.checked_sub(1), Some(to));
        // "5" is a part of 2.5 and of 5.2 too.
        let number = |near, far, own| point(near) && digit(far) && digit(own);
        !(word(before) && word(Some(from))
            || word(after) && word(to.checked_sub(1))
            || number(before, from.checked_sub(2), Some(from))
            || number(after, Some(to + 1), to.checked_sub(1)))
    }

    /// Puts `with` in place of each of [`Content::find_all`], and says how
    /// many there were.
    pub fn replace_all(&mut self, what: &str, with: &str, case: bool, whole: bool) -> usize {
        let places = self.find_all(what, case, whole);
        for &(from, to) in places.iter().rev() {
            self.replace(from, to, with, None);
        }
        places.len()
    }

    /// The size of the largest letters.
    pub(crate) fn largest(&self) -> f32 {
        let of = |l: &Letter| self.looks[l.look].size;
        if self.is_empty() {
            return self.looks[0].size;
        }
        self.letters.iter().map(of).fold(0.0, f32::max)
    }
}

fn changed(look: &Look, change: &Restyle) -> Look {
    let mut new = look.clone();
    if let Some(font) = &change.font {
        new.font.clone_from(font);
    }
    if let Some(size) = change.size {
        let size = size.clamp(1.0, 1000.0);
        new.rise *= size / new.size.max(0.1);
        new.size = size;
    }
    new.color = change.color.unwrap_or(new.color);
    new.bold = change.bold.unwrap_or(new.bold);
    new.italic = change.italic.unwrap_or(new.italic);
    new.underline = change.underline.unwrap_or(new.underline);
    new.strike = change.strike.unwrap_or(new.strike);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(text: &str) -> Content {
        let mut c = Content::new(Look::plain(10.0), 200.0);
        c.replace(0, 0, text, None);
        for (i, l) in c.letters.iter_mut().enumerate() {
            l.was = Some(i);
        }
        c
    }

    #[test]
    fn a_new_text_keeps_the_letters_around_the_change() {
        let mut c = content("The old name stays");
        c.set_text("The new name stays");
        assert_eq!(c.text(), "The new name stays");
        let kept = c.letters.iter().filter(|l| l.was.is_some()).count();
        assert_eq!(kept, 15);
        c.set_text("");
        assert!(c.is_empty());
        c.set_text("Back");
        assert_eq!(c.text(), "Back");
    }

    #[test]
    fn looks_change_for_some_letters_only() {
        let mut c = content("one two");
        let bold = Restyle {
            bold: Some(true),
            ..Default::default()
        };
        c.restyle(4, 7, &bold);
        assert!(c.look_at(5).bold && !c.look_at(1).bold);
        assert!(c.all(4, 7, |l| l.bold) && !c.all(0, 7, |l| l.bold));
        // Typing goes on in the look before it.
        c.replace(7, 7, "!", None);
        assert!(c.look_at(7).bold);
        let big = Restyle {
            size: Some(20.0),
            ..Default::default()
        };
        let len = c.len();
        c.restyle(0, len, &big);
        assert_eq!(c.leading, 24.0);
    }

    #[test]
    fn finding_ignores_capitals_when_asked() {
        let c = content("Clinic and clinic");
        assert_eq!(c.find("clinic", 0, true), Some((11, 17)));
        assert_eq!(c.find("clinic", 0, false), Some((0, 6)));
        assert_eq!(c.find("clinics", 0, false), None);
    }

    #[test]
    fn a_number_inside_a_longer_one_is_left() {
        let mut c = Content::new(Look::plain(10.0), 200.0);
        c.replace(0, 0, "5 mg, 25 mg, 2.5 mg, 5.2 mg, 5.", None);
        assert_eq!(c.clone().replace_all("5", "7", true, false), 5);
        assert_eq!(c.replace_all("5", "7", true, true), 2);
        assert_eq!(c.text(), "7 mg, 25 mg, 2.5 mg, 5.2 mg, 7.");
        assert_eq!(c.replace_all("MG", "g", true, true), 0);
        assert_eq!(c.replace_all("MG", "g", false, true), 4);
    }
}
