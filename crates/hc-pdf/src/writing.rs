//! Writing a line of text onto a page in any direction.
//!
//! The Unicode bidirectional algorithm puts the line's runs in the order
//! the reader sees them. Arabic runs are shaped (letters joined, lam-alef
//! and other ligatures) with the bundled Noto Sans Arabic and written as
//! real text: the file keeps a map from each drawn letter shape back to the
//! letters, so the text can be searched and copied. Latin runs use the
//! built-in PDF font the caller picks. What neither has (≥, ≤, β, arrows,
//! Greek, Cyrillic, ticks) is written the same way as Arabic, with a small
//! bundled font of signs.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use pdfium_render::prelude::*;
use rustybuzz::{Direction, Face, UnicodeBuffer};
use unicode_bidi::{BidiInfo, Level};

use crate::edit::standard_font_can_write;
use crate::{Document, PdfError, Result};

/// Noto Sans Arabic 2.000, SIL Open Font License 1.1 (see `fonts/OFL.txt`).
/// Not a later release: those draw the dots of a letter as signs of their
/// own, which stand between the letters when the text of a PDF is searched
/// or copied.
static ARABIC: &[u8] = include_bytes!("../fonts/NotoSansArabic-Regular.ttf");

/// The Arabic font the app carries, as a TrueType file.
pub fn arabic_font() -> &'static [u8] {
    ARABIC
}

fn engine(e: PdfiumError) -> PdfError {
    crate::told::working(e)
}

/// Greek, Cyrillic, arrows, maths and other signs, cut from the Noto Sans
/// fonts by `tools/make-signs-font.py`; the same licence.
static SIGNS: &[u8] = include_bytes!("../fonts/HypercubeSigns-Regular.ttf");

/// The font of signs, for the engines that lay out Office files.
pub fn signs_font() -> &'static [u8] {
    SIGNS
}

/// A font the app carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carried {
    Arabic,
    Signs,
}

impl Carried {
    fn file(self) -> &'static [u8] {
        match self {
            Carried::Arabic => ARABIC,
            Carried::Signs => SIGNS,
        }
    }

    pub(crate) fn face(self) -> &'static Face<'static> {
        static FACES: [OnceLock<Face<'static>>; 2] = [OnceLock::new(), OnceLock::new()];
        FACES[self as usize].get_or_init(|| {
            Face::from_slice(self.file(), 0).expect("the fonts the app carries are valid")
        })
    }

    fn can(self, c: char) -> bool {
        self.face().glyph_index(c).is_some()
    }

    fn codes(self) -> &'static Codes {
        static CODES: [OnceLock<Codes>; 2] = [OnceLock::new(), OnceLock::new()];
        CODES[self as usize].get_or_init(|| Codes::build(self))
    }
}

/// Whether a letter is written right to left (Arabic, Hebrew and the like).
pub(crate) fn is_rtl(c: char) -> bool {
    use unicode_bidi::BidiClass::{AL, R};
    matches!(unicode_bidi::bidi_class(c), R | AL)
}

fn is_arabic(c: char) -> bool {
    matches!(
        c as u32,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    )
}

fn latin_can(c: char) -> bool {
    let mut b = [0; 4];
    standard_font_can_write(c.encode_utf8(&mut b))
}

fn one_can_write(c: char) -> bool {
    c.is_whitespace() || latin_can(c) || Carried::Arabic.can(c) || Carried::Signs.can(c)
}

/// Whether every letter can be written, by a built-in font or one of the
/// fonts the app carries.
pub fn can_write(text: &str) -> bool {
    text.chars().all(one_can_write)
}

