//! Reading a drawn line that holds right-to-left letters.
//!
//! A PDF only says where each letter is drawn. The order the letters are
//! read in follows from the rules for mixing directions, run backwards:
//! each likely reading is laid out again, and only one that gives back what
//! is on the page is taken. So a range such as 12-16, which stands the
//! other way round after Arabic, never comes back changed.

use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

/// One letter as drawn, from the left of its line (along the writing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    pub c: char,
    pub start: f32,
    pub end: f32,
    /// Its place in the order the PDF engine lists letters in, which tells
    /// letters drawn as one shape apart.
    pub order: usize,
}

/// A line as it is read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    pub text: String,
    /// For each letter of `text`, the drawn letter; none for spaces.
    pub from: Vec<Option<usize>>,
    /// Whether the line begins at the right.
    pub rtl: bool,
}

/// A letter that reads right to left (digits never do).
pub(crate) fn turns(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::R | BidiClass::AL)
}

fn is_mark(c: char) -> bool {
    bidi_class(c) == BidiClass::NSM
}

/// Something seen as one: a letter with its marks, or a space.
type Sign = Vec<Option<usize>>;

/// How far a left-to-right stretch reaches inside right-to-left text.
#[derive(Clone, Copy)]
enum Reach {
    /// Over spaces: "Vitamin D 25".
    Spaces,
    /// Over any sign but a space: "a-b", "12-16".
    Signs,
    /// Only over the signs inside one number: "3/4/2026", "9.8".
    Number,
}

/// Reads letters drawn on one line. A gap wider than `space` between two
/// letters is a space. None when no reading gives back what is drawn.
pub(crate) fn read(letters: &[Drawn], space: f32) -> Option<Reading> {
    let seen = signs(letters, space);
    let char_of = |s: &Sign| s[0].map_or(' ', |i| letters[i].c);
    // Both ends of a line in one script tell its direction; else the script
    // with more letters does.
    let strong: Vec<bool> = (seen.iter().map(char_of))
        .filter(|&c| turns(c) || c.is_alphabetic())
        .map(turns)
        .collect();
    let mostly = match (strong.first(), strong.last()) {
        (Some(a), Some(b)) if a == b => *a,
        _ => strong.iter().filter(|r| **r).count() * 2 >= strong.len(),
    };
    let picture: Vec<char> = seen.iter().map(|s| level(char_of(s))).collect();
    for rtl in [mostly, !mostly] {
        for reach in [Reach::Spaces, Reach::Signs, Reach::Number] {
            let order = if rtl {
                backwards(&seen, &char_of, reach)
            } else {
                forwards(&seen, &char_of, reach)
            };
            let plain: String = order.iter().map(char_of).collect();
            if laid_out(&plain, rtl) != picture {
                continue;
            }
            let from: Vec<Option<usize>> = order.into_iter().flatten().collect();
            let text = from.iter().map(|i| i.map_or(' ', |i| letters[i].c));
            return Some(Reading {
                text: text.collect(),
                from,
                rtl,
            });
        }
    }
    None
}

/// The signs of a line from the left, with spaces put in.
fn signs(letters: &[Drawn], space: f32) -> Vec<Sign> {
    let mut base: Vec<usize> = (0..letters.len())
        .filter(|&i| !is_mark(letters[i].c) && !letters[i].c.is_whitespace())
        .collect();
    // Letters of one shape share a place: the first read is the rightmost.
    base.sort_by(|&a, &b| {
        let (x, y) = (&letters[a], &letters[b]);
        let later = if turns(x.c) && turns(y.c) {
            y.order.cmp(&x.order)
        } else {
            x.order.cmp(&y.order)
        };
        x.start.total_cmp(&y.start).then(later)
    });
    let mut out: Vec<Sign> = Vec::new();
    let mut end = f32::MAX;
    for &i in &base {
        if letters[i].start - end > space {
            out.push(vec![None]);
        }
        out.push(vec![Some(i)]);
        end = if end == f32::MAX {
            letters[i].end
        } else {
            end.max(letters[i].end)
        };
    }
    // A mark belongs to the letter it stands over.
    for (m, mark) in letters.iter().enumerate().filter(|(_, l)| is_mark(l.c)) {
        let middle = (mark.start + mark.end) / 2.0;
        let away = |s: &Sign| {
            s[0].map_or(f32::MAX, |i| {
                (letters[i].start - middle)
                    .max(middle - letters[i].end)
                    .max(0.0)
            })
        };
        if let Some(home) = out.iter_mut().min_by(|a, b| away(a).total_cmp(&away(b))) {
            home.push(Some(m));
        }
    }
    out
}

