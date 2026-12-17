//! Lays a flowing document (Markdown, office text) out on pages: lines
//! broken to fit, each paragraph in its own direction, new pages as
//! needed. Arabic goes through the same shaping as every other text this
//! crate writes.

use std::path::Path;

use hc_core::flow::{Block, Span};
use pdfium_render::prelude::*;
use unicode_bidi::{BidiInfo, Level};

use crate::writing::is_rtl;
use crate::{Document, PageSize, PdfError, Result, pdfium};

fn engine(e: PdfiumError) -> PdfError {
    PdfError::Render(e.to_string())
}

/// The page and type sizes a document is laid out with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// The paper.
    pub paper: PageSize,
    /// Space left empty on every side, in points.
    pub margin: f32,
    /// Size of body text, in points.
    pub size: f32,
}

impl Default for Layout {
    /// A4, 2 cm margins, 11 pt text.
    fn default() -> Self {
        Self {
            paper: PageSize {
                width: 595.0,
                height: 842.0,
            },
            margin: 56.0,
            size: 11.0,
        }
    }
}

const INK: PdfColor = PdfColor::new(29, 29, 31, 255);
const GREY: PdfColor = PdfColor::new(110, 110, 115, 255);
const LINK: PdfColor = PdfColor::new(0, 102, 204, 255);
const RULE: PdfColor = PdfColor::new(210, 210, 215, 255);
const SHADE: PdfColor = PdfColor::new(242, 242, 245, 255);
/// Indent of one list or quote step, in points.
const STEP: f32 = 18.0;

/// The built-in fonts the layout uses.
#[derive(Clone, Copy)]
struct Fonts {
    regular: PdfFontToken,
    bold: PdfFontToken,
    italic: PdfFontToken,
    bold_italic: PdfFontToken,
    mono: PdfFontToken,
}

/// A word (or a piece of one, when its look changes mid-word) ready to set.
#[derive(Clone)]
struct Word {
    text: String,
    font: PdfFontToken,
    size: f32,
    color: PdfColor,
    strike: bool,
    underline: bool,
    width: f32,
    /// A space follows, so the line may break here.
    space_after: bool,
    /// The line must break after this word.
    newline: bool,
}

/// What starts a list item: a bullet or number, or a task's box.
enum Marker {
    Word(Word),
    Box(bool),
}

/// Where the next line goes: the page being filled and the distance from
/// its top edge.
struct Cursor {
    page: usize,
    y: f32,
}

impl Document {
    /// Lays `blocks` out on new pages. Pictures are found relative to
    /// `base` (the folder of the file they come from).
    pub fn typeset(blocks: &[Block], layout: &Layout, base: Option<&Path>) -> Result<Document> {
        let mut doc = Document::from(pdfium()?.create_new_pdf().map_err(engine)?);
        let fonts = {
            let f = doc.doc.fonts_mut();
            Fonts {
                regular: f.helvetica(),
                bold: f.helvetica_bold(),
                italic: f.helvetica_oblique(),
                bold_italic: f.helvetica_bold_oblique(),
                mono: f.courier(),
            }
        };
        let mut setter = Setter {
            doc: &mut doc,
            layout: *layout,
            fonts,
            at: Cursor { page: 0, y: 0.0 },
            base,
            pg: None,
        };
        setter.new_page()?;
        for (i, block) in blocks.iter().enumerate() {
            setter.block(block, i == 0)?;
        }
        setter.finish_page()?;
        Ok(doc)
    }
}

struct Setter<'a> {
    doc: &'a mut Document,
    layout: Layout,
    fonts: Fonts,
    at: Cursor,
    base: Option<&'a Path>,
    /// The page being filled. Its content is written out once, when it is
    /// done, not after every word.
    pg: Option<PdfPage<'static>>,
}

fn no_page() -> PdfError {
    PdfError::Render("no page to write on".into())
}

