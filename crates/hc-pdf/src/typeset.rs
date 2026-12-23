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
    crate::told::working(e)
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

/// Where a heading came to lie when a text was laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedHeading {
    /// 1 (largest) to 6.
    pub level: u8,
    /// Its words.
    pub text: String,
    /// Its page, from 1.
    pub page: usize,
    /// Its distance from the top of the page, 0 to 1.
    pub y: f32,
}

impl Document {
    /// The headings of a document made with [`Document::typeset`], in order.
    pub fn headings(&self) -> &[PlacedHeading] {
        &self.headings
    }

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
            align: TextAlign::Start,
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
    /// Where lines sit across their column (always the start edge in a
    /// flowing document; boxes on a canvas choose).
    align: TextAlign,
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
                let text: String = spans.iter().map(|s| s.text.as_str()).collect();
                self.doc.headings.push(PlacedHeading {
                    level: *level,
                    text: text.trim().to_string(),
                    page: self.at.page,
                    y: self.at.y / self.layout.paper.height,
                });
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

    /// What is written for a letter: itself, or an empty box when no font
    /// here has it, which is then noted ([`Document::missing_letters`]).
    /// Marks that show nothing by themselves are dropped.
    fn letter(&mut self, c: char) -> Option<char> {
        if crate::writing::can_write(c.encode_utf8(&mut [0; 4])) {
            return Some(c);
        }
        if c.is_control()
            || matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}')
        {
            return None;
        }
        if !self.doc.missing.contains(&c) {
            self.doc.missing.push(c);
        }
        Some('□')
    }

    /// Splits spans into words, measured.
    fn words(
        &mut self,
        spans: &[Span],
        size: f32,
        heading: bool,
        color: PdfColor,
    ) -> Result<Vec<Word>> {
        let mut out: Vec<Word> = Vec::new();
        for span in spans {
            let f = self.fonts;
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
                    c => word.extend(self.letter(c)),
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
                    Marker::Word(w) => self.draw_word(w, x, baseline, rtl)?,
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
        let (order, levels) = visual_order(&seen, rtl);
        let mut total = 0.0;
        for (k, &i) in order.iter().enumerate() {
            total += line[i].width;
            if k + 1 < order.len() {
                total += self.gap_between(line, i, order[k + 1]);
            }
        }
        let m = self.layout.margin;
        let room = self.width() - indent;
        let start = if rtl {
            m + self.width() - indent - total
        } else {
            m + indent
        };
        let left = if rtl { m } else { m + indent };
        let mut x = match self.align {
            TextAlign::Start => start,
            TextAlign::Left => left,
            TextAlign::Right => left + room - total,
            TextAlign::Center => left + (room - total) / 2.0,
        };
        for (k, &i) in order.iter().enumerate() {
            // A sign alone ("≥", "(") has no direction of its own: it takes
            // the one of its place, so it is turned round where it has to be.
            let own = line[i].text.chars().any(char::is_alphanumeric);
            let word_rtl = if own { rtl } else { levels[i] % 2 == 1 };
            self.draw_word(&line[i], x, baseline, word_rtl)?;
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

    fn draw_word(&mut self, w: &Word, x: f32, baseline: f32, rtl: bool) -> Result<()> {
        let y = self.pdf_y(baseline);
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        let mut line =
            self.doc
                .write_line_in(&mut *pg, &w.text, Some(rtl), w.size, w.font, w.color)?;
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
            let chars: Vec<char> = l.chars().filter_map(|c| self.letter(c)).collect();
            if chars.is_empty() {
                lines.push(String::new());
            }
            for piece in chars.chunks(per_line) {
                lines.push(piece.iter().collect());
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
            // What each column needs so that no word crosses its border.
            let least: Vec<f32> = (0..cols)
                .map(|c| {
                    let longest = cells.iter().map(|row| self.longest_word(&row[c]));
                    longest.fold(0.0, f32::max) + 2.0 * pad + 0.1
                })
                .collect();
            share(&natural, &least, room)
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
            let mut left_over = laid.iter().map(Vec::len).max().unwrap_or(1).max(1);
            // A row that no page can hold is split over pages, line by line;
            // any other row moves whole.
            let page = self.bottom() - self.layout.margin;
            let whole = left_over as f32 * line_height + 2.0 * pad;
            self.room(if whole <= page {
                whole
            } else {
                3.0 * line_height + 2.0 * pad
            })?;
            let mut from = 0;
            while left_over > 0 {
                let fit = ((self.bottom() - self.at.y - 2.0 * pad) / line_height + 0.01).floor();
                let here = (fit as usize).clamp(1, left_over);
                let height = here as f32 * line_height + 2.0 * pad;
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
                    for (n, line) in lines.iter().skip(from).take(here).enumerate() {
                        let baseline =
                            top + pad + n as f32 * line_height + line_height * 0.5 + size * 0.35;
                        let cell_rtl = direction(line);
                        self.set_cell_line(
                            line,
                            cell_left + pad,
                            w - 2.0 * pad,
                            baseline,
                            cell_rtl,
                        )?;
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
                for c in 0..cols {
                    // The first column of a right-to-left table is at the right.
                    edge += widths[if rtl { cols - 1 - c } else { c }];
                    line(&mut *pg, edge, row_top, edge, bottom)?;
                }
                self.at.y = top + height;
                from += here;
                left_over -= here;
                if left_over > 0 {
                    self.new_page()?;
                }
            }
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

    /// The width of the longest part of a text that is never broken.
    fn longest_word(&self, words: &[Word]) -> f32 {
        let (mut longest, mut now) = (0.0_f32, 0.0);
        for w in words {
            now += w.width;
            longest = longest.max(now);
            if w.space_after || w.newline {
                now = 0.0;
            }
        }
        longest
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
        let Ok(data) = std::fs::read(&path) else {
            return Ok(false);
        };
        let Ok(((iw, ih), _)) = crate::edit::upright_size(&data) else {
            return Ok(false);
        };
        let (pw, ph) = (iw as f32 * 0.75, ih as f32 * 0.75);
        let most_h = (self.bottom() - self.layout.margin) * 0.7;
        let scale = (self.width() / pw).min(most_h / ph).min(1.0);
        let (w, h) = (pw * scale, ph * scale);
        self.room(h)?;
        let x = self.layout.margin + (self.width() - w) / 2.0;
        let y = self.pdf_y(self.at.y + h);
        if !self.place_picture(&data, [x, y, w, h])? {
            return Ok(false);
        }
        self.at.y += h;
        Ok(true)
    }
}

/// Shares `room` between the columns of a table that is too wide: narrow ones
/// keep their width, the rest share what is left, and none becomes narrower
/// than its longest word, as long as those fit at all.
fn share(natural: &[f32], least: &[f32], room: f32) -> Vec<f32> {
    let needed: f32 = least.iter().sum();
    if needed >= room {
        return least.iter().map(|w| w / needed * room).collect();
    }
    let even = room / natural.len() as f32;
    let mut set: Vec<Option<f32>> = natural.iter().map(|&w| (w <= even).then_some(w)).collect();
    loop {
        let taken: f32 = set.iter().flatten().sum();
        let wide: f32 = (natural.iter().zip(&set))
            .filter(|(_, s)| s.is_none())
            .map(|(w, _)| w)
            .sum();
        let part = |i: usize| natural[i] / wide * (room - taken);
        let short: Vec<usize> = (0..set.len())
            .filter(|&i| set[i].is_none() && part(i) < least[i])
            .collect();
        if short.is_empty() {
            return (0..set.len())
                .map(|i| set[i].unwrap_or_else(|| part(i)))
                .collect();
        }
        if short.len() == set.iter().filter(|s| s.is_none()).count() {
            // The narrow columns took too much: everyone gives some.
            let spare = room - needed;
            let wish: f32 = natural
                .iter()
                .zip(least)
                .map(|(n, l)| (n - l).max(0.0))
                .sum();
            return (natural.iter().zip(least))
                .map(|(n, l)| l + (n - l).max(0.0) / wish.max(0.01) * spare)
                .collect();
        }
        for i in short {
            set[i] = Some(least[i]);
        }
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
///
/// Also gives each word's level (odd is right to left).
fn visual_order(line: &[(&str, bool)], rtl: bool) -> (Vec<usize>, Vec<u8>) {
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
    (order, levels)
}

/// Where a line sits across its box. `Start` follows the paragraph's own
/// direction (left for English, right for Arabic); the others are fixed
/// sides, as slide files store them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// The paragraph's start edge.
    #[default]
    Start,
    /// The left side.
    Left,
    /// Centred.
    Center,
    /// The right side.
    Right,
}

/// Where a box's text block sits from top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    /// At the top.
    #[default]
    Top,
    /// In the middle.
    Middle,
    /// At the bottom.
    Bottom,
}

/// A colour, red, green and blue.
pub type Rgb = [u8; 3];

/// A run of text with its own size and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// The text and its weight and slant.
    pub span: Span,
    /// Size in points.
    pub size: f32,
    /// Colour.
    pub color: Rgb,
}

/// One paragraph in a box.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Para {
    /// The runs, in reading order.
    pub runs: Vec<Run>,
    /// Where its lines sit.
    pub align: TextAlign,
    /// Space from the start edge, in points.
    pub indent: f32,
    /// A bullet or number drawn before the first line.
    pub bullet: Option<String>,
    /// Size used when the paragraph is empty, in points.
    pub size: f32,
    /// Line height as a share of the size (1.2 is normal).
    pub spacing: f32,
    /// Space above, in points.
    pub before: f32,
}

/// Something drawn on a canvas. Rectangles are (left, top, width, height)
/// in points from the top-left corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A box (maybe filled or outlined, maybe round) with text inside.
    Text {
        /// Where.
        rect: [f32; 4],
        /// Space kept inside the box: left, top, right, bottom.
        inset: [f32; 4],
        /// The paragraphs.
        paras: Vec<Para>,
        /// Where the text block sits.
        anchor: Anchor,
        /// Fill colour.
        fill: Option<Rgb>,
        /// Outline colour and width.
        line: Option<(Rgb, f32)>,
        /// Drawn as an ellipse.
        round: bool,
        /// Text is shrunk to this share of its size (1.0 keeps it).
        scale: f32,
    },
    /// A picture, from the bytes of a PNG, JPEG, GIF or BMP file.
    Picture {
        /// Where.
        rect: [f32; 4],
        /// The file's bytes.
        data: Vec<u8>,
    },
    /// Straight lines through points (x, y from the top-left corner),
    /// maybe closed into a filled shape: chart bars, lines and slices.
    Shape {
        /// The corners, in order.
        points: Vec<[f32; 2]>,
        /// Joined back to the first point.
        closed: bool,
        /// Fill colour (closed shapes only).
        fill: Option<Rgb>,
        /// Line colour and width.
        line: Option<(Rgb, f32)>,
    },
    /// Something not drawn (a chart, a diagram): a grey box with a label.
    Placeholder {
        /// Where.
        rect: [f32; 4],
        /// What it is.
        label: String,
    },
}

/// One page drawn freely, like a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Canvas {
    /// Width in points.
    pub width: f32,
    /// Height in points.
    pub height: f32,
    /// Background colour (white when none).
    pub background: Option<Rgb>,
    /// What is drawn, back to front.
    pub items: Vec<Item>,
}

fn color(c: Rgb) -> PdfColor {
    PdfColor::new(c[0], c[1], c[2], 255)
}

impl Document {
    /// Draws each canvas on a page of its own size.
    pub fn draw_canvases(canvases: &[Canvas]) -> Result<Document> {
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
            layout: Layout::default(),
            fonts,
            at: Cursor { page: 0, y: 0.0 },
            base: None,
            pg: None,
            align: TextAlign::Start,
        };
        for canvas in canvases {
            setter.layout = Layout {
                paper: PageSize {
                    width: canvas.width.max(1.0),
                    height: canvas.height.max(1.0),
                },
                margin: 0.0,
                size: 18.0,
            };
            setter.new_page()?;
            if let Some(bg) = canvas.background {
                setter.rect(
                    [0.0, 0.0, canvas.width, canvas.height],
                    Some(bg),
                    None,
                    false,
                )?;
            }
            for item in &canvas.items {
                setter.item(item)?;
            }
        }
        setter.finish_page()?;
        Ok(doc)
    }
}

