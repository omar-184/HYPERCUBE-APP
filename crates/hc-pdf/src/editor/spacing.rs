//! Space between letters and words, kept when the engine writes a page anew.
//!
//! A PDF can say "put a little more room between all words" once and draw many
//! lines that way (`Tw` and `Tc`), as justified text often does. The engine
//! forgets both when it writes the page's drawing again, and lines nobody
//! touched would move. So before a page is changed, that room is written into
//! the lines themselves, as steps between their letters, which it does keep.

use std::collections::HashMap;
use std::fmt::Write as _;

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};

use super::tokens::{Piece, Reader};
use crate::{Document, Result};

/// How many bytes a letter's code has in each font of the page, for the fonts
/// where that is known.
pub(super) type Codes = HashMap<Vec<u8>, usize>;

/// What a graphics state says about space in text.
#[derive(Clone, Default)]
struct State {
    word: f32,
    letter: f32,
    size: f32,
    /// Bytes of a code of the font.
    code: Option<usize>,
}

/// The drawing with the space between letters and words written as steps.
/// `None` when there is none, or the drawing cannot be read for certain.
fn stepped(data: &[u8], codes: &Codes) -> Option<Vec<u8>> {
    let mut reader = Reader::new(data);
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 2);
    let mut copied = 0;
    let mut state = State::default();
    let mut saved = Vec::new();
    // What stands before the operator, and where it begins.
    let mut given: Vec<Piece> = Vec::new();
    let mut from = 0;
    let mut changed = false;
    while let Some((at, piece)) = reader.next() {
        if given.is_empty() {
            from = at;
        }
        if piece != Piece::Operator {
            given.push(piece);
            continue;
        }
        let number = |back: usize| match given.len().checked_sub(back).map(|i| &given[i]) {
            Some(Piece::Number(n)) => Some(*n),
            _ => None,
        };
        let operator = &data[at..reader.at];
        let mut before = String::new();
        match operator {
            b"q" => saved.push(state.clone()),
            b"Q" => state = saved.pop().unwrap_or_default(),
            b"Tw" => state.word = number(1)?,
            b"Tc" => state.letter = number(1)?,
            b"Tf" => {
                state.size = number(1)?;
                state.code = match given.len().checked_sub(2).map(|i| &given[i]) {
                    Some(Piece::Name(n)) => codes.get(n).copied(),
                    _ => None,
                };
            }
            b"ID" => reader.past_picture()?,
            b"'" => before.push_str("T* "),
            b"\"" => {
                state.word = number(3)?;
                state.letter = number(2)?;
                let _ = write!(before, "{} Tw {} Tc T* ", state.word, state.letter);
            }
            _ => {}
        }
        let shows = matches!(operator, b"Tj" | b"TJ" | b"'" | b"\"");
        let spaced = state.letter != 0.0 || (state.word != 0.0 && state.code == Some(1));
        if shows
            && spaced
            && state.size != 0.0
            && let Some(code) = state.code
        {
            out.extend_from_slice(&data[copied..from]);
            copied = reader.at;
            out.extend_from_slice(before.as_bytes());
            out.extend_from_slice(b"0 Tw 0 Tc [");
            // The numbers of ["] are not steps.
            let skip = if operator == b"\"" { 2 } else { 0 };
            for piece in given.iter().skip(skip) {
                match piece {
                    Piece::Number(n) => out.extend_from_slice(format!("{n} ").as_bytes()),
                    Piece::Text(t) => steps(&mut out, t, code, &state),
                    _ => {}
                }
            }
            let back = format!("] TJ {} Tw {} Tc", state.word, state.letter);
            out.extend_from_slice(back.as_bytes());
            changed = true;
        }
        given.clear();
    }
    out.extend_from_slice(&data[copied..]);
    changed.then_some(out)
}

/// The letters of a string, with a step where there is space.
fn steps(out: &mut Vec<u8>, text: &[u8], code: usize, state: &State) {
    let mut open = false;
    for letter in text.chunks(code) {
        if !open {
            out.push(b'<');
            open = true;
        }
        for b in letter {
            out.extend_from_slice(format!("{b:02X}").as_bytes());
        }
        // Only a space written as one byte counts as one.
        let word = if letter == b" " { state.word } else { 0.0 };
        let step = -(state.letter + word) * 1000.0 / state.size;
        if step != 0.0 {
            out.extend_from_slice(format!("> {step:.4} ").as_bytes());
            open = false;
        }
    }
    if open {
        out.extend_from_slice(b"> ");
    }
}

