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
