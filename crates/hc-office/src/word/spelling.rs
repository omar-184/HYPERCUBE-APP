//! The spelling check. The engine's own reads the language that a run is
//! marked with for Latin letters only, so Arabic words, which Word files
//! mark apart, would never be looked at. Here each stretch of text in a
//! right-to-left script is checked in that script's language, the rest as
//! the engine does it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use wordcraft_engine::doc::props::TextDirection;
use wordcraft_engine::doc::{Paragraph, Path, Pos, StoryRef};
use wordcraft_engine::layout::Placed;
use wordcraft_engine::layout::para::{ProofRun, is_list_item, paragraph_issues, proof_runs};
use wordcraft_engine::proof::{self, Issue, IssueKind, ProofLang};
use wordcraft_engine::{Selection, Session};

use super::{Rect, Word};
use crate::{OfficeError, Result};

/// The tool that underlines words as they are typed, or stops that.
pub(super) const AS_TYPED: &str = "review.proofing";
/// The tool that goes to the next word to look at.
pub(super) const NEXT: &str = "review.spelling";

/// A word that may be wrong, on a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Doubt {
    /// Where the word is.
    pub area: Rect,
    /// It is known, but may not belong here.
    pub grammar: bool,
}

/// Where a doubt starts and ends in its paragraph, and whether it is one
/// of grammar.
type Span = (usize, usize, bool);

/// What was found in the paragraphs seen lately, by their text and
/// languages.
#[derive(Default)]
pub(super) struct Found {
    on: bool,
    paragraphs: Vec<(u64, Vec<Span>)>,
}

/// The most paragraphs remembered.
const REMEMBERED: usize = 400;

/// The language of a word in this letter's script, when the letter alone
/// tells: the run's own language if it is written so, else the usual one.
fn by_script(c: char, own: &str) -> Option<&'static str> {
    let own = own.split(['-', '_']).next().unwrap_or_default();
    match c {
        '\u{0600}'..='\u{06FF}'
        | '\u{0750}'..='\u{077F}'
        | '\u{FB50}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFC}' => {
            (!["ar", "fa", "ur", "ckb", "ps", "sd", "ug", "ks"].contains(&own)).then_some("ar")
        }
        '\u{0590}'..='\u{05FF}' => (!["he", "yi"].contains(&own)).then_some("he"),
        _ => None,
    }
}

/// The runs of a paragraph, cut where the script changes the language.
fn runs(s: &Session, p: &Paragraph) -> Vec<ProofRun> {
    let mut out: Vec<ProofRun> = Vec::new();
    for run in proof_runs(&s.doc, p, None) {
        let Some(text) = p.text.get(run.range.clone()) else {
            out.push(run);
            continue;
        };
        let own = run.lang.tag().to_string();
        // Spaces and digits go with the letters before them.
        let mut last: Option<&'static str> = None;
        let mut start = run.range.start;
        let mut put = |range: Range<usize>, lang: Option<&str>| {
            if !range.is_empty() {
                out.push(ProofRun {
                    range,
                    lang: lang.map_or(run.lang, |l| ProofLang::from_tag(Some(l))),
                    skip: run.skip,
                });
            }
        };
        for (i, c) in text.char_indices().filter(|(_, c)| c.is_alphabetic()) {
            let now = by_script(c, &own);
            if now != last {
                let at = run.range.start + i;
                put(start..at, last);
                (start, last) = (at, now);
            }
        }
        put(start..run.range.end, last);
    }
    out
}

fn issues(s: &Session, p: &Paragraph) -> Vec<Issue> {
    let list = is_list_item(&s.doc, p);
    paragraph_issues(p, &runs(s, p), &s.prefs.spelling(), true, list)
}

/// Every line that is drawn on a page.
fn lines<'a>(items: &'a [Placed], see: &mut dyn FnMut(&'a Placed)) {
    for item in items {
        match item {
            Placed::Lines { .. } => see(item),
            Placed::Clip { items, .. } => lines(items, see),
            _ => {}
        }
    }
}

impl Word {
    /// Underlines words the dictionaries do not know, or stops that.
    pub fn check_spelling(&mut self, on: bool) {
        self.found = Found {
            on,
            ..Found::default()
        };
    }

    /// Whether unknown words are underlined.
    pub fn checks_spelling(&self) -> bool {
        self.found.on
    }

    /// Forgets what was found: the known words are others now.
    pub(super) fn check_again(&mut self) {
        self.found.paragraphs.clear();
    }

