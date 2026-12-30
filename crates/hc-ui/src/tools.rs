//! The catalogue of tools shown in All Tools, with their names in English and
//! Arabic and the beta milestone that brings each one.

use crate::Language;
use crate::tool_words::{about, folded};

/// A group of tools in All Tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Pages: organize, merge, split and the like.
    Pages,
    /// Reading text and pictures.
    Text,
    /// Security, signing and editing.
    Edit,
    /// Converting to and from PDF, and office files.
    Convert,
}

/// One tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    /// Stable id, also the `hc` command name.
    pub id: &'static str,
    /// Name in English.
    pub en: &'static str,
    /// Name in Arabic.
    pub ar: &'static str,
    /// Group in All Tools.
    pub group: Group,
    /// Beta milestone that brings it (1 is the app shell).
    pub milestone: u8,
}

impl Tool {
    /// The tool's name in a language.
    pub fn name(&self, lang: Language) -> &'static str {
        match lang {
            Language::English => self.en,
            Language::Arabic => self.ar,
        }
    }

    /// Whether the tool works in this build.
    pub fn available(&self) -> bool {
        READY.contains(&self.id)
    }
}

/// Tools that work in this build. Each one is also an `hc` command.
pub const READY: &[&str] = &[
    "read",
    "ocr",
    "ocr-area",
    "organize",
    "merge",
    "split",
    "rotate",
    "remove-pages",
    "extract-pages",
    "sort",
    "crop",
    "n-up",
    "page-size",
    "page-numbers",
    "watermark",
    "flatten",
    "protect",
    "unlock",
    "metadata",
    "remove-metadata",
    "images-to-pdf",
    "pdf-to-images",
    "bookmarks",
    "viewer-prefs",
    "compress",
    "repair",
    "web-optimize",
    "extract-images",
    "from-pdf",
    "overlay",
    "compare",
    "redact",
    "annotate",
    "links",
    "header",
    "bates",
    "background",
    "certificate",
    "signatures",
    "edit-scan",
    "form",
    "fill-form",
    "edit",
    "sign",
    "office",
    "to-pdf",
];

const fn t(
    id: &'static str,
    en: &'static str,
    ar: &'static str,
    group: Group,
    milestone: u8,
) -> Tool {
    Tool {
        id,
        en,
        ar,
        group,
        milestone,
    }
}

/// Every tool, in All Tools order.
pub const TOOLS: &[Tool] = &[
    t("read", "Read PDF", "قراءة PDF", Group::Pages, 1),
    t("organize", "Organize PDF", "تنظيم PDF", Group::Pages, 2),
    t("merge", "Merge PDF", "دمج PDF", Group::Pages, 2),
    t("split", "Split PDF", "تقسيم PDF", Group::Pages, 2),
    t("rotate", "Rotate Pages", "تدوير الصفحات", Group::Pages, 2),
    t("remove-pages", "Remove Pages", "حذف صفحات", Group::Pages, 2),
    t(
        "extract-pages",
        "Extract Pages",
        "استخراج صفحات",
        Group::Pages,
        2,
    ),
    t("sort", "Sort Pages", "ترتيب الصفحات", Group::Pages, 2),
    t("crop", "Crop PDF", "اقتصاص PDF", Group::Pages, 2),
    t(
        "n-up",
        "Pages per Sheet",
        "صفحات في كل ورقة",
        Group::Pages,
        2,
    ),
    t(
        "page-size",
        "Change Page Size",
        "تغيير حجم الصفحة",
        Group::Pages,
        2,
    ),
    t(
        "page-numbers",
        "Add Page Numbers",
        "إضافة أرقام الصفحات",
        Group::Pages,
        2,
    ),
    t(
        "watermark",
        "Add Watermark",
        "إضافة علامة مائية",
        Group::Pages,
        2,
    ),
    t("overlay", "Overlay PDF", "تراكب PDF", Group::Pages, 2),
    t(
        "header",
        "Header and Footer",
        "رأس وتذييل الصفحة",
        Group::Pages,
        2,
    ),
    t("bates", "Bates Numbers", "ترقيم بيتس", Group::Pages, 2),
    t(
        "background",
        "Page Background",
        "خلفية الصفحات",
        Group::Pages,
        2,
    ),
    t("ocr", "Read Text (OCR)", "قراءة النص (OCR)", Group::Text, 3),
    t(
        "edit-scan",
        "Edit This Scan",
        "تحرير الصفحة الممسوحة",
        Group::Text,
        3,
    ),
    t(
        "ocr-area",
        "Copy Text from an Area",
        "نسخ نص من منطقة",
        Group::Text,
        3,
    ),
    t(
        "extract-images",
        "Extract Pictures",
        "استخراج الصور",
        Group::Text,
        3,
    ),
    t(
        "compare",
        "Compare PDFs",
        "مقارنة ملفات PDF",
        Group::Text,
        3,
    ),
    t("protect", "Protect PDF", "حماية PDF", Group::Edit, 4),
    t("unlock", "Unlock PDF", "فتح قفل PDF", Group::Edit, 4),
    t("redact", "Blacken (Redact)", "تسويد (حجب)", Group::Edit, 4),
    t("sign", "Sign PDF", "توقيع PDF", Group::Edit, 4),
    t(
        "certificate",
        "Sign with a Certificate",
        "توقيع بشهادة رقمية",
        Group::Edit,
        4,
    ),
    t(
        "signatures",
        "Check Signatures",
        "التحقق من التوقيعات",
        Group::Edit,
        4,
    ),
    t(
        "annotate",
        "Annotate PDF",
        "التعليق على PDF",
        Group::Edit,
        4,
    ),
    t("edit", "Edit PDF", "تحرير PDF", Group::Edit, 4),
    t("links", "Links", "الروابط", Group::Edit, 4),
    t("flatten", "Flatten PDF", "تسطيح PDF", Group::Edit, 4),
    t(
        "form",
        "Create Fillable Form",
        "إنشاء نموذج قابل للتعبئة",
        Group::Edit,
        4,
    ),
    t("fill-form", "Fill In a Form", "تعبئة نموذج", Group::Edit, 4),
    t(
        "metadata",
        "Edit Metadata",
        "تحرير البيانات الوصفية",
        Group::Edit,
        4,
    ),
    t(
        "remove-metadata",
        "Remove Metadata",
        "إزالة البيانات الوصفية",
        Group::Edit,
        4,
    ),
    t(
        "bookmarks",
        "Edit Bookmarks",
        "تحرير الإشارات المرجعية",
        Group::Edit,
        4,
    ),
    t(
        "viewer-prefs",
        "Viewer Preferences",
        "تفضيلات العرض",
        Group::Edit,
        4,
    ),
    t("repair", "Repair PDF", "إصلاح PDF", Group::Edit, 4),
    t("compress", "Compress PDF", "ضغط PDF", Group::Edit, 4),
    t(
        "web-optimize",
        "Optimize for Web",
        "تحسين للويب",
        Group::Edit,
        4,
    ),
    t(
        "to-pdf",
        "Convert to PDF",
        "تحويل إلى PDF",
        Group::Convert,
        5,
    ),
    t(
        "from-pdf",
        "Convert PDF to…",
        "تحويل PDF إلى…",
        Group::Convert,
        5,
    ),
    t(
        "images-to-pdf",
        "Images to PDF",
        "صور إلى PDF",
        Group::Convert,
        5,
    ),
    t(
        "pdf-to-images",
        "PDF to Images",
        "PDF إلى صور",
        Group::Convert,
        5,
    ),
    t(
        "office",
        "Open Office Files",
        "فتح ملفات أوفيس",
        Group::Convert,
        5,
    ),
];

