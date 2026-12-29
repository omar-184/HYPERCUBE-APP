//! Breaking a changed text into lines.
//!
//! Lines nobody touched stay as they are, with the breaks and spaces they
//! had: only from the first change on is the text set again, and only until
//! it falls back into the old lines.

use super::content::{Align, Content};
use super::page::Block;

/// A line of the changed text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Laid {
    /// Its letters, without the space or line break after it.
    pub from: usize,
    pub to: usize,
    /// Where the next line begins.
    pub next: usize,
    /// The old line it still is.
    pub old: Option<usize>,
    /// It ends a paragraph, so its words are not spread.
    pub last: bool,
    /// It begins a paragraph.
    pub first: bool,
    /// Its place across the lines.
    pub base: f32,
}

/// Breaks `now` into lines; `was` is the block as the page has it, and
/// `measure` tells how wide some of the letters are.
pub(crate) fn lay(
    now: &Content,
    was: &Block,
    measure: &mut dyn FnMut(usize, usize) -> f32,
) -> Vec<Laid> {
    let letters = &now.letters;
    let count = letters.len();
    let mut out: Vec<Laid> = Vec::new();
    let mut at = 0;
    let mut first = true;
    let same_width = (now.width - was.content.width).abs() < 0.01;
    while at < count || (out.is_empty() && count == 0) {
        if count == 0 {
            break;
        }
        let old = whole_line(now, was, at);
        let end = match old {
            Some(k) if same_width && stays(now, was, k, at, measure) => {
                at + was.lines[k].to - was.lines[k].from
            }
            _ => {
                let indent = if first { now.indent.max(0.0) } else { 0.0 };
                fill(now, at, now.width - indent, measure)
            }
        };
        // The line it is after all, when it broke where it did before.
        let old = old.filter(|&k| end - at == was.lines[k].to - was.lines[k].from);
        let mut next = end;
        while next < count && letters[next].c == ' ' {
            next += 1;
        }
        let broken = next < count && letters[next].c == '\n';
        if broken {
            next += 1;
        }
        out.push(Laid {
            from: at,
            to: end,
            next,
            old,
            last: broken || next >= count,
            first,
            base: 0.0,
        });
        first = broken;
        at = next;
        // A break at the very end opens an empty line.
        if broken && next == count {
            out.push(Laid {
                from: count,
                to: count,
                next: count,
                old: None,
                last: true,
                first: true,
                base: 0.0,
            });
        }
    }
    let same_step = (now.leading - was.content.leading).abs() < 0.01;
    for i in 0..out.len() {
        out[i].base = match (i, was.lines.get(i)) {
            (_, Some(line)) if same_step => line.base,
            (0, _) => was.first,
            _ => out[i - 1].base - now.leading,
        };
    }
    out
}

/// The old line whose letters all stand from `at` on, unchanged.
fn whole_line(now: &Content, was: &Block, at: usize) -> Option<usize> {
    let first = now.letters[at].was?;
    let k = was
        .lines
        .iter()
        .position(|l| l.from == first && l.to > l.from)?;
    let line = &was.lines[k];
    let len = line.to - line.from;
    let letters = now.letters.get(at..at + len)?;
    let same = letters
        .iter()
        .zip(line.from..)
        .all(|(l, i)| l.was == Some(i) && l.look == was.content.letters[i].look);
    let ends = match now.letters.get(at + len) {
        None => true,
        Some(l) if l.c == ' ' || l.c == '\n' => true,
        // The next line, after a hyphen.
        Some(l) => l.was == Some(line.to),
    };
    (same && ends).then_some(k)
}

/// Whether an old line still ends where it did: what comes after it is as
/// it was, or does not fit.
fn stays(
    now: &Content,
    was: &Block,
    k: usize,
    at: usize,
    measure: &mut dyn FnMut(usize, usize) -> f32,
) -> bool {
    let line = &was.lines[k];
    let end = at + line.to - line.from;
    let Some(after) = now.letters.get(end) else {
        return true;
    };
    if after.c == '\n' {
        return true;
    }
    let mut from = end;
    while now.letters.get(from).is_some_and(|l| l.c == ' ') {
        from += 1;
    }
    let to = word_end(now, from);
    let Some(next) = was.lines.get(k + 1) else {
        // Text was added after the last line.
        return measure(at, to) > now.width * 1.003 + 0.5;
    };
    let old = word_end(&was.content, next.from);
    let same = from - end <= 1
        && to - from == old - next.from
        && now.letters[from..to]
            .iter()
            .zip(next.from..)
            .all(|(l, i)| l.was == Some(i) && l.look == was.content.letters[i].look);
    same || measure(at, to) > now.width * 1.003 + 0.5
}

/// Where the word at `from` ends; a hyphen ends one too.
fn word_end(content: &Content, from: usize) -> usize {
    let letters = &content.letters;
    let mut at = from;
    while at < letters.len() && !matches!(letters[at].c, ' ' | '\n') {
        let hyphen = letters[at].c == '-' && at > from && letters[at - 1].c.is_alphabetic();
        at += 1;
        if hyphen && letters.get(at).is_some_and(|l| l.c.is_alphabetic()) {
            break;
        }
    }
    at
}

