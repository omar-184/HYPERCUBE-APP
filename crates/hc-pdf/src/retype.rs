//! A scanned page made into one whose text can be edited: the old ink is
//! painted over with the colour of the paper around it, and real text is
//! put in its place. The scan itself stays below, so its lines, pictures
//! and stamps look as before.

use std::collections::HashSet;

use lopdf::{Object, Stream, dictionary};
use pdfium_render::prelude::*;

use crate::edit::Frame;
use crate::editor::exact::{Fates, Ready};
use crate::editor::things;
use crate::structure::{fail, load, write};
use crate::writing::can_write;
use crate::{Document, PdfError, Result};

/// Paper to paint over the ink of one line. Only the marked dots are
/// painted; the rest of the area stays as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    /// Left, top, right and bottom in parts of the visible page.
    pub area: [f32; 4],
    /// Dots across and down.
    pub size: (u32, u32),
    /// Which dots are painted, row by row.
    pub dots: Vec<bool>,
    /// The paper's colours, in fewer dots, across and down.
    pub paper_size: (u32, u32),
    /// Red, green and blue of each of those.
    pub paper: Vec<u8>,
}

/// One line of text to put on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Retyped {
    /// The text in reading order.
    pub text: String,
    /// Where the ink began and ended, in parts of the visible page's width.
    pub from: f32,
    /// See `from`.
    pub to: f32,
    /// Where the letters stand, in parts of the visible page's height.
    pub base: f32,
    /// Red, green, blue.
    pub color: [u8; 3],
    /// How thick the strokes were, in points: heavy letters stand out by it.
    pub stroke: f32,
}

/// Sizes that a reading can give; others are a mistake.
const SIZES: std::ops::RangeInclusive<f32> = 2.0..=300.0;

/// Marks the paper painted over a scan, in the picture's own list.
pub(crate) const PAPER: &[u8] = b"HypercubePaper";

/// The paper painted over scans of a file, as its pictures have it: it is no
/// picture of the file's.
pub(crate) fn papers(bytes: &[u8]) -> Result<HashSet<Vec<u8>>> {
    if !bytes.windows(PAPER.len()).any(|w| w == PAPER) {
        return Ok(HashSet::new());
    }
    let mut found = HashSet::new();
    for object in load(bytes)?.objects.into_values() {
        if let Object::Stream(s) = object
            && s.dict.has(PAPER)
        {
            // The engine packs a stream that was not packed when it writes.
            found.extend(s.decompressed_content().ok());
            found.insert(s.content);
        }
    }
    Ok(found)
}

/// Turns what a page shows by `degrees` clockwise around its middle: whole
/// quarters by turning the page where that works, the rest by turning its
/// drawing.
pub fn straighten(bytes: &[u8], page: usize, degrees: f32) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let quarters = (degrees / 90.0).round();
    let mut rest = degrees - quarters * 90.0;
    let id = things::page_id(&doc, page)?;
    if quarters != 0.0 {
        let had = crate::forms::inherited(&doc, id, b"Rotate")
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0);
        let turn = (had + quarters as i64 * 90).rem_euclid(360);
        if had == 0 && turn == 180 {
            // The engine finds Arabic letters in the wrong order on a page
            // that stands on its head, so its drawing is turned instead.
            rest += 180.0;
        } else {
            let dict = (doc.get_object_mut(id))
                .and_then(Object::as_dict_mut)
                .map_err(fail)?;
            dict.set("Rotate", turn);
        }
    }
    if rest.abs() > 0.01 {
        things::turn_drawing(&mut doc, page, f64::from(rest))?;
    }
    write(&mut doc)
}

/// Paints paper over the ink of a page.
pub fn paint_over(bytes: &[u8], page: usize, covers: &[Cover]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let mut placed = Vec::new();
    for c in covers {
        let (w, h) = (c.size.0 as usize, c.size.1 as usize);
        let (pw, ph) = (c.paper_size.0 as usize, c.paper_size.1 as usize);
        if w * h == 0 || c.dots.len() != w * h || c.paper.len() != pw * ph * 3 || pw * ph == 0 {
            return Err(PdfError::Invalid("the paper does not fit its area".into()));
        }
        // In a mask, 0 is painted and 1 is left.
        let row = w.div_ceil(8);
        let mut bits = vec![0xff_u8; row * h];
        for (i, _) in c.dots.iter().enumerate().filter(|(_, on)| **on) {
            bits[i / w * row + i % w / 8] &= !(0x80 >> (i % w % 8));
        }
        let mut mask = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "ImageMask" => true,
                "Width" => i64::from(c.size.0), "Height" => i64::from(c.size.1),
                "BitsPerComponent" => 1,
            },
            bits,
        );
        mask.compress().map_err(fail)?;
        let mask = doc.add_object(mask);
        let mut paper = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image",
                "Width" => i64::from(c.paper_size.0), "Height" => i64::from(c.paper_size.1),
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
                "Mask" => Object::Reference(mask),
                PAPER => true,
            },
            c.paper.clone(),
        );
        paper.compress().map_err(fail)?;
        placed.push((doc.add_object(paper), c.area));
    }
    things::lay_pictures(&mut doc, page, &placed)?;
    write(&mut doc)
}

