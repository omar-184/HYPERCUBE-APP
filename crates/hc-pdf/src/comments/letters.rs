//! The words of a text box or a stamp, set in lines and drawn.
//!
//! Latin letters use the Helvetica every PDF reader has. Arabic and signs are
//! drawn as outlines from the fonts the app carries, so that the comment
//! looks the same everywhere and the file needs no font for it. The words
//! themselves are kept in the comment and found there.

use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Direction, Face, UnicodeBuffer};

use crate::editor::drawing::nums;
use crate::writing::{Run, is_rtl, visual_runs};

/// Widths of Helvetica's letters from the space on, in thousandths, by their
/// Windows codes. From Adobe's metrics of the font.
#[rustfmt::skip]
const PLAIN: [u16; 224] = [
278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 350,
556, 350, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 350, 611, 350,
350, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 350, 500, 667,
278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,
400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,
667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];
/// The same for Helvetica Bold.
#[rustfmt::skip]
const BOLD: [u16; 224] = [
278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584, 350,
556, 350, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 350, 611, 350,
350, 278, 278, 500, 500, 350, 556, 1000, 333, 1000, 556, 333, 944, 350, 500, 667,
278, 333, 556, 556, 556, 556, 280, 556, 333, 737, 370, 556, 584, 333, 737, 333,
400, 584, 333, 333, 333, 611, 556, 278, 333, 333, 365, 556, 834, 834, 834, 611,
722, 722, 722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278, 278,
611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556,
];

/// The Windows code of a letter Helvetica has.
fn code(c: char) -> u8 {
    // From 0x80 on, where Windows has its own; a dot for the empty places.
    const OWN: &str = "€.‚ƒ„…†‡ˆ‰Š‹Œ.Ž..‘’“”•–—˜™š›œ.žŸ";
    match c as u32 {
        n @ (0x20..=0x7e | 0xa0..=0xff) => n as u8,
        _ => OWN
            .chars()
            .position(|o| o == c && o != '.')
            .map_or(b' ', |i| 0x80 + i as u8),
    }
}

/// A line of text, as wide as at one point.
pub(crate) struct Line {
    runs: Vec<Run>,
    pub width: f64,
    /// It reads from right to left.
    pub rtl: bool,
}

/// The letters of a run as the font draws them: each with where it stands, in
/// units of the font, and how wide they are together.
fn shape(face: &Face, text: &str, rtl: bool) -> (Vec<(GlyphId, i32, i32)>, i32) {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    let out = rustybuzz::shape(face, &[], buffer);
    let mut pen = 0;
    let letters = (out.glyph_infos().iter().zip(out.glyph_positions()))
        .map(|(info, place)| {
            let at = (pen + place.x_offset, place.y_offset);
            pen += place.x_advance;
            (GlyphId(info.glyph_id as u16), at.0, at.1)
        })
        .collect();
    (letters, pen)
}

fn width_of(run: &Run, bold: bool) -> f64 {
    match run {
        Run::Plain(text) => {
            let table = if bold { &BOLD } else { &PLAIN };
            let all: u32 = (text.chars())
                .map(|c| u32::from(table[usize::from(code(c)) - 32]))
                .sum();
            f64::from(all) / 1000.0
        }
        Run::Shaped { font, text, rtl } => {
            let face = font.face();
            f64::from(shape(face, text, *rtl).1) / f64::from(face.units_per_em())
        }
    }
}

fn line(text: &str, rtl: bool, bold: bool) -> Line {
    let (runs, _) = visual_runs(text, Some(rtl));
    let width = runs.iter().map(|r| width_of(r, bold)).sum();
    Line { runs, width, rtl }
}

/// Whether a text reads from right to left: what its first letter with a
/// direction does.
pub(crate) fn reads_rtl(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(is_rtl)
}