    /// The words of a page to underline; none when that is off. The word
    /// at the caret is left alone while it is written.
    pub fn doubts(&mut self, page: usize) -> Vec<Doubt> {
        if !self.found.on {
            return Vec::new();
        }
        let layout = self.layout();
        let Some(items) = layout.pages.get(page).map(|p| &p.items) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let (s, found) = (&self.s, &mut self.found);
        lines(items, &mut |item| {
            let Placed::Lines {
                story,
                path,
                para,
                l0,
                l1,
                x,
                y,
                turn,
            } = item
            else {
                return;
            };
            let (Some(p), Some(first)) = (s.doc.para(*story, path), para.lines.get(*l0)) else {
                return;
            };
            for &(a, b, grammar) in found.of(s, p) {
                let f = &s.sel.focus;
                let written = s.sel.is_collapsed() && f.story == *story && f.path == *path;
                if written && f.off == b {
                    continue;
                }
                for li in *l0..*l1 {
                    let Some(line) = para.lines.get(li) else {
                        continue;
                    };
                    let (from, to) = (a.max(line.start), b.min(line.stop));
                    if from >= to {
                        continue;
                    }
                    let spans = para.x_spans(li, from, to);
                    let (low, high) = spans.iter().fold((f32::MAX, f32::MIN), |(l, h), s| {
                        (l.min(s.0).min(s.1), h.max(s.0).max(s.1))
                    });
                    if low >= high {
                        continue;
                    }
                    // The line's own frame, turned onto the page.
                    let (top, w, h) = (line.top - first.top, high - low, line.height);
                    let (x, y, w, h) = match turn {
                        TextDirection::Horizontal => (x + low, y + top, w, h),
                        TextDirection::Down => (x - top - h, y + low, h, w),
                        TextDirection::Up => (x + top, y - low - w, h, w),
                    };
                    out.push(Doubt {
                        area: Rect { page, x, y, w, h },
                        grammar,
                    });
                }
            }
        });
        out
    }

    /// Goes to the next word to look at after the caret, round the end of
    /// the text to its start, and says what it may have to be.
    pub(super) fn next_doubt(&mut self) -> Result<String> {
        let caret = self.s.sel.ordered().1.clone();
        let paths = self.s.doc.para_paths(caret.story);
        let start = paths.iter().position(|p| *p == caret.path).unwrap_or(0);
        let once = paths.iter().skip(start).map(|p| (p, false));
        let round = paths.iter().take(start + 1).map(|p| (p, true));
        for (path, again) in once.chain(round) {
            let Some(p) = self.s.doc.para(caret.story, path) else {
                continue;
            };
            let found = issues(&self.s, p)
                .into_iter()
                .find(|i| *path != caret.path || (i.start < caret.off) == again);
            if let Some(issue) = found {
                let word = p.text.get(issue.start..issue.end).unwrap_or_default();
                return Ok(self.go_to(caret.story, path.clone(), word.to_string(), issue));
            }
        }
        Ok("No more words to look at".into())
    }

    fn go_to(&mut self, story: StoryRef, path: Path, word: String, issue: Issue) -> String {
        let at = |off| Pos {
            story,
            path: path.clone(),
            off,
        };
        self.s.sel = Selection {
            anchor: at(issue.start),
            focus: at(issue.end),
        };
        let (better, why) = match issue.kind {
            IssueKind::Spelling => (proof::suggest_in(&word, 6, issue.lang), None),
            _ => (issue.suggestions, Some(issue.message)),
        };
        let mut told = word;
        if let Some(why) = why {
            told = format!("{told}: {why}");
        }
        if !better.is_empty() {
            told = format!("{told}\n{}", better.join("\n"));
        }
        told
    }

    /// The word that Add to Dictionary and Ignore All take when none is
    /// given: the selected one.
    pub(super) fn picked_word(&self) -> Result<String> {
        let word = self.selected_text().trim().to_string();
        if word.is_empty() {
            return Err(OfficeError("select a word first".into()));
        }
        Ok(word)
    }
}

impl Found {
    fn of(&mut self, s: &Session, p: &Paragraph) -> &[Span] {
        let mut hash = DefaultHasher::new();
        p.text.hash(&mut hash);
        for r in proof_runs(&s.doc, p, None) {
            (r.range, r.lang.tag(), r.skip).hash(&mut hash);
        }
        let key = hash.finish();
        let at = self.paragraphs.iter().position(|(k, _)| *k == key);
        let at = at.unwrap_or_else(|| {
            if self.paragraphs.len() >= REMEMBERED {
                self.paragraphs.drain(..REMEMBERED / 2);
            }
            let found = issues(s, p)
                .into_iter()
                .map(|i| (i.start, i.end, i.kind != IssueKind::Spelling))
                .collect();
            self.paragraphs.push((key, found));
            self.paragraphs.len() - 1
        });
        &self.paragraphs[at].1
    }
}