impl Setter<'_> {
    /// A rectangle (or ellipse) given from the top-left corner.
    fn rect(
        &mut self,
        r: [f32; 4],
        fill: Option<Rgb>,
        line: Option<(Rgb, f32)>,
        round: bool,
    ) -> Result<()> {
        if fill.is_none() && line.is_none() {
            return Ok(());
        }
        let page_h = self.layout.paper.height;
        let rect = PdfRect::new_from_values(page_h - r[1] - r[3], r[0], page_h - r[1], r[0] + r[2]);
        let stroke = line.map(|(c, _)| color(c));
        let width = line.map(|(_, w)| PdfPoints::new(w.max(0.25)));
        let fill = fill.map(color);
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        let objects = pg.objects_mut();
        if round {
            objects.create_path_object_ellipse(rect, stroke, width, fill)
        } else {
            objects.create_path_object_rect(rect, stroke, width, fill)
        }
        .map_err(engine)?;
        Ok(())
    }

    fn item(&mut self, item: &Item) -> Result<()> {
        match item {
            Item::Text {
                rect,
                inset,
                paras,
                anchor,
                fill,
                line,
                round,
                scale,
            } => {
                self.rect(*rect, *fill, *line, *round)?;
                self.text_box(*rect, *inset, paras, *anchor, *scale)
            }
            Item::Picture { rect, data } => {
                let y = self.pdf_y(rect[1] + rect[3]);
                let placed =
                    self.place_picture(data, [rect[0], y, rect[2].max(1.0), rect[3].max(1.0)])?;
                if placed {
                    Ok(())
                } else {
                    self.placeholder(*rect, "Picture")
                }
            }
            Item::Placeholder { rect, label } => self.placeholder(*rect, label),
            Item::Shape {
                points,
                closed,
                fill,
                line,
            } => self.shape(points, *closed, *fill, *line),
        }
    }

    /// Puts a picture (the bytes of a JPEG, PNG or other picture file) in
    /// `rect` (PDF points: left, bottom, width, height) on the page.
    /// JPEG files go in as they are (PDF reads JPEG itself), so nothing is
    /// decoded now; other pictures are decoded and, when they hold far more
    /// pixels than the box can show, made smaller first. A slide deck full
    /// of photos used to take seconds and hundreds of megabytes here.
    /// False when the bytes are not a picture.
    fn place_picture(&mut self, data: &[u8], rect: [f32; 4]) -> Result<bool> {
        let [x, y, w, h] = rect;
        if data.starts_with(&[0xFF, 0xD8])
            && !crate::edit::upright_size(data).is_ok_and(|(_, turned)| turned)
            && let Ok(mut obj) =
                PdfPageImageObject::new_from_jpeg_reader(&self.doc.doc, std::io::Cursor::new(data))
        {
            obj.scale(w, h).map_err(engine)?;
            obj.translate(PdfPoints::new(x), PdfPoints::new(y))
                .map_err(engine)?;
            let pg = self.pg.as_mut().ok_or_else(no_page)?;
            pg.objects_mut().add_image_object(obj).map_err(engine)?;
            return Ok(true);
        }
        let Ok(img) = crate::edit::upright(data) else {
            return Ok(false);
        };
        let img = shrink_for_box(img, w, h);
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
        Ok(true)
    }

    /// Straight lines through `points`, closed and filled when asked.
    fn shape(
        &mut self,
        points: &[[f32; 2]],
        closed: bool,
        fill: Option<Rgb>,
        line: Option<(Rgb, f32)>,
    ) -> Result<()> {
        let fill = if closed { fill } else { None };
        if points.len() < 2 || (fill.is_none() && line.is_none()) {
            return Ok(());
        }
        let page_h = self.layout.paper.height;
        let at = |p: [f32; 2]| (PdfPoints::new(p[0]), PdfPoints::new(page_h - p[1]));
        let (x0, y0) = at(points[0]);
        let mut path = PdfPagePathObject::new(
            &self.doc.doc,
            x0,
            y0,
            line.map(|(c, _)| color(c)),
            line.map(|(_, w)| PdfPoints::new(w.max(0.25))),
            fill.map(color),
        )
        .map_err(engine)?;
        for p in &points[1..] {
            let (x, y) = at(*p);
            path.line_to(x, y).map_err(engine)?;
        }
        if closed {
            path.close_path().map_err(engine)?;
        }
        let pg = self.pg.as_mut().ok_or_else(no_page)?;
        pg.objects_mut().add_path_object(path).map_err(engine)?;
        Ok(())
    }

    /// A light grey box with its label in the middle.
    fn placeholder(&mut self, rect: [f32; 4], label: &str) -> Result<()> {
        self.rect(
            rect,
            Some([236, 236, 240]),
            Some(([200, 200, 205], 0.75)),
            false,
        )?;
        let size = (rect[3] * 0.25).clamp(6.0, 14.0);
        let para = Para {
            runs: vec![Run {
                span: Span::plain(label),
                size,
                color: [110, 110, 115],
            }],
            align: TextAlign::Center,
            size,
            spacing: 1.2,
            ..Para::default()
        };
        self.text_box(rect, [4.0; 4], &[para], Anchor::Middle, 1.0)
    }

    /// Breaks the paragraphs into lines that fit the box and sets them.
    /// Text that does not fit runs past the bottom, as on a slide.
    fn text_box(
        &mut self,
        rect: [f32; 4],
        inset: [f32; 4],
        paras: &[Para],
        anchor: Anchor,
        scale: f32,
    ) -> Result<()> {
        struct Set {
            words: Vec<Word>,
            height: f32,
            size: f32,
            rtl: bool,
            align: TextAlign,
            indent: f32,
            bullet: Option<Word>,
        }
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let left = rect[0] + inset[0];
        let room = (rect[2] - inset[0] - inset[2]).max(1.0);
        let mut lines: Vec<(f32, Set)> = Vec::new();
        let mut total = 0.0;
        for para in paras {
            let mut words = Vec::new();
            for run in &para.runs {
                words.extend(self.words(
                    std::slice::from_ref(&run.span),
                    run.size * scale,
                    false,
                    color(run.color),
                )?);
            }
            let size = words
                .iter()
                .map(|w| w.size)
                .fold(0.0, f32::max)
                .max(if words.is_empty() {
                    para.size * scale
                } else {
                    0.0
                })
                .max(1.0);
            let spacing = if para.spacing > 0.0 {
                para.spacing
            } else {
                1.2
            };
            let rtl = direction(&words);
            let indent = para.indent.min(room * 0.8);
            let bullet = match &para.bullet {
                Some(b) if !words.is_empty() => {
                    let c = words
                        .first()
                        .map_or(PdfColor::new(0, 0, 0, 255), |w| w.color);
                    let mut w = self.words(&[Span::plain(b.as_str())], size, false, c)?;
                    w.pop()
                }
                _ => None,
            };
            total += if lines.is_empty() {
                0.0
            } else {
                para.before * scale
            };
            let broken = self.break_lines(&words, (room - indent).max(1.0));
            for (n, line) in broken.into_iter().enumerate() {
                let line_size = line.iter().map(|w| w.size).fold(size, f32::max);
                let height = line_size * spacing;
                lines.push((
                    total,
                    Set {
                        words: line,
                        height,
                        size: line_size,
                        rtl,
                        align: para.align,
                        indent,
                        bullet: if n == 0 { bullet.clone() } else { None },
                    },
                ));
                total += height;
            }
        }
        let inner_h = rect[3] - inset[1] - inset[3];
        let top = rect[1]
            + inset[1]
            + match anchor {
                Anchor::Top => 0.0,
                Anchor::Middle => (inner_h - total) / 2.0,
                Anchor::Bottom => inner_h - total,
            };
        let saved = (self.layout, self.align);
        self.layout.margin = left;
        self.layout.paper.width = 2.0 * left + room;
        for (y, set) in &lines {
            let baseline = top + y + set.height * 0.5 + set.size * 0.35;
            self.align = set.align;
            self.set_line(&set.words, set.indent, baseline, set.rtl)?;
            if let Some(b) = &set.bullet {
                let x = if set.rtl {
                    left + room - set.indent + set.size * 0.3
                } else {
                    left + set.indent - set.size * 0.3 - b.width
                };
                self.draw_word(b, x.max(rect[0]), baseline, set.rtl)?;
            }
        }
        (self.layout, self.align) = saved;
        Ok(())
    }
}