/// Breaks a text into lines no wider than `room`, counted at one point.
pub(crate) fn lines(text: &str, room: f64, bold: bool) -> Vec<Line> {
    let mut out = Vec::new();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for paragraph in text.split('\n') {
        let rtl = reads_rtl(paragraph);
        let fits = |s: &str| line(s.trim_end(), rtl, bold).width <= room;
        let mut now = String::new();
        for word in paragraph.split_inclusive(char::is_whitespace) {
            let longer = format!("{now}{word}");
            if fits(&longer) {
                now = longer;
                continue;
            }
            if !now.trim().is_empty() {
                out.push(line(now.trim_end(), rtl, bold));
            }
            now = word.to_string();
            // A word wider than the box goes on in the next line.
            while !fits(&now) && now.chars().count() > 1 {
                let mut part = String::new();
                for c in now.chars() {
                    part.push(c);
                    if !fits(&part) {
                        part.pop();
                        break;
                    }
                }
                if part.is_empty() {
                    part.extend(now.chars().next());
                }
                now = now[part.len()..].to_string();
                out.push(line(&part, rtl, bold));
            }
        }
        out.push(line(now.trim_end(), rtl, bold));
    }
    out
}

/// Writes the outline of a letter as a PDF path.
struct Outline<'a> {
    out: &'a mut String,
    /// Where the letter stands and how large a unit of the font is.
    at: (f64, f64),
    unit: f64,
    pen: (f64, f64),
}

impl Outline<'_> {
    fn point(&self, x: f64, y: f64) -> [f64; 2] {
        [self.at.0 + x * self.unit, self.at.1 - y * self.unit]
    }

    fn put(&mut self, points: &[(f64, f64)], what: &str) {
        for &(x, y) in points {
            self.out.push_str(&nums(&self.point(x, y)));
        }
        self.out.push_str(what);
        self.out.push('\n');
        if let Some(last) = points.last() {
            self.pen = *last;
        }
    }
}

impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.put(&[(x.into(), y.into())], "m");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.put(&[(x.into(), y.into())], "l");
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (from, by, to) = (
            self.pen,
            (f64::from(x1), f64::from(y1)),
            (f64::from(x), f64::from(y)),
        );
        let near = |end: (f64, f64)| {
            (
                end.0 + (by.0 - end.0) * 2.0 / 3.0,
                end.1 + (by.1 - end.1) * 2.0 / 3.0,
            )
        };
        self.put(&[near(from), near(to), to], "c");
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p = |x: f32, y: f32| (f64::from(x), f64::from(y));
        self.put(&[p(x1, y1), p(x2, y2), p(x, y)], "c");
    }
    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

/// Draws a line in the colour that is set, from `x` on, standing at `y`
/// (counted down). The Helvetica is to be named `Hv`, the bold one `Hb`.
pub(crate) fn draw(line: &Line, out: &mut String, (x, y): (f64, f64), size: f64, bold: bool) {
    let mut pen = x;
    for run in &line.runs {
        match run {
            Run::Plain(text) => {
                let codes: String = text.chars().map(|c| format!("{:02X}", code(c))).collect();
                out.push_str(&format!(
                    "BT /{} 1 Tf {}Tm <{codes}> Tj ET\n",
                    if bold { "Hb" } else { "Hv" },
                    nums(&[size, 0.0, 0.0, -size, pen, y]),
                ));
            }
            Run::Shaped { font, text, rtl } => {
                let face = font.face();
                let unit = size / f64::from(face.units_per_em());
                let mut path = String::new();
                for (glyph, right, up) in shape(face, text, *rtl).0 {
                    let mut outline = Outline {
                        out: &mut path,
                        at: (pen + f64::from(right) * unit, y - f64::from(up) * unit),
                        unit,
                        pen: (0.0, 0.0),
                    };
                    face.outline_glyph(glyph, &mut outline);
                }
                if !path.is_empty() {
                    out.push_str(&path);
                    // Thickened by its own edge where it is to be bold.
                    out.push_str(&if bold {
                        format!("{}w B\n", nums(&[size * 0.03]))
                    } else {
                        "f\n".into()
                    });
                }
            }
        }
        pen += width_of(run, bold) * size;
    }
}
