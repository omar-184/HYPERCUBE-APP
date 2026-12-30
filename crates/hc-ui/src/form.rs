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
    /// Watermark text.
    Text,
    /// The password to open the file (protect) or the file's password (unlock).
    Password,
    /// An optional owner password.
    OwnerPassword,
    /// Allow printing and allow copying.
    Allow,
    /// Where page numbers go.
    Position,
    /// How page numbers are written.
    NumberStyle,
    /// Title, author, subject and keywords.
    Metadata,
    /// Pictures, in order.
    Pictures,
    /// Page size for pictures: their own size, A4 or Letter.
    PicturePaper,
    /// Picture resolution.
    Dpi,
    /// PNG or JPEG.
    ImageFormat,
    /// The bookmark list as editable text (page, title, indent per level).
    BookmarkList,
    /// Open page, layout, side panel and window options for other viewers.
    ViewerPrefs,
    /// Lossless, balanced or strong compression.
    Strength,
    /// Plain text or Markdown.
    TextFormat,
    /// One more PDF: the stamp to overlay, or the file to compare with.
    OtherFile,
    /// On top of the pages or underneath them.
    StampPlace,
    /// The file's form fields, each with its value to fill in.
    FormValues,
    /// What OCR writes: a searchable PDF, text, Markdown, Word or Excel.
    OcrOutput,
    /// The file's pages as pictures, to put in order, turn and take out.
    PageGrid,
    /// Whether the watermark is text or a picture, and the picture.
    MarkKind,
    /// The box on the page that says what stays of it.
    CropBox,
}

impl Field {
    /// Every field, in the order the interface's flag list uses.
    pub const ALL: [Field; 31] = [
        Field::Pages,
        Field::PagesOrAll,
        Field::Degrees,
        Field::SortOrder,
        Field::PerSheet,
        Field::Paper,
        Field::Margins,
        Field::SplitBy,
        Field::Files,
        Field::Text,
        Field::Password,
        Field::OwnerPassword,
        Field::Allow,
        Field::Position,
        Field::NumberStyle,
        Field::Metadata,
        Field::Pictures,
        Field::PicturePaper,
        Field::Dpi,
        Field::ImageFormat,
        Field::BookmarkList,
        Field::ViewerPrefs,
        Field::Strength,
        Field::TextFormat,
        Field::OtherFile,
        Field::StampPlace,
        Field::FormValues,
        Field::OcrOutput,
        Field::PageGrid,
        Field::MarkKind,
        Field::CropBox,
    ];
}

/// The inputs a tool shows, in order.
pub fn fields(tool: &str) -> &'static [Field] {
    use Field::*;
    match tool {
        "merge" => &[Files],
        "split" => &[SplitBy],
        "rotate" => &[Degrees, PagesOrAll],
        "remove-pages" | "extract-pages" => &[Pages],
        "organize" => &[PageGrid, Pages],
        "sort" => &[SortOrder],
        "crop" => &[CropBox, Margins, PagesOrAll],
        "n-up" => &[PerSheet, Paper],
        "page-size" => &[Paper],
        "page-numbers" => &[Position, NumberStyle, PagesOrAll],
        "watermark" => &[MarkKind, Text, PagesOrAll],
        "protect" => &[Password, OwnerPassword, Allow],
        "unlock" => &[Password],
        "metadata" => &[Metadata],
        "images-to-pdf" => &[Pictures, PicturePaper],
        "pdf-to-images" => &[Dpi, ImageFormat, PagesOrAll],
        "bookmarks" => &[BookmarkList],
        "viewer-prefs" => &[ViewerPrefs],
        "compress" => &[Strength],
        "extract-images" => &[PagesOrAll],
        "from-pdf" => &[TextFormat, PagesOrAll],
        "overlay" => &[OtherFile, StampPlace, PagesOrAll],
        "compare" => &[OtherFile],
        "fill-form" => &[FormValues],
        "ocr" => &[OcrOutput, PagesOrAll],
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
        "crop" => ("cropped", "مقتص"),
        "n-up" => ("per sheet", "في كل ورقة"),
        "page-size" => ("resized", "بحجم جديد"),
        "page-numbers" => ("numbered", "مرقم"),
        "watermark" => ("watermarked", "بعلامة مائية"),
        "flatten" => ("flattened", "مسطح"),
        "protect" => ("protected", "محمي"),
        "unlock" => ("unlocked", "بلا قفل"),
        "metadata" => ("info edited", "بيانات معدلة"),
        "remove-metadata" => ("no info", "بلا بيانات"),
        "images-to-pdf" => ("pictures", "صور"),
        "pdf-to-images" => ("pictures", "صور"),
        "bookmarks" => ("bookmarks", "إشارات مرجعية"),
        "viewer-prefs" => ("view settings", "إعدادات العرض"),
        "compress" => ("compressed", "مضغوط"),
        "repair" => ("repaired", "مُصلح"),
        "web-optimize" => ("web", "للويب"),
        "extract-images" => ("pictures", "صور"),
        "from-pdf" => ("text", "نص"),
        "ocr" => ("searchable", "قابل للبحث"),
        "ocr-text" => ("read", "مقروء"),
        "ocr-area" => ("text", "نص"),
        "overlay" => ("overlaid", "مع تراكب"),
        "redact" => ("blackened", "مسود"),
        "annotate" => ("commented", "مع تعليقات"),
        "sign" => ("signed", "موقع"),
        "compare" => ("compared", "مقارنة"),
        "form" => ("form", "نموذج"),
        "fill-form" => ("filled", "معبأ"),
        "edit" => ("changed", "معدل"),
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
    copy_path_as(input, suffix, None)
}

/// Like [`copy_path`], with another extension (`"pdf"`), or none for a folder (`""`).
pub fn copy_path_as(input: &Path, suffix: &str, new_ext: Option<&str>) -> PathBuf {
    let dir = input.parent().unwrap_or(Path::new("."));
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    let ext = match new_ext {
        Some(e) => e.to_string(),
        None => input
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "pdf".into()),
    };
    (1..)
        .map(|n| {
            let tag = if n == 1 {
                suffix.to_string()
            } else {
                format!("{suffix} {n}")
            };
            if ext.is_empty() {
                dir.join(format!("{stem} ({tag})"))
            } else {
                dir.join(format!("{stem} ({tag}).{ext}"))
            }
        })
        .find(|p| !p.exists())
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::READY;

    #[test]
    fn every_ready_tool_with_a_form_names_its_result() {
        for id in READY {
            // These open a file picker instead of a form, or change the open
            // file.
            let own = [
                "links",
                "header",
                "bates",
                "background",
                "certificate",
                "signatures",
                "edit-scan",
            ];
            if !["read", "office", "to-pdf"].contains(id) && !own.contains(id) {
                assert_ne!(suffix(id, Language::English), "edited", "{id}");
            }
        }
        assert_eq!(fields("rotate"), &[Field::Degrees, Field::PagesOrAll]);
        for id in READY {
            for f in fields(id) {
                assert!(Field::ALL.contains(f));
            }
        }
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
