//! Arabic shaping and subset Type3 fonts. Outlines use the same variation coordinates as the
//! shaper; each glyph names its letters, and ActualText the source of lines without Arabic.
use std::{borrow::Cow, collections::BTreeMap, fmt::Write as _, sync::OnceLock};

use harfrust::{Direction, ShaperData, ShaperInstance, UnicodeBuffer};
use skrifa::{
    FontRef, MetadataProvider,
    instance::Size,
    outline::{DrawSettings, OutlinePen},
};
use unicode_bidi::BidiInfo;

use crate::{CID_FONT, EXT_FONT, Error, FONT_COUNT, Font, Run, TextDirection, n, pdf_ext_string, pdf_string, pdf_utf16_string, run_kind};

static ARABIC_FONT: &[u8] = include_bytes!("../../../crates/hc-pdf/fonts/NotoSansArabic-Regular.ttf");
/// Signs, Greek and the like that the standard fonts and the Arabic face lack.
static SIGNS_FONT: &[u8] = include_bytes!("../../../crates/hc-pdf/fonts/HypercubeSigns-Regular.ttf");
/// Marks a glyph number as one of the signs face.
const SIGN: u32 = 1 << 31;

const MAX_TEXT_BYTES: usize = 128 * 1024;
const MAX_OUTLINE_BYTES: usize = 256 * 1024;
const MAX_SUBSET_BYTES: usize = 64 * 1024 * 1024;
const MAX_SUBSET_GLYPHS: usize = 16_384;
const SYNTHETIC_BOLD_STROKE: f32 = 30.0;

/// How `text` set in `font` is drawn. Symbol keeps its own one-run encoding, and Arabic without
/// an installed or bundled face falls back to the standard fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shaping {
    Plain,
    Shaped,
    NoFont,
}

pub(crate) fn shaping(font: Font, text: &str) -> Shaping {
    if font == Font::Symbol || !(needed(text) || text.chars().any(|ch| sign(ch).is_some())) {
        return Shaping::Plain;
    }
    match face(bold(font)) {
        Ok(None) => Shaping::NoFont,
        Ok(Some(_)) | Err(_) => Shaping::Shaped,
    }
}

pub(crate) fn shaped(font: Font, text: &str) -> bool {
    shaping(font, text) == Shaping::Shaped
}

pub(crate) fn needed(text: &str) -> bool {
    text.chars().any(|ch| matches!(ch as u32, 0x0600..=0x06ff | 0x0750..=0x077f | 0x0870..=0x089f | 0x08a0..=0x08ff | 0xfb50..=0xfdff | 0xfe70..=0xfefc | 0x10e60..=0x10e7f | 0x1ee00..=0x1eeff))
}

fn bold(font: Font) -> bool {
    matches!(
        font,
        Font::HelveticaBold | Font::HelveticaBoldOblique | Font::TimesBold | Font::TimesBoldItalic | Font::CourierBold | Font::CourierBoldOblique
    )
}

fn italic(font: Font) -> bool {
    matches!(
        font,
        Font::HelveticaOblique
            | Font::HelveticaBoldOblique
            | Font::TimesItalic
            | Font::TimesBoldItalic
            | Font::CourierOblique
            | Font::CourierBoldOblique
    )
}

struct Face {
    bytes: Cow<'static, [u8]>,
    data: ShaperData,
    instance: ShaperInstance,
    synthetic_bold: bool,
}

impl Face {
    fn new(bytes: Cow<'static, [u8]>, bold: bool) -> Result<Self, Error> {
        let font = FontRef::from_index(&bytes, 0).map_err(|e| Error(format!("Invalid Arabic PDF font: {e}")))?;
        if !"العربية١٢٣".chars().all(|ch| font.charmap().map(ch).is_some()) {
            return Err(Error("The PDF font lacks Arabic glyphs".into()));
        }
        let data = ShaperData::new(&font);
        let instance = ShaperInstance::from_variations(&font, [("wght", if bold { 700.0 } else { 400.0 })]);
        Ok(Self { bytes, data, instance, synthetic_bold: false })
    }

    fn font(&self) -> Result<FontRef<'_>, Error> {
        FontRef::from_index(&self.bytes, 0).map_err(|e| Error(format!("Invalid Arabic PDF font: {e}")))
    }
}

