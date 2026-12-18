//! PowerPoint files (.pptx): shown as slides, with their text edited box by
//! box, and slides added, copied, deleted and moved.
//!
//! Drawing follows the file's own layers: the master's and layout's
//! decorations, then the slide's shapes, each placeholder taking its place
//! and text style from the layout and master when the slide does not say.
//! Charts, diagrams and other things not drawn here show as grey boxes
//! with a label; they are always kept in the file as they were.
//!
//! Editing never rewrites a slide: a changed text box gets new paragraphs
//! (with the settings of the paragraph each replaces), every other byte of
//! the slide stays as it was, and every part of the package not touched by
//! adding or deleting slides is copied back unchanged.

use std::collections::HashMap;

use hc_core::flow::Span;
use hc_pdf::typeset::{Anchor, Canvas, Item, Para, Rgb, Run, TextAlign};
use roxmltree::{Document as Xml, Node};

use crate::docx::{Step, align, picture_size};
use crate::package::{Package, escape, resolve};
use crate::{OfficeError, Result};

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
/// English Metric Units in a point.
const EMU: f32 = 12700.0;
/// A line break inside a paragraph, as the editable text shows it.
pub const LINE_BREAK: char = '\u{2028}';

/// Something on a slide that is kept but not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// A chart.
    Chart,
    /// A SmartArt diagram.
    Diagram,
    /// A picture in a format not drawn here (EMF, WMF, SVG).
    Picture,
    /// An embedded object, video or anything else.
    Object,
}

impl Kept {
    /// Its English name, for labels.
    pub fn english(self) -> &'static str {
        match self {
            Kept::Chart => "Chart",
            Kept::Diagram => "Diagram",
            Kept::Picture => "Picture",
            Kept::Object => "Object",
        }
    }
}

/// What a text box is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The slide's title.
    Title,
    /// The main text (or the subtitle).
    Body,
    /// Any other text box or shape.
    Other,
}

/// A text box of a slide, as the editor shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBox {
    /// The shape's id on its slide.
    pub id: u32,
    /// The shape's name.
    pub name: String,
    /// What it is for.
    pub role: Role,
    /// Its paragraphs, one per line (a line break inside a paragraph is
    /// [`LINE_BREAK`]).
    pub text: String,
}

/// A picture on a slide and where it sits.
#[derive(Debug, Clone, PartialEq)]
pub struct PictureBox {
    /// The shape's id on its slide.
    pub id: u32,
    /// The shape's name.
    pub name: String,
    /// Left, top, width and height in points from the slide's top-left
    /// corner.
    pub rect: [f32; 4],
}

#[derive(Debug, Clone)]
struct SlideRef {
    /// Its id in the presentation's slide list.
    id: u32,
    /// The presentation's relationship to it.
    rel: String,
    /// Its part name, like `ppt/slides/slide3.xml`.
    part: String,
}

/// An open presentation.
#[derive(Debug, Clone)]
pub struct Presentation {
    package: Package,
    slides: Vec<SlideRef>,
    /// Slide width and height in points.
    size: (f32, f32),
}

fn bad(what: &str) -> OfficeError {
    OfficeError(format!("damaged presentation: {what}"))
}

fn is_a(n: &Node, name: &str) -> bool {
    n.has_tag_name((A, name))
}

fn is_p(n: &Node, name: &str) -> bool {
    n.has_tag_name((P, name))
}

fn child<'a, 'i>(n: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name((ns, name)))
}

fn path<'a, 'i>(n: Node<'a, 'i>, steps: &[(&str, &str)]) -> Option<Node<'a, 'i>> {
    let mut at = n;
    for (ns, name) in steps {
        at = child(at, ns, name)?;
    }
    Some(at)
}

fn num(n: Option<Node>, attr: &str) -> Option<f32> {
    n?.attribute(attr)?.parse::<f32>().ok()
}

/// The prefix a document uses for a namespace (empty for the default).
fn prefix_for(doc: &Xml, ns: &str, fallback: &str) -> String {
    doc.root_element()
        .lookup_prefix(ns)
        .map_or_else(|| fallback.to_string(), str::to_string)
}

fn tag(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}:{name}")
    }
}

// ----------------------------------------------------------------------
// Colours

