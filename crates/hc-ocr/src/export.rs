//! Read pages written out as text, Markdown, Word, Excel or a searchable
//! PDF. Shared by `hc ocr` and the app.

use std::path::Path;

use hc_pdf::Document;

use crate::layout::Page;
use crate::numbers::numbers;
use crate::source::{missing_lines, not_checked_note};

/// What to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Plain text, table cells split by tabs.
    Text,
    /// Markdown with pipe tables.
    Markdown,
    /// A Word file.
    Word,
    /// Each table on its own Excel sheet.
    Excel,
}

impl Format {
    /// From a file extension (`txt`, `md`, `docx`, `xlsx`).
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "txt" => Some(Self::Text),
            "md" => Some(Self::Markdown),
            "docx" => Some(Self::Word),
            "xlsx" => Some(Self::Excel),
            _ => None,
        }
    }

    /// The file extension.
    pub fn ext(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Markdown => "md",
            Self::Word => "docx",
            Self::Excel => "xlsx",
        }
    }
}

/// The pages as one text. `checked` leaves out the "numbers not checked"
/// note; page breaks are marked when there is more than one page.
pub fn text(pages: &[(usize, &Page)], md: bool, checked: bool) -> String {
    let only: Vec<&Page> = pages.iter().map(|(_, p)| *p).collect();
    let mut parts = Vec::new();
    if !checked && let Some(n) = not_checked_note(&only) {
        parts.push(if md { format!("> {n}") } else { n });
    }
    let many = pages.len() > 1;
    for (n, p) in pages {
        if many {
            parts.push(if md {
                format!("<!-- page {n} -->")
            } else {
                format!("--- {n} ---")
            });
        }
        parts.push(if md { p.markdown() } else { p.text() });
    }
    parts.join("\n\n") + "\n"
}

/// Said above a table in Excel, whose doubtful cells are filled.
fn excel_note(page: &Page) -> String {
    if page.rtl {
        "الأرقام لم تُراجع. الخلايا الصفراء هي ما شكّ فيه القارئ."
    } else {
        "Numbers not checked. Yellow cells are the ones the reader doubted."
    }
    .to_string()
}

/// The pages' tables as an Excel workbook, one sheet each; Arabic tables
/// on right-to-left sheets. Unless `checked`, a table with numbers says
/// above it that nobody checked them, and the cells the number check
/// flags are yellow. `None` when no table was found.
pub fn xlsx(pages: &[(usize, &Page)], checked: bool) -> Result<Option<Vec<u8>>, String> {
    let many = pages.len() > 1;
    let mut sheets = Vec::new();
    let mut doubtful: Vec<Vec<(u32, u32)>> = Vec::new();
    for (n, page) in pages {
        let numbers = numbers(page);
        for t in page.tables() {
            let i = sheets.len() + 1;
            // Numbers become numbers, codes and the rest stay as written.
            let mut rows: Vec<Vec<String>> = (t.rows.iter())
                .map(|row| row.iter().map(|cell| cell.text.clone()).collect())
                .collect();
            let mut marked = Vec::new();
            let mut any = false;
            for (r, row) in t.rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    let mut own = numbers.iter().filter(|n| cell.lines.contains(&n.line));
                    any |= own.clone().next().is_some();
                    if own.any(|n| !n.flags.is_empty()) {
                        // Below the note and an empty row.
                        marked.push((r as u32 + 2, c as u32));
                    }
                }
            }
            if checked || !any {
                marked.clear();
            } else {
                rows.splice(0..0, [vec![excel_note(page)], Vec::new()]);
            }
            doubtful.push(marked);
            sheets.push(hc_office::book::Table {
                name: if many {
                    format!("Page {n} table {i}")
                } else {
                    format!("Table {i}")
                },
                rtl: t.rtl,
                rows,
            });
        }
    }
    if sheets.is_empty() {
        return Ok(None);
    }
    let mut book = hc_office::book::Book::from_tables(&sheets);
    let yellow = [("color".to_string(), "FFEB9C".to_string())];
    for (i, cells) in doubtful.iter().enumerate() {
        book.go_to(i);
        for &(r, c) in cells {
            book.pick(r, c);
            book.use_tool("home.fillColor", &yellow)
                .map_err(|e| e.to_string())?;
        }
        book.pick(0, 0);
    }
    book.go_to(0);
    book.to_bytes("tables.xlsx")
        .map(Some)
        .map_err(|e| e.to_string())
}

/// The bytes of a text, Markdown, Word or Excel file for the pages.
pub fn bytes(pages: &[(usize, &Page)], format: Format, checked: bool) -> Result<Vec<u8>, String> {
    match format {
        Format::Text => Ok(text(pages, false, checked).into_bytes()),
        Format::Markdown => Ok(text(pages, true, checked).into_bytes()),
        Format::Word => hc_office::docx::Docx::blank()
            .with_markdown(&text(pages, true, checked), None)
            .map_err(|e| e.to_string()),
        Format::Excel => xlsx(pages, checked)?.ok_or_else(|| "no tables found".to_string()),
    }
}

/// The document information key a searchable PDF carries until its
/// numbers are checked.
pub const NOT_CHECKED_KEY: &str = "HypercubeOCR";

/// A searchable copy of `source`: the read pages get their invisible text
/// layer. Unless `checked`, the copy carries the "numbers not checked" note
/// in its information.
pub fn searchable_pdf(
    source: &Path,
    pages: &[(usize, &Page)],
    checked: bool,
) -> Result<Vec<u8>, String> {
    let mut doc = Document::open(source).map_err(|e| e.to_string())?;
    for (n, p) in pages {
        let lines = missing_lines(&doc, *n, p);
        doc.add_hidden_text(*n, &lines).map_err(|e| e.to_string())?;
    }
    let mut bytes = doc.to_bytes().map_err(|e| e.to_string())?;
    let only: Vec<&Page> = pages.iter().map(|(_, p)| *p).collect();
    if !checked && let Some(note) = not_checked_note(&only) {
        bytes = hc_pdf::secure::set_metadata(&bytes, &[(NOT_CHECKED_KEY, &note)])
            .map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}
