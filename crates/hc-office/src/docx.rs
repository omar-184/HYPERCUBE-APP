//! Word files (.docx): shown as pages, and edited as Markdown text.
//!
//! Opening a file turns each paragraph and table of the body into a block
//! of Markdown (headings, lists, bold, italic, links, simple tables).
//! Anything the editor does not understand (pictures, charts, equations,
//! fields, tracked changes, complex tables) becomes a line like
//! `[[keep 3: picture]]` and is written back exactly as it was.
//!
//! Saving matches the edited Markdown against the old blocks: blocks that
//! did not change are written back byte for byte (with every font, colour
//! and spacing they had); changed blocks are written fresh, taking the
//! paragraph and character settings of the block they replace. Every part
//! of the package other than the body is kept, apart from what new
//! headings, lists, links and pictures need.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use hc_core::flow::{Block, Span};
use roxmltree::Node;

use crate::markdown;
use crate::package::{Package, escape, resolve};
use crate::{OfficeError, Result};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// What a block of the body is.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Para,
    Table,
    /// Kept as it is; the text says what it holds.
    Kept(&'static str),
    /// Not shown at all (bookmarks and the like between paragraphs).
    Silent,
}

/// A child element of a property list: its name and its XML.
type Prop = (String, String);

#[derive(Debug, Clone)]
struct Unit {
    kind: Kind,
    /// Its bytes in the document part.
    range: Range<usize>,
    /// The Markdown it is shown as (one block).
    markdown: String,
    /// What the pages show for it.
    preview: Vec<Block>,
    /// Paragraph settings, child by child.
    ppr: Vec<Prop>,
    /// Character settings of its first run, child by child.
    rpr: Vec<Prop>,
    /// Each run's text and character settings, for a paragraph: a changed
    /// paragraph takes each piece's look from the old text around it.
    looks: Vec<(String, Vec<Prop>)>,
    /// For a list item: numbering id, level, numbered (not bullets).
    list: Option<(String, u8, bool)>,
    /// Table settings, for a table.
    tblpr: Option<String>,
}

/// An open Word file.
#[derive(Debug, Clone)]
pub struct Docx {
    pkg: Package,
    part: String,
    xml: String,
    /// The document part up to the first body child, and from the body's
    /// own settings (`sectPr`) on.
    head: Range<usize>,
    tail: Range<usize>,
    units: Vec<Unit>,
}

fn is_w(n: &Node, name: &str) -> bool {
    n.has_tag_name((W, name))
}

fn wattr<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute((W, name))
}

fn child<'a, 'i>(n: &Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is_w(c, name))
}

/// Whether an on/off setting (`<w:b/>`, `<w:b w:val="0"/>`) is on.
fn on(n: Option<Node>) -> bool {
    n.is_some_and(|n| !matches!(wattr(&n, "val"), Some("0" | "false" | "off" | "none")))
}

fn reads_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

pub(crate) fn has_rtl(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// Escapes text so Markdown shows it as written.
fn md_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '~' | '|' | '&' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Stops a paragraph's first characters from reading as a list or a rule.
fn guard_start(md: String) -> String {
    let t = md.trim_start();
    let starts_list = t.starts_with("- ")
        || t.starts_with("+ ")
        || t == "-"
        || t.starts_with("---")
        || t.starts_with("===")
        || {
            let digits = t.chars().take_while(char::is_ascii_digit).count();
            digits > 0 && matches!(t[digits..].chars().next(), Some('.' | ')'))
        };
    if starts_list {
        let lead = md.len() - t.len();
        let first = t.chars().next().unwrap_or(' ');
        if first.is_ascii_digit() {
            let digits = t.chars().take_while(char::is_ascii_digit).count();
            return format!("{}{}\\{}", &md[..lead], &t[..digits], &t[digits..]);
        }
        return format!("{}\\{t}", &md[..lead]);
    }
    md
}

/// Markdown for spans: bold, italic, strike and links marked, the rest
/// escaped. Spaces stay outside the marks so they still count as marks.
fn spans_markdown(spans: &[Span]) -> String {
    let mut out = String::new();
    for s in spans {
        if s.text.is_empty() {
            continue;
        }
        let text = s.text.replace('\n', "\\\n");
        let lead = text.len() - text.trim_start().len();
        let trail = text.len() - text.trim_end().len();
        let core = text.trim();
        if core.is_empty() {
            out.push_str(&text);
            continue;
        }
        let mut inner = md_escape(core).replace("\\\\\n", "\\\n");
        if s.strike {
            inner = format!("~~{inner}~~");
        }
        if s.italic {
            inner = format!("*{inner}*");
        }
        if s.bold {
            inner = format!("**{inner}**");
        }
        if let Some(link) = &s.link {
            inner = format!(
                "[{inner}]({})",
                link.replace(' ', "%20").replace(')', "%29")
            );
        }
        out.push_str(&text[..lead]);
        out.push_str(&inner);
        out.push_str(&text[text.len() - trail..]);
    }
    out
}

/// The props of a property element, child by child.
fn props(n: Option<Node>, xml: &str) -> Vec<Prop> {
    n.map(|n| {
        n.children()
            .filter(|c| c.is_element())
            .map(|c| (c.tag_name().name().to_string(), xml[c.range()].to_string()))
            .collect()
    })
    .unwrap_or_default()
}

/// Paragraph settings in the order Word expects them.
const PPR_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];

/// Character settings in the order Word expects them.
const RPR_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];

/// Writes a property element from its children, after dropping `remove`
/// and adding `add`, in schema order.
fn build_props(
    tag: &str,
    base: &[Prop],
    remove: &[&str],
    add: Vec<Prop>,
    order: &[&str],
) -> String {
    let mut all: Vec<Prop> = base
        .iter()
        .filter(|(n, _)| !remove.contains(&n.as_str()) && !add.iter().any(|(a, _)| a == n))
        .cloned()
        .collect();
    all.extend(add);
    let rank = |n: &str| order.iter().position(|o| *o == n).unwrap_or(order.len());
    all.sort_by_key(|(n, _)| rank(n));
    if all.is_empty() {
        return String::new();
    }
    let inner: String = all.into_iter().map(|(_, x)| x).collect();
    format!("<w:{tag}>{inner}</w:{tag}>")
}

fn prop(name: &str, xml: impl Into<String>) -> Prop {
    (name.to_string(), xml.into())
}