impl Setter<'_> {
    fn width(&self) -> f32 {
        self.layout.paper.width - 2.0 * self.layout.margin
    }

    fn bottom(&self) -> f32 {
        self.layout.paper.height - self.layout.margin
    }

    fn finish_page(&mut self) -> Result<()> {
        if let Some(mut pg) = self.pg.take() {
            pg.regenerate_content().map_err(engine)?;
        }
        Ok(())
    }

    fn new_page(&mut self) -> Result<()> {
        self.finish_page()?;
        let p = self.layout.paper;
        self.doc
            .doc
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::Custom(
                PdfPoints::new(p.width),
                PdfPoints::new(p.height),
            ))
            .map_err(engine)?;
        self.at = Cursor {
            page: self.doc.page_count(),
            y: self.layout.margin,
        };
        let mut pg = self.doc.page(self.at.page)?;
        pg.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        self.pg = Some(pg);
        Ok(())
    }

    /// Makes room for `height` points, on a new page if this one is full
    /// (unless the page is still empty).
    fn room(&mut self, height: f32) -> Result<()> {
        if self.at.y + height > self.bottom() && self.at.y > self.layout.margin + 0.5 {
            self.new_page()?;
        }
        Ok(())
    }

    /// Page y (from the bottom, as PDF counts) of a distance from the top.
    fn pdf_y(&self, from_top: f32) -> f32 {
        self.layout.paper.height - from_top
    }

    fn gap(&mut self, points: f32, first: bool) {
        if !first && self.at.y > self.layout.margin + 0.5 {
            self.at.y += points;
        }
    }

    fn block(&mut self, block: &Block, first: bool) -> Result<()> {
        let size = self.layout.size;
        match block {
            Block::Heading { level, spans } => {
                let h =
                    [2.0, 1.6, 1.35, 1.2, 1.1, 1.0][usize::from(level.clamp(&1, &6) - 1)] * size;
                self.gap(h * 0.9, first);
                let words = self.words(spans, h, true, INK)?;
                // Keep a heading with the line after it.
                self.room(h * 1.3 + size * 1.45)?;
                self.paragraph(&words, 0.0, h * 1.3, None)?;
                if *level <= 2 {
                    let y = self.pdf_y(self.at.y + 3.0);
                    let m = self.layout.margin;
                    let w = self.width();
                    let pg = self.pg.as_mut().ok_or_else(no_page)?;
                    pg.objects_mut()
                        .create_path_object_line(
                            PdfPoints::new(m),
                            PdfPoints::new(y),
                            PdfPoints::new(m + w),
                            PdfPoints::new(y),
                            RULE,
                            PdfPoints::new(0.75),
                        )
                        .map_err(engine)?;
                    self.at.y += 6.0;
                }
                self.at.y += h * 0.3;
            }
            Block::Paragraph {
                depth,
                quote,
                spans,
            } => {
                self.gap(size * 0.5, first);
                let color = if *quote { GREY } else { INK };
                let words = self.words(spans, size, false, color)?;
                let indent = f32::from(*depth) * STEP;
                let top = (self.at.page, self.at.y);
                self.paragraph(&words, indent, size * 1.45, None)?;
                if *quote {
                    self.quote_bar(top, indent, &words)?;
                }
                self.at.y += size * 0.3;
            }
            Block::Item {
                depth,
                marker,
                spans,
            } => {
                self.gap(size * 0.15, first);
                let words = self.words(spans, size, false, INK)?;
                let indent = f32::from(*depth) * STEP;
                let marker = match marker.as_str() {
                    "☐" => Marker::Box(false),
                    "☑" | "☒" => Marker::Box(true),
                    m => match self.words(&[Span::plain(m)], size, false, INK)?.pop() {
                        Some(w) => Marker::Word(w),
                        None => Marker::Box(false),
                    },
                };
                self.paragraph(&words, indent, size * 1.45, Some(marker))?;
            }
            Block::Code { depth, text } => {
                self.gap(size * 0.5, first);
                self.code(text, f32::from(*depth) * STEP)?;
                self.at.y += size * 0.3;
            }
            Block::Table { rows, header } => {
                self.gap(size * 0.6, first);
                self.table(rows, *header)?;
                self.at.y += size * 0.4;
            }
            Block::Picture { source, alt } => {
                self.gap(size * 0.5, first);
                if !self.picture(source)? {
                    let text = if alt.is_empty() {
                        format!("[{source}]")
                    } else {
                        format!("[{alt}]")
                    };
                    let mut words = self.words(&[Span::plain(text)], size, false, GREY)?;
                    for w in &mut words {
                        w.font = self.fonts.italic;
                    }
                    self.paragraph(&words, 0.0, size * 1.45, None)?;
                }
                self.at.y += size * 0.3;
            }
            Block::Rule => {
                self.gap(size * 0.6, first);
                self.room(size)?;
                let y = self.pdf_y(self.at.y + size * 0.5);
                let m = self.layout.margin;
                let w = self.width();
                let pg = self.pg.as_mut().ok_or_else(no_page)?;
                pg.objects_mut()
                    .create_path_object_line(
                        PdfPoints::new(m),
                        PdfPoints::new(y),
                        PdfPoints::new(m + w),
                        PdfPoints::new(y),
                        RULE,
                        PdfPoints::new(1.0),
                    )
                    .map_err(engine)?;
                self.at.y += size * 1.2;
            }
        }
        Ok(())
    }

    /// Splits spans into words, measured.
    fn words(
        &self,
        spans: &[Span],
        size: f32,
        heading: bool,
        color: PdfColor,
    ) -> Result<Vec<Word>> {
        let mut out: Vec<Word> = Vec::new();
        for span in spans {
            let f = &self.fonts;
            let font = match (span.mono, span.bold || heading, span.italic) {
                (true, _, _) => f.mono,
                (false, true, true) => f.bold_italic,
                (false, true, false) => f.bold,
                (false, false, true) => f.italic,
                (false, false, false) => f.regular,
            };
            let size = if span.mono && !heading {
                size * 0.9
            } else {
                size
            };
            let color = if span.link.is_some() { LINK } else { color };
            let mut word = String::new();
            let push = |out: &mut Vec<Word>, word: &mut String, space: bool, newline: bool| {
                if word.is_empty() {
                    if let Some(last) = out.last_mut() {
                        last.space_after |= space;
                        last.newline |= newline;
                    }
                    return;
                }
                out.push(Word {
                    text: std::mem::take(word),
                    font,
                    size,
                    color,
                    strike: span.strike,
                    underline: span.link.is_some(),
                    width: 0.0,
                    space_after: space,
                    newline,
                });
            };
            for c in span.text.chars() {
                match c {
                    '\n' => push(&mut out, &mut word, false, true),
                    c if c.is_whitespace() => push(&mut out, &mut word, true, false),
                    // A letter no font here has is shown as a question mark
                    // rather than stopping the whole document.
                    c if !crate::writing::can_write(c.encode_utf8(&mut [0; 4])) => word.push('?'),
                    c => word.push(c),
                }
            }
            push(&mut out, &mut word, false, false);
        }
        for w in &mut out {
            w.width = self.doc.measure(&w.text, w.size, w.font)?;
        }
        Ok(out)
    }

    fn space(word: &Word, mono: PdfFontToken) -> f32 {
        word.size * if word.font == mono { 0.6 } else { 0.278 }
    }

    /// Breaks words into lines no wider than the room and sets them. The
    /// marker (of a list item) goes before the first line at the start edge.
    fn paragraph(
        &mut self,
        words: &[Word],
        indent: f32,
        line_height: f32,
        marker: Option<Marker>,
    ) -> Result<()> {
        let room = (self.width() - indent).max(STEP);
        let rtl = direction(words);
        let mut lines: Vec<Vec<Word>> = Vec::new();
        let mut line: Vec<Word> = Vec::new();
        let mut width = 0.0;
        // Words joined without a space stay together.
        let mut i = 0;
        while i < words.len() {
            let mut j = i;
            while j + 1 < words.len() && !words[j].space_after && !words[j].newline {
                j += 1;
            }
            let chunk = &words[i..=j];
            let chunk_width: f32 = chunk.iter().map(|w| w.width).sum();
            let space = line
                .last()
                .map_or(0.0, |w: &Word| Self::space(w, self.fonts.mono));
            if !line.is_empty() && width + space + chunk_width > room {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
            }
            let space = line
                .last()
                .map_or(0.0, |w: &Word| Self::space(w, self.fonts.mono));
            width += if line.is_empty() { 0.0 } else { space } + chunk_width;
            line.extend(chunk.iter().cloned());
            if chunk.last().is_some_and(|w| w.newline) {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
            }
            i = j + 1;
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
        for (n, line) in lines.iter().enumerate() {
            self.room(line_height)?;
            let size = line.iter().map(|w| w.size).fold(self.layout.size, f32::max);
            let baseline = self.at.y + line_height * 0.5 + size * 0.35;
            self.set_line(line, indent, baseline, rtl)?;
            if n == 0
                && let Some(m) = &marker
            {
                let m_left = self.layout.margin;
                let width = match m {
                    Marker::Word(w) => w.width,
                    Marker::Box(_) => size * 0.75,
                };
                let x = if rtl {
                    m_left + self.width() - indent + 5.0
                } else {
                    m_left + indent - 5.0 - width
                };
                match m {
                    Marker::Word(w) => self.draw_word(w, x, baseline)?,
                    Marker::Box(done) => self.check_box(x, baseline, width, *done)?,
                }
            }
            self.at.y += line_height;
        }
        Ok(())
    }

    /// Sets one line: words put in the order they are seen, then aligned to
    /// the paragraph's start edge.
    fn set_line(&mut self, line: &[Word], indent: f32, baseline: f32, rtl: bool) -> Result<()> {
        if line.is_empty() {
            return Ok(());
        }
        let seen: Vec<(&str, bool)> = line
            .iter()
            .map(|w| (w.text.as_str(), w.space_after))
            .collect();
        let order = visual_order(&seen, rtl);
        let mut total = 0.0;
        for (k, &i) in order.iter().enumerate() {
            total += line[i].width;
            if k + 1 < order.len() {
                total += self.gap_between(line, i, order[k + 1]);
            }
        }
        let m = self.layout.margin;
        let mut x = if rtl {
            m + self.width() - indent - total
        } else {
            m + indent
        };
        for (k, &i) in order.iter().enumerate() {
            self.draw_word(&line[i], x, baseline)?;
            x += line[i].width;
            if k + 1 < order.len() {
                x += self.gap_between(line, i, order[k + 1]);
            }
        }
        Ok(())
    }

    /// Space between two words seen side by side: one space when either
    /// had a space after it in reading order.
    fn gap_between(&self, line: &[Word], a: usize, b: usize) -> f32 {
        let (first, second) = (a.min(b), a.max(b));
        if second == first + 1 && !line[first].space_after {
            0.0
        } else {
            Self::space(&line[first], self.fonts.mono)
        }
    }

    fn draw_word(&mut self, w: &Word, x: f32, baseline: f32) -> Result<()> {
        let y = self.pdf_y(baseline);
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        let mut line = self
            .doc
            .write_line(&mut *pg, &w.text, w.size, w.font, w.color)?;
        line.each(|o| o.translate(PdfPoints::new(x), PdfPoints::new(y)))?;
        let marks = [
            (w.strike, y + w.size * 0.3),
            (w.underline, y - w.size * 0.12),
        ];
        for (on, at) in marks {
            if on {
                pg.objects_mut()
                    .create_path_object_line(
                        PdfPoints::new(x),
                        PdfPoints::new(at),
                        PdfPoints::new(x + w.width),
                        PdfPoints::new(at),
                        w.color,
                        PdfPoints::new(w.size * 0.06),
                    )
                    .map_err(engine)?;
            }
        }
        Ok(())
    }

    /// A task's box, ticked when done, sitting on the baseline.
    fn check_box(&mut self, x: f32, baseline: f32, side: f32, done: bool) -> Result<()> {
        let y = self.pdf_y(baseline) - side * 0.1;
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        let rect = PdfRect::new_from_values(y, x, y + side, x + side);
        pg.objects_mut()
            .create_path_object_rect(rect, Some(GREY), Some(PdfPoints::new(0.8)), None)
            .map_err(engine)?;
        if done {
            let p =
                |fx: f32, fy: f32| (PdfPoints::new(x + side * fx), PdfPoints::new(y + side * fy));
            for ((x1, y1), (x2, y2)) in
                [(p(0.2, 0.5), p(0.42, 0.25)), (p(0.42, 0.25), p(0.82, 0.8))]
            {
                pg.objects_mut()
                    .create_path_object_line(x1, y1, x2, y2, INK, PdfPoints::new(side * 0.14))
                    .map_err(engine)?;
            }
        }
        Ok(())
    }

    fn quote_bar(&mut self, top: (usize, f32), indent: f32, words: &[Word]) -> Result<()> {
        let rtl = direction(words);
        // The bar covers the part of the quote on this page.
        let from = if top.0 == self.at.page {
            top.1
        } else {
            self.layout.margin
        };
        let m = self.layout.margin;
        let x = if rtl {
            m + self.width() - indent + 8.0
        } else {
            m + indent - 8.0
        };
        let rect =
            PdfRect::new_from_values(self.pdf_y(self.at.y), x - 1.5, self.pdf_y(from), x + 1.5);
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        pg.objects_mut()
            .create_path_object_rect(rect, None, None, Some(RULE))
            .map_err(engine)?;
        Ok(())
    }

    fn code(&mut self, text: &str, indent: f32) -> Result<()> {
        let size = self.layout.size * 0.85;
        let line_height = size * 1.4;
        let pad = 6.0;
        let room = self.width() - indent - 2.0 * pad;
        let per_line = ((room / (size * 0.6)).floor() as usize).max(8);
        let mut lines: Vec<String> = Vec::new();
        for l in text.trim_end_matches('\n').split('\n') {
            let l = l.replace('\t', "    ");
            let chars: Vec<char> = l.chars().collect();
            if chars.is_empty() {
                lines.push(String::new());
            }
            for piece in chars.chunks(per_line) {
                lines.push(
                    piece
                        .iter()
                        .map(|&c| {
                            if crate::writing::can_write(c.encode_utf8(&mut [0; 4])) {
                                c
                            } else {
                                '?'
                            }
                        })
                        .collect(),
                );
            }
        }
        let m = self.layout.margin;
        let mut rest: &[String] = &lines;
        while !rest.is_empty() {
            self.room(line_height + 2.0 * pad)?;
            // As many lines as fit here, shaded first so the text is on top.
            let fit = (((self.bottom() - self.at.y - 2.0 * pad) / line_height).floor() as usize)
                .clamp(1, rest.len());
            let (here, later) = rest.split_at(fit);
            let top = self.at.y;
            let height = here.len() as f32 * line_height + 2.0 * pad;
            let rect = PdfRect::new_from_values(
                self.pdf_y(top + height),
                m + indent,
                self.pdf_y(top),
                m + self.width(),
            );
            let pg = self.pg.as_mut().ok_or_else(no_page)?;
            pg.objects_mut()
                .create_path_object_rect(rect, None, None, Some(SHADE))
                .map_err(engine)?;
            self.at.y += pad;
            for l in here {
                if !l.trim().is_empty() {
                    let baseline = self.at.y + line_height * 0.5 + size * 0.35;
                    let y = self.layout.paper.height - baseline;
                    let mut set = self
                        .doc
                        .write_line(&mut *pg, l, size, self.fonts.mono, INK)?;
                    set.each(|o| o.translate(PdfPoints::new(m + indent + pad), PdfPoints::new(y)))?;
                }
                self.at.y += line_height;
            }
            self.at.y += pad;
            rest = later;
            if !rest.is_empty() {
                self.new_page()?;
            }
        }
        Ok(())
    }

    fn table(&mut self, rows: &[Vec<Vec<Span>>], header: bool) -> Result<()> {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return Ok(());
        }
        let size = self.layout.size * 0.95;
        let pad = 5.0;
        let line_height = size * 1.4;
        let mut cells: Vec<Vec<Vec<Word>>> = Vec::new();
        for (r, row) in rows.iter().enumerate() {
            let mut out = Vec::new();
            for c in 0..cols {
                let spans = row.get(c).map(Vec::as_slice).unwrap_or(&[]);
                out.push(self.words(spans, size, header && r == 0, INK)?);
            }
            cells.push(out);
        }
        // Columns share the width by how much text they hold.
        let natural: Vec<f32> = (0..cols)
            .map(|c| {
                cells
                    .iter()
                    .map(|row| {
                        row[c]
                            .iter()
                            .map(|w| w.width + Self::space(w, self.fonts.mono))
                            .sum::<f32>()
                    })
                    .fold(0.0, f32::max)
                    + 2.0 * pad
            })
            .collect();
        let total: f32 = natural.iter().sum();
        let room = self.width();
        let widths: Vec<f32> = if total <= room {
            natural
        } else {
            let even = room / cols as f32;
            // Narrow columns keep their width; the rest share what is left.
            let narrow: f32 = natural.iter().filter(|&&w| w <= even).sum();
            let wide: f32 = natural.iter().filter(|&&w| w > even).sum();
            natural
                .iter()
                .map(|&w| {
                    if w <= even {
                        w
                    } else {
                        w / wide * (room - narrow)
                    }
                })
                .collect()
        };
        let table_width: f32 = widths.iter().sum();
        let rtl = cells
            .iter()
            .flat_map(|row| row.iter())
            .find(|cell| !cell.is_empty())
            .is_some_and(|cell| direction(cell));
        let m = self.layout.margin;
        let left = if rtl { m + room - table_width } else { m };
        for (r, row) in cells.iter().enumerate() {
            // Lines of each cell.
            let laid: Vec<Vec<Vec<Word>>> = row
                .iter()
                .enumerate()
                .map(|(c, words)| self.break_lines(words, widths[c] - 2.0 * pad))
                .collect();
            let height = laid.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32 * line_height
                + 2.0 * pad;
            self.room(height)?;
            let top = self.at.y;
            if header && r == 0 {
                let rect = PdfRect::new_from_values(
                    self.pdf_y(top + height),
                    left,
                    self.pdf_y(top),
                    left + table_width,
                );
                let pg = self.pg.as_mut().ok_or_else(no_page)?;
                pg.objects_mut()
                    .create_path_object_rect(rect, None, None, Some(SHADE))
                    .map_err(engine)?;
            }
            let mut x = if rtl { left + table_width } else { left };
            for (c, lines) in laid.iter().enumerate() {
                let w = widths[c];
                let cell_left = if rtl { x - w } else { x };
                for (n, line) in lines.iter().enumerate() {
                    let baseline =
                        top + pad + n as f32 * line_height + line_height * 0.5 + size * 0.35;
                    let cell_rtl = direction(line);
                    self.set_cell_line(line, cell_left + pad, w - 2.0 * pad, baseline, cell_rtl)?;
                }
                x = if rtl { x - w } else { x + w };
            }
            // Borders: the line under the row, and the cells' sides.
            let bottom = self.pdf_y(top + height);
            let row_top = self.pdf_y(top);
            let page_top = top <= self.layout.margin + 0.5;
            let pg = self.pg.as_mut().ok_or_else(no_page)?;
            let line = |pg: &mut PdfPage, x1: f32, y1: f32, x2: f32, y2: f32| {
                pg.objects_mut()
                    .create_path_object_line(
                        PdfPoints::new(x1),
                        PdfPoints::new(y1),
                        PdfPoints::new(x2),
                        PdfPoints::new(y2),
                        RULE,
                        PdfPoints::new(0.75),
                    )
                    .map(|_| ())
                    .map_err(engine)
            };
            if r == 0 || page_top {
                line(&mut *pg, left, row_top, left + table_width, row_top)?;
            }
            line(&mut *pg, left, bottom, left + table_width, bottom)?;
            let mut edge = left;
            line(&mut *pg, edge, row_top, edge, bottom)?;
            for w in &widths {
                edge += w;
                line(&mut *pg, edge, row_top, edge, bottom)?;
            }
            self.at.y = top + height;
        }
        Ok(())
    }

    fn set_cell_line(
        &mut self,
        line: &[Word],
        left: f32,
        room: f32,
        baseline: f32,
        rtl: bool,
    ) -> Result<()> {
        // Reuse `set_line` by framing the cell as the page's text column.
        let saved = self.layout;
        let m = left;
        self.layout.margin = m;
        self.layout.paper.width = 2.0 * m + room;
        let done = self.set_line(line, 0.0, baseline, rtl);
        self.layout = saved;
        done
    }

    fn break_lines(&self, words: &[Word], room: f32) -> Vec<Vec<Word>> {
        let mut lines = Vec::new();
        let mut line: Vec<Word> = Vec::new();
        let mut width = 0.0;
        for w in words {
            let space = line
                .last()
                .map_or(0.0, |l: &Word| Self::space(l, self.fonts.mono));
            if !line.is_empty()
                && line.last().is_some_and(|l| l.space_after)
                && width + space + w.width > room
            {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
            }
            width += if line.is_empty() { 0.0 } else { space } + w.width;
            line.push(w.clone());
            if w.newline {
                lines.push(std::mem::take(&mut line));
                width = 0.0;
            }
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
        lines
    }

    /// Draws a picture from a file next to the document, fitted to the
    /// text width. False when there is no such picture.
    fn picture(&mut self, source: &str) -> Result<bool> {
        if source.contains("://") {
            // Offline: pictures on the web are not fetched.
            return Ok(false);
        }
        let path = match self.base {
            Some(base) => base.join(source),
            None => Path::new(source).to_path_buf(),
        };
        let Ok(img) = image::open(&path) else {
            return Ok(false);
        };
        let (pw, ph) = (img.width() as f32 * 0.75, img.height() as f32 * 0.75);
        let most_h = (self.bottom() - self.layout.margin) * 0.7;
        let scale = (self.width() / pw).min(most_h / ph).min(1.0);
        let (w, h) = (pw * scale, ph * scale);
        self.room(h)?;
        let x = self.layout.margin + (self.width() - w) / 2.0;
        let y = self.pdf_y(self.at.y + h);
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        pg.objects_mut()
            .create_image_object(
                PdfPoints::new(x),
                PdfPoints::new(y),
                &img,
                Some(PdfPoints::new(w)),
                Some(PdfPoints::new(h)),
            )
            .map_err(engine)?;
        self.at.y += h;
        Ok(true)
    }
}

