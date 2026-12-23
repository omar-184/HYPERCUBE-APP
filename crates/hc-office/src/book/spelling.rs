//! The spelling check of a sheet. The engine's own looks words up in the
//! list some computers have; this one uses the same dictionaries as Word
//! files, each word in the language of its script.

use craft_proof::{Issue, Options, ProofLang};
use gridcraft_core::{CellRef, Value as Held};
use gridcraft_model::Sheet;
use serde_json::{Value, json};

use super::Book;
use crate::languages::by_script;
use crate::tools::{Kind, Tool};
use crate::{OfficeError, Result};

const NEXT: &str = "review.spelling";
const ADD: &str = "review.addToDictionary";
const CHANGE: &str = "review.changeSpelling";
const WORDS: &str = "review.thesaurus";

/// Leaves out of the forms of the tools for words, notes and pages what
/// need not be asked.
pub(super) fn simplify(all: &mut [Tool]) {
    for tool in all {
        match tool.id {
            // On when it was off, and the other way round.
            "view.showPageBreaks" | "review.showAllNotes" => tool.asks.clear(),
            // About the cell or the sheet in view.
            NEXT
            | "review.showNote"
            | "view.normal"
            | "view.pageLayout"
            | "view.pageBreakPreview" => tool.asks.clear(),
            CHANGE => {
                tool.label = "Correct a Word";
                tool.asks.retain(|a| a.key != "cell");
                for ask in &mut tool.asks {
                    ask.needed = ask.key == "to";
                    if ask.needed {
                        // Not a place in a row, as elsewhere.
                        ask.kind = Kind::Text;
                    }
                }
            }
            ADD | WORDS => tool.asks.iter_mut().for_each(|a| a.needed = false),
            _ => {}
        }
    }
}

/// The unknown words of a text.
fn doubts(text: &str) -> Vec<Issue> {
    let mut spans = Vec::new();
    let mut last = None;
    let mut start = 0;
    let tag = |l: Option<&str>| ProofLang::from_tag(Some(l.unwrap_or("en")));
    for (i, c) in text.char_indices().filter(|(_, c)| c.is_alphabetic()) {
        let now = by_script(c, "en");
        if now != last {
            if start < i {
                spans.push((start..i, tag(last)));
            }
            (start, last) = (i, now);
        }
    }
    spans.push((start..text.len(), tag(last)));
    craft_proof::check_text_with(text, &spans, &Options::default(), false, false)
}

/// The words of a cell; none for one that holds a formula or a number.
fn text(sheet: &Sheet, at: CellRef) -> Option<&str> {
    let cell = sheet.cell(at)?;
    match &cell.value {
        Held::Text(t) if cell.formula.is_none() => Some(t),
        _ => None,
    }
}

impl Book {
    /// Does what the tools about spelling name. None for any other tool.
    pub(super) fn check_words(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        let given = |key: &str| {
            told[key]
                .as_str()
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(String::from)
        };
        Some(match id {
            NEXT => Ok(self.next_doubt()),
            ADD => self.add_word(given("word")),
            CHANGE => match given("to") {
                Some(to) => self.change_word(given("word"), &to, told["all"] == json!(true)),
                None => Err(OfficeError("say what the word should be".into())),
            },
            WORDS => self.like(given("word")),
            _ => return None,
        })
    }

    /// The first unknown word of the cell in view.
    fn doubt_here(&self) -> Option<Issue> {
        let (row, col) = self.cell();
        doubts(text(self.sheet(), super::at(row, col))?)
            .into_iter()
            .next()
    }

    fn word_here(&self, given: Option<String>) -> Result<String> {
        if let Some(word) = given {
            return Ok(word);
        }
        let (row, col) = self.cell();
        self.doubt_here()
            .and_then(|i| text(self.sheet(), super::at(row, col))?.get(i.start..i.end))
            .map(String::from)
            .ok_or_else(|| OfficeError("this cell has no unknown word".into()))
    }

    /// Words like this one, or like the first in the cell in view: a line
    /// of those that mean the same, a line of those that start alike.
    fn like(&self, word: Option<String>) -> Result<String> {
        let (row, col) = self.cell();
        let word = word
            .or_else(|| {
                let text = text(self.sheet(), super::at(row, col))?;
                let (from, to) = *craft_proof::words(text).first()?;
                text.get(from..to).map(String::from)
            })
            .ok_or_else(|| OfficeError("this cell has no words".into()))?;
        let word = word.to_lowercase();
        let lines: Vec<String> = [
            ("Same meaning", crate::word::synonyms(&word)),
            ("Starts alike", alike(&word)),
        ]
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .map(|(what, words)| format!("{what}: {}", words.join(", ")))
        .collect();
        if lines.is_empty() {
            return Err(OfficeError(format!("{word}: no words like it are known")));
        }
        Ok(lines.join("\n"))
    }

