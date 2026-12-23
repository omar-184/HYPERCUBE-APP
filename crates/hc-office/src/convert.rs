//! Office files and Markdown to PDF, through the page layout of `hc-pdf`.

use std::path::Path;

use hc_pdf::Document;
use hc_pdf::typeset::Layout;

use crate::docx::Docx;
use crate::markdown;

/// Lays Markdown out on A4 pages; pictures are found from `base`.
pub fn markdown_to_pdf(md: &str, base: Option<&Path>) -> hc_pdf::Result<Document> {
    Document::typeset(&markdown::blocks(md), &Layout::default(), base)
}

/// Whether [`file_to_pdf`] takes this file, by its extension.
pub fn can_make_pdf(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "docx"
            | "doc"
            | "xlsx"
            | "xlsm"
            | "xls"
            | "ods"
            | "csv"
            | "tsv"
            | "pptx"
            | "ppt"
            | "md"
            | "markdown"
    )
}

/// Any office file or Markdown file as a PDF: Word at its paper size,
/// workbooks sheet by sheet, slides each on a page of its own size.
pub fn file_to_pdf(path: &Path) -> crate::Result<Document> {
    use crate::OfficeError;
    let err = |e: &dyn std::fmt::Display| OfficeError(format!("{}: {e}", path.display()));
    let bytes = std::fs::read(path).map_err(|e| err(&e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let base = path.parent();
    let pdf = match ext.as_str() {
        // The engines the editors use, so the pages are the same.
        "docx" | "doc" => Document::from_bytes(
            crate::word::Word::open(&name, &bytes)
                .and_then(|w| w.to_pdf())
                .map_err(|e| err(&e))?,
        ),
        "xlsx" | "xlsm" | "xls" | "ods" | "csv" | "tsv" => Document::from_bytes(
            crate::book::Book::open(&name, &bytes, None)
                .and_then(|mut b| b.to_pdf())
                .map_err(|e| err(&e))?,
        ),
        "pptx" | "ppt" => Document::from_bytes(
            crate::deck::Deck::open(&name, &bytes)
                .and_then(|d| d.to_pdf())
                .map_err(|e| err(&e))?,
        ),
        "md" | "markdown" => {
            let text = String::from_utf8_lossy(&bytes);
            markdown_to_pdf(&text, base)
        }
        _ => {
            return Err(OfficeError(format!(
                "{name}: not an office or Markdown file"
            )));
        }
    };
    pdf.map_err(|e| err(&e))
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn markdown_and_csv_files_become_pdfs() {
        let dir = std::env::temp_dir().join(format!("hc-office-any-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let md = dir.join("n.md");
        std::fs::write(&md, "# Hello\n\nالنتيجة طبيعية.\n").unwrap();
        let csv = dir.join("t.csv");
        std::fs::write(&csv, "Test,Value\nHb,12.0\n").unwrap();
        for f in [&md, &csv] {
            assert!(can_make_pdf(f));
            let doc = file_to_pdf(f).unwrap();
            assert!(doc.page_count() >= 1);
        }
        // The engine of the editor: headers, IDs and results all come along.
        let csv = dir.join("ids.csv");
        std::fs::write(&csv, "ID\n29901011234567\n").unwrap();
        let text = file_to_pdf(&csv).unwrap().page_text(1).unwrap();
        assert!(text.contains("29901011234567"), "{text}");
        for old in ["old-report.doc", "old-lab.xls"] {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/");
            let file = std::path::PathBuf::from(format!("{path}{old}"));
            assert!(can_make_pdf(&file));
            assert!(file_to_pdf(&file).unwrap().page_count() >= 1);
        }
        assert!(!can_make_pdf(Path::new("a.pdf")));
        assert!(file_to_pdf(&dir.join("x.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// PDF pages as a Word file: headings, paragraphs, lists and tables as
/// [`Document::to_markdown`] finds them, and the pictures.
pub fn pdf_to_docx(doc: &Document, pages: &[usize]) -> crate::Result<Vec<u8>> {
    let (md, pictures) = doc
        .to_markdown_with_pictures(pages)
        .map_err(|e| crate::OfficeError(e.to_string()))?;
    let given = pictures
        .into_iter()
        .enumerate()
        .map(|(i, p)| (format!("picture-{i}"), (p.data, p.width)))
        .collect();
    Docx::blank().with_markdown_and(&md, None, given)
}

/// Whether most letters of `texts` are written right to left.
fn mostly_arabic<'a>(texts: impl Iterator<Item = &'a String>) -> bool {
    let (mut arabic, mut all) = (0, 0);
    for c in texts.flat_map(|t| t.chars()).filter(|c| c.is_alphabetic()) {
        all += 1;
        arabic += usize::from(matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC));
    }
    arabic * 2 > all
}

/// The text of PDF pages as a workbook, one sheet per page named by
/// `sheet_name(page)`: each line a row, pieces split at wide gaps in
/// their own columns (see [`Document::table`]). Numbers become numbers;
/// long IDs and codes stay as they stand on the page.
pub fn pdf_to_xlsx(
    doc: &Document,
    pages: &[usize],
    sheet_name: &dyn Fn(usize) -> String,
) -> crate::Result<Vec<u8>> {
    use crate::book::{Book, Table};
    let mut tables = Vec::new();
    for (i, &page) in pages.iter().enumerate() {
        hc_core::job::step(i, pages.len()).map_err(|e| crate::OfficeError(e.to_string()))?;
        let rows = doc
            .table(page)
            .map_err(|e| crate::OfficeError(e.to_string()))?;
        tables.push(Table {
            name: sheet_name(page),
            // An Arabic page makes a sheet that begins at the right.
            rtl: mostly_arabic(rows.iter().flatten()),
            rows,
        });
    }
    Book::from_tables(&tables).to_bytes("new.xlsx")
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    #[test]
    fn pdf_text_becomes_word_and_excel() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let md = "# Results\n\nThe test went well.\n\n| Test | Value |\n|---|---|\n| Sodium | 140 |\n| Potassium | 4.5 |\n";
        let pdf = markdown_to_pdf(md, None).unwrap();
        let docx = pdf_to_docx(&pdf, &[1]).unwrap();
        let text = Docx::open(&docx).unwrap().markdown();
        assert!(text.contains("# Results"), "{text}");
        assert!(text.contains("The test went well."), "{text}");

        let xlsx = pdf_to_xlsx(&pdf, &[1], &|n| format!("Page {n}")).unwrap();
        let mut b = crate::book::Book::open("t.xlsx", &xlsx, None).unwrap();
        let all = b.to_text();
        assert!(all.starts_with("# Page 1\n"), "{all}");
        // Each value sits in the column after its name.
        assert!(all.contains("\nSodium\t140\n"), "{all}");
    }

    /// Every kind of file, as a search in another reader sees its PDF.
    #[test]
    fn arabic_in_every_pdf_can_be_searched() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let text = "تقرير المختبر للمريضة الأولى إن شاء الله تعالى لا ثلاثة";
        let word = Docx::blank().with_markdown(text, None).unwrap();
        let word = crate::word::Word::open("a.docx", &word).unwrap();
        let mut book = crate::book::Book::blank(true);
        book.pick(0, 0);
        book.enter(text).unwrap();
        let mut deck = crate::deck::Deck::blank(true).unwrap();
        let title = deck.things(0)[0].id;
        assert!(deck.pick(title));
        deck.act(&format!("type:{text}")).unwrap();
        for (kind, pdf) in [
            (
                "Markdown",
                markdown_to_pdf(text, None).unwrap().to_bytes().unwrap(),
            ),
            ("Word", word.to_pdf().unwrap()),
            ("Excel", book.to_pdf().unwrap()),
            ("PowerPoint", deck.to_pdf().unwrap()),
        ] {
            let doc = Document::from_bytes(pdf).unwrap();
            for seen in [doc.engine_text(1).unwrap(), doc.page_text(1).unwrap()] {
                for word in text.split(' ') {
                    assert!(seen.contains(word), "{kind}: {word} is not in {seen:?}");
                }
            }
        }
    }

    #[test]
    fn tables_and_pictures_reach_word() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let name = "Haemoglobin measured in the morning blood sample of the ward";
        let md = format!(
            "| ID | Test | Value | Range |\n|---|---|---|---|\n\
             | 12345678901234567890 | {name} | 9.8 | 12-16 |\n| 1E5 | Sodium | 140 | 135-145 |\n"
        );
        let pdf = markdown_to_pdf(&md, None).unwrap();
        // The long name wraps in its cell and stays one name.
        let rows = pdf.table(1).unwrap();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[1], ["12345678901234567890", name, "9.8", "12-16"]);
        let word = Docx::open(&pdf_to_docx(&pdf, &[1]).unwrap()).unwrap();
        let text = word.markdown();
        assert!(text.contains("| 1E5 | Sodium | 140 | 135-145 |"), "{text}");

        let photo = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hc-imaging/tests/data/tilted-photo.jpg"
        ));
        let pdf = Document::from_images(&[photo], None, 0.0).unwrap();
        let docx = pdf_to_docx(&pdf, &[1]).unwrap();
        let has = |b: &[u8]| docx.windows(b.len()).any(|w| w == b);
        assert!(has(b"word/media/hc_picture"), "the picture is left out");
    }

    #[test]
    fn arabic_tables_start_at_the_right() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let md = "| الفحص | القيمة |\n|---|---|\n| الصوديوم | 140 |\n| البوتاسيوم | 4.5 |\n";
        let pdf = markdown_to_pdf(md, None).unwrap();
        let rows = pdf.table(1).unwrap();
        let row = rows
            .iter()
            .find(|r| r.iter().any(|c| c == "140"))
            .unwrap_or_else(|| panic!("{rows:?}"));
        assert_eq!(row.len(), 2, "{rows:?}");
        assert_eq!(row[1], "140", "{rows:?}");
        // No made-up space inside a joined word.
        assert!(pdf.page_text(1).unwrap().contains("الفحص"));
        assert_eq!(rows[0][0], "الفحص", "{rows:?}");
    }
}