/// Reads the runs of a paragraph (or hyperlink, or inserted text) into
/// spans; `link` is the address of an enclosing hyperlink.
fn runs(n: Node, rels: &HashMap<String, String>, link: Option<&str>, out: &mut Vec<Span>) {
    for c in n.children().filter(|c| c.is_element()) {
        if is_w(&c, "r") {
            let rpr = child(&c, "rPr");
            let get = |name| rpr.and_then(|p| child(&p, name));
            let bold = on(get("b")) || on(get("bCs"));
            let italic = on(get("i")) || on(get("iCs"));
            let strike = on(get("strike")) || on(get("dstrike"));
            let mut text = String::new();
            for t in c.children().filter(|t| t.is_element()) {
                match t.tag_name().name() {
                    "t" => text.push_str(t.text().unwrap_or_default()),
                    "tab" | "ptab" => text.push('\t'),
                    "br" | "cr" => text.push('\n'),
                    "noBreakHyphen" => text.push('-'),
                    "softHyphen" => {}
                    _ => {}
                }
            }
            let span = Span {
                text,
                bold,
                italic,
                mono: false,
                strike,
                link: link.map(str::to_string),
            };
            match out.last_mut() {
                Some(l)
                    if l.bold == span.bold
                        && l.italic == span.italic
                        && l.strike == span.strike
                        && l.link == span.link =>
                {
                    l.text.push_str(&span.text);
                }
                _ => out.push(span),
            }
        } else if is_w(&c, "hyperlink") {
            let target = c
                .attribute((R, "id"))
                .and_then(|id| rels.get(id).cloned())
                .or_else(|| wattr(&c, "anchor").map(|a| format!("#{a}")));
            runs(c, rels, target.as_deref().or(link), out);
        } else if matches!(
            c.tag_name().name(),
            "smartTag" | "customXml" | "ins" | "fldSimple"
        ) {
            runs(c, rels, link, out);
        }
    }
}

/// Each run's text (as [`runs`] reads it) and character settings, in
/// order, through hyperlinks and the like.
fn run_looks(n: Node, xml: &str) -> Vec<(String, Vec<Prop>)> {
    let mut out = Vec::new();
    for c in n.children().filter(|c| c.is_element()) {
        if is_w(&c, "r") {
            let mut text = String::new();
            for t in c.children().filter(|t| t.is_element()) {
                match t.tag_name().name() {
                    "t" => text.push_str(t.text().unwrap_or_default()),
                    "tab" | "ptab" => text.push('\t'),
                    "br" | "cr" => text.push('\n'),
                    "noBreakHyphen" => text.push('-'),
                    _ => {}
                }
            }
            if !text.is_empty() {
                out.push((text, props(child(&c, "rPr"), xml)));
            }
        } else if matches!(
            c.tag_name().name(),
            "hyperlink" | "smartTag" | "customXml" | "ins" | "fldSimple"
        ) {
            out.extend(run_looks(c, xml));
        }
    }
    out
}

