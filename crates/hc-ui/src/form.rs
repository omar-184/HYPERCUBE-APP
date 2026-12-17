//! What each tool asks for, and where its result is saved.
//!
//! The app draws a tool's sheet from [`fields`]; results go next to the
//! original as a copy ([`copy_path`]), so nothing the user owns is replaced.

use std::path::{Path, PathBuf};

use crate::Language;

/// One input on a tool's sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// A page list such as "1-3, 5" that must be filled in.
    Pages,
    /// A page list that may be left empty for "every page".
    PagesOrAll,
    /// 90, 180 or 270 degrees.
    Degrees,
    /// Reverse, odd then even, or interleave.
    SortOrder,
    /// 2, 4, 6, 9 or 16 pages per sheet.
    PerSheet,
    /// A3, A4, A5, Letter or Legal.
    Paper,
    /// Four margins in mm.
    Margins,
    /// Every N pages, or page lists separated by ";".
    SplitBy,
    /// More PDF files, in order.
    Files,
}

/// The inputs a tool shows, in order.
pub fn fields(tool: &str) -> &'static [Field] {
    use Field::*;
    match tool {
        "merge" => &[Files],
        "split" => &[SplitBy],
        "rotate" => &[Degrees, PagesOrAll],
        "remove-pages" | "extract-pages" => &[Pages],
        "organize" => &[Pages],
        "sort" => &[SortOrder],
        "crop" => &[Margins, PagesOrAll],
        "n-up" => &[PerSheet, Paper],
        "page-size" => &[Paper],
        _ => &[],
    }
}

/// Word put in brackets after the file name of a tool's result.
pub fn suffix(tool: &str, lang: Language) -> &'static str {
    let (en, ar) = match tool {
        "merge" => ("merged", "مدمج"),
        "split" => ("part", "جزء"),
        "rotate" => ("rotated", "مُدار"),
        "remove-pages" => ("pages removed", "صفحات محذوفة"),
        "extract-pages" => ("extract", "مستخرج"),
        "organize" => ("organized", "مُنظم"),
        "sort" => ("sorted", "مرتب"),
        "crop" => ("cropped", "مقصوص"),
        "n-up" => ("per sheet", "في كل ورقة"),
        "page-size" => ("resized", "بحجم جديد"),
        _ => ("edited", "معدل"),
    };
    match lang {
        Language::English => en,
        Language::Arabic => ar,
    }
}

/// A free path next to `input` named "name (suffix).ext", then
/// "name (suffix 2).ext" and so on, so an existing file is never replaced.
pub fn copy_path(input: &Path, suffix: &str) -> PathBuf {
    let dir = input.parent().unwrap_or(Path::new("."));
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    let ext = input
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "pdf".into());
    (1..)
        .map(|n| {
            let tag = if n == 1 {
                suffix.to_string()
            } else {
                format!("{suffix} {n}")
            };
            dir.join(format!("{stem} ({tag}).{ext}"))
        })
        .find(|p| !p.exists())
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::READY;

    #[test]
    fn every_ready_tool_but_read_has_a_form_or_needs_none() {
        for id in READY {
            if *id != "read" {
                assert_ne!(suffix(id, Language::English), "edited", "{id}");
            }
        }
        assert_eq!(fields("rotate"), &[Field::Degrees, Field::PagesOrAll]);
        assert!(fields("unknown").is_empty());
    }

    #[test]
    fn copies_never_replace_a_file() {
        let dir = std::env::temp_dir().join(format!("hc-ui-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("تقرير.pdf");
        let first = copy_path(&input, "rotated");
        assert_eq!(first, dir.join("تقرير (rotated).pdf"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(
            copy_path(&input, "rotated"),
            dir.join("تقرير (rotated 2).pdf")
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