/// The end of a line that begins at `at` and is at most `width` wide.
fn fill(
    now: &Content,
    at: usize,
    width: f32,
    measure: &mut dyn FnMut(usize, usize) -> f32,
) -> usize {
    let most = width * 1.003 + 0.5;
    let letters = &now.letters;
    let mut end = at;
    loop {
        let mut from = end;
        while from < letters.len() && letters[from].c == ' ' {
            from += 1;
        }
        if from >= letters.len() || letters[from].c == '\n' {
            // Spaces typed at the end stay on the line.
            return if end == at { from } else { end };
        }
        let to = word_end(now, from);
        if measure(at, to) > most {
            if end > at {
                return end;
            }
            // A word wider than the line is cut.
            let mut cut = from + 1;
            while cut < to && measure(at, cut + 1) <= most {
                cut += 1;
            }
            return cut;
        }
        end = to;
    }
}

/// Where a line of `width` begins between two edges.
pub(crate) fn place(align: Align, rtl: bool, last: bool, edges: (f32, f32), width: f32) -> f32 {
    match align {
        Align::Left => edges.0,
        Align::Right => edges.1 - width,
        Align::Center => (edges.0 + edges.1 - width) / 2.0,
        Align::Justify if rtl && last => edges.1 - width,
        Align::Justify => edges.0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::content::Look;
    use super::super::page::Line;
    use super::*;

    /// A block whose letters are 5 wide, in the given lines.
    fn block(lines: &[&str], width: f32) -> Block {
        let mut content = Content::new(Look::plain(10.0), width);
        content.replace(0, 0, &lines.join(" "), None);
        for (i, l) in content.letters.iter_mut().enumerate() {
            l.was = Some(i);
        }
        let mut from = 0;
        let lines = (lines.iter().enumerate())
            .map(|(i, l)| {
                let to = from + l.chars().count();
                let line = Line {
                    from,
                    to,
                    start: 0.0,
                    end: 5.0 * (to - from) as f32,
                    base: 700.0 - 12.0 * i as f32,
                    places: Vec::new(),
                    objects: vec![i],
                    strokes: Vec::new(),
                };
                from = to + 1;
                line
            })
            .collect();
        content.leading = 12.0;
        Block {
            content,
            lines,
            along: (1.0, 0.0),
            start: 0.0,
            end: width,
            first: 700.0,
            locked: None,
        }
    }

    fn texts(now: &Content, was: &Block) -> Vec<(String, Option<usize>)> {
        lay(now, was, &mut |a, b| 5.0 * (b - a) as f32)
            .iter()
            .map(|l| (now.slice(l.from, l.to), l.old))
            .collect()
    }

    #[test]
    fn only_the_lines_from_the_change_on_are_set_again() {
        // The second line had room for "ends", yet nobody touched it.
        let was = block(
            &["one two three", "four five", "ends here now", "and more"],
            75.0,
        );
        assert!(
            texts(&was.content, &was)
                .iter()
                .all(|(_, old)| old.is_some())
        );
        let mut now = was.content.clone();
        let at = now.text().find("here").unwrap();
        now.replace(at, at + 4, "there", None);
        let got = texts(&now, &was);
        assert_eq!(got[0], ("one two three".into(), Some(0)));
        assert_eq!(got[1], ("four five".into(), Some(1)));
        assert_eq!(got[2], ("ends there now".into(), None));
        assert_eq!(got[3], ("and more".into(), Some(3)));
    }

    #[test]
    fn text_flows_until_it_meets_the_old_lines() {
        let was = block(&["aaaa bbbb cccc", "dddd eeee ffff", "gggg hhhh"], 70.0);
        let mut now = was.content.clone();
        now.replace(5, 5, "new words go here ", None);
        let got = texts(&now, &was);
        let lines: Vec<&str> = got.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(
            lines,
            [
                "aaaa new words",
                "go here bbbb",
                "cccc dddd eeee",
                "ffff gggg hhhh"
            ]
        );
        // Taking the new words out again gives the page as it was.
        now.replace(5, 23, "", None);
        assert_eq!(
            texts(&now, &was).iter().filter(|g| g.1.is_some()).count(),
            3
        );
    }

    #[test]
    fn a_shorter_word_comes_up_to_the_line_before() {
        let was = block(&["aaaa bbbb", "ccccccc dddd"], 60.0);
        let mut now = was.content.clone();
        now.replace(10, 17, "c", None);
        assert_eq!(texts(&now, &was)[0].0, "aaaa bbbb c");
    }

    #[test]
    fn breaks_and_long_words() {
        let was = block(&["aaaa bbbb"], 50.0);
        let mut now = was.content.clone();
        now.replace(4, 5, "\n", None);
        let got = texts(&now, &was);
        assert_eq!(got.len(), 2);
        now.set_text("abcdefghijklmnop");
        assert_eq!(texts(&now, &was)[0].0, "abcdefghij");
        now.set_text("ab\n");
        assert_eq!(texts(&now, &was).len(), 2);
        now.set_text("");
        assert!(texts(&now, &was).is_empty());
    }

    #[test]
    fn a_new_width_sets_every_line_again() {
        let was = block(&["aaaa bbbb", "cccc dddd"], 50.0);
        let mut now = was.content.clone();
        now.width = 200.0;
        assert_eq!(texts(&now, &was)[0].0, "aaaa bbbb cccc dddd");
        let laid = lay(&now, &was, &mut |a, b| 5.0 * (b - a) as f32);
        assert_eq!(laid[0].base, 700.0);
    }
}
