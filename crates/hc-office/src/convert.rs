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
/// when the sheets are wide, each sheet's charts after its table, one to a
/// page.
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
    let has_charts = (0..wb.sheets.len()).any(|i| !wb.sheets[i].hidden && !wb.charts(i).is_empty());
    if !has_charts {
        return Document::typeset(&workbook_blocks(wb), &layout, None);
    }
    // Sheet by sheet, so each sheet's charts follow its cells.
    let mut parts = Vec::new();
    for (i, sheet) in wb.sheets.iter().enumerate() {
        if sheet.hidden {
            continue;
        }
        let mut one = wb.clone();
        for (j, s) in one.sheets.iter_mut().enumerate() {
            s.hidden = j != i;
        }
        let blocks = workbook_blocks(&one);
        let charts: Vec<(crate::chart::Chart, [f32; 2])> = wb
            .charts(i)
            .into_iter()
            .map(|(c, place)| {
                let r = wb.chart_rect(i, &place);
                (c, [r[2], r[3]])
            })
            .collect();
        let cells_shown = sheet.kept.is_none() || charts.is_empty();
        if cells_shown {
            parts.push(Document::typeset(&blocks, &layout, None)?);
        }
        if !charts.is_empty() {
            parts.push(charts_to_pdf(&charts, &layout)?);
        }
    }
    let refs: Vec<&Document> = parts.iter().collect();
    Document::merge(&refs)
}

/// Charts drawn one to a page, as large as the page's margins allow,
/// keeping their shape.
pub fn charts_to_pdf(
    charts: &[(crate::chart::Chart, [f32; 2])],
    layout: &Layout,
) -> hc_pdf::Result<Document> {
    let (pw, ph, m) = (layout.paper.width, layout.paper.height, layout.margin);
    let canvases: Vec<hc_pdf::typeset::Canvas> = charts
        .iter()
        .map(|(chart, [w, h])| {
            let room = (pw - 2.0 * m, ph - 2.0 * m);
            let k = (room.0 / w.max(1.0)).min(room.1 / h.max(1.0));
            let (w, h) = (w * k, h * k);
            hc_pdf::typeset::Canvas {
                width: pw,
                height: ph,
                background: None,
                items: chart.draw([m + (room.0 - w) / 2.0, m, w, h]),
            }
        })
        .collect();
    Document::draw_canvases(&canvases)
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

/// The text of PDF pages as a Word file: headings, paragraphs and lists
/// as [`Document::to_markdown`] finds them.
pub fn pdf_to_docx(doc: &Document, pages: &[usize]) -> crate::Result<Vec<u8>> {
    let md = doc
        .to_markdown(pages)
        .map_err(|e| crate::OfficeError(e.to_string()))?;
    Docx::blank().with_markdown(&md, None)
}

/// The text of PDF pages as a workbook, one sheet per page named by
/// `sheet_name(page)`: each line a row, pieces split at wide gaps in
/// their own columns (see [`Document::table`]). Numbers become numbers.
pub fn pdf_to_xlsx(
    doc: &Document,
    pages: &[usize],
    sheet_name: &dyn Fn(usize) -> String,
) -> crate::Result<Vec<u8>> {
    use crate::sheet::Workbook;
    let mut wb: Option<Workbook> = None;
    for &page in pages {
        let rows = doc
            .table(page)
            .map_err(|e| crate::OfficeError(e.to_string()))?;
        let name = sheet_name(page);
        let sheet = match &mut wb {
            None => {
                wb = Some(Workbook::new(&name));
                0
            }
            Some(wb) => wb.add_sheet(&name),
        };
        let wb = wb.as_mut().expect("made above");
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate() {
                if text.is_empty() {
                    continue;
                }
                // Text that looks like a formula stays text.
                let typed = if text.starts_with('=') || text.starts_with('\'') {
                    format!("'{text}")
                } else {
                    text.clone()
                };
                wb.set(sheet, r as u32, c as u32, &typed)?;
            }
        }
    }
    wb.unwrap_or_else(|| Workbook::new(&sheet_name(1)))
        .to_xlsx()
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
        let wb = crate::sheet::Workbook::open(&xlsx, "t.xlsx").unwrap();
        let all = workbook_text(&wb);
        assert!(all.contains("Sodium"), "{all}");
        // Each value sits in the column after its name.
        let row = (0..20)
            .find(|&r| wb.input(0, r, 0) == "Sodium")
            .unwrap_or_else(|| panic!("no Sodium row:\n{all}"));
        assert_eq!(wb.input(0, row, 1), "140", "{all}");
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