/// Pixels per point kept for a picture: 300 dots an inch, enough for
/// print and for zooming in on screen.
const PICTURE_PX_PER_PT: f32 = 300.0 / 72.0;

/// `img`, made smaller when it holds more pixels than a `w` by `h` point
/// box shows at [`PICTURE_PX_PER_PT`].
fn shrink_for_box(img: image::DynamicImage, w: f32, h: f32) -> image::DynamicImage {
    let most_w = (w * PICTURE_PX_PER_PT).ceil().max(16.0) as u32;
    let most_h = (h * PICTURE_PX_PER_PT).ceil().max(16.0) as u32;
    if img.width() <= most_w && img.height() <= most_h {
        return img;
    }
    // the picture is stretched to the box anyway, so each side shrinks
    // on its own
    img.resize_exact(
        img.width().min(most_w),
        img.height().min(most_h),
        image::imageops::FilterType::Triangle,
    )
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
        assert_eq!(visual_order(&line, true).0, vec![3, 1, 2, 0]);
        let line: Vec<(&str, bool)> = ["Result", "النتيجة", "الأولى", "ok"]
            .iter()
            .map(|t| (*t, true))
            .collect();
        assert_eq!(visual_order(&line, false).0, vec![0, 2, 1, 3]);
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph {
            depth: 0,
            quote: false,
            spans: vec![Span::plain(text)],
        }
    }

    #[test]
    fn signs_are_written_not_replaced() {
        let line = "Keep SBP ≥ 90 mmHg and INR ≤ 3, β α Δ → ↑ ↓ ≠ ≈ ∞ µ μ ½";
        let code = Block::Code {
            depth: 0,
            text: "K ≥ 5.5 → ECG".into(),
        };
        let d = Document::typeset(&[paragraph(line), code], &Layout::default(), None).unwrap();
        let text = Document::from_bytes(d.to_bytes().unwrap())
            .unwrap()
            .page_text(1)
            .unwrap();
        assert!(text.contains(line), "{text}");
        assert!(text.contains("K ≥ 5.5 → ECG"), "{text}");
        assert!(d.missing_letters().is_empty());
    }

    #[test]
    fn signs_in_arabic_lines_are_turned_round_and_read_back() {
        // "Pressure at least 90, and at most 3".
        let line = "الضغط ≥ 90 و ≤ 3";
        let d = Document::typeset(&[paragraph(line)], &Layout::default(), None).unwrap();
        let text = Document::from_bytes(d.to_bytes().unwrap())
            .unwrap()
            .page_text(1)
            .unwrap();
        let at = |t: &str| text.find(t).unwrap_or_else(|| panic!("{t} in {text}"));
        assert!(at("≥") < at("≤"), "{text}");
        assert!(at("≥") < at("90") && at("≤") < at("3"), "{text}");
    }

    #[test]
    fn a_letter_no_font_has_is_told() {
        let d = Document::typeset(
            &[paragraph("Name 你 5"), paragraph("你好 again ✓\u{FE0F}")],
            &Layout::default(),
            None,
        )
        .unwrap();
        assert_eq!(d.missing_letters(), ['你', '好']);
        let text = d.page_text(1).unwrap();
        assert!(text.contains("Name □ 5"), "{text}");
        assert!(!text.contains('?'), "{text}");
        let both = Document::merge(&[&d, &d]).unwrap();
        assert_eq!(both.missing_letters(), ['你', '好']);
    }

    #[test]
    fn a_row_longer_than_a_page_goes_on_over_pages() {
        let long: Vec<String> = (0..1200).map(|i| format!("w{i}")).collect();
        let cell = |t: &str| vec![Span::plain(t)];
        let rows = vec![
            vec![cell("Bed"), cell("Notes")],
            vec![cell("4"), cell(&long.join(" "))],
            vec![cell("5"), cell("after")],
        ];
        let table = Block::Table { rows, header: true };
        let d = Document::typeset(&[table], &Layout::default(), None).unwrap();
        assert!(d.page_count() >= 2);
        let all: String = (1..=d.page_count())
            .map(|p| d.page_text(p).unwrap() + " ")
            .collect();
        let words: Vec<&str> = all.split_whitespace().collect();
        for w in &long {
            assert_eq!(words.iter().filter(|x| *x == w).count(), 1, "{w}");
        }
        assert!(words.contains(&"after"));
        // Nothing runs into the bottom margin.
        let bottom = Layout::default().margin - 2.0;
        for p in 1..=d.page_count() {
            for o in d.page(p).unwrap().objects().iter() {
                assert!(o.bounds().unwrap().bottom().value >= bottom);
            }
        }
    }

    #[test]
    fn columns_hold_their_longest_word() {
        let widths = share(&[130.0, 400.0, 40.0], &[125.0, 60.0, 40.0], 400.0);
        assert!(
            (widths.iter().sum::<f32>() - 400.0).abs() < 0.1,
            "{widths:?}"
        );
        assert!(widths[0] >= 125.0 && widths[2] >= 40.0, "{widths:?}");
        // The narrow columns must give some for the last one's long word.
        let widths = share(
            &[95.0, 95.0, 95.0, 300.0],
            &[20.0, 20.0, 20.0, 250.0],
            400.0,
        );
        assert!(
            (widths.iter().sum::<f32>() - 400.0).abs() < 0.1,
            "{widths:?}"
        );
        assert!(widths[3] >= 250.0, "{widths:?}");
    }

    #[test]
    fn lines_of_an_arabic_table_stay_between_its_columns() {
        let cell = |t: &str| vec![Span::plain(t)];
        let rows = vec![
            vec![
                cell("التحليل"),
                cell("ملاحظات طويلة جدًا عن المريض"),
                cell("س"),
            ],
            vec![cell("الصوديوم"), cell("135 - 145"), cell("ص")],
        ];
        let table = Block::Table { rows, header: true };
        let d = Document::typeset(&[table], &Layout::default(), None).unwrap();
        let page = d.page(1).unwrap();
        let mut lines = Vec::new();
        let mut words = Vec::new();
        for o in page.objects().iter() {
            let b = o.bounds().unwrap();
            let (l, r) = (b.left().value, b.right().value);
            if o.as_text_object().is_some() {
                words.push((l, r));
            } else if r - l < 2.0 {
                lines.push((l + r) / 2.0);
            }
        }
        assert!(lines.len() >= 8, "{lines:?}");
        for x in lines {
            for (l, r) in &words {
                assert!(x <= *l || x >= *r, "the line at {x} cuts {l}..{r}");
            }
        }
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
        blocks.push(Block::Heading {
            level: 2,
            spans: vec![Span::plain("The "), Span::plain("end")],
        });
        let d = Document::typeset(&blocks, &Layout::default(), None).unwrap();
        assert!(d.page_count() >= 3, "{}", d.page_count());
        let first = d.page_text(1).unwrap();
        assert!(first.starts_with("Report"), "{first}");
        assert!(first.contains("Row 0: haemoglobin"), "{first}");
        let last = crate::letters(&d.page_text(d.page_count()).unwrap());
        assert!(last.contains("النتيجةطبيعية"), "{last}");
        let [report, end] = d.headings() else {
            panic!("{:?}", d.headings());
        };
        assert_eq!(
            (report.text.as_str(), report.level, report.page),
            ("Report", 1, 1)
        );
        assert!(report.y < 0.1);
        assert_eq!((end.text.as_str(), end.page), ("The end", d.page_count()));
        assert!(end.y > 0.05 && end.y < 1.0, "{}", end.y);
    }
}