/// Splits new spans where the old look under them changes: kept letters
/// keep their own run's look, new letters take the look of the kept
/// letter before them. Gives each piece with the old run's settings.
fn looks_for(spans: &[Span], looks: &[(String, Vec<Prop>)]) -> Vec<(Span, Vec<Prop>)> {
    // The old run of each old letter.
    let old: Vec<(char, usize)> = looks
        .iter()
        .enumerate()
        .flat_map(|(i, (t, _))| t.chars().map(move |c| (c, i)))
        .collect();
    let new: Vec<char> = spans.iter().flat_map(|s| s.text.chars()).collect();
    let mut owner = vec![usize::MAX; new.len()];
    let (n, m) = (old.len(), new.len());
    if n * m <= 4_000_000 {
        // Letters kept, by longest common subsequence.
        let mut len = vec![0u16; (n + 1) * (m + 1)];
        let at = |i: usize, j: usize| i * (m + 1) + j;
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                len[at(i, j)] = if old[i].0 == new[j] {
                    len[at(i + 1, j + 1)].saturating_add(1)
                } else {
                    len[at(i + 1, j)].max(len[at(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if old[i].0 == new[j] {
                owner[j] = old[i].1;
                i += 1;
                j += 1;
            } else if len[at(i + 1, j)] >= len[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        // Too long to compare letter by letter: the kept start and end.
        let mut pre = 0;
        while pre < n && pre < m && old[pre].0 == new[pre] {
            owner[pre] = old[pre].1;
            pre += 1;
        }
        let mut suf = 0;
        while suf < n - pre && suf < m - pre && old[n - 1 - suf].0 == new[m - 1 - suf] {
            owner[m - 1 - suf] = old[n - 1 - suf].1;
            suf += 1;
        }
    }
    // New letters take the look of the kept letter before them (or, at
    // the start, after them).
    let first_kept = owner
        .iter()
        .copied()
        .find(|&o| o != usize::MAX)
        .unwrap_or(0);
    let mut last = first_kept;
    for o in owner.iter_mut() {
        if *o == usize::MAX {
            *o = last;
        } else {
            last = *o;
        }
    }
    let mut out: Vec<(Span, Vec<Prop>)> = Vec::new();
    let mut at = 0;
    for s in spans {
        let mut piece = String::new();
        let mut piece_owner = None;
        for ch in s.text.chars() {
            let o = owner[at];
            at += 1;
            if piece_owner.is_some_and(|p| p != o) {
                let p = piece_owner.unwrap_or(0);
                out.push((
                    Span {
                        text: std::mem::take(&mut piece),
                        ..s.clone()
                    },
                    looks.get(p).map(|l| l.1.clone()).unwrap_or_default(),
                ));
            }
            piece_owner = Some(o);
            piece.push(ch);
        }
        if !piece.is_empty() {
            let p = piece_owner.unwrap_or(0);
            out.push((
                Span {
                    text: piece,
                    ..s.clone()
                },
                looks.get(p).map(|l| l.1.clone()).unwrap_or_default(),
            ));
        }
    }
    out
}

/// What, if anything, makes a paragraph too rich to edit as text.
fn too_rich(p: Node) -> Option<&'static str> {
    for d in p.descendants().filter(|d| d.is_element()) {
        let name = d.tag_name().name();
        let what = match name {
            "drawing" | "pict" | "object" => "picture",
            "AlternateContent" => "picture",
            "oMath" | "oMathPara" => "equation",
            "fldChar" | "fldSimple" | "instrText" => "field",
            "sdt" => "content control",
            "ins" | "del" | "moveFrom" | "moveTo" | "rPrChange" | "pPrChange" => "tracked change",
            "commentReference" | "footnoteReference" | "endnoteReference" => "note",
            "sym" | "ruby" => "symbol",
            "br" if d.attribute((W, "type")) == Some("page") => "page break",
            "lastRenderedPageBreak" => continue,
            _ => continue,
        };
        return Some(what);
    }
    None
}

impl Docx {
    /// Opens a Word file from its bytes.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let pkg = Package::read(bytes)?;
        let part = pkg
            .rels("")
            .into_iter()
            .find(|r| r.kind.ends_with("/officeDocument"))
            .map(|r| resolve("", &r.target))
            .unwrap_or_else(|| "word/document.xml".into());
        let xml = pkg
            .text(&part)
            .ok_or_else(|| OfficeError("this is not a Word file".into()))?;
        let mut d = Self {
            pkg,
            part,
            xml,
            head: 0..0,
            tail: 0..0,
            units: Vec::new(),
        };
        d.read()?;
        Ok(d)
    }

    /// A new, empty Word file (A4).
    pub fn blank() -> Self {
        let mut pkg = Package::default();
        pkg.set(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#
                .to_vec(),
        );
        pkg.set(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#
                .to_vec(),
        );
        pkg.set(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#
                .to_vec(),
        );
        pkg.set(
            "word/styles.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Arial"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style></w:styles>"#
                .to_vec(),
        );
        pkg.set(
            "word/document.xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
                .to_vec(),
        );
        Self::open(&pkg.write().unwrap_or_default()).unwrap_or_else(|_| Self {
            pkg,
            part: "word/document.xml".into(),
            xml: String::new(),
            head: 0..0,
            tail: 0..0,
            units: Vec::new(),
        })
    }

    fn rel_map(&self) -> HashMap<String, String> {
        self.pkg
            .rels(&self.part)
            .into_iter()
            .map(|r| {
                let target = if r.external {
                    r.target
                } else {
                    resolve(&self.part, &r.target)
                };
                (r.id, target)
            })
            .collect()
    }

    /// Style ids of heading styles, with their level.
    fn heading_styles(&self) -> HashMap<String, u8> {
        let mut out = HashMap::new();
        let Some(xml) = self.pkg.text("word/styles.xml") else {
            return out;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            return out;
        };
        for s in doc.descendants().filter(|n| is_w(n, "style")) {
            let (Some(id), Some(name)) = (
                wattr(&s, "styleId"),
                child(&s, "name").and_then(|n| wattr(&n, "val")),
            ) else {
                continue;
            };
            let name = name.to_lowercase();
            let level = if name == "title" {
                Some(1)
            } else {
                name.strip_prefix("heading ")
                    .and_then(|l| l.trim().parse::<u8>().ok())
            };
            if let Some(l) = level.filter(|l| (1..=6).contains(l)) {
                out.insert(id.to_string(), l);
            }
        }
        out
    }

    /// Lists given by paragraph styles (like "List Bullet"): style id to
    /// numbering id and level, following `basedOn`.
    fn style_lists(&self) -> HashMap<String, (String, u8)> {
        let mut out = HashMap::new();
        let Some(xml) = self.pkg.text("word/styles.xml") else {
            return out;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            return out;
        };
        // Each style's own list (numbering id, level) and the style it is based on.
        type Own = (Option<(String, u8)>, Option<String>);
        let mut own: HashMap<String, Own> = HashMap::new();
        for s in doc.descendants().filter(|n| is_w(n, "style")) {
            let Some(id) = wattr(&s, "styleId") else {
                continue;
            };
            let num = child(&s, "pPr")
                .and_then(|p| child(&p, "numPr"))
                .and_then(|n| {
                    let id = child(&n, "numId").and_then(|i| wattr(&i, "val"))?;
                    let lvl = child(&n, "ilvl")
                        .and_then(|i| wattr(&i, "val"))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    Some((id.to_string(), lvl))
                });
            let based = child(&s, "basedOn")
                .and_then(|b| wattr(&b, "val"))
                .map(str::to_string);
            own.insert(id.to_string(), (num, based));
        }
        for id in own.keys() {
            let mut at = Some(id.clone());
            for _ in 0..8 {
                let Some(cur) = at.take() else { break };
                match own.get(&cur) {
                    Some((Some(num), _)) => {
                        if num.0 != "0" {
                            out.insert(id.clone(), num.clone());
                        }
                        break;
                    }
                    Some((None, based)) => at = based.clone(),
                    None => break,
                }
            }
        }
        out
    }

    /// Whether each numbering id counts (true) or uses bullets, by level.
    fn numbering(&self) -> HashMap<(String, u8), bool> {
        let mut out = HashMap::new();
        let Some(xml) = self.pkg.text("word/numbering.xml") else {
            return out;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            return out;
        };
        let mut abstracts: HashMap<String, Vec<(u8, bool)>> = HashMap::new();
        for a in doc.descendants().filter(|n| is_w(n, "abstractNum")) {
            let id = wattr(&a, "abstractNumId").unwrap_or_default().to_string();
            let levels = a
                .children()
                .filter(|l| is_w(l, "lvl"))
                .map(|l| {
                    let level = wattr(&l, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let fmt = child(&l, "numFmt").and_then(|f| wattr(&f, "val"));
                    (level, !matches!(fmt, Some("bullet" | "none") | None))
                })
                .collect();
            abstracts.insert(id, levels);
        }
        for n in doc.descendants().filter(|n| is_w(n, "num")) {
            let id = wattr(&n, "numId").unwrap_or_default().to_string();
            let Some(abs) = child(&n, "abstractNumId").and_then(|a| wattr(&a, "val")) else {
                continue;
            };
            for &(level, ordered) in abstracts.get(abs).map(Vec::as_slice).unwrap_or(&[]) {
                out.insert((id.clone(), level), ordered);
            }
        }
        out
    }

    fn read(&mut self) -> Result<()> {
        let xml = self.xml.clone();
        let doc = roxmltree::Document::parse(&xml)
            .map_err(|e| OfficeError(format!("the document part is damaged: {e}")))?;
        let body = doc
            .root_element()
            .children()
            .find(|n| is_w(n, "body"))
            .ok_or_else(|| OfficeError("the document has no body".into()))?;
        let rels = self.rel_map();
        let headings = self.heading_styles();
        let numbering = self.numbering();
        let style_lists = self.style_lists();
        let children: Vec<Node> = body.children().filter(|c| c.is_element()).collect();
        let body_start = xml[..body.range().end]
            .rfind("</w:body>")
            .map(|_| ())
            .and_then(|_| children.first().map(|c| c.range().start))
            .unwrap_or_else(|| {
                // An empty body: everything before `</w:body>` is the head.
                xml.rfind("</w:body>").unwrap_or(xml.len())
            });
        let mut tail_start = xml.rfind("</w:body>").unwrap_or(xml.len());
        let mut units = Vec::new();
        let mut kept = 0;
        let mut prev_level: Option<u8> = None;
        for c in &children {
            if is_w(c, "sectPr") {
                tail_start = c.range().start;
                break;
            }
            let unit = if is_w(c, "p") {
                if let Some(what) = too_rich(*c) {
                    kept += 1;
                    self.kept_unit(*c, what, kept, &rels)
                } else {
                    let mut spans = Vec::new();
                    runs(*c, &rels, None, &mut spans);
                    let ppr = child(c, "pPr");
                    let style = ppr
                        .and_then(|p| child(&p, "pStyle"))
                        .and_then(|s| wattr(&s, "val"));
                    let level = style.and_then(|s| headings.get(s).copied());
                    let own = ppr.and_then(|p| child(&p, "numPr")).map(|n| {
                        let id = child(&n, "numId").and_then(|i| wattr(&i, "val"));
                        let lvl = child(&n, "ilvl")
                            .and_then(|i| wattr(&i, "val"))
                            .and_then(|v| v.parse::<u8>().ok());
                        (id.map(str::to_string), lvl)
                    });
                    let from_style = style.and_then(|s| style_lists.get(s));
                    // The paragraph's own numbering wins; a style gives the
                    // rest; numbering id 0 means "no list".
                    let id = own
                        .as_ref()
                        .and_then(|(id, _)| id.clone())
                        .or_else(|| from_style.map(|(id, _)| id.clone()));
                    let lvl = own
                        .as_ref()
                        .and_then(|(_, l)| *l)
                        .or_else(|| from_style.map(|(_, l)| *l))
                        .unwrap_or(0);
                    let list = id.filter(|id| id != "0").map(|id| {
                        let ordered = numbering.get(&(id.clone(), lvl)).copied().unwrap_or(false);
                        (id, lvl, ordered)
                    });
                    let first_rpr = c
                        .descendants()
                        .find(|r| is_w(r, "r"))
                        .and_then(|r| child(&r, "rPr"));
                    let text = spans_markdown(&spans);
                    let (markdown, preview) = if let Some(l) = level {
                        let md = if text.trim().is_empty() {
                            "&nbsp;".to_string()
                        } else {
                            format!("{} {}", "#".repeat(usize::from(l)), text.trim())
                        };
                        (
                            md,
                            Block::Heading {
                                level: l,
                                spans: spans.clone(),
                            },
                        )
                    } else if let Some((_, lvl, ordered)) = &list {
                        // A level deeper than the last item's would make
                        // Markdown read a code block.
                        let lvl = (*lvl).min(prev_level.map_or(0, |p| p + 1));
                        let marker = if *ordered { "1." } else { "-" };
                        let md =
                            format!("{}{marker} {}", "   ".repeat(usize::from(lvl)), text.trim());
                        (
                            md,
                            Block::Item {
                                depth: lvl + 1,
                                // Numbers are filled in below, once the items are counted.
                                marker: "•".into(),
                                spans: spans.clone(),
                            },
                        )
                    } else if text.trim().is_empty() {
                        (
                            "&nbsp;".to_string(),
                            Block::Paragraph {
                                depth: 0,
                                quote: false,
                                spans: vec![Span::plain("\u{a0}")],
                            },
                        )
                    } else {
                        (
                            guard_start(text),
                            Block::Paragraph {
                                depth: 0,
                                quote: false,
                                spans: spans.clone(),
                            },
                        )
                    };
                    prev_level = list.as_ref().map(|l| l.1);
                    Unit {
                        kind: Kind::Para,
                        range: c.range(),
                        markdown,
                        preview: vec![preview],
                        ppr: props(ppr, &xml),
                        rpr: props(first_rpr, &xml),
                        looks: run_looks(*c, &xml),
                        list,
                        tblpr: None,
                    }
                }
            } else if is_w(c, "tbl") {
                prev_level = None;
                match self.table_unit(*c, &rels) {
                    Some(u) => u,
                    None => {
                        kept += 1;
                        self.kept_unit(*c, "table", kept, &rels)
                    }
                }
            } else if c.tag_name().name() == "sdt" {
                prev_level = None;
                kept += 1;
                self.kept_unit(*c, "content control", kept, &rels)
            } else {
                Unit {
                    kind: Kind::Silent,
                    range: c.range(),
                    markdown: String::new(),
                    preview: Vec::new(),
                    ppr: Vec::new(),
                    rpr: Vec::new(),
                    looks: Vec::new(),
                    list: None,
                    tblpr: None,
                }
            };
            units.push(unit);
        }
        // Number ordered items for the pages: each run of items counts up.
        let mut counters = [0u32; 10];
        for u in &mut units {
            match (&u.list, u.preview.first_mut()) {
                (Some((_, lvl, ordered)), Some(Block::Item { marker, .. })) => {
                    let l = usize::from((*lvl).min(9));
                    counters[l] += 1;
                    counters.iter_mut().skip(l + 1).for_each(|c| *c = 0);
                    if *ordered {
                        *marker = format!("{}.", counters[l]);
                    }
                }
                _ if u.kind != Kind::Silent => counters = [0; 10],
                _ => {}
            }
        }
        self.head = 0..body_start;
        self.tail = tail_start..xml.len();
        self.units = units;
        Ok(())
    }

    fn kept_unit(
        &self,
        n: Node,
        what: &'static str,
        number: usize,
        rels: &HashMap<String, String>,
    ) -> Unit {
        let mut preview = Vec::new();
        let mut spans = Vec::new();
        runs(n, rels, None, &mut spans);
        if is_w(&n, "tbl") {
            preview.push(self.table_preview(n, rels));
        } else if spans.iter().any(|s| !s.text.trim().is_empty()) {
            preview.push(Block::Paragraph {
                depth: 0,
                quote: false,
                spans,
            });
        }
        for blip in n.descendants().filter(|d| d.has_tag_name((A, "blip"))) {
            if let Some(target) = blip.attribute((R, "embed")).and_then(|id| rels.get(id)) {
                preview.push(Block::Picture {
                    source: format!("package:{target}"),
                    alt: what.into(),
                });
            }
        }
        if preview.is_empty() {
            preview.push(Block::Paragraph {
                depth: 0,
                quote: false,
                spans: vec![Span {
                    text: format!("[{what}]"),
                    italic: true,
                    ..Span::default()
                }],
            });
        }
        Unit {
            kind: Kind::Kept(what),
            range: n.range(),
            markdown: format!("[[keep {number}: {what}]]"),
            preview,
            ppr: Vec::new(),
            rpr: Vec::new(),
            looks: Vec::new(),
            list: None,
            tblpr: None,
        }
    }

    fn cell_spans(cell: Node, rels: &HashMap<String, String>) -> Vec<Span> {
        let mut spans = Vec::new();
        for (i, p) in cell.children().filter(|p| is_w(p, "p")).enumerate() {
            if i > 0 {
                spans.push(Span::plain(" "));
            }
            runs(p, rels, None, &mut spans);
        }
        spans
    }

    fn table_preview(&self, t: Node, rels: &HashMap<String, String>) -> Block {
        let rows = t
            .children()
            .filter(|r| is_w(r, "tr"))
            .map(|r| {
                r.children()
                    .filter(|c| is_w(c, "tc"))
                    .map(|c| Self::cell_spans(c, rels))
                    .collect()
            })
            .collect();
        Block::Table { rows, header: true }
    }

    /// A table that is a plain grid of one-paragraph cells, as Markdown.
    fn table_unit(&self, t: Node, rels: &HashMap<String, String>) -> Option<Unit> {
        let rows: Vec<Node> = t.children().filter(|r| is_w(r, "tr")).collect();
        let cols = rows.first()?.children().filter(|c| is_w(c, "tc")).count();
        for r in &rows {
            let cells: Vec<Node> = r.children().filter(|c| is_w(c, "tc")).collect();
            if cells.len() != cols {
                return None;
            }
            for c in cells {
                if c.children().filter(|p| is_w(p, "p")).count() != 1
                    || c.children().any(|k| is_w(&k, "tbl"))
                    || too_rich(c).is_some()
                {
                    return None;
                }
                if let Some(pr) = child(&c, "tcPr")
                    && (child(&pr, "gridSpan").is_some() || child(&pr, "vMerge").is_some())
                {
                    return None;
                }
            }
        }
        if cols == 0 {
            return None;
        }
        let mut md = String::new();
        for (i, r) in rows.iter().enumerate() {
            let cells: Vec<String> = r
                .children()
                .filter(|c| is_w(c, "tc"))
                .map(|c| {
                    let text = spans_markdown(&Self::cell_spans(c, rels)).replace('\n', " ");
                    if text.trim().is_empty() {
                        " ".to_string()
                    } else {
                        text.trim().to_string()
                    }
                })
                .collect();
            md.push_str(&format!("| {} |\n", cells.join(" | ")));
            if i == 0 {
                md.push_str(&format!("|{}\n", " --- |".repeat(cols)));
            }
        }
        if rows.len() == 1 {
            // Markdown tables need a header row: an empty one keeps the
            // single row as the body.
        }
        let tblpr = child(&t, "tblPr").map(|p| self.xml[p.range()].to_string());
        let first_rpr = t
            .descendants()
            .find(|r| is_w(r, "r"))
            .and_then(|r| child(&r, "rPr"));
        Some(Unit {
            kind: Kind::Table,
            range: t.range(),
            markdown: md.trim_end().to_string(),
            preview: vec![self.table_preview(t, rels)],
            ppr: Vec::new(),
            rpr: props(first_rpr, &self.xml),
            looks: Vec::new(),
            list: None,
            tblpr,
        })
    }

    /// The file as Markdown, for the editor.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        let mut last_list = false;
        for u in self.units.iter().filter(|u| u.kind != Kind::Silent) {
            let list = u.list.is_some();
            if !out.is_empty() {
                out.push_str(if list && last_list { "\n" } else { "\n\n" });
            }
            out.push_str(&u.markdown);
            last_list = list;
        }
        out.push('\n');
        out
    }

    /// What the pages show. Pictures inside the file are written into
    /// `media` so the page layout can find them.
    pub fn blocks(&self, media: Option<&Path>) -> Vec<Block> {
        let mut out = Vec::new();
        for u in &self.units {
            for b in &u.preview {
                match b {
                    Block::Picture { source, alt } => {
                        let Some(part) = source.strip_prefix("package:") else {
                            out.push(b.clone());
                            continue;
                        };
                        let file = media.and_then(|dir| {
                            let data = self.pkg.get(part)?;
                            let name = part.replace('/', "_");
                            let path = dir.join(name);
                            std::fs::create_dir_all(dir).ok()?;
                            std::fs::write(&path, data).ok()?;
                            Some(path)
                        });
                        out.push(Block::Picture {
                            source: file
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            alt: alt.clone(),
                        });
                    }
                    b => out.push(b.clone()),
                }
            }
        }
        out
    }

    /// The text of the file, a paragraph a line.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for b in self.blocks(None) {
            let line = match &b {
                Block::Heading { spans, .. }
                | Block::Paragraph { spans, .. }
                | Block::Item { spans, .. } => hc_core::flow::text_of(spans),
                Block::Table { rows, .. } => rows
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|c| hc_core::flow::text_of(c))
                            .collect::<Vec<_>>()
                            .join("\t")
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Block::Code { text, .. } => text.clone(),
                Block::Picture { .. } | Block::Rule => continue,
            };
            out.push_str(line.trim_end_matches('\u{a0}'));
            out.push('\n');
        }
        out
    }

    /// The page size and margin of the file, in points: width, height,
    /// smallest margin.
    pub fn page(&self) -> Option<(f32, f32, f32)> {
        let doc = roxmltree::Document::parse(&self.xml).ok()?;
        let sect = doc.descendants().rfind(|n| is_w(n, "sectPr"))?;
        let size = child(&sect, "pgSz")?;
        let tw = |n: &Node, a: &str| {
            wattr(n, a)
                .and_then(|v| v.parse::<f32>().ok())
                .map(|v| v / 20.0)
        };
        let (w, h) = (tw(&size, "w")?, tw(&size, "h")?);
        let margin = child(&sect, "pgMar")
            .and_then(|m| {
                ["left", "right", "top"]
                    .iter()
                    .filter_map(|a| tw(&m, a))
                    .reduce(f32::min)
            })
            .unwrap_or(72.0);
        Some((w, h, margin.clamp(18.0, 144.0)))
    }

    /// A Word file with the body written from `md` (an edited copy of
    /// [`Docx::markdown`]). Pictures added in the text are read from
    /// `base` (the folder of the file).
    pub fn with_markdown(&self, md: &str, base: Option<&Path>) -> Result<Vec<u8>> {
        self.with_markdown_and(md, base, HashMap::new())
    }

    /// Like [`Docx::with_markdown`], with pictures that are in no file: the
    /// data by the link used in the text, and the width in points.
    pub(crate) fn with_markdown_and(
        &self,
        md: &str,
        base: Option<&Path>,
        given: HashMap<String, (Vec<u8>, f32)>,
    ) -> Result<Vec<u8>> {
        let new = markdown::units(md);
        let new_text: Vec<String> = new
            .iter()
            .map(|(_, r)| md[r.clone()].trim().to_string())
            .collect();
        let shown: Vec<usize> = (0..self.units.len())
            .filter(|&i| self.units[i].kind != Kind::Silent)
            .collect();
        let old_text: Vec<String> = shown
            .iter()
            .map(|&i| self.units[i].markdown.trim().to_string())
            .collect();
        let steps = align(&old_text, &new_text);

        let mut w = Writer {
            pkg: self.pkg.clone(),
            part: self.part.clone(),
            base: base.map(Path::to_path_buf),
            given,
            heading_ids: self.heading_styles(),
            numbering: self.numbering(),
            bullet_id: None,
            ordered_id: None,
            next_picture: 1000,
            needs: Vec::new(),
        };
        let mut body = String::new();
        // Old blocks not shown (bookmarks and the like) stay where they were.
        let mut next_old = 0;
        let silent_before = |upto: usize, body: &mut String, next_old: &mut usize| {
            while *next_old < upto {
                if self.units[*next_old].kind == Kind::Silent {
                    body.push_str(&self.xml[self.units[*next_old].range.clone()]);
                }
                *next_old += 1;
            }
        };
        // Old blocks dropped in a gap lend their settings to new ones there.
        let mut gap_old: Vec<usize> = Vec::new();
        let mut gap_new: Vec<usize> = Vec::new();
        let flush_gap = |gap_old: &mut Vec<usize>,
                         gap_new: &mut Vec<usize>,
                         body: &mut String,
                         w: &mut Writer|
         -> Result<()> {
            for (k, &j) in gap_new.iter().enumerate() {
                let text = &new_text[j];
                // A kept line moved somewhere else.
                if let Some(u) = self
                    .units
                    .iter()
                    .find(|u| matches!(u.kind, Kind::Kept(_)) && u.markdown == *text)
                {
                    body.push_str(&self.xml[u.range.clone()]);
                    continue;
                }
                let like = gap_old.get(k).map(|&o| &self.units[shown[o]]);
                body.push_str(&w.block(&new[j].0, like)?);
            }
            gap_old.clear();
            gap_new.clear();
            Ok(())
        };
        for step in steps {
            match step {
                Step::Same(o, _) => {
                    flush_gap(&mut gap_old, &mut gap_new, &mut body, &mut w)?;
                    silent_before(shown[o], &mut body, &mut next_old);
                    next_old = shown[o] + 1;
                    body.push_str(&self.xml[self.units[shown[o]].range.clone()]);
                }
                Step::Old(o) => {
                    silent_before(shown[o], &mut body, &mut next_old);
                    next_old = shown[o] + 1;
                    gap_old.push(o);
                }
                Step::New(j) => gap_new.push(j),
            }
        }
        flush_gap(&mut gap_old, &mut gap_new, &mut body, &mut w)?;
        silent_before(self.units.len(), &mut body, &mut next_old);

        let mut head = self.xml[self.head.clone()].to_string();
        for (prefix, uri) in std::mem::take(&mut w.needs) {
            head = declare(&head, prefix, uri);
        }
        let xml = format!("{head}{body}{}", &self.xml[self.tail.clone()]);
        // A body must end with a paragraph before its settings for Word.
        let mut pkg = w.pkg;
        pkg.set(&self.part, xml.into_bytes());
        pkg.write()
    }
}