fn hex(s: &str) -> Option<Rgb> {
    let v = u32::from_str_radix(s, 16).ok()?;
    (s.len() == 6).then_some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn to_hsl(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    if s <= 0.0 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v; 3];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

/// Applies the changes a colour element lists (lighter, darker...).
fn modify(mut c: Rgb, el: Node) -> Rgb {
    for m in el.children().filter(Node::is_element) {
        let v = m
            .attribute("val")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(100_000.0)
            / 100_000.0;
        match m.tag_name().name() {
            "lumMod" => {
                let (h, s, l) = to_hsl(c);
                c = from_hsl(h, s, (l * v).clamp(0.0, 1.0));
            }
            "lumOff" => {
                let (h, s, l) = to_hsl(c);
                c = from_hsl(h, s, (l + v).clamp(0.0, 1.0));
            }
            "tint" => c = c.map(|x| (f32::from(x) + (255.0 - f32::from(x)) * (1.0 - v)) as u8),
            "shade" => c = c.map(|x| (f32::from(x) * v) as u8),
            _ => {}
        }
    }
    c
}

/// The theme's colours by every name a file may use for them.
#[derive(Debug, Clone, Default)]
struct Colors(HashMap<String, Rgb>);

impl Colors {
    fn read(theme: Option<&Xml>, map: Option<Node>) -> Self {
        let mut c = HashMap::new();
        if let Some(scheme) =
            theme.and_then(|t| t.descendants().find(|n| n.has_tag_name((A, "clrScheme"))))
        {
            for slot in scheme.children().filter(Node::is_element) {
                let value = slot.children().find(Node::is_element).and_then(|e| {
                    match e.tag_name().name() {
                        "srgbClr" => e.attribute("val").and_then(hex),
                        "sysClr" => e.attribute("lastClr").and_then(hex),
                        _ => None,
                    }
                });
                if let Some(v) = value {
                    c.insert(slot.tag_name().name().to_string(), v);
                }
            }
        }
        let pairs = [
            ("bg1", "lt1"),
            ("tx1", "dk1"),
            ("bg2", "lt2"),
            ("tx2", "dk2"),
        ];
        for (name, default) in pairs {
            let to = map.and_then(|m| m.attribute(name)).unwrap_or(default);
            if let Some(&v) = c.get(to) {
                c.insert(name.to_string(), v);
            }
        }
        c.entry("dk1".into()).or_insert([0, 0, 0]);
        c.entry("lt1".into()).or_insert([255, 255, 255]);
        c.entry("tx1".into()).or_insert([0, 0, 0]);
        c.entry("bg1".into()).or_insert([255, 255, 255]);
        Colors(c)
    }

    /// The colour of a colour element (`srgbClr`, `schemeClr`...).
    fn of(&self, el: Node) -> Option<Rgb> {
        let base = match el.tag_name().name() {
            "srgbClr" => el.attribute("val").and_then(hex),
            "sysClr" => el.attribute("lastClr").and_then(hex),
            "schemeClr" => self.0.get(el.attribute("val")?).copied(),
            "prstClr" => match el.attribute("val")? {
                "black" => Some([0, 0, 0]),
                "white" => Some([255, 255, 255]),
                "red" => Some([255, 0, 0]),
                "green" => Some([0, 128, 0]),
                "blue" => Some([0, 0, 255]),
                "yellow" => Some([255, 255, 0]),
                "gray" | "grey" => Some([128, 128, 128]),
                _ => None,
            },
            "scrgbClr" => {
                let p = |a: &str| {
                    el.attribute(a)
                        .and_then(|v| v.parse::<f32>().ok())
                        .map_or(0, |v| (v / 100_000.0 * 255.0) as u8)
                };
                Some([p("r"), p("g"), p("b")])
            }
            _ => None,
        }?;
        Some(modify(base, el))
    }

    /// The colour inside a fill-like element (`solidFill`, a style ref).
    fn inside(&self, n: Node) -> Option<Rgb> {
        n.children()
            .filter(Node::is_element)
            .find_map(|e| self.of(e))
    }
}

// ----------------------------------------------------------------------
// Text styles

#[derive(Debug, Clone, PartialEq)]
enum Bullet {
    None,
    Char(String),
    Auto(String, u32),
}

/// Paragraph and character settings; unset ones come from further up.
#[derive(Debug, Clone, Default)]
struct Lvl {
    mar_l: Option<f32>,
    indent: Option<f32>,
    algn: Option<TextAlign>,
    rtl: Option<bool>,
    bullet: Option<Bullet>,
    before: Option<f32>,
    spacing: Option<f32>,
    run: RunProps,
}

#[derive(Debug, Clone, Default)]
struct RunProps {
    size: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    color: Option<Rgb>,
}

impl RunProps {
    fn read(n: Option<Node>, colors: &Colors) -> Self {
        let Some(n) = n else {
            return Self::default();
        };
        let flag = |a: &str| n.attribute(a).map(|v| v == "1" || v == "true");
        Self {
            size: num(Some(n), "sz").map(|v| v / 100.0),
            bold: flag("b"),
            italic: flag("i"),
            color: child(n, A, "solidFill").and_then(|f| colors.inside(f)),
        }
    }

    fn over(&self, base: &RunProps) -> RunProps {
        RunProps {
            size: self.size.or(base.size),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            color: self.color.or(base.color),
        }
    }
}

impl Lvl {
    /// Reads a `lvlNpPr` or `pPr` element.
    fn read(n: Option<Node>, colors: &Colors) -> Self {
        let Some(n) = n else {
            return Self::default();
        };
        let bullet = n.children().filter(Node::is_element).find_map(|b| {
            match b.tag_name().name() {
                "buNone" => Some(Bullet::None),
                "buChar" => {
                    let c = b.attribute("char").unwrap_or("•");
                    // Symbol fonts draw letters as shapes: show a plain dot.
                    let symbol = child(n, A, "buFont")
                        .and_then(|f| f.attribute("typeface"))
                        .is_some_and(|f| f.contains("Wingdings") || f == "Symbol");
                    Some(Bullet::Char(if symbol || c.trim().is_empty() {
                        "•".into()
                    } else {
                        c.to_string()
                    }))
                }
                "buAutoNum" => Some(Bullet::Auto(
                    b.attribute("type").unwrap_or("arabicPeriod").to_string(),
                    b.attribute("startAt")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                )),
                _ => None,
            }
        });
        let pts = |name: &str| -> Option<f32> {
            let s = child(n, A, name)?;
            num(child(s, A, "spcPts"), "val").map(|v| v / 100.0)
        };
        let spacing = child(n, A, "lnSpc")
            .and_then(|s| num(child(s, A, "spcPct"), "val").map(|v| v / 100_000.0 * 1.2));
        Self {
            mar_l: num(Some(n), "marL").map(|v| v / EMU),
            indent: num(Some(n), "indent").map(|v| v / EMU),
            algn: n.attribute("algn").map(|a| match a {
                "ctr" => TextAlign::Center,
                "r" => TextAlign::Right,
                "l" => TextAlign::Left,
                _ => TextAlign::Start,
            }),
            rtl: n.attribute("rtl").map(|v| v == "1" || v == "true"),
            bullet,
            before: pts("spcBef"),
            spacing,
            run: RunProps::read(child(n, A, "defRPr"), colors),
        }
    }

    fn over(&self, base: &Lvl) -> Lvl {
        Lvl {
            mar_l: self.mar_l.or(base.mar_l),
            indent: self.indent.or(base.indent),
            algn: self.algn.or(base.algn),
            rtl: self.rtl.or(base.rtl),
            bullet: self.bullet.clone().or_else(|| base.bullet.clone()),
            before: self.before.or(base.before),
            spacing: self.spacing.or(base.spacing),
            run: self.run.over(&base.run),
        }
    }
}

/// Settings for the nine outline levels.
type Levels = Vec<Lvl>;

fn levels(n: Option<Node>, colors: &Colors) -> Levels {
    (1..=9)
        .map(|i| Lvl::read(n.and_then(|n| child(n, A, &format!("lvl{i}pPr"))), colors))
        .collect()
}

fn stack(base: &Levels, top: &Levels) -> Levels {
    base.iter().zip(top).map(|(b, t)| t.over(b)).collect()
}

/// A number for an automatically numbered paragraph.
fn auto_number(kind: &str, n: u32) -> String {
    fn roman(mut n: u32) -> String {
        let table = [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ];
        let mut s = String::new();
        for (v, r) in table {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        s
    }
    let letter = |n: u32| char::from(b'a' + ((n.max(1) - 1) % 26) as u8).to_string();
    let body = if kind.starts_with("alphaLc") {
        letter(n)
    } else if kind.starts_with("alphaUc") {
        letter(n).to_uppercase()
    } else if kind.starts_with("romanLc") {
        roman(n)
    } else if kind.starts_with("romanUc") {
        roman(n).to_uppercase()
    } else {
        n.to_string()
    };
    if kind.ends_with("ParenBoth") {
        format!("({body})")
    } else if kind.ends_with("ParenR") {
        format!("{body})")
    } else if kind.ends_with("Plain") {
        body
    } else {
        format!("{body}.")
    }
}

// ----------------------------------------------------------------------
// Reading a presentation

impl Presentation {
    /// Opens a presentation from the bytes of a .pptx file.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let package = Package::read(bytes)?;
        let pres_part = "ppt/presentation.xml";
        let xml = package
            .text(pres_part)
            .ok_or_else(|| OfficeError("not a PowerPoint file".into()))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let root = doc.root_element();
        let rels: HashMap<String, String> = package
            .rels(pres_part)
            .into_iter()
            .map(|r| (r.id, resolve(pres_part, &r.target)))
            .collect();
        let mut slides = Vec::new();
        if let Some(list) = child(root, P, "sldIdLst") {
            for s in list.children().filter(|n| is_p(n, "sldId")) {
                let rel = s.attribute((R, "id")).unwrap_or_default().to_string();
                let Some(part) = rels.get(&rel) else { continue };
                if package.get(part).is_none() {
                    continue;
                }
                slides.push(SlideRef {
                    id: s
                        .attribute("id")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(256),
                    rel,
                    part: part.clone(),
                });
            }
        }
        let sz = child(root, P, "sldSz");
        let size = (
            num(sz, "cx").unwrap_or(9_144_000.0) / EMU,
            num(sz, "cy").unwrap_or(6_858_000.0) / EMU,
        );
        Ok(Self {
            package,
            slides,
            size,
        })
    }

    /// How many slides there are.
    pub fn count(&self) -> usize {
        self.slides.len()
    }

    /// Slide width and height in points.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    fn slide_xml(&self, i: usize) -> Option<String> {
        self.package.text(&self.slides.get(i)?.part)
    }

    /// The part a relationship of `part` of the given kind points to.
    fn related(&self, part: &str, kind: &str) -> Option<String> {
        self.package
            .rels(part)
            .into_iter()
            .find(|r| r.kind.ends_with(kind) && !r.external)
            .map(|r| resolve(part, &r.target))
    }

    /// Whether a slide is hidden in the slide show.
    pub fn hidden(&self, i: usize) -> bool {
        self.slide_xml(i).is_some_and(|x| {
            Xml::parse(&x).is_ok_and(|d| d.root_element().attribute("show") == Some("0"))
        })
    }

    /// The text boxes of a slide, in drawing order.
    pub fn texts(&self, i: usize) -> Vec<TextBox> {
        let Some(xml) = self.slide_xml(i) else {
            return Vec::new();
        };
        let Ok(doc) = Xml::parse(&xml) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for sp in doc.descendants().filter(|n| is_p(n, "sp")) {
            let Some(body) = child(sp, P, "txBody") else {
                continue;
            };
            let Some(c) = path(sp, &[(P, "nvSpPr"), (P, "cNvPr")]) else {
                continue;
            };
            let ph = path(sp, &[(P, "nvSpPr"), (P, "nvPr"), (P, "ph")]);
            let role = match ph.map(|p| p.attribute("type").unwrap_or("body")) {
                Some("title" | "ctrTitle") => Role::Title,
                Some("body" | "subTitle" | "obj") => Role::Body,
                _ => Role::Other,
            };
            if ph.is_some_and(|p| {
                matches!(p.attribute("type"), Some("dt" | "ftr" | "sldNum" | "hdr"))
            }) {
                continue;
            }
            out.push(TextBox {
                id: c.attribute("id").and_then(|v| v.parse().ok()).unwrap_or(0),
                name: c.attribute("name").unwrap_or_default().to_string(),
                role,
                text: body
                    .children()
                    .filter(|n| is_a(n, "p"))
                    .map(para_text)
                    .collect::<Vec<_>>()
                    .join("\n"),
            });
        }
        out
    }

    /// The pictures placed on a slide (not inside groups), in drawing order.
    pub fn pictures(&self, i: usize) -> Vec<PictureBox> {
        let Some(xml) = self.slide_xml(i) else {
            return Vec::new();
        };
        let Ok(doc) = Xml::parse(&xml) else {
            return Vec::new();
        };
        let Some(tree) = doc.descendants().find(|n| is_p(n, "spTree")) else {
            return Vec::new();
        };
        tree.children()
            .filter(|n| is_p(n, "pic"))
            .filter_map(|pic| {
                let c = path(pic, &[(P, "nvPicPr"), (P, "cNvPr")])?;
                Some(PictureBox {
                    id: c.attribute("id")?.parse().ok()?,
                    name: c.attribute("name").unwrap_or_default().to_string(),
                    rect: xfrm(pic)?,
                })
            })
            .collect()
    }

    /// Moves and resizes picture `id` on slide `i` (rectangle in points, as
    /// [`PictureBox::rect`]). Nothing else in the slide changes.
    pub fn place_picture(&mut self, i: usize, id: u32, rect: [f32; 4]) -> Result<()> {
        if rect.iter().any(|v| !v.is_finite()) || rect[2] < 1.0 || rect[3] < 1.0 {
            return Err(OfficeError(
                "a picture needs a width and height of at least 1 point".into(),
            ));
        }
        let part = self.index(i)?.part.clone();
        let xml = self
            .package
            .text(&part)
            .ok_or_else(|| bad("slide missing"))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let pic = doc
            .descendants()
            .find(|n| {
                is_p(n, "pic")
                    && path(*n, &[(P, "nvPicPr"), (P, "cNvPr")])
                        .and_then(|c| c.attribute("id"))
                        .and_then(|v| v.parse::<u32>().ok())
                        == Some(id)
            })
            .ok_or_else(|| OfficeError(format!("slide {} has no picture {id}", i + 1)))?;
        let x = child(pic, P, "spPr")
            .and_then(|sp| child(sp, A, "xfrm"))
            .ok_or_else(|| OfficeError(format!("picture {id} takes its place from the layout")))?;
        let (off, ext) = (child(x, A, "off"), child(x, A, "ext"));
        let (Some(off), Some(ext)) = (off, ext) else {
            return Err(bad("picture place"));
        };
        let emu = |v: f32| (v * EMU).round() as i64;
        let qname = |n: Node| {
            let r = n.range();
            xml[r.start + 1..r.end]
                .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .next()
                .unwrap_or_default()
                .to_string()
        };
        let mut edits = vec![
            (
                off.range(),
                format!(
                    "<{} x=\"{}\" y=\"{}\"/>",
                    qname(off),
                    emu(rect[0]),
                    emu(rect[1])
                ),
            ),
            (
                ext.range(),
                format!(
                    "<{} cx=\"{}\" cy=\"{}\"/>",
                    qname(ext),
                    emu(rect[2]),
                    emu(rect[3])
                ),
            ),
        ];
        edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
        let mut out = xml.clone();
        for (r, text) in edits {
            out.replace_range(r, &text);
        }
        self.package.set(&part, out.into_bytes());
        Ok(())
    }

    /// The slide's title, or its first line of text.
    pub fn title(&self, i: usize) -> String {
        let texts = self.texts(i);
        texts
            .iter()
            .find(|t| t.role == Role::Title && !t.text.trim().is_empty())
            .or_else(|| texts.iter().find(|t| !t.text.trim().is_empty()))
            .map(|t| {
                t.text
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .replace(LINE_BREAK, " ")
            })
            .unwrap_or_default()
    }

    /// The speaker notes of a slide.
    pub fn notes(&self, i: usize) -> String {
        let Some(part) = self.slides.get(i).map(|s| s.part.clone()) else {
            return String::new();
        };
        let Some(xml) = self
            .related(&part, "/notesSlide")
            .and_then(|n| self.package.text(&n))
        else {
            return String::new();
        };
        let Ok(doc) = Xml::parse(&xml) else {
            return String::new();
        };
        doc.descendants()
            .filter(|n| is_p(n, "sp"))
            .filter(|sp| {
                path(*sp, &[(P, "nvSpPr"), (P, "nvPr"), (P, "ph")])
                    .is_some_and(|p| p.attribute("type") == Some("body"))
            })
            .filter_map(|sp| child(sp, P, "txBody"))
            .flat_map(|b| b.children().filter(|n| is_a(n, "p")).map(para_text))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    }

    /// Every slide's text (and table text), slide by slide.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for i in 0..self.count() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&format!("--- {} ---\n", i + 1));
            let Some(xml) = self.slide_xml(i) else {
                continue;
            };
            let Ok(doc) = Xml::parse(&xml) else { continue };
            for body in doc
                .descendants()
                .filter(|n| is_p(n, "txBody") || is_a(n, "txBody"))
            {
                for p in body.children().filter(|n| is_a(n, "p")) {
                    let t = para_text(p).replace(LINE_BREAK, "\n");
                    if !t.trim().is_empty() {
                        out.push_str(&t);
                        out.push('\n');
                    }
                }
            }
        }
        out
    }
}