/// The Arabic face for a weight.
fn face(is_bold: bool) -> Result<Option<&'static Face>, Error> {
    static REGULAR: OnceLock<Result<Option<Face>, Error>> = OnceLock::new();
    static BOLD: OnceLock<Result<Option<Face>, Error>> = OnceLock::new();
    let cache = if is_bold { &BOLD } else { &REGULAR };
    let load = || {
        let mut face = Face::new(Cow::Borrowed(ARABIC_FONT), is_bold)?;
        // The face has one weight: bold is stroked.
        face.synthetic_bold = is_bold;
        Ok(Some(face))
    };
    cache.get_or_init(load).as_ref().map(Option::as_ref).map_err(Error::clone)
}

fn loaded_face(font: Font) -> Result<&'static Face, Error> {
    face(bold(font))?.ok_or_else(|| Error("Arabic PDF export needs Noto Sans Arabic".into()))
}

fn signs() -> Option<&'static FontRef<'static>> {
    static FONT: OnceLock<Option<FontRef<'static>>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::from_index(SIGNS_FONT, 0).ok()).as_ref()
}

/// The glyph and width of a character only the signs face has.
fn sign(ch: char) -> Option<(u32, f32)> {
    if !matches!(run_kind(ch), Run::Cid) {
        return None;
    }
    let raw = signs()?;
    let id = raw.charmap().map(ch)?;
    let width = raw.glyph_metrics(Size::new(1000.0), skrifa::instance::LocationRef::default()).advance_width(id)?;
    Some((id.to_u32() | SIGN, width))
}

#[derive(Debug)]
pub(crate) enum Item {
    Glyph {
        id: u32,
        x: f32,
        y: f32,
        source: String,
    },
    Latin {
        text: String,
        x: f32,
    },
    /// Latin Extended-A letters WinAnsiEncoding lacks, set in the face's extended font.
    Ext {
        text: String,
        x: f32,
    },
    Cid {
        text: String,
        x: f32,
    },
}

pub(crate) struct Layout {
    pub items: Vec<Item>,
    pub width: f32,
}

