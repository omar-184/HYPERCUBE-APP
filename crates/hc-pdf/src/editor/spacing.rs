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

use crate::{Document, Result};

/// How many bytes a letter's code has in each font of the page, for the fonts
/// where that is known.
type Codes = HashMap<Vec<u8>, usize>;

/// What a graphics state says about space in text.
#[derive(Clone, Default)]
struct State {
    word: f32,
    letter: f32,
    size: f32,
    /// Bytes of a code of the font.
    code: Option<usize>,
}

/// A piece of a page's drawing.
#[derive(Debug, PartialEq)]
enum Piece {
    Number(f32),
    Name(Vec<u8>),
    Text(Vec<u8>),
    /// `[` and `]`.
    Open,
    Close,
    Operator,
    Other,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

fn blank(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn regular(b: u8) -> bool {
    !blank(b) && !b"()<>[]{}/%".contains(&b)
}

impl Reader<'_> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.data.get(self.at + ahead).copied()
    }

    fn word(&mut self) -> &[u8] {
        let from = self.at;
        while self.peek(0).is_some_and(regular) {
            self.at += 1;
        }
        &self.data[from..self.at]
    }

    /// The next piece and where it begins; `None` at the end.
    fn next(&mut self) -> Option<(usize, Piece)> {
        loop {
            match self.peek(0)? {
                b if blank(b) => self.at += 1,
                b'%' => {
                    while self.peek(0).is_some_and(|b| b != b'\n' && b != b'\r') {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
        let from = self.at;
        let first = self.peek(0)?;
        let piece = match first {
            b'(' => Piece::Text(self.round()),
            b'<' if self.peek(1) == Some(b'<') => {
                self.at += 2;
                Piece::Other
            }
            b'<' => Piece::Text(self.hex()),
            b'>' => {
                self.at += if self.peek(1) == Some(b'>') { 2 } else { 1 };
                Piece::Other
            }
            b'[' => {
                self.at += 1;
                Piece::Open
            }
            b']' => {
                self.at += 1;
                Piece::Close
            }
            b'/' => {
                self.at += 1;
                Piece::Name(name(self.word()))
            }
            b if regular(b) => {
                let word = std::str::from_utf8(self.word()).unwrap_or("");
                match word.parse::<f32>() {
                    Ok(n) if !word.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                        Piece::Number(n)
                    }
                    _ => Piece::Operator,
                }
            }
            _ => {
                self.at += 1;
                Piece::Other
            }
        };
        Some((from, piece))
    }

    /// A string in round brackets.
    fn round(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut deep = 0;
        while let Some(b) = self.peek(0) {
            self.at += 1;
            match b {
                b'(' => {
                    deep += 1;
                    if deep > 1 {
                        out.push(b);
                    }
                }
                b')' => {
                    deep -= 1;
                    if deep == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => self.escaped(&mut out),
                // Any line end in a string is one line feed.
                b'\r' => {
                    if self.peek(0) == Some(b'\n') {
                        self.at += 1;
                    }
                    out.push(b'\n');
                }
                b => out.push(b),
            }
        }
        out
    }

    fn escaped(&mut self, out: &mut Vec<u8>) {
        let Some(b) = self.peek(0) else { return };
        self.at += 1;
        match b {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'0'..=b'7' => {
                let mut code = u32::from(b - b'0');
                for _ in 0..2 {
                    let Some(d @ b'0'..=b'7') = self.peek(0) else {
                        break;
                    };
                    code = code * 8 + u32::from(d - b'0');
                    self.at += 1;
                }
                out.push(code as u8);
            }
            b'\r' => {
                if self.peek(0) == Some(b'\n') {
                    self.at += 1;
                }
            }
            b'\n' => {}
            b => out.push(b),
        }
    }

    /// A string in hexadecimal.
    fn hex(&mut self) -> Vec<u8> {
        self.at += 1;
        let mut digits = Vec::new();
        while let Some(b) = self.peek(0) {
            self.at += 1;
            if b == b'>' {
                break;
            }
            if let Some(d) = char::from(b).to_digit(16) {
                digits.push(d as u8);
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(0);
        }
        digits.chunks(2).map(|d| d[0] * 16 + d[1]).collect()
    }

    /// Past a picture written among the drawing, after its `ID`.
    fn past_picture(&mut self) -> Option<()> {
        self.at += 1;
        loop {
            let rest = self.data.get(self.at..)?;
            let i = rest.windows(2).position(|w| w == b"EI")?;
            let (before, after) = (rest.get(i.wrapping_sub(1)), rest.get(i + 2));
            self.at += i + 2;
            // Only an EI on its own, with readable drawing after it, ends it.
            let alone = before.is_none_or(|b| blank(*b)) && after.is_none_or(|b| blank(*b));
            let plain = (rest[i + 2..].iter().take(12))
                .all(|b| blank(*b) && *b != 0 || (32..127).contains(b));
            if alone && plain {
                return Some(());
            }
        }
    }
}

/// A name with its `#xx` signs read.
fn name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let code = (raw[i] == b'#')
            .then(|| raw.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(raw[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    out
}

/// The drawing with the space between letters and words written as steps.
/// `None` when there is none, or the drawing cannot be read for certain.
fn stepped(data: &[u8], codes: &Codes) -> Option<Vec<u8>> {
    let mut reader = Reader { data, at: 0 };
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
fn codes(doc: &lopdf::Document, page: ObjectId) -> Codes {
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
    /// Readies a page for its drawing to be written anew.
    pub(crate) fn hold_spacing(&mut self, page: usize) -> Result<()> {
        let mut doc = lopdf::Document::load_mem(&self.to_bytes()?).map_err(crate::told::opening)?;
        let Some(&id) = doc.get_pages().get(&(page as u32)) else {
            return Ok(());
        };
        let Ok(data) = doc.get_page_content(id) else {
            return Ok(());
        };
        let Some(new) = stepped(&data, &codes(&doc, id)) else {
            return Ok(());
        };
        let stream = doc.add_object(Stream::new(dictionary! {}, new));
        if let Ok(page) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
            page.set("Contents", Object::Reference(stream));
        }
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(crate::told::working)?;
        *self = Document::from_bytes(out)?;
        Ok(())
    }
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