/// Adds a namespace declaration to the document's root element if it is
/// missing.
fn declare(head: &str, prefix: &str, uri: &str) -> String {
    let attr = format!("xmlns:{prefix}=");
    let Some(root) = head.find("<w:document") else {
        return head.to_string();
    };
    let end = head[root..].find('>').map_or(head.len(), |e| root + e);
    if head[root..end].contains(&attr) {
        return head.to_string();
    }
    format!("{} xmlns:{prefix}=\"{uri}\"{}", &head[..end], &head[end..])
}

/// One step of matching old blocks to new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Same(usize, usize),
    Old(usize),
    New(usize),
}

/// Matches two lists by their longest common run of equal items.
pub(crate) fn align(old: &[String], new: &[String]) -> Vec<Step> {
    let mut pre = 0;
    while pre < old.len() && pre < new.len() && old[pre] == new[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < old.len() - pre
        && suf < new.len() - pre
        && old[old.len() - 1 - suf] == new[new.len() - 1 - suf]
    {
        suf += 1;
    }
    let a = &old[pre..old.len() - suf];
    let b = &new[pre..new.len() - suf];
    let (n, m) = (a.len(), b.len());
    let mut table = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if a[i] == b[j] {
                table[at(i + 1, j + 1)] + 1
            } else {
                table[at(i + 1, j)].max(table[at(i, j + 1)])
            };
        }
    }
    let mut steps: Vec<Step> = (0..pre).map(|i| Step::Same(i, i)).collect();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            steps.push(Step::Same(pre + i, pre + j));
            i += 1;
            j += 1;
        } else if j < m && (i == n || table[at(i, j + 1)] >= table[at(i + 1, j)]) {
            steps.push(Step::New(pre + j));
            j += 1;
        } else {
            steps.push(Step::Old(pre + i));
            i += 1;
        }
    }
    for k in 0..suf {
        steps.push(Step::Same(old.len() - suf + k, new.len() - suf + k));
    }
    steps
}

