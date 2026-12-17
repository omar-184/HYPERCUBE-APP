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

/// Lays a Word file out at its own paper size. Its pictures are written to
/// a temporary folder for the layout and removed after.
pub fn docx_to_pdf(doc: &Docx, base: Option<&Path>) -> hc_pdf::Result<Document> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let media = std::env::temp_dir().join(format!("hypercube-media-{}-{n}", std::process::id()));
    let blocks = doc.blocks(Some(&media));
    let mut layout = Layout::default();
    if let Some((w, h, margin)) = doc.page() {
        layout.paper = hc_pdf::PageSize {
            width: w,
            height: h,
        };
        layout.margin = margin;
    }
    let pdf = Document::typeset(&blocks, &layout, base);
    std::fs::remove_dir_all(&media).ok();
    pdf
}

/// The sheets of a workbook as blocks: each sheet's name, then its cells
/// as shown, without hidden rows.
pub fn workbook_blocks(wb: &crate::sheet::Workbook) -> Vec<hc_core::flow::Block> {
    use hc_core::flow::{Block, Span};
    let mut blocks = Vec::new();
    for (i, sheet) in wb.sheets.iter().enumerate() {
        if sheet.hidden {
            continue;
        }
        blocks.push(Block::Heading {
            level: 2,
            spans: vec![Span::plain(&sheet.name)],
        });
        if let Some(what) = &sheet.kept {
            blocks.push(Block::Paragraph {
                depth: 0,
                quote: false,
                spans: vec![Span::plain(format!("[{what}: kept as it is]"))],
            });
            continue;
        }
        let (rows, cols) = sheet.size();
        let mut table = Vec::new();
        for r in 0..rows {
            if sheet.row_hidden(r, wb) {
                continue;
            }
            let row: Vec<Vec<Span>> = (0..cols)
                .map(|c| vec![Span::plain(wb.shown(i, r, c))])
                .collect();
            table.push(row);
        }
        if !table.is_empty() {
            let header = wb.has_header(
                i,
                &crate::sheet::Area {
                    top: 0,
                    left: 0,
                    bottom: rows.saturating_sub(1),
                    right: cols.saturating_sub(1),
                },
            );
            blocks.push(Block::Table {
                rows: table,
                header,
            });
        }
    }
    blocks
}

/// A workbook laid out as pages: one table per sheet, across the page
/// when the sheets are wide.
pub fn workbook_to_pdf(wb: &crate::sheet::Workbook) -> hc_pdf::Result<Document> {
    let wide = wb.sheets.iter().any(|s| s.size().1 > 6);
    let mut layout = Layout::default();
    if wide {
        layout.paper = hc_pdf::PageSize {
            width: layout.paper.height,
            height: layout.paper.width,
        };
        layout.size = 9.0;
        layout.margin = 36.0;
    }
    Document::typeset(&workbook_blocks(wb), &layout, None)
}

/// A workbook as plain text: each sheet's name, then its rows with tabs
/// between cells.
pub fn workbook_text(wb: &crate::sheet::Workbook) -> String {
    let mut out = String::new();
    for (i, sheet) in wb.sheets.iter().enumerate() {
        out.push_str(&format!("# {}\n", sheet.name));
        let (rows, cols) = sheet.size();
        for r in 0..rows {
            let line: Vec<String> = (0..cols).map(|c| wb.shown(i, r, c)).collect();
            out.push_str(line.join("\t").trim_end_matches('\t'));
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// Draws every slide of a presentation as a page of its own size.
pub fn slides_to_pdf(
    p: &crate::slides::Presentation,
    label: &dyn Fn(crate::slides::Kept) -> String,
) -> hc_pdf::Result<Document> {
    Document::draw_canvases(&p.canvases(label))
}

/// Whether [`file_to_pdf`] takes this file, by its extension.
pub fn can_make_pdf(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "docx" | "xlsx" | "xlsm" | "csv" | "pptx" | "doc" | "xls" | "ppt" | "md" | "markdown"
    )
}

/// Any office file or Markdown file as a PDF: Word at its paper size,
/// workbooks sheet by sheet, slides each on a page of its own size.
/// `label` names what a slide keeps but does not draw (a chart, ...).
pub fn file_to_pdf(
    path: &Path,
    label: &dyn Fn(crate::slides::Kept) -> String,
) -> crate::Result<Document> {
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
        "docx" => docx_to_pdf(&Docx::open(&bytes).map_err(|e| err(&e))?, base),
        "xlsx" | "xlsm" | "csv" => {
            workbook_to_pdf(&crate::sheet::Workbook::open(&bytes, &name).map_err(|e| err(&e))?)
        }
        "pptx" => slides_to_pdf(
            &crate::slides::Presentation::open(&bytes).map_err(|e| err(&e))?,
            label,
        ),
        "doc" => markdown_to_pdf(
            &crate::legacy::doc_markdown(&bytes).map_err(|e| err(&e))?,
            base,
        ),
        "xls" => workbook_to_pdf(&crate::legacy::xls_workbook(&bytes).map_err(|e| err(&e))?),
        "ppt" => {
            let (list, size) = crate::legacy::ppt_slides(&bytes).map_err(|e| err(&e))?;
            Document::draw_canvases(&crate::legacy::ppt_canvases(&list, size))
        }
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
        let label = |_| String::from("kept");
        for f in [&md, &csv] {
            assert!(can_make_pdf(f));
            let doc = file_to_pdf(f, &label).unwrap();
            assert!(doc.page_count() >= 1);
        }
        assert!(!can_make_pdf(Path::new("a.pdf")));
        assert!(file_to_pdf(&dir.join("x.png"), &label).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