/// The letters of `text` that no font here can write, each once.
pub fn missing_letters(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for c in text.chars() {
        if !one_can_write(c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Says which letters cannot be written, with their numbers, as some of
/// them may not show on the reader's screen either.
pub(crate) fn cannot_write(text: &str) -> PdfError {
    let missing = missing_letters(text);
    let mut names: Vec<String> = missing
        .iter()
        .take(5)
        .map(|&c| format!("\u{2068}{c}\u{2069} (U+{:04X})", c as u32))
        .collect();
    if missing.len() > 5 {
        names.push(format!("and {} more", missing.len() - 5));
    }
    PdfError::Invalid(format!(
        "the text has letters that the fonts here cannot write: {}",
        names.join(", ")
    ))
}

/// A run of the line, in the order it is seen.
#[derive(Debug, PartialEq)]
pub(crate) enum Run {
    /// Written with a font the app carries, shaped; `rtl` for right to left.
    Shaped {
        font: Carried,
        text: String,
        rtl: bool,
    },
    /// Written with the built-in font.
    Plain(String),
}

/// The font a letter is written with (`None` is the built-in one), next to
/// letters written with `beside`. The built-in font is not used right to
/// left: it would not turn signs such as "<" and "(" round.
fn font_for(c: char, rtl: bool, beside: Option<Option<Carried>>) -> Option<Carried> {
    let can = |font: Option<Carried>| match font {
        None => !rtl && latin_can(c),
        Some(f) => f.can(c),
    };
    let neutral = !c.is_alphanumeric();
    if let Some(font) = beside
        && neutral
        && can(font)
    {
        return font;
    }
    if is_arabic(c) && can(Some(Carried::Arabic)) {
        return Some(Carried::Arabic);
    }
    [None, Some(Carried::Arabic), Some(Carried::Signs)]
        .into_iter()
        .find(|&f| can(f))
        .unwrap_or(Some(Carried::Signs))
}

/// Splits a line into runs in the order they are seen, and says whether
/// the line as a whole reads right to left. `base` is the direction of the
/// paragraph the line is in, when that is known.
pub(crate) fn visual_runs(text: &str, base: Option<bool>) -> (Vec<Run>, bool) {
    let text: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let base = base.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
    let info = BidiInfo::new(&text, base);
    let Some(para) = info.paragraphs.first() else {
        return (Vec::new(), false);
    };
    let rtl = para.level.is_rtl();
    let (levels, ranges) = info.visual_runs(para, para.range.clone());
    let mut out = Vec::new();
    for range in ranges {
        let run_rtl = levels[range.start].is_rtl();
        // Stretches by font.
        let mut stretches: Vec<(Option<Carried>, String)> = Vec::new();
        for c in text[range].chars() {
            let font = font_for(c, run_rtl, stretches.last().map(|(f, _)| *f));
            match stretches.last_mut() {
                Some((cur, s)) if *cur == font => s.push(c),
                _ => stretches.push((font, c.to_string())),
            }
        }
        if run_rtl {
            stretches.reverse();
        }
        for (font, text) in stretches {
            out.push(match font {
                Some(font) => Run::Shaped {
                    font,
                    text,
                    rtl: run_rtl,
                },
                None => Run::Plain(text),
            });
        }
    }
    (out, rtl)
}

/// How a carried font is written: each code (CID) names a glyph and the
/// letters it stands for. Codes below the glyph count are the glyphs
/// themselves with their usual letters; codes above are extra pairs, for
/// a glyph that stands for different letters in different words (a
/// final yeh drawn as alef maksura plus dots) or for none (the dots).
struct Codes {
    glyphs: u16,
    /// Letters of each code that has any.
    text: BTreeMap<u16, String>,
    /// Extra codes: (glyph, letters) to code.
    extra: BTreeMap<(u16, String), u16>,
    /// Glyph of each extra code, from `glyphs` up.
    extra_glyphs: Vec<u16>,
}

impl Codes {
    fn build(font: Carried) -> Codes {
        let f = font.face();
        let glyphs = f.number_of_glyphs();
        let mut text: BTreeMap<u16, String> = BTreeMap::new();
        // Presentation forms (old encodings of joined shapes) come last,
        // so a joined shape maps back to the plain letter.
        let presentation = |c: char| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF);
        let mut forms: Vec<(u16, char)> = Vec::new();
        if let Some(cmap) = f.tables().cmap {
            for sub in cmap.subtables {
                if !sub.is_unicode() {
                    continue;
                }
                sub.codepoints(|cp| {
                    if let (Some(c), Some(g)) = (char::from_u32(cp), sub.glyph_index(cp)) {
                        if presentation(c) {
                            forms.push((g.0, c));
                        } else {
                            text.entry(g.0).or_insert_with(|| c.to_string());
                        }
                    }
                });
            }
        }
        let mut codes = Codes {
            glyphs,
            text,
            extra: BTreeMap::new(),
            extra_glyphs: Vec::new(),
        };
        let tatweel = '\u{0640}';
        let mut samples: Vec<String> = Vec::new();
        for cp in (0x0620..=0x064A).chain(0x0671..=0x06D3) {
            if font != Carried::Arabic {
                break;
            }
            if let Some(c) = char::from_u32(cp)
                && f.glyph_index(c).is_some()
            {
                samples.push(c.to_string());
                samples.push(format!("{tatweel}{c}{tatweel}"));
                samples.push(format!("{c}{tatweel}"));
                samples.push(format!("{tatweel}{c}"));
            }
        }
        let alefs: &[char] = if font == Carried::Arabic {
            &['\u{0627}', '\u{0623}', '\u{0625}', '\u{0622}']
        } else {
            &[]
        };
        for alef in alefs {
            samples.push(format!("\u{0644}{alef}"));
            samples.push(format!("{tatweel}\u{0644}{alef}"));
        }
        for sample in samples {
            for (g, letters) in shape(f, &sample, true).0 {
                if letters.contains(tatweel) {
                    continue;
                }
                match codes.text.get(&g) {
                    None if !letters.is_empty() => {
                        codes.text.insert(g, letters);
                    }
                    Some(t) if *t == letters => {}
                    None if letters.is_empty() => {}
                    _ => codes.add_extra(g, letters),
                }
            }
        }
        for (g, c) in forms {
            codes.text.entry(g).or_insert_with(|| c.to_string());
        }
        codes
    }

    fn add_extra(&mut self, glyph: u16, letters: String) {
        let next = self.glyphs as usize + self.extra_glyphs.len();
        if next > u16::MAX as usize || self.extra.contains_key(&(glyph, letters.clone())) {
            return;
        }
        let code = next as u16;
        self.extra.insert((glyph, letters.clone()), code);
        self.extra_glyphs.push(glyph);
        if !letters.is_empty() {
            self.text.insert(code, letters);
        }
    }

    /// The code to write for a glyph standing for `letters`.
    fn code(&self, glyph: u16, letters: &str) -> u32 {
        let usual = self.text.get(&glyph).map_or("", String::as_str);
        if usual == letters {
            return u32::from(glyph);
        }
        self.extra
            .get(&(glyph, letters.to_string()))
            .map_or(u32::from(glyph), |&c| u32::from(c))
    }

    /// The CIDToGIDMap: the glyph of every code, two bytes each.
    fn cid_to_gid(&self) -> Vec<u8> {
        (0..self.glyphs)
            .chain(self.extra_glyphs.iter().copied())
            .flat_map(u16::to_be_bytes)
            .collect()
    }

    /// The ToUnicode program.
    fn to_unicode(&self) -> String {
        let mut out = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        // Codes that stand for no letters (dots, marks drawn apart) map
        // to nothing, so extraction does not invent letters for them.
        let silent: Vec<u16> = (0..self.glyphs)
            .chain(
                self.extra
                    .iter()
                    .filter(|((_, t), _)| t.is_empty())
                    .map(|(_, &c)| c),
            )
            .filter(|c| !self.text.contains_key(c))
            .collect();
        for chunk in silent.chunks(100) {
            out.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for c in chunk {
                out.push_str(&format!("<{c:04X}> <200B>\n"));
            }
            out.push_str("endbfchar\n");
        }
        let entries: Vec<(&u16, &String)> = self.text.iter().collect();
        for chunk in entries.chunks(100) {
            out.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for (g, t) in chunk {
                let one = crate::joined::one_code(t).map(String::from);
                let letters = hex16(one.as_ref().unwrap_or(t));
                out.push_str(&format!("<{g:04X}> <{letters}>\n"));
            }
            out.push_str("endbfchar\n");
        }
        out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        out
    }
}

/// Shapes `text`; returns each glyph (in the order seen, left to right)
/// with the letters it stands for, and its pen offset and advance in
/// font units.
#[allow(clippy::type_complexity)]
fn shape(f: &Face, text: &str, rtl: bool) -> (Vec<(u16, String)>, Vec<(i32, i32)>) {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    let out = rustybuzz::shape(f, &[], buffer);
    let infos = out.glyph_infos();
    let positions = out.glyph_positions();
    // Cluster starts, to find the letters each glyph stands for.
    let mut starts: Vec<usize> = infos.iter().map(|i| i.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    // One glyph per cluster carries the letters (the widest, so the
    // letter's body, not its dots or marks); the others carry none.
    let mut base: BTreeMap<u32, (usize, i32)> = BTreeMap::new();
    for (i, (info, pos)) in infos.iter().zip(positions).enumerate() {
        let e = base.entry(info.cluster).or_insert((i, pos.x_advance));
        if pos.x_advance > e.1 {
            *e = (i, pos.x_advance);
        }
    }
    let mut glyphs = Vec::with_capacity(infos.len());
    let mut pens = Vec::with_capacity(infos.len());
    let mut pen = 0;
    for (i, (info, pos)) in infos.iter().zip(positions).enumerate() {
        let start = info.cluster as usize;
        let end = starts
            .iter()
            .copied()
            .find(|&s| s > start)
            .unwrap_or(text.len());
        let letters = if base[&info.cluster].0 == i {
            text[start..end].to_string()
        } else {
            String::new()
        };
        glyphs.push((info.glyph_id as u16, letters));
        pens.push((pen + pos.x_offset, pos.x_advance));
        pen += pos.x_advance;
    }
    (glyphs, pens)
}

fn hex16(text: &str) -> String {
    text.encode_utf16().map(|u| format!("{u:04X}")).collect()
}

/// A line written on a page: its objects, placed from x = 0 on the
/// baseline, and its width in points.
pub(crate) struct Line {
    pub objects: Vec<PdfPageObject<'static>>,
    pub width: f32,
    /// Whether the line reads right to left (to align it to the right).
    pub rtl: bool,
}

impl Line {
    /// Turns the line `degrees` counterclockwise around its middle (taken
    /// `height` above the baseline) and moves that middle to (x, y).
    pub fn centre_at(&mut self, height: f32, degrees: f32, x: f32, y: f32) -> Result<()> {
        let w = self.width;
        self.each(|o| {
            o.translate(PdfPoints::new(-w / 2.0), PdfPoints::new(-height / 2.0))?;
            o.rotate_counter_clockwise_degrees(degrees)?;
            o.translate(PdfPoints::new(x), PdfPoints::new(y))
        })
    }

    /// Applies the same move to every object of the line.
    pub fn each(
        &mut self,
        mut f: impl FnMut(&mut PdfPageObject<'static>) -> std::result::Result<(), PdfiumError>,
    ) -> Result<()> {
        for o in &mut self.objects {
            f(o).map_err(engine)?;
        }
        Ok(())
    }
}

impl Document {
    fn carried_font(&mut self, which: Carried) -> Result<PdfFontToken> {
        if let Some(font) = self.carried[which as usize].get() {
            return Ok(font);
        }
        let c = which.codes();
        let font = self
            .doc
            .fonts_mut()
            .load_cid_type2_from_bytes(which.file(), &c.to_unicode(), &c.cid_to_gid())
            .map_err(engine)?;
        self.carried[which as usize].set(Some(font));
        Ok(font)
    }

    /// How far the pen moves after `text` in a built-in font. PDFium only
    /// measures ink, so `text` is measured with a letter after it, less
    /// that letter alone: the right edges differ by the advance.
    pub(crate) fn advance(&self, text: &str, font: PdfFontToken, size: f32) -> Result<f32> {
        let right = |t: &str| -> Result<f32> {
            let probe =
                PdfPageTextObject::new(&self.doc, t, font, PdfPoints::new(size)).map_err(engine)?;
            Ok(probe.bounds().map_err(engine)?.right().value)
        };
        Ok(right(&format!("{text}H"))? - right("H")?)
    }

    /// How wide `text` is written at `size` points, Latin runs in `latin`.
    pub(crate) fn measure(&self, text: &str, size: f32, latin: PdfFontToken) -> Result<f32> {
        let (runs, _) = visual_runs(text, None);
        let mut width = 0.0;
        for run in runs {
            width += match run {
                Run::Plain(s) => self.advance(&s, latin, size)?,
                Run::Shaped { font, text, rtl } => {
                    let f = font.face();
                    let scale = size / f.units_per_em() as f32;
                    let (_, pens) = shape(f, &text, rtl);
                    pens.iter().map(|(_, adv)| *adv as f32).sum::<f32>() * scale
                }
            };
        }
        Ok(width)
    }

    /// Writes one line of text on `page` at `size` points, Latin runs in
    /// `latin`. Refuses letters no font here can write.
    pub(crate) fn write_line(
        &mut self,
        page: &mut PdfPage<'static>,
        text: &str,
        size: f32,
        latin: PdfFontToken,
        color: PdfColor,
    ) -> Result<Line> {
        self.write_line_in(page, text, None, size, latin, color)
    }

    /// [`Document::write_line`] for a piece of a paragraph whose direction
    /// is known: `Some(true)` for right to left.
    pub(crate) fn write_line_in(
        &mut self,
        page: &mut PdfPage<'static>,
        text: &str,
        base: Option<bool>,
        size: f32,
        latin: PdfFontToken,
        color: PdfColor,
    ) -> Result<Line> {
        let mut line = self.build_line_in(text, base, size, latin, color)?;
        let mut placed = Vec::with_capacity(line.objects.len());
        for obj in line.objects.drain(..) {
            placed.push(page.objects_mut().add_object(obj).map_err(engine)?);
        }
        line.objects = placed;
        Ok(line)
    }

    /// Makes the objects of one line of text, on no page yet, placed from
    /// x = 0 on the baseline (see [`Document::write_line`]).
    pub(crate) fn build_line(
        &mut self,
        text: &str,
        size: f32,
        latin: PdfFontToken,
        color: PdfColor,
    ) -> Result<Line> {
        self.build_line_in(text, None, size, latin, color)
    }

    fn build_line_in(
        &mut self,
        text: &str,
        base: Option<bool>,
        size: f32,
        latin: PdfFontToken,
        color: PdfColor,
    ) -> Result<Line> {
        if !can_write(text) {
            return Err(cannot_write(text));
        }
        let (runs, rtl) = visual_runs(text, base);
        let mut objects = Vec::new();
        let mut x = 0.0;
        for run in runs {
            match run {
                Run::Plain(s) => {
                    let mut t = PdfPageTextObject::new(&self.doc, &s, latin, PdfPoints::new(size))
                        .map_err(engine)?;
                    t.set_fill_color(color).map_err(engine)?;
                    let mut obj = PdfPageObject::from(t);
                    obj.translate(PdfPoints::new(x), PdfPoints::ZERO)
                        .map_err(engine)?;
                    x += self.advance(&s, latin, size)?;
                    objects.push(obj);
                }
                Run::Shaped {
                    font: which,
                    text,
                    rtl,
                } => {
                    let font = self.carried_font(which)?;
                    let f = which.face();
                    let scale = size / f.units_per_em() as f32;
                    let (glyphs, pens) = shape(f, &text, rtl);
                    if glyphs.is_empty() {
                        continue;
                    }
                    let mut t = PdfPageTextObject::new(&self.doc, " ", font, PdfPoints::new(size))
                        .map_err(engine)?;
                    let table = which.codes();
                    let codes: Vec<u32> = glyphs.iter().map(|(g, t)| table.code(*g, t)).collect();
                    t.set_charcodes(&codes).map_err(engine)?;
                    if codes.len() > 1 {
                        let first = pens[0].0 as f32 * scale;
                        let offsets: Vec<f32> = pens[1..]
                            .iter()
                            .map(|(at, _)| *at as f32 * scale - first)
                            .collect();
                        t.set_positions(&offsets).map_err(engine)?;
                    }
                    t.set_fill_color(color).map_err(engine)?;
                    let mut obj = PdfPageObject::from(t);
                    obj.translate(
                        PdfPoints::new(x + pens[0].0 as f32 * scale),
                        PdfPoints::ZERO,
                    )
                    .map_err(engine)?;
                    x += pens.iter().map(|(_, adv)| *adv as f32).sum::<f32>() * scale;
                    objects.push(obj);
                }
            }
        }
        Ok(Line {
            objects,
            width: x,
            rtl,
        })
    }

    /// Breaks `text` into lines no wider than `width` at `size` points,
    /// at spaces (and at its own line breaks). A word wider than `width`
    /// stays whole on a line of its own.
    pub(crate) fn wrap(
        &self,
        text: &str,
        size: f32,
        latin: PdfFontToken,
        width: f32,
    ) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for para in text.lines() {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let tried = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && self.measure(&tried, size, latin)? > width {
                    out.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = tried;
                }
            }
            out.push(line);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_come_in_the_order_seen() {
        let (runs, rtl) = visual_runs("الهيموجلوبين 12.5 g/dL", None);
        assert!(rtl);
        // Seen from the left: the Latin unit, the number, then the Arabic word.
        assert_eq!(runs.len(), 4, "{runs:?}");
        assert_eq!(runs[0], Run::Plain("g/dL".into()));
        assert_eq!(runs[2], Run::Plain("12.5".into()));
        assert!(
            matches!(&runs[3], Run::Shaped { font: Carried::Arabic, text, rtl: true } if text.starts_with("الهيموجلوبين"))
        );
        let (runs, rtl) = visual_runs("Total 12", None);
        assert!(!rtl);
        assert_eq!(runs, [Run::Plain("Total 12".into())]);
    }

    #[test]
    fn signs_use_the_carried_font_and_turn_round_in_arabic() {
        let (runs, _) = visual_runs("SBP ≥ 90", None);
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert!(matches!(
            &runs[1],
            Run::Shaped {
                font: Carried::Signs,
                rtl: false,
                ..
            }
        ));
        // Read from the right, "at least" is drawn the other way round.
        for (sign, seen) in [('≥', '≤'), ('≤', '≥'), ('<', '>'), ('(', ')')] {
            let (runs, _) = visual_runs(&sign.to_string(), Some(true));
            let [
                Run::Shaped {
                    font,
                    text,
                    rtl: true,
                },
            ] = &runs[..]
            else {
                panic!("{runs:?}");
            };
            let (glyphs, _) = shape(font.face(), text, true);
            assert_eq!(glyphs[0].0, font.face().glyph_index(seen).unwrap().0);
        }
        assert!(can_write("≥ ≤ β α Δ → ↑ ↓ ≠ ≈ ∞ µ μ √ ✓ ☐ ♀ ♂ ₂ Ж"));
        assert_eq!(missing_letters("a 你好 你"), ['你', '好']);
        let said = cannot_write("你").to_string();
        assert!(said.contains("你") && said.contains("U+4F60"), "{said}");
    }

    #[test]
    fn arabic_is_joined_and_mapped_back() {
        let f = Carried::Arabic.face();
        let (glyphs, _) = shape(f, "سلام", true);
        // Lam-alef is one shape.
        assert_eq!(glyphs.len(), 3, "{glyphs:?}");
        // The first letter (drawn last, at the right) takes its joining form.
        let alone = f.glyph_index('س').unwrap().0;
        assert_ne!(glyphs[2].0, alone);
        // Each letter is one glyph, dots and all: signs of their own would
        // stand between the letters when the text is searched.
        let dotted = shape(f, "تثبيت", true).0;
        assert_eq!(dotted.len(), 5, "{dotted:?}");
        let table = Carried::Arabic.codes();
        let back: String = glyphs
            .iter()
            .rev()
            .map(|(g, t)| {
                let code = table.code(*g, t) as u16;
                table.text.get(&code).cloned().unwrap_or_default()
            })
            .collect();
        assert_eq!(back, "سلام");
        // A final yeh is drawn like an alef maksura plus dots, yet reads back as yeh.
        let (glyphs, _) = shape(f, "سري", true);
        let back: String = glyphs
            .iter()
            .rev()
            .map(|(g, t)| {
                table
                    .text
                    .get(&(table.code(*g, t) as u16))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(back, "سري");
        assert!(can_write("مرحبا Omar 5"));
        assert!(!can_write("你好"));
    }
}
