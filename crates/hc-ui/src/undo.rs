//! Undo for plain text: a step ends at each space, after a pause and
//! around anything that is not one letter typed or deleted.

use std::time::{Duration, Instant};

/// A longer rest than this between two letters starts a new step.
const PAUSE: Duration = Duration::from_millis(1500);
/// The text all steps together may hold; the oldest go first.
const MOST: usize = 32 << 20;

/// The text at one moment, and where the caret was (in bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    text: String,
    caret: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Typed { space: bool },
    Deleted,
    Other,
}

/// The steps of one text.
#[derive(Debug, Default)]
pub struct Undo {
    steps: Vec<Step>,
    /// The step in view.
    at: usize,
    last: Option<(Change, Instant)>,
}

/// What made `new` out of `old`, when it was one letter.
fn change(old: &str, new: &str, caret: usize) -> Change {
    let (longer, shorter, typed) = if new.len() > old.len() {
        (new, old, true)
    } else {
        (old, new, false)
    };
    let more = longer.len() - shorter.len();
    let start = if typed {
        caret.checked_sub(more)
    } else {
        Some(caret)
    };
    let Some(start) = start.filter(|s| shorter.is_char_boundary(*s)) else {
        return Change::Other;
    };
    let Some(piece) = longer.get(start..start + more) else {
        return Change::Other;
    };
    let one = piece.chars().count() == 1
        && longer[..start] == shorter[..start]
        && longer[start + more..] == shorter[start..];
    match (one, typed) {
        (true, true) => Change::Typed {
            space: piece.starts_with(char::is_whitespace),
        },
        (true, false) => Change::Deleted,
        _ => Change::Other,
    }
}

impl Undo {
    /// Starts again with a text just opened.
    pub fn open(&mut self, text: &str) {
        *self = Self {
            steps: vec![Step {
                text: text.into(),
                caret: 0,
            }],
            at: 0,
            last: None,
        };
    }

    /// The text changed at `now`; the caret stands at `caret`.
    pub fn changed(&mut self, text: &str, caret: usize, now: Instant) {
        if self.steps.is_empty() {
            self.open("");
        }
        let old = &self.steps[self.at];
        if old.text == text {
            return;
        }
        let made = change(&old.text, text, caret);
        let goes_on = self.at > 0
            && self.at + 1 == self.steps.len()
            && self.last.is_some_and(|(before, when)| {
                now.duration_since(when) < PAUSE
                    && match (before, made) {
                        // The space belongs to the word before it.
                        (Change::Typed { space: a }, Change::Typed { space: b }) => !a || b,
                        (Change::Deleted, Change::Deleted) => true,
                        _ => false,
                    }
            });
        let step = Step {
            text: text.into(),
            caret,
        };
        if goes_on {
            self.steps[self.at] = step;
        } else {
            self.steps.truncate(self.at + 1);
            self.steps.push(step);
            self.at += 1;
            let mut held: usize = self.steps.iter().map(|s| s.text.len()).sum();
            while held > MOST && self.at > 1 {
                held -= self.steps.remove(0).text.len();
                self.at -= 1;
            }
        }
        self.last = Some((made, now));
    }

    /// Whether there is a step back.
    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    /// Whether there is a step forward.
    pub fn can_redo(&self) -> bool {
        self.at + 1 < self.steps.len()
    }

    /// One step back: the text and the caret.
    pub fn undo(&mut self) -> Option<(&str, usize)> {
        self.at = self.at.checked_sub(1)?;
        self.last = None;
        let s = &self.steps[self.at];
        // Where the change was, when the step had no caret of its own.
        let caret = match self.at {
            0 => same_start(&s.text, &self.steps[1].text),
            _ => s.caret,
        };
        Some((&s.text, caret))
    }

    /// One step forward again.
    pub fn redo(&mut self) -> Option<(&str, usize)> {
        if !self.can_redo() {
            return None;
        }
        self.at += 1;
        self.last = None;
        let s = &self.steps[self.at];
        Some((&s.text, s.caret))
    }
}

/// How many bytes two texts share from the start.
fn same_start(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(u: &mut Undo, text: &mut String, more: &str, at: &mut Instant) {
        for c in more.chars() {
            text.push(c);
            *at += Duration::from_millis(100);
            u.changed(text, text.len(), *at);
        }
    }

    #[test]
    fn a_step_is_a_word_and_a_pause_ends_one() {
        let (mut u, mut t, mut at) = (Undo::default(), String::from("# "), Instant::now());
        u.open(&t);
        assert!(!u.can_undo() && !u.can_redo());
        typed(&mut u, &mut t, "four خمسة six", &mut at);
        assert_eq!(u.undo().unwrap().0, "# four خمسة ");
        assert_eq!(u.undo().unwrap().0, "# four ");
        assert_eq!(u.redo().unwrap().0, "# four خمسة ");
        assert_eq!(u.redo().unwrap().0, "# four خمسة six");
        assert!(u.redo().is_none());
        at += Duration::from_secs(5);
        typed(&mut u, &mut t, "ty", &mut at);
        assert_eq!(u.undo().unwrap().0, "# four خمسة six");
        // Typing after going back drops what was undone.
        let mut t = String::from("# four خمسة six");
        typed(&mut u, &mut t, "!", &mut at);
        assert!(!u.can_redo());
    }

    #[test]
    fn deleting_and_formatting_are_steps_of_their_own() {
        let (mut u, mut at) = (Undo::default(), Instant::now());
        u.open("abc");
        for (text, caret) in [("ab", 2), ("a", 1)] {
            at += Duration::from_millis(50);
            u.changed(text, caret, at);
        }
        u.changed("**a**", 5, at);
        assert_eq!(u.undo().unwrap(), ("a", 1));
        assert_eq!(u.undo().unwrap(), ("abc", 1));
        assert!(!u.can_undo());
    }
}
