//! Reading a page as a person does: finding words, picking text with a
//! pointer or a finger, and pressing links.
//!
//! Everything here works on the letters of a page ([`Document::letters`]),
//! in reading order, so Arabic lines are picked and copied in the order
//! they are read.

use std::ops::Range;

use pdfium_render::prelude::*;
use unicode_normalization::UnicodeNormalization;

use crate::extract::Letter;
use crate::{Document, PdfError, Result};

/// A place where a searched text stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The page, counted from 1.
    pub page: usize,
    /// Which of the page's letters.
    pub letters: Range<usize>,
    /// Its boxes, one a line: left, top, right and bottom as fractions of
    /// the page as the reader sees it.
    pub areas: Vec<[f32; 4]>,
    /// The line it stands in.
    pub line: String,
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A page of this file, counted from 1.
    Page(usize),
    /// A web or mail address.
    Web(String),
}

/// A link on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// Left, top, right and bottom as fractions of the page.
    pub area: [f32; 4],
    /// Where it goes.
    pub target: Target,
}

/// The letters a search compares for `c`: small letters, the same for all
/// kinds of digits and for the ways alef, yeh and joined shapes are
/// written; nothing for vowel marks and the stretching line.
fn plain(c: char) -> impl Iterator<Item = char> {
    std::iter::once(c)
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter_map(|c| {
            Some(match c {
                '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{00AD}' => return None,
                '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {
                    return None;
                }
                'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
                'ى' | 'ی' => 'ي',
                'ک' => 'ك',
                '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
                '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
                '٫' => '.',
                '’' | '‘' => '\'',
                '“' | '”' => '"',
                '‐' | '‑' | '–' | '−' => '-',
                c if c.is_whitespace() => ' ',
                c => c,
            })
        })
}

/// Whether a letter is written from right to left.
pub fn rtl(c: char) -> bool {
    crate::reading::turns(c)
}

