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