/// Reads signs from the right, with numbers and Latin words from the left.
fn backwards(seen: &[Sign], char_of: &dyn Fn(&Sign) -> char, reach: Reach) -> Vec<Sign> {
    let mut out: Vec<Sign> = seen.iter().rev().cloned().collect();
    let chars: Vec<char> = out.iter().map(char_of).collect();
    let ltr = |c: char| c.is_alphanumeric() && !turns(c);
    let mut i = 0;
    while i < out.len() {
        if !ltr(chars[i]) {
            i += 1;
            continue;
        }
        let mut last = i;
        for (j, &c) in chars.iter().enumerate().skip(i + 1) {
            if ltr(c) {
                last = j;
                continue;
            }
            let over = match reach {
                Reach::Spaces => !turns(c),
                Reach::Signs => !turns(c) && c != ' ',
                Reach::Number => matches!(c, '.' | ',' | '/' | ':' | '٫' | '٬'),
            };
            if !over {
                break;
            }
        }
        out[i..=last].reverse();
        i = last + 1;
    }
    out
}

/// Reads signs from the left, with right-to-left stretches from the right.
fn forwards(seen: &[Sign], char_of: &dyn Fn(&Sign) -> char, reach: Reach) -> Vec<Sign> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < seen.len() {
        if !turns(char_of(&seen[i])) {
            out.push(seen[i].clone());
            i += 1;
            continue;
        }
        let mut last = i;
        for (j, s) in seen.iter().enumerate().skip(i + 1) {
            let c = char_of(s);
            if turns(c) {
                last = j;
            } else if c.is_alphabetic() {
                break;
            }
        }
        out.extend(backwards(&seen[i..=last], char_of, reach));
        i = last + 1;
    }
    out
}

/// Brackets turn round with the text, and files differ in which one they
/// name, so both sides count as one.
fn level(c: char) -> char {
    match c {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        '>' => '<',
        '»' => '«',
        c => c,
    }
}

/// The signs of `text` from the left, as they are laid out.
fn laid_out(text: &str, rtl: bool) -> Vec<char> {
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(text, Some(base));
    let Some(para) = info.paragraphs.first() else {
        return Vec::new();
    };
    let (levels, ranges) = info.visual_runs(para, para.range.clone());
    let mut out = Vec::new();
    for range in ranges {
        let part = text[range.clone()].chars().map(level);
        if levels[range.start].is_rtl() {
            out.extend(part.collect::<Vec<_>>().into_iter().rev());
        } else {
            out.extend(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as it is drawn on a line, each letter one wide.
    fn drawn(text: &str, rtl: bool) -> Vec<Drawn> {
        let mut out = Vec::new();
        for (i, c) in laid_out(text, rtl).into_iter().enumerate() {
            if c != ' ' {
                let start = i as f32;
                out.push(Drawn {
                    c,
                    start,
                    end: start + 1.0,
                    order: i,
                });
            }
        }
        out
    }

    #[test]
    fn mixed_lines_are_read_in_order() {
        for (text, rtl) in [
            ("تقرير المختبر للمريضة", true),
            ("تم الفحص يوم 3/4/2026 وكانت النتيجة 9.8 أقل", true),
            ("المعدل الطبيعي 12-16 للنساء", true),
            ("نتيجة Vitamin D 25 طبيعية", true),
            ("Name: سارة أحمد (ward 3)", false),
            ("Result 12-16 in the ward", false),
            ("العمر ٤٥ سنة", true),
        ] {
            let read = read(&drawn(text, rtl), 0.5).unwrap();
            let plain = |t: &str| t.chars().map(level).collect::<String>();
            assert_eq!(read.text, plain(text));
            assert_eq!(read.rtl, rtl, "{text}");
            assert_eq!(read.from.len(), read.text.chars().count());
        }
    }

    #[test]
    fn marks_and_joined_shapes_keep_their_letters() {
        let at = |c, start, end, order| Drawn {
            c,
            start,
            end,
            order,
        };
        // بَر with ب and ر in one shape, and the mark over it.
        let line = [
            at('ل', 5.0, 8.0, 0),
            at('ا', 0.0, 5.0, 2),
            at('ب', 8.0, 12.0, 3),
            at('\u{64e}', 9.0, 10.0, 4),
            at('ل', 0.0, 5.0, 1),
        ];
        assert_eq!(read(&line, 0.5).unwrap().text, "ب\u{64e}للا");
    }
}