/// A paragraph's text, line breaks as [`LINE_BREAK`].
fn para_text(p: Node) -> String {
    let mut s = String::new();
    for r in p.children() {
        if is_a(&r, "r") || is_a(&r, "fld") {
            if let Some(t) = child(r, A, "t") {
                s.push_str(t.text().unwrap_or_default());
            }
        } else if is_a(&r, "br") {
            s.push(LINE_BREAK);
        }
    }
    s
}

// ----------------------------------------------------------------------
// Drawing

/// A slide's layout and master, parsed, with what they lend the slide.
struct Layers<'a, 'i> {
    colors: Colors,
    /// The presentation's default text style.
    default: Levels,
    /// The master's title, body and other text styles.
    title: Levels,
    body: Levels,
    other: Levels,
    layout: Option<(&'a Xml<'i>, String)>,
    master: Option<(&'a Xml<'i>, String)>,
}

/// Which master text style a placeholder type takes.
fn style_kind(ph_type: &str) -> &'static str {
    match ph_type {
        "title" | "ctrTitle" => "title",
        "dt" | "ftr" | "sldNum" | "hdr" => "other",
        _ => "body",
    }
}

/// A placeholder's type and index.
fn ph_of(n: Node) -> Option<(String, Option<String>)> {
    let ph = n
        .children()
        .filter(Node::is_element)
        .find_map(|c| c.children().find(|x| is_p(x, "nvPr")))
        .and_then(|nv| child(nv, P, "ph"))?;
    Some((
        ph.attribute("type").unwrap_or("body").to_string(),
        ph.attribute("idx").map(str::to_string),
    ))
}

/// Finds the placeholder in a layout or master that a slide's
/// placeholder takes after: same index first, then the same type.
fn find_ph<'a, 'i>(doc: &'a Xml<'i>, ty: &str, idx: Option<&str>) -> Option<Node<'a, 'i>> {
    let shapes: Vec<Node> = doc
        .descendants()
        .filter(|n| is_p(n, "sp") || is_p(n, "pic"))
        .collect();
    fn norm(t: &str) -> &str {
        match t {
            "ctrTitle" => "title",
            "subTitle" | "obj" => "body",
            t => t,
        }
    }
    let same = |a: &str, b: &str| norm(a) == norm(b);
    if let Some(idx) = idx
        && let Some(n) = shapes
            .iter()
            .find(|s| ph_of(**s).is_some_and(|(_, i)| i.as_deref() == Some(idx)))
    {
        return Some(*n);
    }
    shapes
        .iter()
        .find(|s| ph_of(**s).is_some_and(|(t, _)| same(&t, ty)))
        .copied()
}

/// Where a shape is: (left, top, width, height) in points, if it says.
fn xfrm(n: Node) -> Option<[f32; 4]> {
    let x = n.children().filter(Node::is_element).find_map(|c| {
        if is_a(&c, "xfrm") || is_p(&c, "xfrm") {
            Some(c)
        } else {
            c.children().find(|x| is_a(x, "xfrm"))
        }
    })?;
    let off = child(x, A, "off");
    let ext = child(x, A, "ext");
    Some([
        num(off, "x")? / EMU,
        num(off, "y")? / EMU,
        num(ext, "cx")? / EMU,
        num(ext, "cy")? / EMU,
    ])
}

