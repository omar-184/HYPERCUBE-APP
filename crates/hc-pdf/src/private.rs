//! Finding what is to be blackened: words, and the e-mail addresses, phone
//! and card numbers of a file. It only proposes places: a person looks at
//! them before [`Document::redact`] removes anything.
//!
//! What stands in a field of a form or in a comment is found too, and then
//! the whole field or comment is the place. Words in a picture cannot be
//! found; [`Hits::pictures`] names those pages.

use std::ops::Range;

use crate::extract::Letter;
use crate::look::{self, plain};
use crate::markup::Area;
use crate::{Document, Result};

/// What to look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// These words, wherever they stand, also inside longer ones.
    Words(String),
    /// E-mail addresses.
    Emails,
    /// Phone numbers.
    Phones,
    /// Numbers of bank cards; their check digit must be right.
    Cards,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    /// The places, page by page.
    pub areas: Vec<Area>,
    /// How many times it was found; one that runs over two lines has two
    /// places.
    pub count: usize,
    /// The pages (from 1) that are scans or pictures without words of their
    /// own: nothing could be looked for there.
    pub pictures: Vec<usize>,
}

impl Hits {
    /// [`Hits::pictures`] as a person writes them: "1-3, 7".
    pub fn pictures_written(&self) -> String {
        let pages: Vec<(usize, i32)> = self.pictures.iter().map(|&p| (p, 0)).collect();
        crate::ranges::write_turned(&pages)
    }
}

/// A letter as it is compared, with its place in the text.
type Sign = (char, usize);

/// A run of digits, with what stands before it: a plus, a bracket, a point.
struct Group {
    signs: Range<usize>,
    digits: String,
    /// What is between it and the group before.
    before: String,
}

/// The lengths of the parts of dates such as 30-12-2026 or 2026.12.30.
const DATES: [&[usize]; 6] = [
    &[2, 2, 4],
    &[4, 2, 2],
    &[2, 2, 2],
    &[1, 2, 4],
    &[2, 1, 4],
    &[1, 1, 4],
];

fn is_card(groups: &[Group]) -> bool {
    let digits: String = groups.iter().map(|g| g.digits.as_str()).collect();
    if !(13..=19).contains(&digits.len())
        || !digits.starts_with(['2', '3', '4', '5', '6'])
        || groups[1..].iter().any(|g| !matches!(&*g.before, " " | "-"))
        || (groups.len() > 1
            && groups[..groups.len() - 1]
                .iter()
                .any(|g| g.digits.len() < 4))
    {
        return false;
    }
    let sum: u32 = (digits.bytes().rev().enumerate())
        .map(|(i, b)| {
            let n = u32::from(b - b'0') * (1 + i as u32 % 2);
            n / 10 + n % 10
        })
        .sum();
    sum.is_multiple_of(10)
}

fn is_phone(groups: &[Group]) -> bool {
    let first = &groups[0];
    let n: usize = groups.iter().map(|g| g.digits.len()).sum();
    if first.before.contains('+') {
        return (8..=15).contains(&n);
    }
    let shape: Vec<usize> = groups.iter().map(|g| g.digits.len()).collect();
    if DATES.contains(&&shape[..]) || is_card(groups) {
        return false;
    }
    // 0.12345678 is a measurement.
    if first.digits == "0" && groups.get(1).is_some_and(|g| g.before == ".") {
        return false;
    }
    if first.before.ends_with('(') && groups.get(1).is_some_and(|g| g.before.contains(')')) {
        return (7..=15).contains(&n);
    }
    if first.digits.starts_with("00") {
        return (10..=15).contains(&n);
    }
    if first.digits.starts_with('0') {
        return (8..=12).contains(&n);
    }
    match &shape[..] {
        [3, 3, 4] | [10] => true,
        [1, 3, 3, 4] => first.digits == "1",
        [3, 4] => groups[1].before == "-",
        _ => false,
    }
}