/// The tools a search finds, the closest first: by name, by what people
/// call them ("word to pdf", "password"), then by what they do, in either
/// language. Every word typed must be there.
pub fn search(query: &str) -> Vec<&'static Tool> {
    let query = folded(query.trim());
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return TOOLS.iter().collect();
    }
    let mut found: Vec<(usize, &Tool)> = TOOLS
        .iter()
        .filter_map(|t| {
            let about = about(t.id)?;
            let all = |text: &str| {
                let text = folded(text);
                words.iter().all(|w| {
                    // "word" is not in "password"; Arabic words carry "ال".
                    if w.is_ascii() {
                        text.split(|c: char| !c.is_alphanumeric())
                            .any(|t| t.starts_with(w))
                    } else {
                        text.contains(w)
                    }
                })
            };
            let rank = if folded(t.en).starts_with(&query) || folded(t.ar).starts_with(&query) {
                0
            } else if folded(about.words).split('|').any(|p| p == query) {
                1
            } else if all(t.en) || all(t.ar) || t.id.contains(&query) {
                2
            } else if folded(about.words)
                .split('|')
                .any(|p| p.starts_with(&query))
            {
                3
            } else if about.words.split('|').any(all) {
                4
            } else if all(&format!("{} {} {}", t.en, about.words, about.en))
                || all(&format!("{} {} {}", t.ar, about.words, about.ar))
            {
                5
            } else {
                return None;
            };
            Some((rank, t))
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_names_present() {
        let mut ids: Vec<_> = TOOLS.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TOOLS.len());
        assert!(TOOLS.iter().all(|t| !t.en.is_empty() && !t.ar.is_empty()));
        assert!(TOOLS.iter().all(|t| (1..=5).contains(&t.milestone)));
    }

    #[test]
    fn covers_pdf24s_list_but_the_two_form_builders() {
        // PDF24 shows 37 tools; this catalogue leaves out "Create invoice" and
        // "Create PDF job application", and adds Read PDF, Office files and
        // Fill In a Form (PDF24 fills forms inside its viewer), and Copy Text
        // from an Area. Links, headers, Bates numbers and backgrounds come
        // from Acrobat.
        assert_eq!(TOOLS.len(), 46);
    }

    #[test]
    fn search_finds_both_languages() {
        assert_eq!(search("merge")[0].id, "merge");
        assert_eq!(search("دمج")[0].id, "merge");
        assert_eq!(search("").len(), TOOLS.len());
        assert!(search("zzz").is_empty());
    }

    #[test]
    fn tools_are_found_by_what_people_call_them() {
        for (typed, id) in [
            ("word to pdf", "to-pdf"),
            ("excel to pdf", "to-pdf"),
            ("jpg to pdf", "images-to-pdf"),
            ("pdf to word", "from-pdf"),
            ("password", "protect"),
            ("join", "merge"),
            ("combine", "merge"),
            ("delete pages", "remove-pages"),
            ("Smaller", "compress"),
            ("اضافه علامه", "watermark"),
            ("كلمه مرور", "protect"),
            ("وورد", "office"),
        ] {
            let found = search(typed);
            assert_eq!(found.first().map(|t| t.id), Some(id), "{typed}");
        }
        for typed in ["delete", "scan"] {
            assert!(!search(typed).is_empty(), "{typed}");
        }
        assert!(search("delete").iter().any(|t| t.id == "remove-pages"));
        assert!(search("scan").iter().any(|t| t.id == "ocr"));
    }

    #[test]
    fn ready_tools_exist_and_are_available() {
        for id in READY {
            let tool = TOOLS
                .iter()
                .find(|t| t.id == *id)
                .expect("ready tool is listed");
            assert!(tool.available());
        }
    }
}