/// The text of a scan as it would be written in one font.
struct Fit {
    /// The size each line gets.
    gets: Vec<f32>,
    /// How far the needed sizes are from the given ones.
    off: f32,
}

/// Gives lines of nearly one size the same size. A few letters say little
/// about a size, so short lines follow the long ones.
fn settle(needs: &[f32], letters: &[usize]) -> Vec<f32> {
    let least = if letters.iter().any(|n| *n >= 10) {
        10
    } else {
        6
    };
    let mut long: Vec<usize> = (0..needs.len()).filter(|&i| letters[i] >= least).collect();
    long.sort_by(|a, b| needs[*a].total_cmp(&needs[*b]));
    let groups = long.chunk_by(|a, b| needs[*b] <= needs[*a] * 1.05);
    let sizes: Vec<f32> = groups
        .map(|g| middle(g.iter().map(|&i| (needs[i], letters[i]))))
        .collect();
    (needs.iter().zip(letters))
        .map(|(&need, &n)| {
            let far = |s: f32| (s / need).ln().abs();
            let near = (sizes.iter().copied()).min_by(|a, b| far(*a).total_cmp(&far(*b)));
            // How far a size may be from what the width asks for, and how
            // much wider than its ink the line may get: it would run into
            // what stands beside it.
            let (reach, wider): (f32, f32) = match n {
                20.. => (1.13, 1.04),
                6.. => (1.25, 1.12),
                _ => (1.5, 1.4),
            };
            let size = near.filter(|s| far(*s) <= reach.ln()).unwrap_or(need);
            (size.min(need * wider) * 10.0).round() / 10.0
        })
        .collect()
}

/// The value in the middle, where each counts as often as it says.
fn middle(values: impl Iterator<Item = (f32, usize)>) -> f32 {
    let mut all: Vec<(f32, usize)> = values.collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = all.iter().map(|v| v.1).sum::<usize>() / 2;
    let mut seen = 0;
    let found = all.iter().find(|v| {
        seen += v.1;
        seen > half
    });
    found.or(all.last()).map_or(0.0, |v| v.0)
}

impl Document {
    /// Takes the invisible text of an earlier reading off a page.
    pub fn drop_hidden_text(&mut self, page: usize) -> Result<usize> {
        let hidden = |doc: &Document| -> Result<Vec<usize>> {
            let invisible = |o: &PdfPageObject| {
                o.as_text_object()
                    .is_some_and(|t| t.render_mode() == PdfPageTextRenderMode::Invisible)
            };
            Ok((doc.page(page)?.objects().iter().enumerate())
                .filter(|(_, o)| invisible(o))
                .map(|(i, _)| i)
                .collect())
        };
        if hidden(self)?.is_empty() {
            return Ok(0);
        }
        let cannot =
            || PdfError::Invalid("the hidden text of this page cannot be taken off".into());
        let (doc, ready) = Ready::open(&self.to_bytes()?, page)?.ok_or_else(cannot)?;
        let gone = hidden(&doc)?;
        let count = gone.len();
        let fates = Fates {
            gone,
            ..Fates::default()
        };
        *self = Document::from_bytes(ready.write(&doc, &fates)?.ok_or_else(cannot)?)?;
        Ok(count)
    }

    /// Whether a page is a picture of a page, read before or not.
    pub fn is_scan_or_read(&self, page: usize) -> Result<bool> {
        if self.is_scan(page)? {
            return Ok(true);
        }
        let p = self.page(page)?;
        let (mut hidden, mut seen) = (0, 0);
        for o in p.objects().iter() {
            if let Some(t) = o.as_text_object() {
                match t.render_mode() {
                    PdfPageTextRenderMode::Invisible => hidden += 1,
                    _ => seen += 1,
                }
            }
        }
        Ok(hidden > seen)
    }

    /// The size in points each line needs to be as wide as its ink was. One
    /// far from the ink's height tells that words were lost or made up.
    pub fn sizes_needed(&mut self, page: usize, lines: &[Retyped]) -> Result<Vec<f32>> {
        let wide = self.page_size(page)?.width;
        let font = self.doc.fonts_mut().helvetica();
        (lines.iter())
            .map(|l| {
                let one = self.measure(&l.text, 10.0, font)? / 10.0;
                Ok((l.to - l.from) * wide / one.max(0.01))
            })
            .collect()
    }