/// Whether words read right to left: by their first strong letter.
fn direction(words: &[Word]) -> bool {
    for w in words {
        for c in w.text.chars() {
            if is_rtl(c) {
                return true;
            }
            if c.is_alphabetic() {
                return false;
            }
        }
    }
    false
}

/// The order words are seen in, left to right, by the Unicode rules for
/// mixed directions (applied to whole words).
fn visual_order(line: &[(&str, bool)], rtl: bool) -> Vec<usize> {
    let mut text = String::new();
    let mut starts = Vec::new();
    for (word, space_after) in line {
        starts.push(text.len());
        text.push_str(word);
        text.push(if *space_after { ' ' } else { '\u{200B}' });
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&text, Some(base));
    let levels: Vec<u8> = line
        .iter()
        .zip(&starts)
        .map(|((w, _), &s)| {
            // A word takes the level of its first strong letter.
            let at = w
                .char_indices()
                .find(|(_, c)| c.is_alphanumeric())
                .map_or(0, |(i, _)| i);
            info.levels
                .get(s + at)
                .map_or(base.number(), |l| l.number())
        })
        .collect();
    let mut order: Vec<usize> = (0..line.len()).collect();
    let top = levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = levels
        .iter()
        .copied()
        .filter(|l| l % 2 == 1)
        .min()
        .unwrap_or(top + 1);
    let mut level = top;
    while level >= lowest_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_lines_are_seen_in_the_right_order() {
        let line: Vec<(&str, bool)> = ["النتيجة", "11.5", "g/dL", "طبيعية"]
            .iter()
            .map(|t| (*t, true))
            .collect();
        // Right to left: the last Arabic word is leftmost; the number and
        // unit keep their own left-to-right order.
        assert_eq!(visual_order(&line, true), vec![3, 1, 2, 0]);
        let line: Vec<(&str, bool)> = ["Result", "النتيجة", "الأولى", "ok"]
            .iter()
            .map(|t| (*t, true))
            .collect();
        assert_eq!(visual_order(&line, false), vec![0, 2, 1, 3]);
    }

    #[test]
    fn blocks_flow_onto_pages() {
        let mut blocks = vec![Block::Heading {
            level: 1,
            spans: vec![Span::plain("Report")],
        }];
        for i in 0..60 {
            blocks.push(Block::Paragraph {
                depth: 0,
                quote: false,
                spans: vec![Span::plain(format!(
                    "Row {i}: haemoglobin 12.0 g/dL, a line long enough to wrap once on the page."
                ))],
            });
        }
        blocks.push(Block::Item {
            depth: 1,
            marker: "☑".into(),
            spans: vec![Span::plain("النتيجة طبيعية")],
        });
        let d = Document::typeset(&blocks, &Layout::default(), None).unwrap();
        assert!(d.page_count() >= 3, "{}", d.page_count());
        let first = d.page_text(1).unwrap();
        assert!(first.starts_with("Report"), "{first}");
        assert!(first.contains("Row 0: haemoglobin"), "{first}");
        let last = crate::letters(&d.page_text(d.page_count()).unwrap());
        assert!(last.contains("النتيجةطبيعية"), "{last}");
    }
}
