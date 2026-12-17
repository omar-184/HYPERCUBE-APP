//! Markdown files: read into a flowing document (for pages and the
//! preview), written out as a web page, and their headings listed.
//!
//! CommonMark with tables, task lists, strikethrough and footnotes, read
//! by `pulldown-cmark`. Every block of the web page gets `dir="auto"`, so
//! Arabic paragraphs read right to left and English ones left to right.

use hc_core::flow::{Block, Span};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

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
    let mut out = Vec::new();
    let mut look = Look::default();
    let mut lists: Vec<List> = Vec::new();
    let mut quotes: u8 = 0;
    // Text being gathered for the current paragraph, heading or item.
    let mut spans: Vec<Span> = Vec::new();
    // An item whose first paragraph has not been written yet: its marker.
    let mut item: Option<String> = None;
    let mut heading: Option<u8> = None;
    let mut code: Option<String> = None;
    let mut table: Option<(Vec<Vec<Vec<Span>>>, bool)> = None;
    let mut in_head = false;
    let mut picture: Option<(String, String)> = None;
    let mut pictures: Vec<Block> = Vec::new();

    let depth = |lists: &[List], quotes: u8| -> u8 {
        u8::try_from(lists.len())
            .unwrap_or(u8::MAX)
            .saturating_add(quotes)
    };

    // Writes what has been gathered as an item or a paragraph.
    let flush = |out: &mut Vec<Block>,
                 spans: &mut Vec<Span>,
                 item: &mut Option<String>,
                 pictures: &mut Vec<Block>,
                 depth: u8,
                 quote: bool| {
        let had_text = spans.iter().any(|s| !s.text.trim().is_empty());
        if let Some(marker) = item.take() {
            out.push(Block::Item {
                depth,
                marker,
                spans: std::mem::take(spans),
            });
        } else if had_text {
            out.push(Block::Paragraph {
                depth,
                quote,
                spans: std::mem::take(spans),
            });
        }
        spans.clear();
        out.append(pictures);
    };

    for event in Parser::new_ext(md, options()) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level: h, .. } => {
                    heading = Some(level(h));
                    spans.clear();
                }
                Tag::BlockQuote(_) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                    quotes = quotes.saturating_add(1);
                }
                Tag::CodeBlock(kind) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                    let _ = matches!(kind, CodeBlockKind::Fenced(_));
                    code = Some(String::new());
                }
                Tag::List(start) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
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
                    item = Some(marker);
                    spans.clear();
                }
                Tag::FootnoteDefinition(label) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                    spans.push(Span::plain(format!("[{label}] ")));
                }
                Tag::Table(_) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                    table = Some((Vec::new(), false));
                }
                Tag::TableHead => {
                    in_head = true;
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
                Tag::TableCell => spans.clear(),
                Tag::Emphasis => look.italic += 1,
                Tag::Strong => look.bold += 1,
                Tag::Strikethrough => look.strike += 1,
                Tag::Link { dest_url, .. } => look.link.push(dest_url.to_string()),
                Tag::Image { dest_url, .. } => {
                    picture = Some((dest_url.to_string(), String::new()));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    if table.is_none() {
                        flush(
                            &mut out,
                            &mut spans,
                            &mut item,
                            &mut pictures,
                            depth(&lists, quotes),
                            quotes > 0,
                        );
                    }
                }
                TagEnd::Heading(_) => {
                    if let Some(level) = heading.take() {
                        out.push(Block::Heading {
                            level,
                            spans: std::mem::take(&mut spans),
                        });
                        out.append(&mut pictures);
                    }
                }
                TagEnd::BlockQuote(_) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        true,
                    );
                    quotes = quotes.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    if let Some(text) = code.take() {
                        out.push(Block::Code {
                            depth: depth(&lists, quotes),
                            text,
                        });
                    }
                }
                TagEnd::List(_) => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                    lists.pop();
                }
                TagEnd::Item | TagEnd::FootnoteDefinition => {
                    flush(
                        &mut out,
                        &mut spans,
                        &mut item,
                        &mut pictures,
                        depth(&lists, quotes),
                        quotes > 0,
                    );
                }
                TagEnd::TableHead => in_head = false,
                TagEnd::TableCell => {
                    if let Some((rows, _)) = table.as_mut()
                        && let Some(row) = rows.last_mut()
                    {
                        row.push(std::mem::take(&mut spans));
                    }
                }
                TagEnd::Table => {
                    if let Some((rows, header)) = table.take() {
                        let rows: Vec<_> = rows.into_iter().filter(|r| !r.is_empty()).collect();
                        out.push(Block::Table { rows, header });
                        out.append(&mut pictures);
                    }
                }
                TagEnd::Emphasis => look.italic = look.italic.saturating_sub(1),
                TagEnd::Strong => look.bold = look.bold.saturating_sub(1),
                TagEnd::Strikethrough => look.strike = look.strike.saturating_sub(1),
                TagEnd::Link => {
                    look.link.pop();
                }
                TagEnd::Image => {
                    if let Some((source, alt)) = picture.take() {
                        pictures.push(Block::Picture { source, alt });
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if let Some(c) = code.as_mut() {
                    c.push_str(&t);
                } else if let Some((_, alt)) = picture.as_mut() {
                    alt.push_str(&t);
                } else {
                    push(&mut spans, &look, &t, false);
                }
            }
            Event::Code(t) => push(&mut spans, &look, &t, true),
            Event::InlineMath(t) | Event::DisplayMath(t) => push(&mut spans, &look, &t, true),
            Event::Html(t) | Event::InlineHtml(t) => {
                if let Some(c) = code.as_mut() {
                    c.push_str(&t);
                }
            }
            Event::FootnoteReference(label) => {
                push(&mut spans, &look, &format!("[{label}]"), false);
            }
            Event::SoftBreak => push(&mut spans, &look, " ", false),
            Event::HardBreak => push(&mut spans, &look, "\n", false),
            Event::Rule => {
                flush(
                    &mut out,
                    &mut spans,
                    &mut item,
                    &mut pictures,
                    depth(&lists, quotes),
                    quotes > 0,
                );
                out.push(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                if let Some(m) = item.as_mut() {
                    *m = if done { "☑" } else { "☐" }.to_string();
                }
            }
        }
    }
    let _ = in_head;
    flush(&mut out, &mut spans, &mut item, &mut pictures, 0, false);
    out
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
}