/// The runs of digit groups of `text` that `fits` takes, the longest first.
fn numbers(text: &[Sign], fits: fn(&[Group]) -> bool) -> Vec<Range<usize>> {
    let digit = |i: usize| text.get(i).is_some_and(|s| s.0.is_ascii_digit());
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        // Digits that are part of a word are none.
        let mut groups: Vec<Group> = Vec::new();
        let mut from = i;
        while from > 0 && matches!(text[from - 1].0, '+' | '(') {
            from -= 1;
        }
        let glued = from > 0 && text[from - 1].0.is_alphanumeric();
        let mut before: String = text[from..i].iter().map(|s| s.0).collect();
        loop {
            let end = (i..text.len()).find(|&j| !digit(j)).unwrap_or(text.len());
            groups.push(Group {
                signs: i..end,
                digits: text[i..end].iter().map(|s| s.0).collect(),
                before: std::mem::take(&mut before),
            });
            i = end;
            let next = (end..text.len().min(end + 4)).find(|&j| digit(j));
            let Some(next) = next else { break };
            let between: String = text[end..next].iter().map(|s| s.0).collect();
            if !between.chars().all(|c| " -.()+".contains(c)) {
                break;
            }
            (before, i) = (between, next);
        }
        let mut s = usize::from(glued);
        let tail = text.get(i).is_some_and(|c| c.0.is_alphabetic());
        while s < groups.len() {
            let ends = (s + 1..=groups.len()).rev();
            let last = |e: usize| !(tail && e == groups.len());
            match ends.into_iter().find(|&e| last(e) && fits(&groups[s..e])) {
                Some(e) => {
                    let signs = groups[s].signs.start..groups[e - 1].signs.end;
                    let lead = (0..signs.start).rev();
                    let lead = lead.take_while(|&j| matches!(text[j].0, '+' | '(')).count();
                    out.push(signs.start - lead..signs.end);
                    s = e;
                }
                None => s += 1,
            }
        }
    }
    out
}

fn emails(text: &[Sign]) -> Vec<Range<usize>> {
    let name = |c: char| c.is_alphanumeric() || "._%+-'".contains(c);
    let host = |c: char| c.is_alphanumeric() || ".-".contains(c);
    let mut out = Vec::new();
    for at in (0..text.len()).filter(|&i| text[i].0 == '@') {
        let from = at - (text[..at].iter().rev().take_while(|s| name(s.0))).count();
        let mut to = at + 1 + (text[at + 1..].iter().take_while(|s| host(s.0))).count();
        while to > at + 1 && !text[to - 1].0.is_alphanumeric() {
            to -= 1;
        }
        let domain: String = text[at + 1..to].iter().map(|s| s.0).collect();
        let known = (domain.rsplit_once('.'))
            .is_some_and(|(host, last)| !host.is_empty() && last.chars().count() >= 2);
        if from < at && known {
            out.push(from..to);
        }
    }
    out
}

/// Where it stands among `letters`.
pub fn find(letters: &[Letter], what: &What) -> Vec<Range<usize>> {
    if let What::Words(words) = what {
        return look::find(letters, words);
    }
    let mut text: Vec<Sign> = Vec::new();
    for (i, l) in letters.iter().enumerate() {
        if l.c == '\n' {
            text.push(('\n', i));
        } else {
            text.extend(plain(l.c).map(|c| (c, i)));
        }
    }
    let found = match what {
        What::Emails => emails(&text),
        What::Phones => numbers(&text, is_phone),
        What::Cards => numbers(&text, is_card),
        What::Words(_) => Vec::new(),
    };
    (found.into_iter())
        .map(|r| text[r.start].1..text[r.end - 1].1 + 1)
        .collect()
}

/// Whether it stands in a text without a place.
fn holds(text: &str, what: &What) -> bool {
    let letters: Vec<Letter> = text.chars().map(|c| Letter { c, area: None }).collect();
    !find(&letters, what).is_empty()
}

impl Document {
    /// Everywhere one of `what` stands in the file.
    pub fn private(&self, what: &[What]) -> Result<Hits> {
        let mut hits = Hits::default();
        for page in 1..=self.page_count() {
            let letters = self.letters(page)?;
            if self.is_scan(page)? {
                hits.pictures.push(page);
            }
            for run in what.iter().flat_map(|w| find(&letters, w)) {
                hits.count += 1;
                for [x0, y0, x1, y1] in look::areas(&letters, run) {
                    // A little wider: some letters lean out of their box.
                    let more = (y1 - y0) * 0.06;
                    hits.areas.push(Area {
                        page,
                        x: x0 - more,
                        y: y0,
                        w: x1 - x0 + 2.0 * more,
                        h: y1 - y0,
                    });
                }
            }
        }
        let bytes = self.to_bytes()?;
        let mut boxed = |page: usize, [l, t, r, b]: [f32; 4], text: &str| -> Result<()> {
            if page == 0 || !what.iter().any(|w| holds(text, w)) {
                return Ok(());
            }
            let size = self.page_size(page)?;
            let turned = self.rotation(page)? % 180 != 0;
            let (w, h) = match turned {
                true => (size.height, size.width),
                false => (size.width, size.height),
            };
            hits.count += 1;
            hits.areas.push(Area {
                page,
                x: l / w,
                y: t / h,
                w: (r - l).max(4.0) / w,
                h: (b - t).max(4.0) / h,
            });
            Ok(())
        };
        let values = crate::forms::fields(&bytes)?;
        for b in crate::forms::boxes::boxes(&bytes)? {
            if let Some(f) = values.iter().find(|f| f.name == b.field) {
                boxed(b.page, b.bounds, &f.value)?;
            }
        }
        for c in crate::comments::Comments::open(&bytes)?.all()? {
            boxed(c.page, c.bounds, &c.text)?;
        }
        hits.areas.sort_by_key(|a| a.page);
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str, what: &What) -> Vec<String> {
        let letters: Vec<Letter> = text.chars().map(|c| Letter { c, area: None }).collect();
        (find(&letters, what).into_iter())
            .map(|r| look::text(&letters, r))
            .collect()
    }