/// Writes new blocks as Word XML, adding to the package what they need.
struct Writer {
    pkg: Package,
    part: String,
    base: Option<PathBuf>,
    /// Pictures that are in no file, by their link, with their width.
    given: HashMap<String, (Vec<u8>, f32)>,
    heading_ids: HashMap<String, u8>,
    numbering: HashMap<(String, u8), bool>,
    bullet_id: Option<String>,
    ordered_id: Option<String>,
    next_picture: u32,
    /// Namespace prefixes the new XML uses.
    needs: Vec<(&'static str, &'static str)>,
}

impl Writer {
    fn need(&mut self, prefix: &'static str, uri: &'static str) {
        if !self.needs.iter().any(|(p, _)| *p == prefix) {
            self.needs.push((prefix, uri));
        }
    }

    fn block(&mut self, block: &Block, like: Option<&Unit>) -> Result<String> {
        let like_para = like.filter(|u| u.kind == Kind::Para);
        let rpr_base: Vec<Prop> = like.map(|u| u.rpr.clone()).unwrap_or_default();
        Ok(match block {
            Block::Heading { level, spans } => {
                let id = self.heading_style(*level);
                let rtl = reads_rtl(&hc_core::flow::text_of(spans));
                let base: Vec<Prop> = like_para
                    .filter(|u| u.ppr.iter().any(|(n, x)| n == "pStyle" && x.contains(&format!("\"{id}\""))))
                    .map(|u| u.ppr.clone())
                    .unwrap_or_default();
                let mut add = vec![prop("pStyle", format!("<w:pStyle w:val=\"{id}\"/>"))];
                if rtl {
                    add.push(prop("bidi", "<w:bidi/>"));
                }
                let ppr = build_props("pPr", &base, &["numPr"], add, PPR_ORDER);
                format!("<w:p>{ppr}{}</w:p>", self.para_runs(spans, like, &rpr_base)?)
            }
            Block::Paragraph { depth, quote, spans } => {
                let text = hc_core::flow::text_of(spans);
                let blank = text.trim_matches(|c: char| c.is_whitespace()).is_empty();
                let base: Vec<Prop> = like_para
                    .filter(|u| u.list.is_none())
                    .map(|u| u.ppr.clone())
                    .unwrap_or_default();
                let mut add = Vec::new();
                if reads_rtl(&text) {
                    add.push(prop("bidi", "<w:bidi/>"));
                }
                if *quote || *depth > 0 {
                    let at = 720 * u32::from((*depth).max(1));
                    add.push(prop("ind", format!("<w:ind w:start=\"{at}\" w:left=\"{at}\"/>")));
                }
                let remove: &[&str] = if base.iter().any(|(n, x)| n == "pStyle" && self.is_heading_prop(x)) {
                    &["pStyle", "numPr"]
                } else {
                    &["numPr"]
                };
                let ppr = build_props("pPr", &base, remove, add, PPR_ORDER);
                let runs = if blank {
                    String::new()
                } else {
                    self.para_runs(spans, like, &rpr_base)?
                };
                format!("<w:p>{ppr}{runs}</w:p>")
            }
            Block::Item {
                depth,
                marker,
                spans,
            } => {
                let ordered = marker.chars().next().is_some_and(|c| c.is_ascii_digit());
                let level = depth.saturating_sub(1).min(8);
                let num = match like_para.and_then(|u| u.list.clone()) {
                    Some((id, _, o)) if o == ordered => id,
                    _ => self.list_id(ordered),
                };
                let base: Vec<Prop> = like_para
                    .filter(|u| u.list.is_some())
                    .map(|u| u.ppr.clone())
                    .unwrap_or_default();
                let mut add = vec![prop(
                    "numPr",
                    format!(
                        "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{num}\"/></w:numPr>"
                    ),
                )];
                if reads_rtl(&hc_core::flow::text_of(spans)) {
                    add.push(prop("bidi", "<w:bidi/>"));
                }
                let ppr = build_props("pPr", &base, &[], add, PPR_ORDER);
                format!("<w:p>{ppr}{}</w:p>", self.para_runs(spans, like, &rpr_base)?)
            }
            Block::Code { text, .. } => {
                let mono = vec![
                    prop(
                        "rFonts",
                        "<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/>",
                    ),
                    prop("sz", "<w:sz w:val=\"20\"/>"),
                ];
                let rpr = build_props("rPr", &[], &[], mono, RPR_ORDER);
                text.trim_end_matches('\n')
                    .split('\n')
                    .map(|line| {
                        format!(
                            "<w:p><w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:r>{rpr}<w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                            escape(line)
                        )
                    })
                    .collect()
            }
            Block::Rule => "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>".to_string(),
            Block::Table { rows, header } => self.table(rows, *header, like, &rpr_base)?,
            Block::Picture { source, alt } => self.picture(source, alt)?,
        })
    }