/// Maps a group's children into slide space.
#[derive(Clone, Copy)]
struct Space {
    sx: f32,
    sy: f32,
    dx: f32,
    dy: f32,
}

impl Space {
    const IDENTITY: Space = Space {
        sx: 1.0,
        sy: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    fn map(&self, r: [f32; 4]) -> [f32; 4] {
        [
            r[0] * self.sx + self.dx,
            r[1] * self.sy + self.dy,
            r[2] * self.sx,
            r[3] * self.sy,
        ]
    }

    fn group(&self, g: Node) -> Space {
        let Some(x) = path(g, &[(P, "grpSpPr"), (A, "xfrm")]) else {
            return *self;
        };
        let v = |n: &str, a: &str| num(child(x, A, n), a).map(|v| v / EMU);
        let (Some(ox), Some(oy), Some(cx), Some(cy)) =
            (v("off", "x"), v("off", "y"), v("ext", "cx"), v("ext", "cy"))
        else {
            return *self;
        };
        let (chx, chy) = (v("chOff", "x").unwrap_or(ox), v("chOff", "y").unwrap_or(oy));
        let (chw, chh) = (
            v("chExt", "cx").unwrap_or(cx).max(0.001),
            v("chExt", "cy").unwrap_or(cy).max(0.001),
        );
        let inner = Space {
            sx: cx / chw,
            sy: cy / chh,
            dx: ox - chx * cx / chw,
            dy: oy - chy * cy / chh,
        };
        Space {
            sx: self.sx * inner.sx,
            sy: self.sy * inner.sy,
            dx: self.dx + self.sx * inner.dx,
            dy: self.dy + self.sy * inner.dy,
        }
    }
}

impl Presentation {
    /// Draws a slide. `label` names the things shown as grey boxes.
    pub fn canvas(&self, i: usize, label: &dyn Fn(Kept) -> String) -> Canvas {
        let (width, height) = self.size;
        let blank = Canvas {
            width,
            height,
            background: Some([255, 255, 255]),
            items: Vec::new(),
        };
        let Some(slide_part) = self.slides.get(i).map(|s| s.part.clone()) else {
            return blank;
        };
        let Some(slide_xml) = self.package.text(&slide_part) else {
            return blank;
        };
        let layout_part = self.related(&slide_part, "/slideLayout");
        let master_part = layout_part
            .as_deref()
            .and_then(|l| self.related(l, "/slideMaster"));
        let theme_part = master_part
            .as_deref()
            .and_then(|m| self.related(m, "/theme"));
        let text = |p: &Option<String>| p.as_deref().and_then(|p| self.package.text(p));
        let (layout_xml, master_xml, theme_xml) =
            (text(&layout_part), text(&master_part), text(&theme_part));
        let pres_xml = self
            .package
            .text("ppt/presentation.xml")
            .unwrap_or_default();
        fn parse(s: &Option<String>) -> Option<Xml<'_>> {
            s.as_deref().and_then(|s| Xml::parse(s).ok())
        }
        let Ok(slide) = Xml::parse(&slide_xml) else {
            return blank;
        };
        let (layout, master, theme) = (parse(&layout_xml), parse(&master_xml), parse(&theme_xml));
        let pres = Xml::parse(&pres_xml).ok();

        let map = master
            .as_ref()
            .and_then(|m| child(m.root_element(), P, "clrMap"));
        let colors = Colors::read(theme.as_ref(), map);
        let tx_styles = master
            .as_ref()
            .and_then(|m| child(m.root_element(), P, "txStyles"));
        let default = {
            let base = levels(
                pres.as_ref()
                    .and_then(|p| child(p.root_element(), P, "defaultTextStyle")),
                &colors,
            );
            let mut start = vec![Lvl::default(); 9];
            for l in &mut start {
                l.run.size = Some(18.0);
                l.run.color = colors.0.get("tx1").copied();
            }
            stack(&start, &base)
        };
        let style = |name: &str| {
            stack(
                &default,
                &levels(tx_styles.and_then(|t| child(t, P, name)), &colors),
            )
        };
        let layers = Layers {
            title: style("titleStyle"),
            body: style("bodyStyle"),
            other: style("otherStyle"),
            default,
            colors,
            layout: layout.as_ref().zip(layout_part.clone()),
            master: master.as_ref().zip(master_part.clone()),
        };

        let mut canvas = blank;
        // Background: the slide's, else the layout's, else the master's.
        let bg = [Some(&slide), layout.as_ref(), master.as_ref()]
            .into_iter()
            .zip([
                Some(slide_part.clone()),
                layout_part.clone(),
                master_part.clone(),
            ])
            .find_map(|(d, part)| {
                let bg = path(d?.root_element(), &[(P, "cSld"), (P, "bg")])?;
                Some((bg, part?))
            });
        if let Some((bg, part)) = bg {
            if let Some(pr) = child(bg, P, "bgPr") {
                if let Some(f) = child(pr, A, "solidFill") {
                    canvas.background = layers.colors.inside(f);
                } else if let Some(g) = child(pr, A, "gradFill") {
                    canvas.background = g
                        .descendants()
                        .find(|n| is_a(n, "gs"))
                        .and_then(|gs| layers.colors.inside(gs));
                } else if let Some(b) = child(pr, A, "blipFill")
                    && let Some(data) = self.blip(&part, b)
                {
                    canvas.items.push(Item::Picture {
                        rect: [0.0, 0.0, width, height],
                        data,
                    });
                }
            } else if let Some(r) = child(bg, P, "bgRef") {
                canvas.background = layers.colors.inside(r);
            }
        }
        let shows = |d: Option<&Xml>| {
            d.is_none_or(|d| d.root_element().attribute("showMasterSp") != Some("0"))
        };
        if shows(Some(&slide)) {
            if shows(layout.as_ref())
                && let Some((m, part)) = &layers.master
            {
                self.tree(m, part, &layers, false, label, &mut canvas.items);
            }
            if let Some((l, part)) = &layers.layout {
                self.tree(l, part, &layers, false, label, &mut canvas.items);
            }
        }
        self.tree(&slide, &slide_part, &layers, true, label, &mut canvas.items);
        canvas
    }

    /// Every slide drawn, in order (hidden ones too).
    pub fn canvases(&self, label: &dyn Fn(Kept) -> String) -> Vec<Canvas> {
        (0..self.count()).map(|i| self.canvas(i, label)).collect()
    }

    /// The bytes of the picture a `blipFill` names.
    fn blip(&self, part: &str, fill: Node) -> Option<Vec<u8>> {
        let id = child(fill, A, "blip")?.attribute((R, "embed"))?;
        let rel = self
            .package
            .rels(part)
            .into_iter()
            .find(|r| r.id == id && !r.external)?;
        self.package
            .get(&resolve(part, &rel.target))
            .map(<[u8]>::to_vec)
    }

    /// The chart a graphic frame shows, read with the values kept in the
    /// file.
    fn chart(&self, part: &str, frame: Node) -> Option<crate::chart::Chart> {
        let c = frame.descendants().find(|d| {
            d.tag_name().name() == "chart"
                && d.tag_name()
                    .namespace()
                    .is_some_and(|ns| ns.ends_with("/chart"))
        })?;
        let id = c.attribute((R, "id"))?;
        let rel = self
            .package
            .rels(part)
            .into_iter()
            .find(|r| r.id == id && !r.external)?;
        let xml = self.package.text(&resolve(part, &rel.target))?;
        crate::chart::parse(&xml, &|_| None)
    }

