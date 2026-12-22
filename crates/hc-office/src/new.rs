//! Blank files to start from: a Word document, an Excel workbook, a
//! PowerPoint presentation and a Markdown note. Each is the smallest file
//! the owning program opens without a repair prompt, A4 where paper size
//! matters, and right to left when asked.

use crate::Result;
use crate::docx::Docx;
use crate::package::Package;
use crate::sheet::Workbook;

/// The kinds of blank file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Word document (.docx).
    Word,
    /// An Excel workbook (.xlsx).
    Excel,
    /// A PowerPoint presentation (.pptx).
    PowerPoint,
    /// A Markdown note (.md).
    Markdown,
}

impl Kind {
    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Word => "docx",
            Kind::Excel => "xlsx",
            Kind::PowerPoint => "pptx",
            Kind::Markdown => "md",
        }
    }

    /// Reads a kind from a word like `word`, `excel`, `docx` or `md`.
    pub fn parse(word: &str) -> Option<Kind> {
        match word.to_lowercase().as_str() {
            "word" | "docx" | "document" => Some(Kind::Word),
            "excel" | "xlsx" | "sheet" | "workbook" => Some(Kind::Excel),
            "powerpoint" | "pptx" | "slides" | "presentation" => Some(Kind::PowerPoint),
            "markdown" | "md" | "note" => Some(Kind::Markdown),
            _ => None,
        }
    }
}

/// The bytes of a blank file of `kind`. `rtl` makes the document read
/// right to left (Word paragraphs, the Excel sheet, slide text).
pub fn blank(kind: Kind, rtl: bool) -> Result<Vec<u8>> {
    match kind {
        Kind::Word => word(rtl),
        Kind::Excel => excel(rtl),
        Kind::PowerPoint => crate::deck::Deck::blank(rtl)?.to_pptx(),
        // An empty note: the editor opens on it at once.
        Kind::Markdown => Ok(Vec::new()),
    }
}

fn word(rtl: bool) -> Result<Vec<u8>> {
    let bytes = Docx::blank().with_markdown("", None)?;
    if !rtl {
        return Ok(bytes);
    }
    // Right to left by default: every paragraph and run of the Normal
    // style reads right to left.
    let mut pkg = Package::read(&bytes)?;
    let styles = pkg.text("word/styles.xml").unwrap_or_default().replace(
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>",
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/><w:pPr><w:bidi/></w:pPr><w:rPr><w:rtl/></w:rPr></w:style>",
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    pkg.write()
}

fn excel(rtl: bool) -> Result<Vec<u8>> {
    let mut wb = Workbook::new(if rtl { "ورقة1" } else { "Sheet1" });
    wb.sheets[0].rtl = rtl;
    crate::sheet::xlsx::write(&wb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Deck;

    #[test]
    fn blank_files_open_again() {
        for rtl in [false, true] {
            let d = Docx::open(&blank(Kind::Word, rtl).unwrap()).unwrap();
            assert_eq!(d.markdown().trim(), "");
            let wb = Workbook::open(&blank(Kind::Excel, rtl).unwrap(), "x.xlsx").unwrap();
            assert_eq!(wb.sheets.len(), 1);
            assert_eq!(wb.sheets[0].rtl, rtl);
            let p = Deck::open("a.pptx", &blank(Kind::PowerPoint, rtl).unwrap()).unwrap();
            assert_eq!(p.count(), 1);
            assert_eq!(p.size(), (960.0, 540.0));
            assert!(blank(Kind::Markdown, rtl).unwrap().is_empty());
        }
    }

    #[test]
    fn kinds_read_from_words() {
        assert_eq!(Kind::parse("Word"), Some(Kind::Word));
        assert_eq!(Kind::parse("xlsx"), Some(Kind::Excel));
        assert_eq!(Kind::parse("slides"), Some(Kind::PowerPoint));
        assert_eq!(Kind::parse("md"), Some(Kind::Markdown));
        assert_eq!(Kind::parse("pdf"), None);
        assert_eq!(Kind::PowerPoint.extension(), "pptx");
    }
}