/// Where `what` stands among `letters`. Capitals, vowel marks, kinds of
/// digits and line ends make no difference.
pub fn find(letters: &[Letter], what: &str) -> Vec<Range<usize>> {
    let mut wanted: Vec<char> = Vec::new();
    for c in what.trim().chars().flat_map(plain) {
        if c != ' ' || wanted.last() != Some(&' ') {
            wanted.push(c);
        }
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    // The page the same way, each letter with its place.
    let mut page: Vec<(char, usize)> = Vec::new();
    for (i, l) in letters.iter().enumerate() {
        for c in plain(l.c) {
            if c != ' ' || page.last().is_some_and(|p| p.0 != ' ') {
                page.push((c, i));
            }
        }
    }
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    while at + wanted.len() <= page.len() {
        if (page[at..].iter().zip(&wanted)).all(|(p, w)| p.0 == *w) {
            out.push(page[at].1..page[at + wanted.len() - 1].1 + 1);
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    out
}

/// The boxes to colour for a run of letters: one a line, or more where a
/// line has a wide gap or turns from Arabic to Latin.
pub fn areas(letters: &[Letter], run: Range<usize>) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = Vec::new();
    let mut gap = false;
    for l in &letters[run.start.min(letters.len())..run.end.min(letters.len())] {
        let Some(a) = l.area.filter(|a| a[2] > a[0]) else {
            gap |= l.c == '\n';
            continue;
        };
        if let Some(last) = out.last_mut() {
            let tall = (last[3] - last[1]).max(a[3] - a[1]);
            let same_line =
                !gap && a[1].max(last[1]) + 0.5 * tall < a[3].min(last[3]) + 0.25 * tall;
            // Page fractions across and down differ by the page's shape;
            // a letter's height across is near enough for a gap.
            let near = a[0] < last[2] + 2.0 * tall && a[2] > last[0] - 2.0 * tall;
            if same_line && near {
                *last = [
                    last[0].min(a[0]),
                    last[1].min(a[1]),
                    last[2].max(a[2]),
                    last[3].max(a[3]),
                ];
                continue;
            }
        }
        gap = false;
        out.push(a);
    }
    out
}

/// The letter nearest to a point of the page (fractions from its top-left
/// corner); a point beside a line means that line.
pub fn nearest(letters: &[Letter], x: f32, y: f32) -> Option<usize> {
    let off = |v: f32, from: f32, to: f32| (from - v).max(v - to).max(0.0);
    (letters.iter().enumerate())
        .filter_map(|(i, l)| {
            let a = l.area?;
            Some((i, off(y, a[1], a[3]) * 20.0 + off(x, a[0], a[2])))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The word around a letter.
pub fn word(letters: &[Letter], at: usize) -> Range<usize> {
    let part = |i: usize| {
        let c = letters[i].c;
        // 5.3, 120/80 and 10-20 are picked whole.
        c.is_alphanumeric()
            || matches!(
                c,
                '_' | '\'' | '’' | '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
            )
            || (matches!(c, '.' | ',' | '/' | '-' | ':' | '@')
                && i > 0
                && i + 1 < letters.len()
                && letters[i - 1].c.is_alphanumeric()
                && letters[i + 1].c.is_alphanumeric())
    };
    if at >= letters.len() {
        return letters.len()..letters.len();
    }
    if !part(at) {
        return at..at + 1;
    }
    let start = (0..at).rev().take_while(|&i| part(i)).last().unwrap_or(at);
    let end = (at..letters.len()).take_while(|&i| part(i)).last();
    start..end.unwrap_or(at) + 1
}

/// The text of a run of letters.
pub fn text(letters: &[Letter], run: Range<usize>) -> String {
    letters[run.start.min(letters.len())..run.end.min(letters.len())]
        .iter()
        .map(|l| l.c)
        .collect()
}

/// Addresses a link may open: web pages and mail, nothing that could run a
/// program or open a file.
fn web(address: &str) -> Option<String> {
    let address = address.trim();
    let low = address.to_lowercase();
    let known = ["https://", "http://", "mailto:"];
    (known.iter().any(|k| low.starts_with(k))
        && address.len() < 2048
        && !address
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '"'))
    .then(|| address.to_string())
}

impl Document {
    /// Everywhere `what` stands on a page (from 1).
    pub fn find(&self, page: usize, what: &str) -> Result<Vec<Found>> {
        let letters = self.letters(page)?;
        Ok(find(&letters, what)
            .into_iter()
            .map(|run| {
                let ends = |i: &usize| letters[*i].c == '\n';
                let from = (0..run.start).rev().find(ends).map_or(0, |i| i + 1);
                let to = (run.end..letters.len()).find(ends).unwrap_or(letters.len());
                Found {
                    page,
                    areas: areas(&letters, run.clone()),
                    line: text(&letters, from..to).replace('\n', " ").trim().into(),
                    letters: run,
                }
            })
            .collect())
    }

    /// The links on a page (from 1) that go to a page of this file, a web
    /// page or a mail address.
    pub fn links(&self, page: usize) -> Result<Vec<Link>> {
        let engine = |e: PdfiumError| PdfError::Render(e.to_string());
        let p = self.page(page)?;
        let frame = crate::edit::Frame::of(&p)?;
        let to_page = |d: PdfDestination| {
            Some(Target::Page(
                usize::try_from(d.page_index().ok()?).ok()? + 1,
            ))
        };
        let mut out = Vec::new();
        for link in p.links().iter() {
            let action = link.action();
            let target = action
                .as_ref()
                .and_then(|a| a.as_uri_action())
                .and_then(|a| web(&a.uri().ok()?))
                .map(Target::Web)
                .or_else(|| link.destination().and_then(to_page))
                .or_else(|| {
                    let a = action.as_ref()?.as_local_destination_action()?;
                    to_page(a.destination().ok()?)
                });
            if let Some(target) = target {
                let r = link.rect().map_err(engine)?;
                out.push(Link {
                    area: frame.seen([
                        r.left().value,
                        r.bottom().value,
                        r.right().value,
                        r.top().value,
                    ]),
                    target,
                });
            }
        }
        // PDFium names a link once more for every note or field before it.
        out.dedup_by(|a, b| a.area == b.area && a.target == b.target);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters ten to a page's width, one line for each line of `s`.
    fn laid(s: &str) -> Vec<Letter> {
        let (mut x, mut y) = (0.0, 0.0);
        s.chars()
            .map(|c| {
                if c == '\n' {
                    (x, y) = (0.0, y + 0.1);
                    return Letter { c, area: None };
                }
                x += 0.02;
                Letter {
                    c,
                    area: Some([x - 0.02, y, x, y + 0.03]),
                }
            })
            .collect()
    }

    fn all(s: &str, what: &str) -> Vec<String> {
        let l = laid(s);
        find(&l, what).into_iter().map(|r| text(&l, r)).collect()
    }

    #[test]
    fn capitals_marks_digits_and_line_ends_do_not_matter() {
        assert_eq!(all("Potassium and potassium", "POTASSIUM").len(), 2);
        assert_eq!(all("serum\nsodium", "Serum  sodium"), ["serum\nsodium"]);
        assert_eq!(all("إلى المُختبر", "الى المختبر"), ["إلى المُختبر"]);
        assert_eq!(all("الجرعة ٥٫٣ مل", "5.3"), ["٥٫٣"]);
        assert_eq!(all("5.3", "٥٫٣"), ["5.3"]);
        assert!(all("abc", " ").is_empty());
        assert!(all("abc", "abcd").is_empty());
    }

    #[test]
    fn a_run_gets_one_box_a_line() {
        let l = laid("one two\nthree");
        let boxes = areas(&l, 4..13);
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        assert!((boxes[0][0] - 0.08).abs() < 0.001 && (boxes[0][2] - 0.14).abs() < 0.001);
        assert!((boxes[1][1] - 0.1).abs() < 0.001);
    }

    #[test]
    fn a_point_picks_its_word() {
        let l = laid("BP 120/80 today.\nnext");
        let at = nearest(&l, 0.11, 0.01).unwrap();
        assert_eq!(text(&l, word(&l, at)), "120/80");
        // Beside the end of a line is still that line.
        let at = nearest(&l, 0.9, 0.11).unwrap();
        assert_eq!(l[at].c, 't');
        assert_eq!(text(&l, word(&l, 14)), "today");
        assert_eq!(text(&l, word(&l, 15)), ".");
        assert!(nearest(&[], 0.5, 0.5).is_none());
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(web("https://example.org/a?b=1").is_some());
        assert!(web("mailto:a@example.org").is_some());
        for bad in [
            "file:///etc/passwd",
            "C:\\a.exe",
            "javascript:alert(1)",
            "http://a b",
        ] {
            assert!(web(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn words_and_links_are_found_on_real_pages() {
        if !crate::available() {
            return;
        }
        let blocks = [hc_core::flow::Block::Paragraph {
            depth: 0,
            quote: false,
            spans: vec![hc_core::flow::Span::plain("Potassium 5.3 البوتاسيوم مرتفع")],
        }];
        let doc = Document::typeset(&blocks, &Default::default(), None).unwrap();
        for what in ["potassium", "5.3", "البوتاسيوم", "مرتفع"] {
            let found = doc.find(1, what).unwrap();
            assert_eq!(found.len(), 1, "{what}");
            let [x0, y0, x1, y1] = found[0].areas[0];
            assert!(
                x0 >= 0.0 && x1 <= 1.0 && x1 > x0 && y0 > 0.0 && y1 < 0.3,
                "{found:?}"
            );
        }
        assert!(doc.links(1).unwrap().is_empty());

        use lopdf::{Object, dictionary};
        let mut raw = lopdf::Document::load_mem(&doc.to_bytes().unwrap()).unwrap();
        let page = raw.get_pages()[&1];
        let link = |target: (&str, Object)| {
            let mut d = dictionary! {
                "Type" => "Annot", "Subtype" => "Link",
                "Rect" => vec![0.into(), 421.into(), 100.into(), 842.into()],
            };
            d.set(target.0, target.1);
            Object::Dictionary(d)
        };
        let uri = |s: &str| {
            let d = dictionary! { "S" => "URI", "URI" => Object::string_literal(s) };
            link(("A", Object::Dictionary(d)))
        };
        let here = vec![Object::Reference(page), "Fit".into()];
        let annots = vec![
            uri("https://example.org/"),
            uri("file:///etc/passwd"),
            link(("Dest", Object::Array(here))),
        ];
        let p = raw.get_object_mut(page).unwrap().as_dict_mut().unwrap();
        p.set("Annots", annots);
        let mut bytes = Vec::new();
        raw.save_to(&mut bytes).unwrap();
        let links = Document::from_bytes(bytes).unwrap().links(1).unwrap();
        let targets: Vec<&Target> = links.iter().map(|l| &l.target).collect();
        let web = Target::Web("https://example.org/".into());
        assert_eq!(targets, [&web, &Target::Page(1)]);
        assert!(links[0].area[1] < 0.01 && (links[0].area[3] - 0.5).abs() < 0.01);
    }
}
