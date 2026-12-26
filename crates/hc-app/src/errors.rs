//! Error texts in the language of the app. The parts under the interface
//! say what went wrong in English; `translations/ar/errors.txt` has the same
//! in Arabic, also for an error inside another ("NAME: wrong password").

use std::sync::OnceLock;

use hc_ui::Language;
use slint::SharedString;

struct Said {
    /// The English text around the `{}`.
    pieces: Vec<&'static str>,
    arabic: &'static str,
}

fn list() -> &'static [Said] {
    static LIST: OnceLock<Vec<Said>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut list: Vec<Said> = include_str!("../translations/ar/errors.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = "))
            .map(|(english, arabic)| Said {
                pieces: english.split("{}").collect(),
                arabic,
            })
            .collect();
        // The one that says most itself is tried first.
        list.sort_by_key(|s| std::cmp::Reverse(s.pieces.iter().map(|p| p.len()).sum::<usize>()));
        list
    })
}

/// What stands for each `{}` when `text` is this error.
fn holes<'a>(pieces: &[&str], text: &'a str) -> Option<Vec<&'a str>> {
    let (first, rest) = pieces.split_first()?;
    let mut left = text.strip_prefix(first)?;
    let Some((last, middle)) = rest.split_last() else {
        return left.is_empty().then(Vec::new);
    };
    let mut found = Vec::new();
    for piece in middle {
        let (hole, after) = left.split_once(piece)?;
        found.push(hole);
        left = after;
    }
    found.push(left.strip_suffix(last)?);
    found.iter().all(|h| !h.is_empty()).then_some(found)
}

fn exact(text: &str) -> Option<String> {
    list().iter().find_map(|s| {
        let found = holes(&s.pieces, text)?;
        let mut out = String::new();
        let mut parts = s.arabic.split("{}");
        out.push_str(parts.next()?);
        for (hole, after) in found.into_iter().zip(parts) {
            out.push_str(&arabic(hole));
            out.push_str(after);
        }
        Some(out)
    })
}

/// The system's own errors end in their number, whatever their language.
fn system(text: &str) -> Option<String> {
    if text.contains(": ") {
        return None;
    }
    let number: u32 = text
        .strip_suffix(')')?
        .rsplit_once("(os error ")?
        .1
        .parse()
        .ok()?;
    let kind = match number {
        2 => "not-found",
        3 if cfg!(windows) => "not-found",
        5 if cfg!(windows) => "denied",
        13 if !cfg!(windows) => "denied",
        80 | 183 if cfg!(windows) => "exists",
        17 if !cfg!(windows) => "exists",
        39 | 112 if cfg!(windows) => "full",
        28 if !cfg!(windows) => "full",
        32 | 33 if cfg!(windows) => "in-use",
        19 if cfg!(windows) => "read-only",
        30 if !cfg!(windows) => "read-only",
        _ => return None,
    };
    exact(&format!("(os error {kind})"))
}

/// The text in Arabic, as far as it is known; the rest stays as it is.
fn arabic(text: &str) -> String {
    if let Some(told) = exact(text).or_else(|| system(text)) {
        return told;
    }
    // Several things said, a line each.
    if text.contains('\n') {
        return text.lines().map(arabic).collect::<Vec<_>>().join("\n");
    }
    // "NAME: what went wrong", also after words that are Arabic already.
    for (at, _) in text.match_indices(": ") {
        let (before, after) = (&text[..at], &text[at + 2..]);
        if let Some(told) = exact(after).or_else(|| system(after)) {
            return format!("{before}: {told}");
        }
    }
    text.to_string()
}

/// Without the number the system puts after its own errors.
fn plain(text: &str) -> &str {
    text.rsplit_once(" (os error ")
        .filter(|(_, n)| n.trim_end_matches(')').parse::<u32>().is_ok())
        .map_or(text, |(told, _)| told)
}

/// An error text for the screen, in `lang`.
pub(crate) fn in_words(text: &str, lang: Language) -> String {
    match lang {
        Language::English => plain(text).to_string(),
        Language::Arabic => arabic(text),
    }
}

/// An error text for the screen, in the language of the app.
pub(crate) fn told(text: impl AsRef<str>) -> SharedString {
    in_words(text.as_ref(), crate::language()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One word for one thing, in both languages.
    #[test]
    fn the_shown_texts_keep_to_one_word_list() {
        for text in [
            include_str!("../translations/ar/LC_MESSAGES/hc-app.po"),
            include_str!("../translations/ar/tools.txt"),
            include_str!("../translations/ar/errors.txt"),
            include_str!("../ui/app.slint"),
        ] {
            // كلمة مرور, السمة, and American spelling
            for other in ["كلمة سر", "كلمة السر", "النسق"] {
                assert!(!text.contains(other), "{other}");
            }
            for line in text.lines().filter(|l| l.contains("tr(\"")) {
                for other in ["olour", "Grey", "Centre"] {
                    assert!(!line.contains(other), "{line}");
                }
            }
        }
    }

    #[test]
    fn errors_are_told_in_arabic() {
        assert_eq!(arabic("wrong password"), "كلمة المرور خاطئة");
        assert_eq!(
            arabic("page 9 does not exist (the document has 3)"),
            "الصفحة 9 غير موجودة (عدد صفحات الملف 3)"
        );
        assert_eq!(arabic("a.pdf: wrong password"), "a.pdf: كلمة المرور خاطئة");
        assert_eq!(
            arabic("تعذّر الحفظ: file error: Permission denied (os error 2)"),
            "تعذّر الحفظ: خطأ في الملف: لم يُعثر على الملف أو المجلد"
        );
        assert_eq!(arabic("something new"), "something new");
        assert_eq!(
            in_words("wrong password (os error 5)", Language::English),
            "wrong password"
        );
    }

    #[test]
    fn every_line_has_as_many_places_in_both_languages() {
        for s in list() {
            let english = s.pieces.len();
            let arabic = s.arabic.split("{}").count();
            assert_eq!(english, arabic, "{:?}", s.pieces);
            assert!(
                s.arabic
                    .chars()
                    .any(|c| ('\u{620}'..='\u{64A}').contains(&c))
            );
        }
    }

    /// The errors of the page tools, as they are made, are all known.
    #[test]
    fn page_tools_never_speak_english_in_arabic() {
        for text in [
            hc_pdf::ranges::parse("9", 3).unwrap_err(),
            hc_pdf::ranges::parse("x", 3).unwrap_err(),
            hc_pdf::ranges::parse("", 3).unwrap_err(),
            hc_pdf::structure::parse_bookmarks("Title").unwrap_err(),
            hc_pdf::secure::protect(b"", "", "", hc_pdf::secure::Allow::default())
                .unwrap_err()
                .to_string(),
        ] {
            let told = arabic(&text);
            assert!(!told.contains(" the ") && told != text, "{text} -> {told}");
        }
    }
}