    fn is_heading_prop(&self, xml: &str) -> bool {
        self.heading_ids
            .keys()
            .any(|id| xml.contains(&format!("\"{id}\"")))
    }

    /// Runs for a changed paragraph: each piece on top of the look of the
    /// old run it replaces (see [`looks_for`]), else of `base`.
    fn para_runs(&mut self, spans: &[Span], like: Option<&Unit>, base: &[Prop]) -> Result<String> {
        let Some(looks) = like.map(|u| &u.looks).filter(|l| !l.is_empty()) else {
            return self.runs(spans, base);
        };
        let mut out = String::new();
        for (span, look) in looks_for(spans, looks) {
            out.push_str(&self.runs(std::slice::from_ref(&span), &look)?);
        }
        Ok(out)
    }

    /// Runs for spans, on top of the character settings in `base`.
    fn runs(&mut self, spans: &[Span], base: &[Prop]) -> Result<String> {
        let mut out = String::new();
        for s in spans {
            if s.text.is_empty() {
                continue;
            }
            let rtl = has_rtl(&s.text);
            let mut add = Vec::new();
            if s.bold {
                add.push(prop("b", "<w:b/>"));
                add.push(prop("bCs", "<w:bCs/>"));
            }
            if s.italic {
                add.push(prop("i", "<w:i/>"));
                add.push(prop("iCs", "<w:iCs/>"));
            }
            if s.strike {
                add.push(prop("strike", "<w:strike/>"));
            }
            if s.mono {
                add.push(prop(
                    "rFonts",
                    "<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:cs=\"Courier New\"/>",
                ));
            }
            if s.link.is_some() {
                add.push(prop("color", "<w:color w:val=\"0563C1\"/>"));
                add.push(prop("u", "<w:u w:val=\"single\"/>"));
            }
            if rtl {
                add.push(prop("rtl", "<w:rtl/>"));
            }
            let remove = [
                "b", "bCs", "i", "iCs", "strike", "dstrike", "u", "rtl", "vanish",
            ];
            let rpr = build_props("rPr", base, &remove, add, RPR_ORDER);
            let mut content = String::new();
            for (k, line) in s.text.split('\n').enumerate() {
                if k > 0 {
                    content.push_str("<w:br/>");
                }
                for (t, piece) in line.split('\t').enumerate() {
                    if t > 0 {
                        content.push_str("<w:tab/>");
                    }
                    if !piece.is_empty() {
                        content.push_str(&format!(
                            "<w:t xml:space=\"preserve\">{}</w:t>",
                            escape(piece)
                        ));
                    }
                }
            }
            let run = format!("<w:r>{rpr}{content}</w:r>");
            match &s.link {
                Some(link) if link.starts_with('#') => out.push_str(&format!(
                    "<w:hyperlink w:anchor=\"{}\">{run}</w:hyperlink>",
                    escape(&link[1..])
                )),
                Some(link) => {
                    let id = self
                        .pkg
                        .add_rel(&self.part, &format!("{REL}/hyperlink"), link, true);
                    self.need("r", R);
                    out.push_str(&format!("<w:hyperlink r:id=\"{id}\">{run}</w:hyperlink>"));
                }
                None => out.push_str(&run),
            }
        }
        Ok(out)
    }