/// The fonts a page can name, from the page or from what it inherits.
pub(super) fn codes(doc: &lopdf::Document, page: ObjectId) -> Codes {
    let mut out = Codes::new();
    let Ok(fonts) = doc.get_page_fonts(page) else {
        return out;
    };
    for (name, font) in fonts {
        let is = |font: &Dictionary, key: &[u8], value: &[u8]| {
            (font.get(key).ok())
                .and_then(|o| doc.dereference(o).ok())
                .and_then(|(_, o)| o.as_name().ok())
                .is_some_and(|n| n == value)
        };
        if !is(font, b"Subtype", b"Type0") {
            out.insert(name, 1);
        } else if is(font, b"Encoding", b"Identity-H") || is(font, b"Encoding", b"Identity-V") {
            out.insert(name, 2);
        }
    }
    out
}

impl Document {
    /// Readies pages for the engine to write their drawing anew: the space
    /// between letters is written into the lines, and what the engine does
    /// not know is put where it leaves it alone. A file that cannot be read
    /// here stays as it is.
    pub(crate) fn hold_pages(&mut self, pages: &[usize]) -> Result<()> {
        let mut doc = crate::mend::open(&self.to_bytes()?)?;
        if doc.is_encrypted() {
            return Ok(());
        }
        let list = doc.get_pages();
        let mut changed = false;
        for page in pages {
            let Some(&id) = list.get(&(*page as u32)) else {
                continue;
            };
            changed |= step_out(&mut doc, id);
            changed |= Document::hold(&mut doc, *page)?;
        }
        if changed {
            let mut out = Vec::new();
            doc.save_to(&mut out).map_err(crate::told::working)?;
            *self = Document::from_bytes(out)?;
        }
        Ok(())
    }

    /// Readies a page for its text to be changed (see [`Document::edit_block`]).
    pub fn hold_page(&mut self, page: usize) -> Result<()> {
        if let Some((doc, ready)) = super::exact::Ready::open(&self.to_bytes()?, page)? {
            *self = doc;
            self.ready = Some(Box::new(ready));
            return Ok(());
        }
        self.hold_pages(&[page])
    }
}

/// Writes the space between the letters of a page as steps.
fn step_out(doc: &mut lopdf::Document, id: ObjectId) -> bool {
    let Ok(data) = doc.get_page_content(id) else {
        return false;
    };
    let Some(new) = stepped(&data, &codes(doc, id)) else {
        return false;
    };
    let stream = doc.add_object(Stream::new(dictionary! {}, new));
    if let Ok(page) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
        page.set("Contents", Object::Reference(stream));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(data: &str) -> Option<String> {
        let codes = Codes::from([(b"F1".to_vec(), 1), (b"F2".to_vec(), 2)]);
        stepped(data.as_bytes(), &codes).map(|v| String::from_utf8(v).unwrap())
    }

    #[test]
    fn space_between_words_becomes_steps() {
        assert_eq!(
            run("BT /F1 10 Tf 2 Tw (a b) Tj 0 Tw (c d) Tj ET").unwrap(),
            "BT /F1 10 Tf 2 Tw 0 Tw 0 Tc [<6120> -200.0000 <62> ] TJ 2 Tw 0 Tc 0 Tw (c d) Tj ET"
        );
        // Codes of two bytes have no word space, but letter space.
        assert_eq!(run("/F2 10 Tf 2 Tw <00200041> Tj"), None);
        assert_eq!(
            run("/F2 10 Tf 1 Tc [<00200041> 30] TJ").unwrap(),
            "/F2 10 Tf 1 Tc 0 Tw 0 Tc [<0020> -100.0000 <0041> -100.0000 30 ] TJ 0 Tw 1 Tc"
        );
    }

    #[test]
    fn the_rest_of_the_drawing_stays_as_it_is() {
        assert_eq!(run("BT /F1 10 Tf (a b) Tj ET"), None);
        // The state goes back with Q; brackets, signs and pictures are passed.
        let picture = "BI /W 1 ID \u{1}Tj EI\u{2} EI\n";
        let rest = format!("Q {picture}(x\\)\\050 y) Tj % (a b) Tj\n");
        let text = format!("/F1 10 Tf q 1 Tw (\\(\\101 () ) ' {rest}");
        assert_eq!(
            run(&text).unwrap(),
            format!(
                "/F1 10 Tf q 1 Tw T* 0 Tw 0 Tc [<284120> -100.0000 <282920> -100.0000 ] TJ 1 Tw 0 Tc {rest}"
            )
        );
        // An unknown font is left alone.
        assert_eq!(run("/F9 10 Tf 1 Tc (ab) Tj"), None);
        assert_eq!(
            run("/F1 10 Tf 1 0 (a b) \"").unwrap(),
            "/F1 10 Tf 1 Tw 0 Tc T* 0 Tw 0 Tc [<6120> -100.0000 <62> ] TJ 1 Tw 0 Tc"
        );
    }
}