/// Positions are in 1/1000 em, matching the Type3 font matrix.
pub(crate) fn layout(font: Font, text: &str, direction: TextDirection) -> Result<Layout, Error> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error("Arabic PDF text exceeds the 128 KiB per-line limit".into()));
    }
    let direction = if direction == TextDirection::Context { direction.resolve(text) } else { direction };
    let face = loaded_face(font)?;
    let raw = face.font()?;
    let shaper = face.data.shaper(&raw).instance(Some(&face.instance)).build();
    let units = shaper.units_per_em();
    if units <= 0 {
        return Err(Error("Arabic PDF font has invalid units per em".into()));
    }
    let scale = 1000.0 / units as f32;
    let single_line: String = text.chars().map(|ch| if is_paragraph_break(ch) { ' ' } else { ch }).collect();
    let text = single_line.as_str();
    let bidi = BidiInfo::new(text, direction.level());
    let mut layout = Layout { items: Vec::new(), width: 0.0 };
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels.get(run.start).is_some_and(|level| level.is_rtl());
            let run_text = text.get(run.clone()).ok_or_else(|| Error("Invalid PDF text boundary".into()))?;
            let mut spans = Vec::new();
            let mut start = 0;
            let mut embedded = None;
            for (i, ch) in run_text.char_indices() {
                let supported = embeddable(raw.charmap().map(ch).is_some(), ch);
                if embedded.is_some_and(|v| v != supported) {
                    spans.push((start..i, embedded.unwrap_or(false)));
                    start = i;
                }
                embedded = Some(supported);
            }
            spans.push((start..run_text.len(), embedded.unwrap_or(false)));
            if rtl {
                spans.reverse();
            }
            for (span, embedded) in spans {
                let part = run_text.get(span.clone()).ok_or_else(|| Error("Invalid PDF text boundary".into()))?;
                if !embedded {
                    let part = part.chars().map(|ch| if is_line_break(ch) { ' ' } else { ch });
                    let part: Vec<char> = if rtl { part.rev().map(mirror_ansi).collect() } else { part.collect() };
                    for run in part.chunk_by(|a, b| run_kind(*a) == run_kind(*b) && sign(*a).is_none() && sign(*b).is_none()) {
                        if let [ch] = run
                            && let Some((id, width)) = sign(*ch)
                        {
                            layout.items.push(Item::Glyph { id, x: layout.width, y: 0.0, source: ch.to_string() });
                            layout.width += width;
                            continue;
                        }
                        let (text, x) = (run.iter().collect(), layout.width);
                        layout.width += run.iter().map(|&ch| f32::from(font.char_width(ch))).sum::<f32>();
                        layout.items.push(match run.first().map(|&ch| run_kind(ch)) {
                            Some(Run::Cid) => Item::Cid { text, x },
                            Some(Run::Ext) => Item::Ext { text, x },
                            _ => Item::Latin { text, x },
                        });
                    }
                    continue;
                }
                let mut buffer = UnicodeBuffer::new();
                buffer.push_str(part);
                buffer.set_pre_context(run_text.get(..span.start).unwrap_or_default());
                buffer.set_post_context(run_text.get(span.end..).unwrap_or_default());
                buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
                buffer.set_flags(harfrust::BufferFlags::REMOVE_DEFAULT_IGNORABLES);
                if needed(part) {
                    buffer.set_script(harfrust::script::ARABIC);
                }
                buffer.guess_segment_properties();
                let shaped = shaper.shape(buffer, harfrust::ShapeOptions::new());
                let mut clusters: Vec<_> = shaped.glyph_infos().iter().map(|g| g.cluster as usize).collect();
                clusters.push(part.len());
                clusters.sort_unstable();
                clusters.dedup();
                let mut previous_cluster = None;
                for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                    if info.glyph_id == 0 {
                        return Err(Error("The Arabic PDF font produced a missing glyph".into()));
                    }
                    let cluster = info.cluster as usize;
                    let source = if previous_cluster == Some(cluster) {
                        String::new()
                    } else {
                        let index = clusters.binary_search(&cluster).map_err(|_| Error("Invalid PDF glyph cluster".into()))?;
                        let end = clusters.get(index + 1).copied().ok_or_else(|| Error("Invalid PDF glyph cluster".into()))?;
                        part.get(cluster..end).ok_or_else(|| Error("Invalid PDF glyph cluster".into()))?.to_string()
                    };
                    previous_cluster = Some(cluster);
                    layout.items.push(Item::Glyph {
                        id: info.glyph_id,
                        x: layout.width + pos.x_offset as f32 * scale,
                        y: pos.y_offset as f32 * scale,
                        source,
                    });
                    layout.width += pos.x_advance as f32 * scale;
                }
            }
        }
    }
    Ok(layout)
}

pub(crate) fn vertical_extents(font: Font, text: &str, direction: TextDirection) -> Result<(f32, f32), Error> {
    let layout = layout(font, text, direction)?;
    let face = loaded_face(font)?;
    let raw = face.font()?;
    let metrics = raw.glyph_metrics(Size::new(1000.0), skrifa::instance::LocationRef::new(face.instance.coords()));
    let (mut ascent, mut descent) = (0.0_f32, 0.0_f32);
    for item in layout.items {
        match item {
            Item::Glyph { id, .. } if id & SIGN != 0 => {
                ascent = ascent.max(800.0);
                descent = descent.max(220.0);
            }
            Item::Glyph { id, y, .. } => {
                let (bottom, top) = if let Some(bounds) = metrics.bounds(id.into()) {
                    (bounds.y_min, bounds.y_max)
                } else {
                    let glyph = raw.outline_glyphs().get(id.into()).ok_or_else(|| Error("Missing Arabic PDF glyph outline".into()))?;
                    let mut pen = Pen::default();
                    glyph
                        .draw(DrawSettings::unhinted(Size::new(1000.0), skrifa::instance::LocationRef::new(face.instance.coords())), &mut pen)
                        .map_err(|e| Error(format!("Cannot measure Arabic PDF glyph: {e}")))?;
                    if pen.full {
                        return Err(Error("Arabic PDF glyph exceeds the outline size limit".into()));
                    }
                    (pen.bounds[1], pen.bounds[3])
                };
                ascent = ascent.max(y + top);
                descent = descent.max(-y - bottom);
            }
            Item::Latin { .. } | Item::Ext { .. } | Item::Cid { .. } => {
                ascent = ascent.max(800.0);
                descent = descent.max(220.0);
            }
        }
    }
    // Ordinary words share the baseline of the numbers beside them, whatever tails they have: the
    // space around a line holds those. Only piled up marks move a line.
    if ascent <= 1000.0 && descent <= 380.0 {
        return Ok((800.0, 220.0));
    }
    Ok((ascent, descent))
}

