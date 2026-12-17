//! A flowing document: headings, paragraphs, lists, tables and code, with
//! no pages yet. Markdown and office files are read into it, and `hc-pdf`
//! lays it out on pages.
//!
//! Text is kept in reading (logical) order; nothing here assumes left to
//! right. Each block's direction is found from its own first strong letter
//! when it is laid out.

/// A stretch of text with one look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    /// The words, in reading order.
    pub text: String,
    /// Drawn heavier.
    pub bold: bool,
    /// Drawn slanted.
    pub italic: bool,
    /// Drawn in a fixed-width font (code).
    pub mono: bool,
    /// Drawn with a line through it.
    pub strike: bool,
    /// Where the text links to, if it is a link.
    pub link: Option<String>,
}

impl Span {
    /// Plain text.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// One block of a flowing document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A heading, level 1 (largest) to 6.
    Heading {
        /// 1 to 6.
        level: u8,
        /// The heading's text.
        spans: Vec<Span>,
    },
    /// A paragraph. `depth` indents it (inside a list item or a quote).
    Paragraph {
        /// How many steps it is indented.
        depth: u8,
        /// Shown as a quotation, with a bar at its start edge.
        quote: bool,
        /// The paragraph's text.
        spans: Vec<Span>,
    },
    /// A list item: its marker ("•", "1.", "☐", "☑") and first paragraph.
    Item {
        /// How deep the list is, from 1.
        depth: u8,
        /// The marker drawn at the start edge.
        marker: String,
        /// The item's text.
        spans: Vec<Span>,
    },
    /// Lines of code, kept exactly.
    Code {
        /// How many steps it is indented.
        depth: u8,
        /// The code, lines split by `\n`.
        text: String,
    },
    /// A table: rows of cells, each cell its spans. The first row is the
    /// header when `header` is true.
    Table {
        /// Rows of cells.
        rows: Vec<Vec<Vec<Span>>>,
        /// Whether the first row is a header.
        header: bool,
    },
    /// A picture: where the file is, and its description.
    Picture {
        /// The path or address as written in the document.
        source: String,
        /// The description shown when the picture cannot be drawn.
        alt: String,
    },
    /// A line across the page.
    Rule,
}

/// The plain words of some spans.
pub fn text_of(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_join_in_reading_order() {
        let spans = [Span::plain("مرحبا "), Span::plain("world")];
        assert_eq!(text_of(&spans), "مرحبا world");
    }
}