    fn table(
        &mut self,
        rows: &[Vec<Vec<Span>>],
        header: bool,
        like: Option<&Unit>,
        rpr: &[Prop],
    ) -> Result<String> {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let width = 9000 / cols;
        let tblpr = like.and_then(|u| u.tblpr.clone()).unwrap_or_else(|| {
            let line = "w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"A0A0A0\"";
            format!(
                "<w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblBorders><w:top {line}/><w:left {line}/><w:bottom {line}/><w:right {line}/><w:insideH {line}/><w:insideV {line}/></w:tblBorders></w:tblPr>"
            )
        });
        let rtl = rows
            .iter()
            .flatten()
            .find(|c| !hc_core::flow::text_of(c).trim().is_empty())
            .is_some_and(|c| reads_rtl(&hc_core::flow::text_of(c)));
        let tblpr = if rtl && !tblpr.contains("bidiVisual") {
            tblpr.replacen("<w:tblW", "<w:bidiVisual/><w:tblW", 1)
        } else {
            tblpr
        };
        let mut out = format!("<w:tbl>{tblpr}<w:tblGrid>");
        for _ in 0..cols {
            out.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
        }
        out.push_str("</w:tblGrid>");
        for (r, row) in rows.iter().enumerate() {
            // The header row repeats on each page.
            out.push_str(if header && r == 0 {
                "<w:tr><w:trPr><w:tblHeader/></w:trPr>"
            } else {
                "<w:tr>"
            });
            for c in 0..cols {
                let spans: Vec<Span> = row.get(c).cloned().unwrap_or_default();
                let bidi = if reads_rtl(&hc_core::flow::text_of(&spans)) {
                    "<w:pPr><w:bidi/></w:pPr>"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr><w:p>{bidi}{}</w:p></w:tc>",
                    self.runs(&spans, rpr)?
                ));
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        Ok(out)
    }

    /// A picture from a file beside the document, as its own paragraph.
    fn picture(&mut self, source: &str, alt: &str) -> Result<String> {
        let path = match &self.base {
            Some(b) => b.join(source),
            None => PathBuf::from(source),
        };
        let (data, width) = match self.given.remove(source) {
            Some((data, width)) => (Some(data), Some(width)),
            None => (std::fs::read(&path).ok(), None),
        };
        let kind = data.as_deref().and_then(picture_size);
        let (Some(data), Some((ext, px_w, px_h))) = (data, kind) else {
            // Not a picture we can read: keep the words of the line.
            let text = if alt.is_empty() { source } else { alt };
            return Ok(format!(
                "<w:p><w:r><w:t xml:space=\"preserve\">[{}]</w:t></w:r></w:p>",
                escape(text)
            ));
        };
        self.next_picture += 1;
        let n = self.next_picture;
        let name = format!("word/media/hc_picture{n}.{ext}");
        self.pkg.set(&name, data);
        let mime = match ext {
            "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            _ => "image/png",
        };
        self.pkg.ensure_default_type(ext, mime);
        let id = self.pkg.add_rel(
            &self.part,
            &format!("{REL}/image"),
            &format!("media/hc_picture{n}.{ext}"),
            false,
        );
        self.need("r", R);
        self.need("wp", WP);
        // 96 pixels an inch; no wider than the text (6 inches).
        let emu = 9525u64;
        let most = 6 * 914_400u64;
        let (mut cx, mut cy) = (u64::from(px_w) * emu, u64::from(px_h) * emu);
        if let Some(width) = width {
            // As wide as it was: 12700 to a point.
            let wide = (f64::from(width) * 12_700.0) as u64;
            cy = cy * wide / cx.max(1);
            cx = wide;
        }
        if cx > most {
            cy = cy * most / cx.max(1);
            cx = most;
        }
        Ok(format!(
            "<w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{alt}\"/><a:graphic xmlns:a=\"{A}\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"Picture {n}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
            alt = escape(alt)
        ))
    }

    /// The style id of heading `level`, added to the styles if missing.
    fn heading_style(&mut self, level: u8) -> String {
        if let Some((id, _)) = self.heading_ids.iter().find(|(_, l)| **l == level) {
            return id.clone();
        }
        let id = format!("Heading{level}");
        let size = [32, 28, 26, 24, 22, 22][usize::from(level.clamp(1, 6) - 1)];
        let style = format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"80\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            level - 1
        );
        let styles = self.styles_part();
        let xml = self.pkg.text(&styles).unwrap_or_default();
        if let Some(at) = xml.rfind("</w:styles>") {
            let xml = format!("{}{style}{}", &xml[..at], &xml[at..]);
            self.pkg.set(&styles, xml.into_bytes());
        }
        self.heading_ids.insert(id.clone(), level);
        id
    }