/// Whether standard-font `text` is drawn in its logical order, unchanged.
pub(crate) fn is_logical_order(text: &str, direction: TextDirection) -> bool {
    direction != TextDirection::RightToLeft && !text.chars().any(is_control)
}

/// Bidi reordering for standard-font text requires no optional Arabic font.
pub(crate) fn latin_visual(text: &str, direction: TextDirection) -> Result<Cow<'_, str>, Error> {
    if is_logical_order(text, direction) {
        return Ok(Cow::Borrowed(text));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error("Bidirectional PDF text exceeds the 128 KiB per-line limit".into()));
    }
    let single_line: String = text.chars().map(|ch| if is_paragraph_break(ch) { ' ' } else { ch }).collect();
    let text = single_line.as_str();
    let bidi = BidiInfo::new(text, direction.level());
    let mut out = String::with_capacity(text.len());
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            let part = text.get(run.clone()).unwrap_or_default();
            if levels.get(run.start).is_some_and(|level| level.is_rtl()) {
                out.extend(part.chars().rev().filter(|ch| !is_control(*ch)).map(mirror_ansi));
            } else {
                out.extend(part.chars().filter(|ch| !is_control(*ch)));
            }
        }
    }
    Ok(Cow::Owned(out))
}

fn mirror_ansi(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        '≤' => '≥',
        '≥' => '≤',
        other => other,
    }
}

/// Whether a character is drawn from the embedded Arabic face. Line breaks never are, so the
/// fallback path draws them as spaces even when the face maps them.
fn embeddable(mapped: bool, ch: char) -> bool {
    (mapped || is_control(ch)) && !is_line_break(ch)
}

fn is_line_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Bidi paragraph separators (class B). A drawn line is one paragraph: left in, they would split it
/// into paragraphs laid out left to right, swapping the parts of a right-to-left line.
fn is_paragraph_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}')
}

