//! Arabic letters drawn as one shape (لا, الله).
//!
//! A PDF names the letters behind each shape. When a shape names two or
//! more, PDFium (the engine of Chrome, Edge and this app) lists them the
//! wrong way round, and the word cannot be searched. Most of these shapes
//! have a code of their own in Unicode; named by that one code, they are
//! read right everywhere.

use std::collections::HashMap;
use std::sync::OnceLock;

use lopdf::{Object, ObjectId};
use unicode_normalization::UnicodeNormalization;

use crate::{PdfError, Result};

/// The one code for `letters` drawn as one shape, if there is one.
pub(crate) fn one_code(letters: &str) -> Option<char> {
    static CODES: OnceLock<HashMap<String, char>> = OnceLock::new();
    let codes = CODES.get_or_init(|| {
        let mut out = HashMap::new();
        // Lam-alef first, then the rest.
        for c in ('\u{fef5}'..='\u{fefc}').chain('\u{fbea}'..='\u{fdfb}') {
            let letters: String = c.nfkc().collect();
            // Forms with a space or a line in them only show vowel marks.
            if letters.chars().count() > 1 && !letters.contains([' ', '\u{640}']) {
                out.entry(letters).or_insert(c);
            }
        }
        out
    });
    codes.get(letters).copied()
}

/// Names joined shapes by their one code in a finished PDF, so that its
/// Arabic can be searched and copied. A file without any stays as it is.
pub fn name_joined_shapes(pdf: Vec<u8>) -> Result<Vec<u8>> {
    let fail = |e: lopdf::Error| PdfError::Render(e.to_string());
    let mut doc = lopdf::Document::load_mem(&pdf).map_err(fail)?;
    let maps: Vec<ObjectId> = (doc.objects.values())
        .filter_map(|o| {
            o.as_dict()
                .ok()?
                .get(b"ToUnicode")
                .ok()?
                .as_reference()
                .ok()
        })
        .collect();
    let mut changed = false;
    for id in maps {
        let Some(Object::Stream(stream)) = doc.objects.get_mut(&id) else {
            continue;
        };
        let plain = match stream.decompressed_content() {
            Ok(plain) => plain,
            Err(_) => stream.content.clone(),
        };
        let Ok(map) = String::from_utf8(plain) else {
            continue;
        };
        if let Some(map) = renamed(&map) {
            stream.set_plain_content(map.into_bytes());
            let _ = stream.compress();
            changed = true;
        }
    }
    if !changed {
        return Ok(pdf);
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| PdfError::Render(e.to_string()))?;
    Ok(out)
}

/// A letter map with the names of joined shapes changed; none when it has
/// no such shape.
fn renamed(map: &str) -> Option<String> {
    let mut changed = false;
    let lines: Vec<String> = map
        .lines()
        .map(|line| {
            // <code> <letters>
            let one = (|| {
                let (code, letters) = line.trim().split_once('>')?;
                let hex = letters.trim().strip_prefix('<')?.strip_suffix('>')?;
                let units: Option<Vec<u16>> = (0..hex.len() / 4)
                    .map(|i| u16::from_str_radix(hex.get(i * 4..i * 4 + 4)?, 16).ok())
                    .collect();
                let c = one_code(&String::from_utf16(&units?).ok()?)?;
                Some(format!("{code}> <{:04X}>", c as u32))
            })();
            changed |= one.is_some();
            one.unwrap_or_else(|| line.to_string())
        })
        .collect();
    changed.then(|| lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_shapes_have_one_code() {
        assert_eq!(one_code("لا"), Some('\u{fefb}'));
        assert_eq!(one_code("لأ"), Some('\u{fef7}'));
        assert_eq!(one_code("الله"), Some('\u{fdf2}'));
        assert_eq!(one_code("ل"), None);
        assert_eq!(one_code("اب"), None);
    }

    #[test]
    fn only_joined_shapes_are_renamed() {
        let map = "2 beginbfchar\n<0001> <0629>\n<0039> <06440627>\n<003A> <00660066>\nendbfchar\n";
        assert_eq!(
            renamed(map).unwrap(),
            "2 beginbfchar\n<0001> <0629>\n<0039> <FEFB>\n<003A> <00660066>\nendbfchar\n"
        );
        assert_eq!(renamed("<0001> <0629>\n"), None);
    }
}