    #[test]
    fn addresses_are_found_whole() {
        let text = "Write to a.b+c@mail.example.org, or <x@y.eg>. Not @home, a@b or @x.org.";
        assert_eq!(
            all(text, &What::Emails),
            ["a.b+c@mail.example.org", "x@y.eg"]
        );
        assert_eq!(all("راسلنا: منى@مثال.مصر", &What::Emails), ["منى@مثال.مصر"]);
    }

    #[test]
    fn phone_numbers_are_told_from_other_numbers() {
        for number in [
            "+20 100 123 4567",
            "0100 123 4567",
            "01001234567",
            "٠١٠٠١٢٣٤٥٦٧",
            "(02) 2735-1234",
            "00201001234567",
            "555-123-4567",
            "1-800-555-1234",
            "555-0199",
            "02.27.35.12.34",
        ] {
            let text = format!("Call {number}, today");
            assert_eq!(all(&text, &What::Phones), [number], "{number}");
        }
        for other in [
            "30-12-2026",
            "2026-12-30",
            "01.02.2026",
            "0.12345678",
            "120/80",
            "5.3 4.1 3.9",
            "4111 1111 1111 1111",
            "A0123456789",
            "12 345",
            "2020 2021",
        ] {
            assert!(all(other, &What::Phones).is_empty(), "{other}");
        }
        assert_eq!(
            all("0100 123 4567\n0100 765 4321", &What::Phones).len(),
            2,
            "one on each line"
        );
    }

    #[test]
    fn card_numbers_have_a_right_check_digit() {
        for number in [
            "4111 1111 1111 1111",
            "5500-0000-0000-0004",
            "378282246310005",
            "3782 822463 10005",
        ] {
            assert_eq!(all(&format!("No. {number}."), &What::Cards), [number]);
        }
        assert!(all("4111 1111 1111 1112", &What::Cards).is_empty());
        assert!(all("1234567890123", &What::Cards).is_empty());
    }

    #[test]
    fn a_file_is_searched_with_its_fields_and_comments() {
        if !crate::available() {
            return;
        }
        let blocks = [hc_core::flow::Block::Paragraph {
            depth: 0,
            quote: false,
            spans: vec![hc_core::flow::Span::plain(
                "Mona Ali, mona@example.org, phone 0100 123 4567. منى علي",
            )],
        }];
        let doc = Document::typeset(&blocks, &Default::default(), None).unwrap();
        let area = |y| Area {
            page: 1,
            x: 0.2,
            y,
            w: 0.4,
            h: 0.04,
        };
        let text = crate::forms::NewKind::Text(false);
        let bytes = crate::forms::add_field(&doc.to_bytes().unwrap(), "Who", &text, area(0.6));
        let bytes = crate::forms::fill(&bytes.unwrap(), &[("Who".into(), "Mona Ali".into())]);
        let mut comments = crate::comments::Comments::open(&bytes.unwrap()).unwrap();
        let note = crate::comments::Kind::Note;
        let mut new = crate::comments::New::of(note, vec![vec![[60.0, 400.0]]]);
        new.text = "Ask x@y.org".into();
        comments.add(1, &new).unwrap();
        let mut doc = Document::from_bytes(comments.to_bytes().unwrap()).unwrap();

        let hits = doc.private(&[What::Words("mona ali".into())]).unwrap();
        assert_eq!((hits.count, hits.areas.len()), (2, 2));
        assert!(hits.pictures.is_empty());
        assert!((hits.areas[1].y - 0.6).abs() < 0.01, "{:?}", hits.areas);
        let hits = doc
            .private(&[What::Emails, What::Phones, What::Words("منى".into())])
            .unwrap();
        assert_eq!(hits.count, 4);

        doc.redact(&hits.areas, 100).unwrap();
        let bytes = doc.to_bytes().unwrap();
        for gone in ["mona@example.org", "x@y.org"] {
            let there = bytes.windows(gone.len()).any(|w| w == gone.as_bytes());
            assert!(!there, "{gone}");
        }
        let again = doc.private(&[What::Emails]).unwrap();
        assert_eq!((again.count, &again.pictures[..]), (0, &[1][..]));
    }
}