fn is_control(ch: char) -> bool {
    matches!(ch, '\u{061c}' | '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[derive(Default)]
pub(crate) struct Subset {
    keys: BTreeMap<(u32, bool, bool, String), usize>,
    glyphs: Vec<Glyph>,
    bytes: usize,
    /// Some text on the page set a run in the CJK CID font, so the page must declare it.
    pub(crate) uses_cid: bool,
    /// The faces (by [`Font::index`]) whose Latin Extended-A font some text on the page used.
    pub(crate) uses_ext: [bool; FONT_COUNT],
}

struct Glyph {
    path: String,
    width: f32,
    source: String,
    bounds: [f32; 4],
    emboldened: bool,
}

/// The Type3 glyph procedure: a filled outline, also stroked in the text colour when emboldened.
fn glyph_procedure(glyph: &Glyph) -> String {
    if glyph.emboldened {
        format!("{} 0 d0\n{} w 1 j\n{}B\n", n(glyph.width), n(SYNTHETIC_BOLD_STROKE), glyph.path)
    } else {
        format!("{} 0 d0\n{}f\n", n(glyph.width), glyph.path)
    }
}

impl Subset {
    fn insert(&mut self, font: Font, id: u32, source: String) -> Result<usize, Error> {
        let key = (id, bold(font), italic(font), source.clone());
        if let Some(index) = self.keys.get(&key) {
            return Ok(*index);
        }
        if self.glyphs.len() >= MAX_SUBSET_GLYPHS {
            return Err(Error("PDF page has too many distinct Arabic glyphs".into()));
        }
        let is_sign = id & SIGN != 0;
        let id = id & !SIGN;
        let face = loaded_face(font)?;
        let (raw, location) = if is_sign {
            (signs().cloned().ok_or_else(|| Error("Missing PDF signs font".into()))?, skrifa::instance::LocationRef::default())
        } else {
            (face.font()?, skrifa::instance::LocationRef::new(face.instance.coords()))
        };
        let glyph = raw.outline_glyphs().get(id.into()).ok_or_else(|| Error("Missing Arabic PDF glyph outline".into()))?;
        let width =
            raw.glyph_metrics(Size::new(1000.0), location).advance_width(id.into()).ok_or_else(|| Error("Missing Arabic PDF glyph width".into()))?;
        let mut pen = Pen { shear: if italic(font) { 0.212_556_56 } else { 0.0 }, ..Default::default() };
        glyph.draw(DrawSettings::unhinted(Size::new(1000.0), location), &mut pen).map_err(|e| Error(format!("Cannot draw Arabic PDF glyph: {e}")))?;
        if pen.full || self.bytes.saturating_add(pen.path.len()).saturating_add(source.len().saturating_mul(2)) > MAX_SUBSET_BYTES {
            return Err(Error("Arabic PDF outlines exceed the page size limit".into()));
        }
        let index = self.glyphs.len();
        self.bytes += pen.path.len() + source.len() * 2;
        let emboldened = face.synthetic_bold;
        let grow = if emboldened { SYNTHETIC_BOLD_STROKE / 2.0 } else { 0.0 };
        let [x0, y0, x1, y1] = pen.bounds;
        self.glyphs.push(Glyph { path: pen.path, width, source, bounds: [x0 - grow, y0 - grow, x1 + grow, y1 + grow], emboldened });
        self.keys.insert(key, index);
        Ok(index)
    }

    pub(crate) fn text(&mut self, font: Font, text: &str, size: f32, direction: TextDirection) -> Result<String, Error> {
        let layout = layout(font, text, direction)?;
        // Readers put the letters of an Arabic line in reading order themselves, from where they
        // stand. They do the same to ActualText, which is in reading order already, and turn every
        // word round: so Arabic goes without it.
        let mut out = if needed(text) {
            "/Span << >> BDC\nBT\n".to_string()
        } else {
            format!("/Span << /ActualText {} >> BDC\nBT\n", unicode_string(text, true))
        };
        // The string being written: its font, its height and where its next letter would stand.
        let mut open: Option<(usize, f32, f32)> = None;
        for item in layout.items {
            if !matches!(item, Item::Glyph { .. }) && open.take().is_some() {
                out.push_str("] TJ\n");
            }
            match item {
                Item::Glyph { id, x, y, source } => {
                    let index = self.insert(font, id, source)?;
                    let width = self.glyphs.get(index).map_or(0.0, |g| g.width);
                    let code = index % 255 + 1;
                    match &mut open {
                        // Letters of a word stay one string: placed one by one, some readers take
                        // them for words, or lines, of their own.
                        Some((batch, height, pen)) if *batch == index / 255 && *height == y => {
                            let _ = write!(out, "{} <{code:02X}>", n(*pen - x));
                            *pen = x + width;
                        }
                        _ => {
                            if open.is_some() {
                                out.push_str("] TJ\n");
                            }
                            let _ = write!(
                                out,
                                "/A{} {} Tf 1 0 0 1 {} {} Tm [<{code:02X}>",
                                index / 255 + 1,
                                n(size),
                                n(x * size / 1000.0),
                                n(y * size / 1000.0),
                            );
                            open = Some((index / 255, y, x + width));
                        }
                    }
                }
                Item::Latin { text, x } => {
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", font.index() + 1, n(size), n(x * size / 1000.0), pdf_string(&text));
                }
                Item::Ext { text, x } => {
                    if let Some(used) = self.uses_ext.get_mut(font.index()) {
                        *used = true;
                    }
                    let _ = writeln!(
                        out,
                        "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj",
                        EXT_FONT + font.index() + 1,
                        n(size),
                        n(x * size / 1000.0),
                        pdf_ext_string(&text)
                    );
                }
                Item::Cid { text, x } => {
                    self.uses_cid = true;
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", CID_FONT + 1, n(size), n(x * size / 1000.0), pdf_utf16_string(&text));
                }
            }
        }
        if open.is_some() {
            out.push_str("] TJ\n");
        }
        out.push_str("ET\nEMC");
        Ok(out)
    }

    /// Writes the subset fonts into `out` and returns their page resource entries.
    pub(crate) fn write_objects(&self, next: &mut u32, out: &mut craft_pdf::classic::Writer) -> Result<String, Error> {
        let mut resources = String::new();
        for (batch, glyphs) in self.glyphs.chunks(255).enumerate() {
            let id = *next;
            let cmap_id = id + 1;
            *next += 2;
            let mut procs = String::new();
            let mut names = String::new();
            let mut widths = String::new();
            let mut mappings = Vec::new();
            let mut bounds = [0.0_f32; 4];
            for (i, glyph) in glyphs.iter().enumerate() {
                let code = i + 1;
                let _ = write!(procs, "/g{code} {} 0 R ", *next);
                let _ = write!(names, "/g{code} ");
                let _ = write!(widths, "{} ", n(glyph.width));
                let body = glyph_procedure(glyph);
                out.stream(*next, "", body.as_bytes())?;
                *next += 1;
                bounds[0] = bounds[0].min(glyph.bounds[0]);
                bounds[1] = bounds[1].min(glyph.bounds[1]);
                bounds[2] = bounds[2].max(glyph.bounds[2]);
                bounds[3] = bounds[3].max(glyph.bounds[3]);
                if !glyph.source.is_empty() {
                    mappings.push(format!("<{code:02X}> {}\n", unicode_string(&glyph.source, false)));
                }
            }
            let mut cmap = "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /GridCraftArabicUnicode def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n".to_string();
            for group in mappings.chunks(100) {
                let _ = writeln!(cmap, "{} beginbfchar", group.len());
                for mapping in group {
                    cmap.push_str(mapping);
                }
                cmap.push_str("endbfchar\n");
            }
            cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
            out.stream(cmap_id, "", cmap.as_bytes())?;
            out.object(id,
                &format!(
                    "<< /Type /Font /Subtype /Type3 /Name /GridCraftArabic /FontBBox [{} {} {} {}] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {procs}>> /Encoding << /Type /Encoding /Differences [1 {names}] >> /FirstChar 1 /LastChar {} /Widths [{widths}] /Resources << >> /ToUnicode {cmap_id} 0 R >>",
                    n(bounds[0]),
                    n(bounds[1]),
                    n(bounds[2]),
                    n(bounds[3]),
                    glyphs.len()
                ),
            )?;
            let _ = write!(resources, "/A{} {id} 0 R ", batch + 1);
        }
        Ok(resources)
    }
}

pub(crate) fn unicode_string(text: &str, bom: bool) -> String {
    let mut out = if bom { "<FEFF".to_string() } else { "<".to_string() };
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

#[derive(Default)]
struct Pen {
    path: String,
    point: [f32; 2],
    bounds: [f32; 4],
    shear: f32,
    full: bool,
}

impl Pen {
    fn point(&mut self, x: f32, y: f32) -> [f32; 2] {
        let x = x + self.shear * y;
        self.bounds[0] = self.bounds[0].min(x);
        self.bounds[1] = self.bounds[1].min(y);
        self.bounds[2] = self.bounds[2].max(x);
        self.bounds[3] = self.bounds[3].max(y);
        [x, y]
    }
    fn op(&mut self, value: &str) {
        if self.path.len().saturating_add(value.len()) > MAX_OUTLINE_BYTES {
            self.full = true;
        }
        if !self.full {
            self.path.push_str(value);
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} m\n", n(px), n(py)));
        self.point = [x, y];
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} l\n", n(px), n(py)));
        self.point = [x, y];
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.curve_to(
            self.point[0] + (cx - self.point[0]) * 2.0 / 3.0,
            self.point[1] + (cy - self.point[1]) * 2.0 / 3.0,
            x + (cx - x) * 2.0 / 3.0,
            y + (cy - y) * 2.0 / 3.0,
            x,
            y,
        );
    }
    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        let [cx, cy] = self.point(cx, cy);
        let [dx, dy] = self.point(dx, dy);
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} {} {} {} {} c\n", n(cx), n(cy), n(dx), n(dy), n(px), n(py)));
        self.point = [x, y];
    }
    fn close(&mut self) {
        self.op("h\n");
    }
}