    fn styles_part(&mut self) -> String {
        let name = "word/styles.xml".to_string();
        if self.pkg.get(&name).is_none() {
            self.pkg.set(
                &name,
                format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"{W}\"></w:styles>")
                    .into_bytes(),
            );
            self.pkg
                .add_rel(&self.part, &format!("{REL}/styles"), "styles.xml", false);
            self.pkg.ensure_override(
                &name,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
            );
        }
        name
    }

    /// A numbering id for bullets or numbers, made if the file has none.
    fn list_id(&mut self, ordered: bool) -> String {
        if let Some(id) = if ordered {
            &self.ordered_id
        } else {
            &self.bullet_id
        } {
            return id.clone();
        }
        if let Some(((id, _), _)) = self
            .numbering
            .iter()
            .filter(|((_, l), o)| *l == 0 && **o == ordered)
            .min_by_key(|((id, _), _)| id.parse::<u32>().unwrap_or(u32::MAX))
        {
            let id = id.clone();
            self.remember(ordered, &id);
            return id;
        }
        let name = "word/numbering.xml";
        let mut xml = self.pkg.text(name).unwrap_or_else(|| {
            self.pkg
                .add_rel(&self.part, &format!("{REL}/numbering"), "numbering.xml", false);
            self.pkg.ensure_override(
                name,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
            );
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"{W}\"></w:numbering>")
        });
        let next = |tag: &str, xml: &str| {
            let key = format!("w:{tag}=\"");
            xml.match_indices(&key)
                .filter_map(|(i, _)| {
                    xml[i + key.len()..]
                        .split('"')
                        .next()
                        .and_then(|v| v.parse::<u32>().ok())
                })
                .max()
                .map_or(1, |m| m + 1)
        };
        let abs = next("abstractNumId", &xml);
        let num = next("numId", &xml);
        let levels: String = (0..9)
            .map(|l| {
                let (fmt, text) = if ordered {
                    ("decimal", format!("%{}.", l + 1))
                } else {
                    ("bullet", ["•", "◦", "▪"][l % 3].to_string())
                };
                let ind = 720 * (l + 1);
                format!(
                    "<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{ind}\" w:hanging=\"360\"/></w:pPr></w:lvl>"
                )
            })
            .collect();
        let abstract_xml = format!(
            "<w:abstractNum w:abstractNumId=\"{abs}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{levels}</w:abstractNum>"
        );
        let num_xml =
            format!("<w:num w:numId=\"{num}\"><w:abstractNumId w:val=\"{abs}\"/></w:num>");
        // Abstract definitions come before the numbers that use them.
        let at = xml
            .find("<w:num ")
            .or_else(|| xml.rfind("</w:numbering>"))
            .unwrap_or(xml.len());
        xml.insert_str(at, &abstract_xml);
        let end = xml.rfind("</w:numbering>").unwrap_or(xml.len());
        xml.insert_str(end, &num_xml);
        self.pkg.set(name, xml.into_bytes());
        let id = num.to_string();
        self.remember(ordered, &id);
        id
    }

    fn remember(&mut self, ordered: bool, id: &str) {
        if ordered {
            self.ordered_id = Some(id.to_string());
        } else {
            self.bullet_id = Some(id.to_string());
        }
    }
}

/// The kind and pixel size of a PNG, JPEG or GIF picture.
pub(crate) fn picture_size(data: &[u8]) -> Option<(&'static str, u32, u32)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.len() > 24 {
        let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
        return Some(("png", w, h));
    }
    if data.starts_with(b"GIF8") && data.len() > 10 {
        let w = u32::from(u16::from_le_bytes([data[6], data[7]]));
        let h = u32::from(u16::from_le_bytes([data[8], data[9]]));
        return Some(("gif", w, h));
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                let h = u32::from(u16::from_be_bytes([data[i + 5], data[i + 6]]));
                let w = u32::from(u16::from_be_bytes([data[i + 7], data[i + 8]]));
                return Some(("jpeg", w, h));
            }
            i += 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests;