    /// Goes to the next cell with an unknown word, row by row after the
    /// one in view and round to it again. Says the word and what it may
    /// have to be, a line each.
    fn next_doubt(&mut self) -> String {
        let (row, col) = self.cell();
        let here = (row, col);
        let sheet = self.sheet();
        let Some(used) = sheet.used_range() else {
            return "No more words to look at".into();
        };
        let mut cells: Vec<(u32, u32)> = sheet
            .cells
            .iter_range(used)
            .map(|(c, _)| (c.row, c.col))
            .collect();
        cells.sort_unstable();
        let after = cells.partition_point(|c| *c <= here);
        cells.rotate_left(after);
        let found = cells.into_iter().find_map(|(r, c)| {
            let text = text(sheet, super::at(r, c))?;
            let issue = doubts(text).into_iter().next()?;
            Some(((r, c), text.get(issue.start..issue.end)?.to_string(), issue))
        });
        let Some(((r, c), word, issue)) = found else {
            return "No more words to look at".into();
        };
        self.pick(r, c);
        let better = craft_proof::suggest_in(&word, 6, issue.lang);
        std::iter::once(word)
            .chain(better)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn add_word(&mut self, word: Option<String>) -> Result<String> {
        let word = self.word_here(word)?;
        let word = craft_proof::custom_word(&word)
            .ok_or_else(|| OfficeError(format!("{word}: give one word")))?;
        craft_proof::add_word(&word);
        crate::languages::keep_own_words()?;
        Ok(String::new())
    }

    /// Puts another word in place of one: whole words only, in the cell in
    /// view or in every cell of the sheet.
    fn change_word(&mut self, word: Option<String>, to: &str, all: bool) -> Result<String> {
        let word = self.word_here(word)?;
        let (row, col) = self.cell();
        let sheet = self.sheet();
        let cells: Vec<CellRef> = match sheet.used_range() {
            Some(used) if all => sheet.cells.iter_range(used).map(|(c, _)| c).collect(),
            _ => vec![super::at(row, col)],
        };
        let changed: Vec<(CellRef, String)> = cells
            .into_iter()
            .filter_map(|c| Some((c, swap(text(sheet, c)?, &word, to, all)?)))
            .collect();
        if changed.is_empty() {
            return Err(OfficeError(format!("{word}: not found")));
        }
        let n = changed.len();
        self.s
            .grouped("Change", |s| {
                for (cell, new) in changed {
                    let cell = cell.a1();
                    // Text stays text, also when it reads like a formula or
                    // a date.
                    if new.starts_with('=') {
                        let new = format!("'{new}");
                        s.execute_headless("cell.set", json!({ "cell": cell, "input": new }))?;
                    } else {
                        let told = json!({ "range": cell, "values": [[new]], "parse": false });
                        s.execute_headless("range.setValues", told)?;
                    }
                }
                Ok(())
            })
            .map_err(|e| crate::tools::plainly(super::fail(e)))?;
        Ok(if all { n.to_string() } else { String::new() })
    }
}

/// What an English word may end with: every one or two letters, and the
/// longer endings that make one word of another.
fn endings() -> impl Iterator<Item = String> {
    const LONG: &str = "able ably ability al ally ance ances ant ate ated ates ation ations ator ed ence \
        ences ent ently er ers est ful fully ial ially ian ians ible ibly ic ical ically ied ier ies iest \
        ily iness ing ings ion ions ious ish ism ist ists ity ive ively ize ized izes less ly ment ments \
        nce nces ncies ncy ness ntly ous ously sion sions some tic tical tically ting tion tions tive ure ures";
    let one = 'a'..='z';
    let two = one
        .clone()
        .flat_map(|a| ('a'..='z').map(move |b| format!("{a}{b}")));
    std::iter::once(String::new())
        .chain(one.map(String::from))
        .chain(two)
        .chain(LONG.split_whitespace().map(String::from))
}

/// The most words [`alike`] gives.
const MOST: usize = 20;

/// The words of the dictionary that start as this one does, as the engine
/// means it: all but the last two letters, and not much longer.
fn alike(word: &str) -> Vec<String> {
    let long = word.chars().count();
    if long < 3 {
        return Vec::new();
    }
    let start: String = word.chars().take((long - 2).max(3)).collect();
    let fits = |w: &str| w != word && w.starts_with(&start) && w.chars().count() <= long + 4;
    let mut found: Vec<String> = match word.chars().find_map(|c| by_script(c, "en")) {
        // The English list can be asked for a word, not read through.
        None => endings()
            .map(|end| format!("{start}{end}"))
            .filter(|w| fits(w) && craft_proof::is_correct(w))
            .collect(),
        Some(language) => crate::languages::stems(language, &start)
            .into_iter()
            .filter(|w| fits(w))
            .collect(),
    };
    found.sort();
    found.dedup();
    found.truncate(MOST);
    found
}

/// The text with a whole word changed: the first one, or each. None when it
/// is not there.
fn swap(text: &str, word: &str, to: &str, all: bool) -> Option<String> {
    let mut out = String::new();
    let mut from = 0;
    for (i, _) in text.match_indices(word) {
        let end = i + word.len();
        let part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if part(text[..i].chars().next_back()) || part(text[end..].chars().next()) {
            continue;
        }
        out.push_str(&text[from..i]);
        out.push_str(to);
        from = end;
        if !all {
            break;
        }
    }
    (from > 0).then(|| out + &text[from..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_words_are_changed() {
        assert_eq!(
            swap("teh tehran teh", "teh", "the", false).unwrap(),
            "the tehran teh"
        );
        assert_eq!(
            swap("teh tehran teh", "teh", "the", true).unwrap(),
            "the tehran the"
        );
        assert_eq!(
            swap("كتب الكتب", "كتب", "كتاب", true).unwrap(),
            "كتاب الكتب"
        );
        assert!(swap("tehran", "teh", "the", true).is_none());
    }

    #[test]
    fn goes_from_doubt_to_doubt_and_round() {
        let mut b = Book::blank(false);
        for (r, c, t) in [
            (0, 0, "The patient recieved it"),
            (1, 1, "Weight"),
            (2, 0, "=\"wrnog\""),
            (4, 2, "Diagnossis and recieved"),
        ] {
            b.pick(r, c);
            b.enter(t).unwrap();
        }
        b.pick(0, 0);
        let said = b.use_tool(NEXT, &[]).unwrap();
        assert!(said.starts_with("Diagnossis\n"), "{said}");
        assert!(said.lines().any(|l| l == "Diagnosis"), "{said}");
        assert_eq!(b.cell(), (4, 2));
        let to = |v: &str| vec![("to".to_string(), v.to_string())];
        b.use_tool(CHANGE, &to("Diagnosis")).unwrap();
        let mut every = to("received");
        every.push(("word".into(), "recieved".into()));
        every.push(("all".into(), "yes".into()));
        assert_eq!(b.use_tool(CHANGE, &every).unwrap(), "2");
        assert_eq!(b.shown(4, 2), "Diagnosis and received");
        assert_eq!(b.shown(0, 0), "The patient received it");
        assert_eq!(b.use_tool(NEXT, &[]).unwrap(), "No more words to look at");
        b.act("undo").unwrap();
        assert_eq!(b.shown(0, 0), "The patient recieved it");
    }

    #[test]
    fn finds_words_like_one() {
        let mut b = Book::blank(false);
        b.enter("Important diagnosis").unwrap();
        b.pick(0, 0);
        let said = b.use_tool(WORDS, &[]).unwrap();
        let lines: Vec<&str> = said.lines().collect();
        assert!(lines[0].starts_with("Same meaning: significant"), "{said}");
        assert!(lines[1].contains("importance"), "{said}");
        let of = |b: &mut Book, w: &str| b.use_tool(WORDS, &[("word".into(), w.into())]);
        let said = of(&mut b, "diagnosis").unwrap();
        assert!(said.starts_with("Starts alike: ") && said.contains("diagnose"));
        assert!(of(&mut b, "zxqhy").is_err());
        b.pick(3, 3);
        assert!(b.use_tool(WORDS, &[]).is_err());
    }

    #[test]
    fn an_added_word_is_known() {
        let mut b = Book::blank(false);
        b.enter("Zxqhyperword").unwrap();
        assert!(b.next_doubt().starts_with("Zxqhyperword"));
        b.use_tool(ADD, &[]).unwrap();
        assert_eq!(b.next_doubt(), "No more words to look at");
    }
}
