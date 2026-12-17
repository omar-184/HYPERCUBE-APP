//! Markdown files: read into a flowing document (for pages and the
//! preview), written out as a web page, and their headings listed.
//!
//! CommonMark with tables, task lists, strikethrough and footnotes, read
//! by `pulldown-cmark`. Every block of the web page gets `dir="auto"`, so
//! Arabic paragraphs read right to left and English ones left to right.

use std::ops::Range;

use hc_core::flow::{Block, Span};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
}

fn level(h: HeadingLevel) -> u8 {
    match h {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// A heading of the document, for the outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 1 (largest) to 6.
    pub level: u8,
    /// Its words.
    pub text: String,
    /// The line of the file it is on, from 1.
    pub line: usize,
}

/// The headings of a Markdown text, in order.
pub fn outline(md: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut open: Option<(u8, String, usize)> = None;
    for (event, range) in Parser::new_ext(md, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level: h, .. }) => {
                let line = md[..range.start].matches('\n').count() + 1;
                open = Some((level(h), String::new(), line));
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, text, _)) = open.as_mut() {
                    text.push_str(&t);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text, line)) = open.take() {
                    out.push(Heading {
                        level,
                        text: text.trim().to_string(),
                        line,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// The outline as text, two spaces of indent per level below the first.
pub fn outline_text(md: &str) -> String {
    let headings = outline(md);
    let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
    headings
        .iter()
        .map(|h| format!("{}{}\n", "  ".repeat(usize::from(h.level - top)), h.text))
        .collect()
}

/// A whole web page for a Markdown text, with its own simple style (light
/// and dark), titled `title`.
pub fn to_html(md: &str, title: &str) -> String {
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, Parser::new_ext(md, options()));
    for tag in [
        "p",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "li",
        "blockquote",
        "td",
        "th",
        "table",
    ] {
        body = body.replace(&format!("<{tag}>"), &format!("<{tag} dir=\"auto\">"));
    }
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        escape(title)
    )
}

const STYLE: &str = "\
:root { color-scheme: light dark; }
body { font: 16px/1.6 system-ui, -apple-system, \"Segoe UI\", \"Noto Sans Arabic\", sans-serif;
  max-width: 46em; margin: 2em auto; padding: 0 1em; color: #1d1d1f; background: #fff; }
@media (prefers-color-scheme: dark) { body { color: #f5f5f7; background: #1c1c1e; }
  pre, code, th { background: #2c2c2e !important; } }
h1, h2 { border-bottom: 1px solid #d2d2d7; padding-bottom: .2em; }
a { color: #0071e3; }
pre, code { font-family: ui-monospace, Consolas, monospace; background: #f2f2f5; border-radius: 6px; }
pre { padding: .8em; overflow-x: auto; direction: ltr; text-align: left; }
code { padding: .1em .3em; }
pre code { padding: 0; }
blockquote { margin: 0; padding-inline-start: 1em; border-inline-start: 3px solid #d2d2d7; color: #6e6e73; }
table { border-collapse: collapse; }
th, td { border: 1px solid #d2d2d7; padding: .3em .6em; }
th { background: #f2f2f5; }
img { max-width: 100%; }
";

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Inline look while reading.
#[derive(Default, Clone)]
struct Look {
    bold: u32,
    italic: u32,
    strike: u32,
    link: Vec<String>,
}

/// An open list: its next number, or none for bullets.
struct List {
    next: Option<u64>,
}

/// Reads Markdown into a flowing document.
pub fn blocks(md: &str) -> Vec<Block> {
    units(md).into_iter().map(|(b, _)| b).collect()
}

/// Where the text being gathered goes when it is written out.
struct Gather {
    out: Vec<(Block, Range<usize>)>,
    spans: Vec<Span>,
    /// An item whose first paragraph has not been written yet: its marker.
    item: Option<String>,
    pictures: Vec<(Block, Range<usize>)>,
    /// Where the block being gathered starts in the Markdown text.
    start: Option<usize>,
}

impl Gather {
    /// Writes what has been gathered as an item or a paragraph, the block
    /// ending at byte `end`.
    fn flush(&mut self, depth: u8, quote: bool, end: usize) {
        let had_text = self.spans.iter().any(|s| !s.text.trim().is_empty());
        let start = self.start.take().unwrap_or(end);
        if let Some(marker) = self.item.take() {
            let spans = std::mem::take(&mut self.spans);
            self.out.push((
                Block::Item {
                    depth,
                    marker,
                    spans,
                },
                start..end,
            ));
        } else if had_text {
            let spans = std::mem::take(&mut self.spans);
            self.out.push((
                Block::Paragraph {
                    depth,
                    quote,
                    spans,
                },
                start..end,
            ));
        }
        self.spans.clear();
        self.out.append(&mut self.pictures);
    }

    fn begin(&mut self, at: usize) {
        if self.start.is_none() {
            self.start = Some(at);
        }
    }
}

/// Reads Markdown into a flowing document, each block with the bytes of
/// the text it came from (so an edited text can be matched to the old).
pub fn units(md: &str) -> Vec<(Block, Range<usize>)> {
    let mut g = Gather {
        out: Vec::new(),
        spans: Vec::new(),
        item: None,
        pictures: Vec::new(),
        start: None,
    };
    let mut look = Look::default();
    let mut lists: Vec<List> = Vec::new();
    let mut quotes: u8 = 0;
    let mut heading: Option<u8> = None;
    let mut code: Option<String> = None;
    let mut table: Option<(Vec<Vec<Vec<Span>>>, bool)> = None;
    let mut picture: Option<(String, String, usize)> = None;

    let depth = |lists: &[List], quotes: u8| -> u8 {
        u8::try_from(lists.len())
            .unwrap_or(u8::MAX)
            .saturating_add(quotes)
    };

    for (event, range) in Parser::new_ext(md, options()).into_offset_iter() {
        let d = depth(&lists, quotes);
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => g.begin(range.start),
                Tag::Heading { level: h, .. } => {
                    heading = Some(level(h));
                    g.spans.clear();
                    g.start = Some(range.start);
                }
                Tag::BlockQuote(_) => {
                    g.flush(d, quotes > 0, range.start);
                    quotes = quotes.saturating_add(1);
                }
                Tag::CodeBlock(_) => {
                    g.flush(d, quotes > 0, range.start);
                    g.start = Some(range.start);
                    code = Some(String::new());
                }
                Tag::List(start) => {
                    g.flush(d, quotes > 0, range.start);
                    lists.push(List { next: start });
                }
                Tag::Item => {
                    let marker = match lists.last_mut() {
                        Some(List { next: Some(n) }) => {
                            let m = format!("{n}.");
                            *n += 1;
                            m
                        }
                        _ => "•".to_string(),
                    };
                    g.item = Some(marker);
                    g.spans.clear();
                    g.start = Some(range.start);
                }
                Tag::FootnoteDefinition(label) => {
                    g.flush(d, quotes > 0, range.start);
                    g.start = Some(range.start);
                    g.spans.push(Span::plain(format!("[{label}] ")));
                }
                Tag::Table(_) => {
                    g.flush(d, quotes > 0, range.start);
                    g.start = Some(range.start);
                    table = Some((Vec::new(), false));
                }
                Tag::TableHead => {
                    if let Some((rows, header)) = table.as_mut() {
                        rows.push(Vec::new());
                        *header = true;
                    }
                }
                Tag::TableRow => {
                    if let Some((rows, _)) = table.as_mut() {
                        rows.push(Vec::new());
                    }
                }
                Tag::TableCell => g.spans.clear(),
                Tag::Emphasis => look.italic += 1,
                Tag::Strong => look.bold += 1,
                Tag::Strikethrough => look.strike += 1,
                Tag::Link { dest_url, .. } => look.link.push(dest_url.to_string()),
                Tag::Image { dest_url, .. } => {
                    picture = Some((dest_url.to_string(), String::new(), range.start));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    if table.is_none() {
                        g.flush(d, quotes > 0, range.end);
                    }
                }
                TagEnd::Heading(_) => {
                    if let Some(level) = heading.take() {
                        let start = g.start.take().unwrap_or(range.start);
                        let spans = std::mem::take(&mut g.spans);
                        g.out
                            .push((Block::Heading { level, spans }, start..range.end));
                        g.out.append(&mut g.pictures);
                    }
                }
                TagEnd::BlockQuote(_) => {
                    g.flush(d, true, range.end);
                    quotes = quotes.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    if let Some(text) = code.take() {
                        let start = g.start.take().unwrap_or(range.start);
                        g.out
                            .push((Block::Code { depth: d, text }, start..range.end));
                    }
                }
                TagEnd::List(_) => {
                    g.flush(d, quotes > 0, range.end);
                    lists.pop();
                }
                TagEnd::Item | TagEnd::FootnoteDefinition => {
                    g.flush(d, quotes > 0, range.end);
                }
                TagEnd::TableCell => {
                    if let Some((rows, _)) = table.as_mut()
                        && let Some(row) = rows.last_mut()
                    {
                        row.push(std::mem::take(&mut g.spans));
                    }
                }
                TagEnd::Table => {
                    if let Some((rows, header)) = table.take() {
                        let rows: Vec<_> = rows.into_iter().filter(|r| !r.is_empty()).collect();
                        let start = g.start.take().unwrap_or(range.start);
                        g.out
                            .push((Block::Table { rows, header }, start..range.end));
                        g.out.append(&mut g.pictures);
                    }
                }
                TagEnd::Emphasis => look.italic = look.italic.saturating_sub(1),
                TagEnd::Strong => look.bold = look.bold.saturating_sub(1),
                TagEnd::Strikethrough => look.strike = look.strike.saturating_sub(1),
                TagEnd::Link => {
                    look.link.pop();
                }
                TagEnd::Image => {
                    if let Some((source, alt, start)) = picture.take() {
                        g.pictures
                            .push((Block::Picture { source, alt }, start..range.end));
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if let Some(c) = code.as_mut() {
                    c.push_str(&t);
                } else if let Some((_, alt, _)) = picture.as_mut() {
                    alt.push_str(&t);
                } else {
                    g.begin(range.start);
                    push(&mut g.spans, &look, &t, false);
                }
            }
            Event::Code(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                g.begin(range.start);
                push(&mut g.spans, &look, &t, true);
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                if let Some(c) = code.as_mut() {
                    c.push_str(&t);
                }
            }
            Event::FootnoteReference(label) => {
                push(&mut g.spans, &look, &format!("[{label}]"), false);
            }
            Event::SoftBreak => push(&mut g.spans, &look, " ", false),
            Event::HardBreak => push(&mut g.spans, &look, "\n", false),
            Event::Rule => {
                g.flush(d, quotes > 0, range.start);
                g.out.push((Block::Rule, range));
            }
            Event::TaskListMarker(done) => {
                if let Some(m) = g.item.as_mut() {
                    *m = if done { "☑" } else { "☐" }.to_string();
                }
            }
        }
    }
    g.flush(0, false, md.len());
    g.out
}

/// Adds text with the current look, joining it to the last span when the
/// look is the same.
fn push(spans: &mut Vec<Span>, look: &Look, text: &str, mono: bool) {
    let span = Span {
        text: text.to_string(),
        bold: look.bold > 0,
        italic: look.italic > 0,
        mono,
        strike: look.strike > 0,
        link: look.link.last().cloned(),
    };
    if let Some(last) = spans.last_mut()
        && last.bold == span.bold
        && last.italic == span.italic
        && last.mono == span.mono
        && last.strike == span.strike
        && last.link == span.link
    {
        last.text.push_str(text);
        return;
    }
    spans.push(span);
}

/// The nearest letter boundary at or before byte `i`.
fn boundary(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Wraps the selected part of `text` (bytes `start..end`) in `mark` on
/// both sides, or removes the marks when they are already there. Returns
/// the new text and the new selection. Used by the editor's Ctrl+B / Ctrl+I.
pub fn toggle(text: &str, start: usize, end: usize, mark: &str) -> (String, usize, usize) {
    let (start, end) = (start.min(end), start.max(end));
    let (start, end) = (boundary(text, start), boundary(text, end));
    let n = mark.len();
    let before = &text[..start];
    let after = &text[end..];
    if before.ends_with(mark) && after.starts_with(mark) {
        let out = format!(
            "{}{}{}",
            &before[..before.len() - n],
            &text[start..end],
            &after[n..]
        );
        return (out, start - n, end - n);
    }
    let out = format!("{before}{mark}{}{mark}{after}", &text[start..end]);
    (out, start + n, end + n)
}

/// Makes the selected words (bytes `start..end`) a link: `[words](url)`,
/// with `url` selected so it can be typed over.
pub fn link(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    let (start, end) = (start.min(end), start.max(end));
    let (start, end) = (boundary(text, start), boundary(text, end));
    let words = &text[start..end];
    let out = format!("{}[{words}](url){}", &text[..start], &text[end..]);
    let url = start + words.len() + 3;
    (out, url, url + 3)
}

/// Makes the line holding byte `at` a heading of `level` (0 = plain text).
pub fn set_heading(text: &str, at: usize, level: u8) -> (String, usize) {
    let at = boundary(text, at);
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let line = &text[line_start..line_end];
    let bare = line.trim_start_matches('#').trim_start();
    let marks = if level == 0 {
        String::new()
    } else {
        format!("{} ", "#".repeat(usize::from(level.min(6))))
    };
    let out = format!("{}{marks}{bare}{}", &text[..line_start], &text[line_end..]);
    (out, line_start + marks.len() + bare.len())
}

/// Puts `block` on lines of its own after the line holding byte `at`,
/// with blank lines around it. Gives the new text and where `block` starts.
fn insert_block(text: &str, at: usize, block: &str) -> (String, usize) {
    let at = boundary(text, at);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let before = text[..line_end].trim_end_matches('\n');
    let after = text[line_end..].trim_start_matches('\n');
    let lead = if before.is_empty() { "" } else { "\n\n" };
    let start = before.len() + lead.len();
    let tail = if after.is_empty() { "\n" } else { "\n\n" };
    (format!("{before}{lead}{block}{tail}{after}"), start)
}

/// Adds an empty table of `rows` by `cols` (the first row is the
/// heading) after the line holding byte `at`, with the first cell
/// selected for typing. Columns run from the start edge of the text, so
/// a right-to-left page shows the first column on the right.
pub fn insert_table(text: &str, at: usize, rows: usize, cols: usize) -> (String, usize, usize) {
    let (rows, cols) = (rows.clamp(1, 50), cols.clamp(1, 20));
    let line = |cells: &[String]| format!("| {} |", cells.join(" | "));
    let head: Vec<String> = (1..=cols).map(|c| format!("Column {c}")).collect();
    let mut block = vec![line(&head), line(&vec!["---".to_string(); cols])];
    for _ in 1..rows {
        block.push(line(&vec!["   ".to_string(); cols]));
    }
    let (out, start) = insert_block(text, at, &block.join("\n"));
    (out, start + 2, start + 2 + "Column 1".len())
}

/// Adds a picture (`![alt](path)`) after the line holding byte `at`, with
/// the alt text selected so a description can be typed over it.
pub fn insert_picture(text: &str, at: usize, path: &str, alt: &str) -> (String, usize, usize) {
    // Markdown reads a backslash before punctuation as an escape; Windows
    // takes forward slashes too.
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    // Spaces and brackets in a path need the <...> form.
    let target = if path.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", path.replace('<', "%3C").replace('>', "%3E"))
    } else {
        path
    };
    let alt = alt.replace(['[', ']'], "");
    let (out, start) = insert_block(text, at, &format!("![{alt}]({target})"));
    (out, start + 2, start + 2 + alt.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_core::flow::text_of;

    const SAMPLE: &str = "# Results\n\nThe **haemoglobin** is *low*: `12.0` g/dL.\n\n\
## النتائج\n\nالهيموجلوبين منخفض.\n\n- one\n- two\n  1. inner\n- [x] done\n\n\
> quoted\n\n```\nlet x = 1;\n```\n\n| Test | Value |\n| --- | --- |\n| Hb | 12.0 |\n\n---\n";

    #[test]
    fn blocks_follow_the_document() {
        let b = blocks(SAMPLE);
        let kinds: Vec<&str> = b
            .iter()
            .map(|b| match b {
                Block::Heading { .. } => "h",
                Block::Paragraph { quote: true, .. } => "q",
                Block::Paragraph { .. } => "p",
                Block::Item { .. } => "i",
                Block::Code { .. } => "c",
                Block::Table { .. } => "t",
                Block::Picture { .. } => "pic",
                Block::Rule => "r",
            })
            .collect();
        assert_eq!(
            kinds,
            ["h", "p", "h", "p", "i", "i", "i", "i", "q", "c", "t", "r"]
        );
        let Block::Paragraph { spans, .. } = &b[1] else {
            panic!()
        };
        assert_eq!(text_of(spans), "The haemoglobin is low: 12.0 g/dL.");
        assert!(spans.iter().any(|s| s.bold && s.text == "haemoglobin"));
        assert!(spans.iter().any(|s| s.mono && s.text == "12.0"));
        let markers: Vec<_> = b
            .iter()
            .filter_map(|b| match b {
                Block::Item { marker, depth, .. } => Some((marker.as_str(), *depth)),
                _ => None,
            })
            .collect();
        assert_eq!(markers, [("•", 1), ("•", 1), ("1.", 2), ("☑", 1)]);
        let Block::Table { rows, header } = &b[10] else {
            panic!()
        };
        assert!(header);
        assert_eq!(rows.len(), 2);
        assert_eq!(text_of(&rows[1][1]), "12.0");
    }

    #[test]
    fn each_block_knows_its_text() {
        let md =
            "# Title\n\nOne *two*.\n\n- a\n- b\n  - c\n\n| x | y |\n| - | - |\n| 1 | 2 |\n\n---\n";
        let got: Vec<&str> = units(md)
            .iter()
            .map(|(_, r)| md[r.clone()].trim())
            .collect();
        assert_eq!(
            got,
            [
                "# Title",
                "One *two*.",
                "- a",
                "- b",
                "- c",
                "| x | y |\n| - | - |\n| 1 | 2 |",
                "---"
            ]
        );
    }

    #[test]
    fn outline_and_web_page() {
        let o = outline(SAMPLE);
        assert_eq!(o.len(), 2);
        assert_eq!(
            (o[1].level, o[1].text.as_str(), o[1].line),
            (2, "النتائج", 5)
        );
        assert_eq!(outline_text(SAMPLE), "Results\n  النتائج\n");
        let html = to_html(SAMPLE, "a <b>");
        assert!(html.contains("<h2 dir=\"auto\">النتائج</h2>"));
        assert!(html.contains("<title>a &lt;b&gt;</title>"));
        assert!(html.contains("<table dir=\"auto\">"));
    }

    #[test]
    fn editor_shortcuts() {
        let (t, s, e) = toggle("make this bold", 5, 9, "**");
        assert_eq!((t.as_str(), s, e), ("make **this** bold", 7, 11));
        let (t, s, e) = toggle(&t, s, e, "**");
        assert_eq!((t.as_str(), s, e), ("make this bold", 5, 9));
        let (t, s, e) = link("see docs here", 4, 8);
        assert_eq!(&t[s..e], "url");
        assert_eq!(t, "see [docs](url) here");
        let (t, _) = set_heading("a\nعنوان\nb", 3, 2);
        assert_eq!(t, "a\n## عنوان\nb");
        let (t, _) = set_heading(&t, 4, 0);
        assert_eq!(t, "a\nعنوان\nb");
    }

    #[test]
    fn tables_and_pictures_go_after_the_line() {
        let (t, a, c) = insert_table("one\ntwo", 1, 2, 2);
        assert_eq!(
            t,
            "one\n\n| Column 1 | Column 2 |\n| --- | --- |\n|     |     |\n\ntwo"
        );
        assert_eq!(&t[a..c], "Column 1");
        let b = blocks(&t);
        assert!(matches!(&b[1], Block::Table { rows, .. } if rows.len() == 2));
        let (t, a, c) = insert_picture("نص", 0, "C:/My pictures/x (1).png", "صورة");
        assert_eq!(t, "نص\n\n![صورة](<C:/My pictures/x (1).png>)\n");
        assert_eq!(&t[a..c], "صورة");
        assert!(
            matches!(&blocks(&t)[1], Block::Picture { source, .. } if source == "C:/My pictures/x (1).png")
        );
    }
}
