//! Which files the engines read, by the ending of their name.

use std::path::Path;

/// Files the Word engine opens.
pub const WORD: &[&str] = &[
    "docx", "doc", "docm", "dotx", "dotm", "dot", "rtf", "odt", "ott", "txt",
];
/// Files the Excel engine opens.
pub const SHEET: &[&str] = &[
    "xlsx", "xls", "csv", "tsv", "xlsm", "xltx", "xltm", "xlsb", "ods",
];
/// Files the PowerPoint engine opens.
pub const SLIDES: &[&str] = &[
    "pptx", "ppt", "pptm", "potx", "potm", "ppsx", "ppsm", "pps", "pot",
];
/// Markdown notes.
pub const MARKDOWN: &[&str] = &["md", "markdown"];

/// The ending of a file's name, in small letters.
pub fn ending(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Whether the Word engine opens this file.
pub fn is_word(path: &Path) -> bool {
    WORD.contains(&ending(path).as_str())
}

/// Whether the Excel engine opens this file.
pub fn is_sheet(path: &Path) -> bool {
    SHEET.contains(&ending(path).as_str())
}

/// Whether the PowerPoint engine opens this file.
pub fn is_slides(path: &Path) -> bool {
    SLIDES.contains(&ending(path).as_str())
}

/// Whether this is a Markdown note.
pub fn is_markdown(path: &Path) -> bool {
    MARKDOWN.contains(&ending(path).as_str())
}

/// The ending a file is saved with when the app reads its own kind but does
/// not write it (or would lose something that kind is for, like macros).
/// `None` when it is saved as what it is.
pub fn saved_as(path: &Path) -> Option<&'static str> {
    let own = ending(path);
    match own.as_str() {
        "docx" | "pptx" => None,
        "xls" | "xlsb" | "ods" => Some("xlsx"),
        _ if is_word(path) => Some("docx"),
        _ if is_slides(path) => Some("pptx"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Deck;
    use crate::word::Word;

    #[test]
    fn endings_tell_the_engine_and_how_a_file_is_saved() {
        assert!(is_word(Path::new("a.RTF")) && is_word(Path::new("notes.txt")));
        assert!(is_sheet(Path::new("a.ods")) && is_slides(Path::new("a.ppsx")));
        assert!(!is_word(Path::new("a.pdf")) && !is_word(Path::new("a")));
        for (from, to) in [
            ("a.docx", None),
            ("a.docm", Some("docx")),
            ("a.odt", Some("docx")),
            ("a.xlsm", None),
            ("a.csv", None),
            ("a.ods", Some("xlsx")),
            ("a.pptm", Some("pptx")),
            ("a.md", None),
        ] {
            assert_eq!(saved_as(Path::new(from)), to, "{from}");
        }
    }

    /// The file's own kind is written inside a docx or pptx too: what the
    /// app reads must not depend on the ending alone.
    fn as_kind(bytes: &[u8], part: &str, from: &str, to: &str) -> Vec<u8> {
        let mut p = crate::package::Package::read(bytes).unwrap();
        let text = String::from_utf8(p.get(part).unwrap().to_vec()).unwrap();
        assert!(text.contains(from));
        p.set(part, text.replace(from, to).into_bytes());
        p.write().unwrap()
    }

    #[test]
    fn other_word_files_open() {
        let text = Word::open("n.txt", "Hb 12.0\nالنتيجة طبيعية".as_bytes()).unwrap();
        assert!(text.text().contains("Hb 12.0") && text.text().contains("النتيجة طبيعية"));
        let rtf = Word::open("n.rtf", br"{\rtf1\ansi Hello {\b there}\par}").unwrap();
        assert!(rtf.text().contains("Hello there"));
        let docx = text.to_docx().unwrap();
        for (name, kind) in [
            (
                "a.docm",
                "application/vnd.ms-word.document.macroEnabled.main+xml",
            ),
            (
                "a.dotx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
            ),
        ] {
            let bytes = as_kind(
                &docx,
                "[Content_Types].xml",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
                kind,
            );
            let w = Word::open(name, &bytes).unwrap();
            assert!(w.text().contains("Hb 12.0"), "{name}");
            // Saved, it is a plain Word file again: one that calls itself
            // a template or holds macros would not open as a .docx.
            let saved = w.to_docx().unwrap();
            let p = crate::package::Package::read(&saved).unwrap();
            let types = String::from_utf8_lossy(p.get("[Content_Types].xml").unwrap()).into_owned();
            assert!(
                types.contains("wordprocessingml.document.main+xml"),
                "{name}: {types}"
            );
        }
    }

    #[test]
    fn other_slide_files_open() {
        let deck = crate::new::blank(crate::new::Kind::PowerPoint, false).unwrap();
        for (name, kind) in [
            (
                "a.pptm",
                "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
            ),
            (
                "a.ppsx",
                "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
            ),
        ] {
            let bytes = as_kind(
                &deck,
                "[Content_Types].xml",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
                kind,
            );
            let d = Deck::open(name, &bytes).unwrap();
            let saved = d.to_pptx().unwrap();
            let p = crate::package::Package::read(&saved).unwrap();
            let types = String::from_utf8_lossy(p.get("[Content_Types].xml").unwrap()).into_owned();
            assert!(
                types.contains("presentationml.presentation.main+xml"),
                "{name}"
            );
        }
    }

    #[test]
    fn damaged_files_are_told_in_plain_words() {
        let junk: Vec<u8> = (0u32..5000).map(|i| (i * 7919 % 251) as u8).collect();
        for (name, e) in [
            ("a.docx", crate::word::Word::open("a.docx", &junk).err()),
            ("a.odt", crate::word::Word::open("a.odt", &junk).err()),
            ("a.doc", crate::word::Word::open("a.doc", &junk).err()),
            (
                "a.xlsx",
                crate::book::Book::open("a.xlsx", &junk, None).err(),
            ),
            ("a.xls", crate::book::Book::open("a.xls", &junk, None).err()),
            ("a.pptx", crate::deck::Deck::open("a.pptx", &junk).err()),
        ] {
            assert_eq!(e.map(|e| e.0).as_deref(), Some(crate::DAMAGED), "{name}");
        }
    }
}