    /// Draws the shapes of a slide, layout or master. Placeholders are only
    /// drawn from the slide itself.
    fn tree(
        &self,
        doc: &Xml,
        part: &str,
        layers: &Layers,
        is_slide: bool,
        label: &dyn Fn(Kept) -> String,
        out: &mut Vec<Item>,
    ) {
        let Some(tree) = path(doc.root_element(), &[(P, "cSld"), (P, "spTree")]) else {
            return;
        };
        self.shapes(tree, Space::IDENTITY, part, layers, is_slide, label, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn shapes(
        &self,
        group: Node,
        space: Space,
        part: &str,
        layers: &Layers,
        is_slide: bool,
        label: &dyn Fn(Kept) -> String,
        out: &mut Vec<Item>,
    ) {
        for n in group.children().filter(Node::is_element) {
            let ph = ph_of(n);
            if ph.is_some() && !is_slide {
                continue;
            }
            let name = n.tag_name().name();
            match name {
                "grpSp" => {
                    self.shapes(n, space.group(n), part, layers, is_slide, label, out);
                }
                "sp" | "cxnSp" => self.shape(n, space, part, layers, ph, out),
                "pic" => {
                    let Some(rect) = self.place(n, ph.as_ref(), layers) else {
                        continue;
                    };
                    let rect = space.map(rect);
                    match child(n, P, "blipFill").and_then(|b| self.blip(part, b)) {
                        Some(data) if image_kind(&data) => out.push(Item::Picture { rect, data }),
                        _ => out.push(Item::Placeholder {
                            rect,
                            label: label(Kept::Picture),
                        }),
                    }
                }
                "graphicFrame" => {
                    let Some(rect) = xfrm(n).map(|r| space.map(r)) else {
                        continue;
                    };
                    let data = n
                        .descendants()
                        .find(|d| is_a(d, "graphicData"))
                        .and_then(|d| d.attribute("uri"))
                        .unwrap_or_default();
                    if let Some(tbl) = n.descendants().find(|d| is_a(d, "tbl")) {
                        table(tbl, rect, layers, out);
                    } else if let Some(chart) = self.chart(part, n) {
                        out.extend(chart.draw(rect));
                    } else {
                        let kind = if data.ends_with("/chart") || data.contains("chartex") {
                            Kept::Chart
                        } else if data.ends_with("/diagram") {
                            Kept::Diagram
                        } else {
                            Kept::Object
                        };
                        out.push(Item::Placeholder {
                            rect,
                            label: label(kind),
                        });
                    }
                }
                "AlternateContent" => {
                    // Newer content with a fallback older readers draw.
                    if let Some(fb) = n.children().find(|c| c.tag_name().name() == "Fallback") {
                        self.shapes(fb, space, part, layers, is_slide, label, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Where a shape goes: its own position, else its placeholder's.
    fn place(
        &self,
        n: Node,
        ph: Option<&(String, Option<String>)>,
        layers: &Layers,
    ) -> Option<[f32; 4]> {
        if let Some(r) = xfrm(n) {
            return Some(r);
        }
        let (ty, idx) = ph?;
        let from_layout = layers
            .layout
            .as_ref()
            .and_then(|(d, _)| find_ph(d, ty, idx.as_deref()));
        let layout_ty = from_layout
            .and_then(ph_of)
            .map_or_else(|| ty.clone(), |(t, _)| t);
        from_layout.and_then(xfrm).or_else(|| {
            layers
                .master
                .as_ref()
                .and_then(|(d, _)| find_ph(d, &layout_ty, None))
                .and_then(xfrm)
        })
    }

    /// A shape (or connector) with its text.
    fn shape(
        &self,
        n: Node,
        space: Space,
        part: &str,
        layers: &Layers,
        ph: Option<(String, Option<String>)>,
        out: &mut Vec<Item>,
    ) {
        let Some(rect) = self.place(n, ph.as_ref(), layers) else {
            return;
        };
        let rect = space.map(rect);
        // The placeholders this one takes after, nearest first.
        let mut chain: Vec<Node> = vec![n];
        let mut kind = "other";
        if let Some((ty, idx)) = &ph {
            kind = style_kind(ty);
            let lay = layers
                .layout
                .as_ref()
                .and_then(|(d, _)| find_ph(d, ty, idx.as_deref()));
            let lay_ty = lay.and_then(ph_of).map_or_else(|| ty.clone(), |(t, _)| t);
            if let Some(l) = lay {
                chain.push(l);
            }
            if let Some(m) = layers
                .master
                .as_ref()
                .and_then(|(d, _)| find_ph(d, &lay_ty, None))
            {
                chain.push(m);
            }
        }
        let colors = &layers.colors;
        fn sp_pr<'a, 'i>(c: &Node<'a, 'i>) -> Option<Node<'a, 'i>> {
            child(*c, P, "spPr")
        }
        // Fill and outline: the shape's, its placeholders', then its style.
        let style = child(n, P, "style");
        let mut fill = None;
        let mut fill_set = false;
        let mut picture = None;
        for c in &chain {
            let Some(pr) = sp_pr(c) else { continue };
            if child(pr, A, "noFill").is_some() {
                fill_set = true;
            } else if let Some(f) = child(pr, A, "solidFill") {
                fill = colors.inside(f);
                fill_set = true;
            } else if let Some(g) = child(pr, A, "gradFill") {
                fill = g
                    .descendants()
                    .find(|x| is_a(x, "gs"))
                    .and_then(|gs| colors.inside(gs));
                fill_set = true;
            } else if let Some(b) = child(pr, A, "blipFill") {
                picture = self.blip(part, b);
                fill_set = true;
            }
            if fill_set {
                break;
            }
        }
        if !fill_set
            && let Some(r) = style.and_then(|s| child(s, A, "fillRef"))
            && r.attribute("idx").is_some_and(|i| i != "0")
        {
            fill = colors.inside(r);
        }
        let mut line = None;
        let mut line_set = false;
        for c in &chain {
            let Some(ln) = sp_pr(c).and_then(|p| child(p, A, "ln")) else {
                continue;
            };
            let w = num(Some(ln), "w").map_or(0.75, |w| w / EMU);
            if child(ln, A, "noFill").is_some() {
                line_set = true;
            } else if let Some(f) = child(ln, A, "solidFill") {
                line = colors.inside(f).map(|c| (c, w));
                line_set = true;
            }
            if line_set {
                break;
            }
        }
        if !line_set
            && let Some(r) = style.and_then(|s| child(s, A, "lnRef"))
            && r.attribute("idx").is_some_and(|i| i != "0")
        {
            line = colors.inside(r).map(|c| (c, 0.75));
        }
        if n.tag_name().name() == "cxnSp" {
            // A connector: drawn as a thin box along its line.
            if let Some((c, w)) = line {
                let r = if rect[2] < rect[3] {
                    [rect[0], rect[1], w, rect[3]]
                } else {
                    [rect[0], rect[1], rect[2], w]
                };
                out.push(Item::Text {
                    rect: r,
                    inset: [0.0; 4],
                    paras: Vec::new(),
                    anchor: Anchor::Top,
                    fill: Some(c),
                    line: None,
                    round: false,
                    scale: 1.0,
                });
            }
            return;
        }
        let geometry = chain
            .iter()
            .find_map(|c| sp_pr(c).and_then(|p| child(p, A, "prstGeom")))
            .and_then(|g| g.attribute("prst"))
            .unwrap_or("rect");
        if let Some(data) = picture.filter(|d| image_kind(d)) {
            out.push(Item::Picture { rect, data });
            fill = None;
        }

        // Text: body settings from the nearest that says.
        let bodies: Vec<Node> = chain
            .iter()
            .filter_map(|c| child(*c, P, "txBody").and_then(|b| child(b, A, "bodyPr")))
            .collect();
        let battr = |a: &str| bodies.iter().find_map(|b| b.attribute(a));
        let inset = [
            battr("lIns")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(91440.0)
                / EMU,
            battr("tIns")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(45720.0)
                / EMU,
            battr("rIns")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(91440.0)
                / EMU,
            battr("bIns")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(45720.0)
                / EMU,
        ];
        let anchor = match battr("anchor") {
            Some("ctr") => Anchor::Middle,
            Some("b") => Anchor::Bottom,
            _ => Anchor::Top,
        };
        let scale = bodies
            .first()
            .and_then(|b| child(*b, A, "normAutofit"))
            .and_then(|a| a.attribute("fontScale"))
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1.0, |v| v / 100_000.0);

        // Text style: master style, then each placeholder's list style
        // (farthest first), then the shape's own.
        let mut lv = match kind {
            "title" => layers.title.clone(),
            "body" if ph.is_some() => layers.body.clone(),
            _ if ph.is_some() => layers.other.clone(),
            _ => layers.default.clone(),
        };
        for c in chain.iter().rev() {
            let list = child(*c, P, "txBody").and_then(|b| child(b, A, "lstStyle"));
            lv = stack(&lv, &levels(list, colors));
        }
        // A shape's style may give its text a colour (white on a filled box).
        let font_color = style
            .and_then(|s| child(s, A, "fontRef"))
            .and_then(|f| colors.inside(f));
        let paras = child(n, P, "txBody")
            .map(|b| paragraphs(b, &lv, font_color, colors))
            .unwrap_or_default();
        out.push(Item::Text {
            rect,
            inset,
            paras,
            anchor,
            fill,
            line,
            round: geometry == "ellipse",
            scale,
        });
    }
}

/// Whether bytes are a picture the drawing can show.
fn image_kind(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG")
        || data.starts_with(b"\xFF\xD8")
        || data.starts_with(b"GIF8")
        || data.starts_with(b"BM")
}

/// Turns a text body into paragraphs ready to draw.
fn paragraphs(body: Node, lv: &Levels, font_color: Option<Rgb>, colors: &Colors) -> Vec<Para> {
    let mut out = Vec::new();
    let mut counters = [0u32; 9];
    for p in body.children().filter(|n| is_a(n, "p")) {
        let ppr = child(p, A, "pPr");
        let level = num(ppr, "lvl").map_or(0, |v| (v as usize).min(8));
        let own = Lvl::read(ppr, colors);
        let mut base = lv[level].clone();
        if let Some(c) = font_color {
            base.run.color = Some(c);
        }
        let props = own.over(&base);
        let mut runs = Vec::new();
        for r in p.children().filter(Node::is_element) {
            let rp = RunProps::read(child(r, A, "rPr"), colors).over(&props.run);
            let text = if is_a(&r, "r") || is_a(&r, "fld") {
                child(r, A, "t")
                    .and_then(|t| t.text())
                    .unwrap_or_default()
                    .to_string()
            } else if is_a(&r, "br") {
                "\n".into()
            } else {
                continue;
            };
            runs.push(Run {
                span: Span {
                    text,
                    bold: rp.bold.unwrap_or(false),
                    italic: rp.italic.unwrap_or(false),
                    ..Span::default()
                },
                size: rp.size.unwrap_or(18.0),
                color: rp.color.unwrap_or([0, 0, 0]),
            });
        }
        let empty_size = RunProps::read(child(p, A, "endParaRPr"), colors)
            .over(&props.run)
            .size
            .unwrap_or(18.0);
        let has_text = runs.iter().any(|r| !r.span.text.trim().is_empty());
        // Numbering restarts after a paragraph at a shallower level.
        for c in counters.iter_mut().skip(level + 1) {
            *c = 0;
        }
        let bullet = match (&props.bullet, has_text) {
            (Some(Bullet::Char(c)), true) => Some(c.clone()),
            (Some(Bullet::Auto(kind, start)), true) => {
                counters[level] += 1;
                Some(auto_number(kind, start + counters[level] - 1))
            }
            _ => None,
        };
        let rtl = props.rtl.unwrap_or(false);
        // A right-to-left paragraph that does not set its own side takes
        // its start edge (the right).
        let align = match (own.algn, rtl) {
            (Some(a), _) => a,
            (None, true) => TextAlign::Start,
            (None, false) => props.algn.unwrap_or(TextAlign::Start),
        };
        out.push(Para {
            runs,
            align,
            indent: props.mar_l.unwrap_or(0.0).max(0.0),
            bullet,
            size: empty_size,
            spacing: props.spacing.unwrap_or(1.2),
            before: props.before.unwrap_or(0.0),
        });
    }
    out
}

/// Draws a table as boxes, one per cell.
fn table(tbl: Node, rect: [f32; 4], layers: &Layers, out: &mut Vec<Item>) {
    let colors = &layers.colors;
    let widths: Vec<f32> = child(tbl, A, "tblGrid")
        .map(|g| {
            g.children()
                .filter(|c| is_a(c, "gridCol"))
                .map(|c| num(Some(c), "w").unwrap_or(0.0) / EMU)
                .collect()
        })
        .unwrap_or_default();
    let pr = child(tbl, A, "tblPr");
    let flag = |a: &str| pr.and_then(|p| p.attribute(a)).is_some_and(|v| v == "1");
    let styled = pr
        .and_then(|p| child(p, A, "tableStyleId"))
        .and_then(|s| s.text())
        .is_some_and(|id| id.trim() != "{2D5ABB26-0587-4C30-8999-92F81FD0307C}");
    let accent = colors.0.get("accent1").copied().unwrap_or([79, 129, 189]);
    let light = {
        let (h, s, _) = to_hsl(accent);
        (from_hsl(h, s, 0.80), from_hsl(h, s, 0.90))
    };
    let mut y = rect[1];
    for (r, tr) in tbl.children().filter(|c| is_a(c, "tr")).enumerate() {
        let h = num(Some(tr), "h").unwrap_or(0.0) / EMU;
        let mut x = rect[0];
        let mut col = 0;
        for tc in tr.children().filter(|c| is_a(c, "tc")) {
            let span = tc
                .attribute("gridSpan")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1);
            let w: f32 = widths.iter().skip(col).take(span).sum();
            col += span;
            let merged = tc.attribute("hMerge") == Some("1") || tc.attribute("vMerge") == Some("1");
            if merged {
                x += w;
                continue;
            }
            let rows = tc
                .attribute("rowSpan")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1);
            let cell_h: f32 = tbl
                .children()
                .filter(|c| is_a(c, "tr"))
                .skip(r)
                .take(rows)
                .map(|t| num(Some(t), "h").unwrap_or(0.0) / EMU)
                .sum();
            let header = r == 0 && flag("firstRow");
            let tcpr = child(tc, A, "tcPr");
            let own_fill = tcpr
                .and_then(|p| child(p, A, "solidFill"))
                .and_then(|f| colors.inside(f));
            let fill = own_fill.or(if !styled {
                None
            } else if header {
                Some(accent)
            } else if flag("bandRow") && r % 2 == 1 {
                Some(light.0)
            } else {
                Some(light.1)
            });
            let line = if styled {
                Some(([255, 255, 255], 1.0))
            } else {
                Some(([0, 0, 0], 0.75))
            };
            let mut lv = layers.default.clone();
            if header && styled {
                for l in &mut lv {
                    l.run.bold = Some(true);
                    l.run.color = Some([255, 255, 255]);
                }
            }
            let paras = child(tc, A, "txBody")
                .map(|b| paragraphs(b, &lv, None, colors))
                .unwrap_or_default();
            let ins = |a: &str, d: f32| num(tcpr, a).unwrap_or(d) / EMU;
            out.push(Item::Text {
                rect: [x, y, w, cell_h.max(h)],
                inset: [
                    ins("marL", 91440.0),
                    ins("marT", 45720.0),
                    ins("marR", 91440.0),
                    ins("marB", 45720.0),
                ],
                paras,
                anchor: match tcpr.and_then(|p| p.attribute("anchor")) {
                    Some("ctr") => Anchor::Middle,
                    Some("b") => Anchor::Bottom,
                    _ => Anchor::Top,
                },
                fill,
                line,
                round: false,
                scale: 1.0,
            });
            x += w;
        }
        y += h;
    }
}

// ----------------------------------------------------------------------
// Editing

impl Presentation {
    /// Replaces the text of a text box: one paragraph per line. Unchanged
    /// paragraphs are kept exactly; new ones take the settings of the
    /// paragraph they replace (or the one before them).
    pub fn set_text(&mut self, i: usize, id: u32, text: &str) -> Result<()> {
        let part = self
            .slides
            .get(i)
            .ok_or_else(|| OfficeError(format!("there is no slide {}", i + 1)))?
            .part
            .clone();
        let xml = self
            .package
            .text(&part)
            .ok_or_else(|| bad("slide missing"))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let sp = doc
            .descendants()
            .filter(|n| is_p(n, "sp"))
            .find(|sp| {
                path(*sp, &[(P, "nvSpPr"), (P, "cNvPr")])
                    .and_then(|c| c.attribute("id"))
                    .and_then(|v| v.parse::<u32>().ok())
                    == Some(id)
            })
            .ok_or_else(|| OfficeError(format!("slide {} has no text box {id}", i + 1)))?;
        let body = child(sp, P, "txBody")
            .ok_or_else(|| OfficeError(format!("shape {id} holds no text")))?;
        let a = prefix_for(&doc, A, "a");
        let old: Vec<Node> = body.children().filter(|n| is_a(n, "p")).collect();
        let old_text: Vec<String> = old.iter().map(|p| para_text(*p)).collect();
        let new: Vec<String> = text
            .split('\n')
            .map(|l| l.trim_end_matches('\r').to_string())
            .collect();
        let mut paras = String::new();
        let mut last = 0usize;
        for step in align(&old_text, &new) {
            match step {
                Step::Same(o, _) => {
                    paras.push_str(&xml[old[o].range()]);
                    last = o;
                }
                Step::Old(o) => last = o,
                Step::New(j) => {
                    paras.push_str(&build_para(&xml, old.get(last).copied(), &new[j], &a));
                }
            }
        }
        // Keep what comes before the first paragraph (body and list
        // settings) and after the last.
        let range = body.range();
        let (start, end) = match (old.first(), old.last()) {
            (Some(f), Some(l)) => (f.range().start, l.range().end),
            _ => {
                let close = xml[range.clone()]
                    .rfind("</")
                    .map_or(range.end, |e| range.start + e);
                (close, close)
            }
        };
        let out = format!("{}{paras}{}", &xml[..start], &xml[end..]);
        self.package.set(&part, out.into_bytes());
        Ok(())
    }
}

/// Writes one paragraph like `template`: its paragraph settings, and its
/// first run's character settings.
fn build_para(xml: &str, template: Option<Node>, line: &str, a: &str) -> String {
    let t = |n: &str| tag(a, n);
    let ppr = template
        .and_then(|p| child(p, A, "pPr"))
        .map(|n| xml[n.range()].to_string())
        .unwrap_or_default();
    let rpr = template
        .and_then(|p| {
            p.children()
                .filter(|r| is_a(r, "r"))
                .find_map(|r| child(r, A, "rPr"))
        })
        .map(|n| xml[n.range()].to_string())
        .or_else(|| {
            template
                .and_then(|p| child(p, A, "endParaRPr"))
                .map(|n| rename_end(&xml[n.range()], a))
        })
        .unwrap_or_default();
    let mut s = format!("<{}>{ppr}", t("p"));
    if line.is_empty() {
        let end = if rpr.is_empty() {
            String::new()
        } else {
            to_end(&rpr, a)
        };
        s.push_str(&end);
    } else {
        for (k, piece) in line.split(LINE_BREAK).enumerate() {
            if k > 0 {
                s.push_str(&format!("<{}/>", t("br")));
            }
            if !piece.is_empty() {
                s.push_str(&format!(
                    "<{r}>{rpr}<{tt}>{}</{tt}></{r}>",
                    escape(piece),
                    r = t("r"),
                    tt = t("t")
                ));
            }
        }
    }
    s.push_str(&format!("</{}>", t("p")));
    s
}

/// `endParaRPr` settings turned into run settings (`rPr`).
fn rename_end(end: &str, a: &str) -> String {
    let from = tag(a, "endParaRPr");
    end.replacen(&format!("<{from}"), &format!("<{}", tag(a, "rPr")), 1)
        .replacen(&format!("</{from}>"), &format!("</{}>", tag(a, "rPr")), 1)
}

/// Run settings turned into end-of-paragraph settings.
fn to_end(rpr: &str, a: &str) -> String {
    let from = tag(a, "rPr");
    let to = tag(a, "endParaRPr");
    rpr.replacen(&format!("<{from}"), &format!("<{to}"), 1)
        .replacen(&format!("</{from}>"), &format!("</{to}>"), 1)
}

impl Presentation {
    fn index(&self, i: usize) -> Result<&SlideRef> {
        self.slides
            .get(i)
            .ok_or_else(|| OfficeError(format!("there is no slide {}", i + 1)))
    }

    fn free_part(&self) -> String {
        (1..)
            .map(|n| format!("ppt/slides/slide{n}.xml"))
            .find(|p| self.package.get(p).is_none())
            .unwrap_or_default()
    }

    fn next_id(&self) -> u32 {
        self.slides
            .iter()
            .map(|s| s.id)
            .max()
            .unwrap_or(255)
            .max(255)
            + 1
    }

    /// Registers a new slide part (already written) after slide `after`
    /// (or first, when `after` is `None`) and returns its index.
    fn register(&mut self, part: String, after: Option<usize>) -> usize {
        self.package.ensure_override(&part, SLIDE_TYPE);
        let target = part.trim_start_matches("ppt/").to_string();
        let rel = self.package.add_rel(
            "ppt/presentation.xml",
            &format!("{REL}/slide"),
            &target,
            false,
        );
        let at = after.map_or(0, |a| (a + 1).min(self.slides.len()));
        let id = self.next_id();
        self.slides.insert(at, SlideRef { id, rel, part });
        at
    }

    /// Adds an empty slide after slide `after`, with the same layout (its
    /// title and text placeholders, empty). Returns the new slide's index.
    pub fn add_slide(&mut self, after: usize) -> Result<usize> {
        let from = self
            .index(after.min(self.count().saturating_sub(1)))?
            .part
            .clone();
        let mut layout = self
            .related(&from, "/slideLayout")
            .ok_or_else(|| bad("a slide has no layout"))?;
        // After a title slide, the next slide gets title and text, as in
        // PowerPoint, when the master has such a layout.
        if let Some(next) = self.content_layout_after(&layout) {
            layout = next;
        }
        let layout_xml = self
            .package
            .text(&layout)
            .ok_or_else(|| bad("layout missing"))?;
        let ldoc = Xml::parse(&layout_xml).map_err(|e| bad(&e.to_string()))?;
        let mut shapes = String::new();
        let mut id = 2;
        for sp in ldoc.descendants().filter(|n| is_p(n, "sp")) {
            let Some(ph) = path(sp, &[(P, "nvSpPr"), (P, "nvPr"), (P, "ph")]) else {
                continue;
            };
            let ty = ph.attribute("type").unwrap_or("body");
            if matches!(
                ty,
                "dt" | "ftr"
                    | "sldNum"
                    | "hdr"
                    | "pic"
                    | "chart"
                    | "tbl"
                    | "media"
                    | "clipArt"
                    | "dgm"
            ) {
                continue;
            }
            let mut attrs = String::new();
            for a in ["type", "orient", "sz", "idx"] {
                if let Some(v) = ph.attribute(a) {
                    attrs.push_str(&format!(" {a}=\"{}\"", escape(v)));
                }
            }
            let name = path(sp, &[(P, "nvSpPr"), (P, "cNvPr")])
                .and_then(|c| c.attribute("name"))
                .unwrap_or("Placeholder");
            shapes.push_str(&format!(
                "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph{attrs}/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>",
                escape(name)
            ));
            id += 1;
        }
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<p:sld xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"
        );
        let part = self.free_part();
        self.package.set(&part, xml.into_bytes());
        let target = relative(&part, &layout);
        self.package
            .add_rel(&part, &format!("{REL}/slideLayout"), &target, false);
        Ok(self.register(part, Some(after)))
    }

    /// For a title-slide layout, its master's title-and-text layout.
    fn content_layout_after(&self, layout: &str) -> Option<String> {
        let kind_of = |part: &str| {
            let xml = self.package.text(part)?;
            let doc = Xml::parse(&xml).ok()?;
            Some(
                doc.root_element()
                    .attribute("type")
                    .unwrap_or("")
                    .to_string(),
            )
        };
        if kind_of(layout)? != "title" {
            return None;
        }
        let master = self.related(layout, "/slideMaster")?;
        self.package
            .rels(&master)
            .into_iter()
            .filter(|r| r.kind.ends_with("/slideLayout"))
            .map(|r| resolve(&master, &r.target))
            .find(|part| kind_of(part).as_deref() == Some("obj"))
    }

    /// Puts a picture (PNG, JPEG or GIF bytes) in the middle of slide `i`,
    /// at most two thirds of the slide's width and height, its shape kept.
    /// Returns the new shape's id.
    pub fn add_picture(&mut self, i: usize, data: &[u8], name: &str) -> Result<u32> {
        let (ext, px_w, px_h) = picture_size(data)
            .filter(|(_, w, h)| *w > 0 && *h > 0)
            .ok_or_else(|| OfficeError("only PNG, JPEG and GIF pictures can be added".into()))?;
        let part = self.index(i)?.part.clone();
        let xml = self
            .package
            .text(&part)
            .ok_or_else(|| bad("slide missing"))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let tree = doc
            .descendants()
            .find(|n| is_p(n, "spTree"))
            .ok_or_else(|| bad("slide has no shapes"))?;
        let id = doc
            .descendants()
            .filter(|n| is_p(n, "cNvPr"))
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(1)
            + 1;
        // the picture file and the slide's link to it
        let media = (1..)
            .map(|n| format!("ppt/media/image{n}.{ext}"))
            .find(|p| self.package.get(p).is_none())
            .unwrap_or_default();
        self.package.set(&media, data.to_vec());
        self.package
            .ensure_default_type(ext, &format!("image/{ext}"));
        let rid = self.package.add_rel(
            &part,
            &format!("{REL}/image"),
            &relative(&part, &media),
            false,
        );
        // fitted into two thirds of the slide, centred
        let (sw, sh) = self.size;
        let scale = (sw * 2.0 / 3.0 / px_w as f32).min(sh * 2.0 / 3.0 / px_h as f32);
        let (w, h) = (px_w as f32 * scale, px_h as f32 * scale);
        let emu = |v: f32| (v * EMU).round() as i64;
        let (x, y) = (emu((sw - w) / 2.0), emu((sh - h) / 2.0));
        let (cx, cy) = (emu(w), emu(h));
        let (p, a) = (prefix_for(&doc, P, "p"), prefix_for(&doc, A, "a"));
        let r = prefix_for(&doc, R, "r");
        let (pt, at) = (|n: &str| tag(&p, n), |n: &str| tag(&a, n));
        let name = escape(name);
        let mut pic = format!(
            "<{pic}><{nv}><{c} id=\"{id}\" name=\"{name}\" descr=\"{name}\"/><{cp}><{locks} noChangeAspect=\"1\"/></{cp}><{nvpr}/></{nv}><{fill}><{blip} {r}:embed=\"{rid}\"/><{stretch}><{rect}/></{stretch}></{fill}><{sppr}><{xfrm}><{off} x=\"{x}\" y=\"{y}\"/><{ext_} cx=\"{cx}\" cy=\"{cy}\"/></{xfrm}><{geom} prst=\"rect\"><{av}/></{geom}></{sppr}></{pic}>",
            pic = pt("pic"),
            nv = pt("nvPicPr"),
            c = pt("cNvPr"),
            cp = pt("cNvPicPr"),
            locks = at("picLocks"),
            nvpr = pt("nvPr"),
            fill = pt("blipFill"),
            blip = at("blip"),
            stretch = at("stretch"),
            rect = at("fillRect"),
            sppr = pt("spPr"),
            xfrm = at("xfrm"),
            off = at("off"),
            ext_ = at("ext"),
            geom = at("prstGeom"),
            av = at("avLst"),
        );
        // a slide that never used one of these says here what it means
        let mut declare = String::new();
        for (ns, pre) in [(A, &a), (R, &r)] {
            if doc.root_element().lookup_prefix(ns).is_none() {
                declare.push_str(&format!(" xmlns:{pre}=\"{ns}\""));
            }
        }
        if !declare.is_empty() {
            let open = format!("<{}", pt("pic"));
            pic = pic.replacen(&open, &format!("{open}{declare}"), 1);
        }
        let range = tree.range();
        let close = range.start
            + xml[range.clone()]
                .rfind("</")
                .ok_or_else(|| bad("slide shapes"))?;
        let out = format!("{}{pic}{}", &xml[..close], &xml[close..]);
        self.package.set(&part, out.into_bytes());
        Ok(id)
    }

    /// Copies slide `i` (without its speaker notes) to just after it.
    /// Returns the copy's index.
    pub fn duplicate(&mut self, i: usize) -> Result<usize> {
        let from = self.index(i)?.part.clone();
        let xml = self
            .package
            .get(&from)
            .ok_or_else(|| bad("slide missing"))?
            .to_vec();
        let part = self.free_part();
        self.package.set(&part, xml);
        let rels: Vec<_> = self
            .package
            .rels(&from)
            .into_iter()
            .filter(|r| !r.kind.ends_with("/notesSlide"))
            .collect();
        let mut out = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">".to_string();
        for r in rels {
            let mode = if r.external {
                " TargetMode=\"External\""
            } else {
                ""
            };
            out.push_str(&format!(
                "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
                escape(&r.id),
                escape(&r.kind),
                escape(&r.target)
            ));
        }
        out.push_str("</Relationships>");
        self.package
            .set(&Package::rels_name(&part), out.into_bytes());
        Ok(self.register(part, Some(i)))
    }

    /// Deletes slide `i` (and its speaker notes). The last slide cannot be
    /// deleted.
    pub fn delete(&mut self, i: usize) -> Result<()> {
        self.index(i)?;
        if self.count() == 1 {
            return Err(OfficeError(
                "a presentation keeps at least one slide".into(),
            ));
        }
        let s = self.slides.remove(i);
        if let Some(notes) = self.related(&s.part, "/notesSlide") {
            self.package.remove(&notes);
            self.package.remove(&Package::rels_name(&notes));
            self.package.remove_override(&notes);
        }
        self.package.remove_rel("ppt/presentation.xml", &s.rel);
        self.package.remove(&s.part);
        self.package.remove(&Package::rels_name(&s.part));
        self.package.remove_override(&s.part);
        Ok(())
    }

    /// Moves slide `from` so it becomes slide `to` (both counted from 0).
    pub fn move_slide(&mut self, from: usize, to: usize) -> Result<()> {
        self.index(from)?;
        let s = self.slides.remove(from);
        self.slides.insert(to.min(self.slides.len()), s);
        Ok(())
    }

    /// Shows or hides a slide in the slide show.
    pub fn set_hidden(&mut self, i: usize, hidden: bool) -> Result<()> {
        let part = self.index(i)?.part.clone();
        let xml = self
            .package
            .text(&part)
            .ok_or_else(|| bad("slide missing"))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let root = doc.root_element();
        let head_end =
            root.range().start + xml[root.range()].find('>').ok_or_else(|| bad("slide"))?;
        let mut head = xml[root.range().start..head_end].to_string();
        if let Some(at) = head.find(" show=\"") {
            let close = head[at + 7..]
                .find('"')
                .map_or(head.len(), |e| at + 7 + e + 1);
            head.replace_range(at..close, "");
        }
        let head = head.trim_end_matches('/').to_string();
        let head = if hidden {
            format!("{head} show=\"0\"")
        } else {
            head
        };
        let self_closing = xml[..head_end].ends_with('/');
        let rest_from = if self_closing { head_end - 1 } else { head_end };
        let out = format!("{}{head}{}", &xml[..root.range().start], &xml[rest_from..]);
        self.package.set(&part, out.into_bytes());
        Ok(())
    }

    /// The presentation as the bytes of a .pptx file.
    pub fn to_pptx(&self) -> Result<Vec<u8>> {
        let mut package = self.package.clone();
        let part = "ppt/presentation.xml";
        let xml = package.text(part).ok_or_else(|| bad("presentation part"))?;
        let doc = Xml::parse(&xml).map_err(|e| bad(&e.to_string()))?;
        let root = doc.root_element();
        let p = prefix_for(&doc, P, "p");
        let r = root.lookup_prefix(R).map(str::to_string);
        let (r, head) = match r {
            Some(r) => (r, None),
            None => ("r".to_string(), Some(format!(" xmlns:r=\"{R}\""))),
        };
        let mut list = format!("<{}>", tag(&p, "sldIdLst"));
        for s in &self.slides {
            list.push_str(&format!(
                "<{} id=\"{}\" {r}:id=\"{}\"/>",
                tag(&p, "sldId"),
                s.id,
                escape(&s.rel)
            ));
        }
        list.push_str(&format!("</{}>", tag(&p, "sldIdLst")));
        let mut out = match child(root, P, "sldIdLst") {
            Some(old) => format!(
                "{}{list}{}",
                &xml[..old.range().start],
                &xml[old.range().end..]
            ),
            None => {
                let after = child(root, P, "sldMasterIdLst")
                    .map(|m| m.range().end)
                    .ok_or_else(|| bad("no masters"))?;
                format!("{}{list}{}", &xml[..after], &xml[after..])
            }
        };
        if let Some(ns) = head {
            let start = root.range().start;
            let end = start + out[start..].find('>').unwrap_or(0);
            out.insert_str(end, &ns);
        }
        package.set(part, out.into_bytes());
        // The slide count in the document properties.
        if let Some(app) = package.text("docProps/app.xml")
            && let (Some(a), Some(b)) = (app.find("<Slides>"), app.find("</Slides>"))
        {
            let fixed = format!("{}<Slides>{}{}", &app[..a], self.count(), &app[b..]);
            package.set("docProps/app.xml", fixed.into_bytes());
        }
        package.write()
    }
}

/// The target of a relationship from `from` to `to` (both part names).
fn relative(from: &str, to: &str) -> String {
    let from_dir: Vec<&str> = from.split('/').collect();
    let from_dir = &from_dir[..from_dir.len().saturating_sub(1)];
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dir
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: Vec<&str> = vec![".."; from_dir.len() - common];
    out.extend(&to_parts[common..]);
    out.join("/")
}

#[cfg(test)]
mod tests;