    /// Writes lines of text where a scan had them, in the font and the
    /// sizes that come nearest to what the page showed.
    pub fn type_lines(&mut self, page: usize, lines: &[Retyped]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        // The engine only writes the text; the page's drawing stays as it is.
        let Some((doc, ready)) = Ready::open(&self.to_bytes()?, page)? else {
            return self.type_with_engine(page, lines);
        };
        let mut doc = doc;
        doc.type_with_engine(page, lines)?;
        let fates = Fates {
            new: true,
            ..Fates::default()
        };
        match ready.write(&doc, &fates)? {
            Some(bytes) => *self = Document::from_bytes(bytes)?,
            None => self.type_with_engine(page, lines)?,
        }
        Ok(())
    }

    fn type_with_engine(&mut self, page: usize, lines: &[Retyped]) -> Result<()> {
        if let Some(l) = lines.iter().find(|l| !can_write(&l.text)) {
            return Err(crate::writing::cannot_write(&l.text));
        }
        self.prepare_to_draw()?;
        let fonts = self.doc.fonts_mut();
        let plain = [fonts.helvetica(), fonts.times_roman()];
        let heavy = [fonts.helvetica_bold(), fonts.times_bold()];
        let mut pg = self.page(page)?;
        let frame = Frame::of(&pg)?;
        let (vw, vh) = frame.visible();
        let letters: Vec<usize> = (lines.iter())
            .map(|l| l.text.chars().filter(|c| !c.is_whitespace()).count())
            .collect();
        // Only Latin letters have a heavy font every reader knows.
        let latin = |l: &Retyped| crate::edit::standard_font_can_write(&l.text);
        let long = |i: usize| latin(&lines[i]) && letters[i] >= 6;
        let fit = |font: PdfFontToken, heavy: PdfFontToken, bold: &[bool]| -> Result<Fit> {
            let mut needs = Vec::new();
            for (l, bold) in lines.iter().zip(bold) {
                let font = if *bold && latin(l) { heavy } else { font };
                let one = self.measure(&l.text, 10.0, font)? / 10.0;
                let need = (l.to - l.from) * vw / one.max(0.01);
                needs.push(need.clamp(*SIZES.start(), *SIZES.end()));
            }
            let gets = settle(&needs, &letters);
            let off = (0..lines.len())
                .filter(|&i| long(i))
                .map(|i| (needs[i] / gets[i]).ln().abs() * letters[i] as f32)
                .sum();
            Ok(Fit { gets, off })
        };
        let none = vec![false; lines.len()];
        let mut found = Vec::new();
        for (plain, heavy) in plain.into_iter().zip(heavy) {
            // Heavy letters are wider, so they are fitted once more.
            let first = fit(plain, heavy, &none)?;
            let thick = |i: usize| lines[i].stroke / first.gets[i];
            let usual = middle((0..lines.len()).map(|i| (thick(i), letters[i])));
            let bold: Vec<bool> = (0..lines.len()).map(|i| thick(i) > usual * 1.28).collect();
            found.push((fit(plain, heavy, &bold)?, bold, plain, heavy));
        }
        // Serifs only when they fit clearly better.
        let serif = (0..lines.len()).filter(|&i| long(i)).count() >= 4
            && found[1].0.off < found[0].0.off * 0.7;
        let (fit, bold, plain, heavy) = &found[usize::from(serif)];
        pg.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        for (i, l) in lines.iter().enumerate() {
            // The Arabic letters the app carries have one weight: a line with
            // them is made heavy as a whole, by its outline.
            let thicken = bold[i] && !latin(l);
            let font = if bold[i] && !thicken { *heavy } else { *plain };
            let [r, g, b] = l.color;
            let color = PdfColor::new(r, g, b, 255);
            let size = fit.gets[i];
            let mut written = self.write_line(&mut pg, l.text.trim(), size, font, color)?;
            // Text that begins at the right keeps its right edge.
            let x = if written.rtl {
                l.to * vw - written.width
            } else {
                l.from * vw
            };
            let (x, y) = frame.to_page(x, (1.0 - l.base) * vh);
            let turn = frame.turn as f32;
            written.each(|o| {
                if thicken && let Some(t) = o.as_text_object_mut() {
                    t.set_render_mode(PdfPageTextRenderMode::FilledThenStroked)?;
                    o.set_stroke_color(color)?;
                    o.set_stroke_width(PdfPoints::new(size * 0.03))?;
                }
                o.rotate_counter_clockwise_degrees(turn)?;
                o.translate(PdfPoints::new(x), PdfPoints::new(y))
            })?;
        }
        pg.regenerate_content().map_err(crate::told::working)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidden::HiddenLine;

    /// The colour at a place of the page, in points from the top.
    fn seen(doc: &Document, x: f32, y: f32) -> [u8; 3] {
        let pic = doc.render(1, 600).unwrap();
        let at = ((y * 2.0) as usize * pic.width as usize + (x * 2.0) as usize) * 4;
        [pic.rgba[at], pic.rgba[at + 1], pic.rgba[at + 2]]
    }

    fn line(text: &str, from: f32, to: f32, base: f32) -> Retyped {
        Retyped {
            text: text.into(),
            from,
            to,
            base,
            color: [10, 20, 30],
            stroke: 1.0,
        }
    }

    /// A page of 300 by 200 points: a pattern below, a black bar as ink.
    fn page() -> Vec<u8> {
        crate::editor::tests::drawn(
            "/Pattern cs /T1 scn 0 0 300 40 re f 0 g 60 150 90 10 re f 200 150 90 10 re f",
        )
    }

    #[test]
    fn ink_is_painted_over_and_text_takes_its_place() {
        let cover = Cover {
            area: [0.2, 0.2, 0.5, 0.25],
            size: (90, 10),
            dots: vec![true; 900],
            paper_size: (1, 1),
            paper: vec![250, 240, 230],
        };
        let before = Document::from_bytes(page()).unwrap();
        let bytes = paint_over(&page(), 1, std::slice::from_ref(&cover)).unwrap();
        let mut doc = Document::from_bytes(bytes).unwrap();
        assert_eq!(seen(&doc, 100.0, 45.0), [250, 240, 230]);
        // The other ink and the pattern are as before.
        assert_eq!(seen(&doc, 240.0, 45.0), [0, 0, 0]);
        assert_eq!(seen(&doc, 100.0, 180.0), seen(&before, 100.0, 180.0));
        // Nobody can pick it by mistake, and it is not among the pictures.
        assert_eq!(doc.things(1).unwrap().list.len(), 3);
        assert!(!papers(&doc.to_bytes().unwrap()).unwrap().is_empty());
        let folder = std::env::temp_dir().join(format!("hc-paper-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(doc.save_images(&[1], &folder, "p").unwrap().is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
        doc.type_lines(1, &[line("Typed text", 0.2, 0.5, 0.25)])
            .unwrap();
        assert_eq!(seen(&doc, 100.0, 180.0), seen(&before, 100.0, 180.0));
        let blocks = doc.text_blocks(1).unwrap();
        assert_eq!(blocks[0].content.text(), "Typed text");
        // It is as wide as the ink was.
        let [left, _, right, _] = blocks[0].bounds;
        assert!((left - 0.2).abs() < 0.02 && (right - 0.5).abs() < 0.03);
        let wrong = Cover {
            dots: vec![true; 5],
            ..cover
        };
        assert!(paint_over(&page(), 1, &[wrong]).is_err());
    }

    #[test]
    fn lines_of_one_kind_get_one_size() {
        let sizes = settle(&[11.0, 11.3, 11.1, 20.0, 12.0], &[30, 40, 30, 12, 2]);
        assert_eq!(sizes[0], sizes[1]);
        assert_eq!(sizes[1], sizes[2]);
        assert_eq!(sizes[4], sizes[0]);
        assert_eq!(sizes[3], 20.0);
    }

    #[test]
    fn a_hidden_reading_is_taken_off_and_the_rest_stays() {
        let mut doc = Document::from_bytes(page()).unwrap();
        let before = doc.render(1, 600).unwrap();
        doc.add_hidden_text(
            1,
            &[HiddenLine {
                text: "Read before".into(),
                quad: [[0.2, 0.2], [0.5, 0.2], [0.5, 0.25], [0.2, 0.25]],
            }],
        )
        .unwrap();
        let mut doc = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
        assert!(doc.is_scan_or_read(1).unwrap());
        assert_eq!(doc.drop_hidden_text(1).unwrap(), 1);
        assert!(doc.text_blocks(1).unwrap().is_empty());
        assert_eq!(doc.drop_hidden_text(1).unwrap(), 0);
        assert!(doc.render(1, 600).unwrap().rgba == before.rgba);
    }

    #[test]
    fn a_page_askew_or_upside_down_is_straightened() {
        let turned = straighten(&page(), 1, 180.0).unwrap();
        let doc = Document::from_bytes(turned).unwrap();
        assert_eq!(seen(&doc, 200.0, 155.0), [0, 0, 0]);
        let same = straighten(&straighten(&page(), 1, 3.0).unwrap(), 1, -3.0).unwrap();
        let doc = Document::from_bytes(same).unwrap();
        assert_eq!(seen(&doc, 100.0, 45.0), [0, 0, 0]);
        assert_eq!(seen(&doc, 30.0, 45.0), [255, 255, 255]);
    }
}
