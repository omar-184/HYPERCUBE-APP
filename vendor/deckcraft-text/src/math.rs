//! Equations in slide text. The layout of an equation itself is not known here: whoever sets
//! one up (see [`set_math`]) is asked for it, and gets back a box that stands in the line like a
//! wide letter.

use std::sync::OnceLock;

use super::style::{Cell, Style};
use super::{Arc, FontFace, Rgba};

/// The character an equation stands for in its paragraph (the object replacement character).
pub const MATH_CHAR: char = '\u{FFFC}';

/// An equation to be laid out.
#[derive(Clone, Copy, Debug)]
pub struct MathAsk<'a> {
    /// Its Office Math markup: `m:oMath`, or `m:oMathPara` for one on a line of its own.
    pub omml: &'a str,
    /// The size of the text it stands in, in points, shrunk with the text.
    pub size: f64,
    /// That size was given for the equation: it goes before sizes in the markup.
    pub sized: bool,
    /// What the text was shrunk by, for sizes in the markup.
    pub scale: f64,
    /// The same for its color.
    pub colored: bool,
}

/// Letters of an equation in one face and size.
#[derive(Clone, Debug)]
pub struct MathGlyphs {
    pub face: Arc<FontFace>,
    pub size: f64,
    /// A color of its own; `None` for that of the text.
    pub color: Option<Rgba>,
    pub fake_bold: bool,
    pub fake_italic: bool,
    /// Glyph id and pen position from the start of the box on its baseline, down is more.
    pub glyphs: Vec<(u32, f64, f64)>,
}

/// A filled box of an equation: a fraction's line, the roof of a root.
#[derive(Clone, Copy, Debug)]
pub struct MathBar {
    pub rect: super::Rect,
    pub color: Option<Rgba>,
}

/// An equation laid out, from its left edge on its baseline.
#[derive(Clone, Debug, Default)]
pub struct MathBox {
    pub width: f64,
    /// How far it reaches above and below the baseline.
    pub ascent: f64,
    pub descent: f64,
    pub glyphs: Vec<MathGlyphs>,
    pub bars: Vec<MathBar>,
}

/// Lays out an equation; `None` when it cannot be read, and its plain text is shown.
pub type LayMath = fn(&MathAsk) -> Option<Arc<MathBox>>;

static LAY: OnceLock<LayMath> = OnceLock::new();

/// Says who lays out equations. Only the first call counts; without one they are shown as plain
/// text.
pub fn set_math(lay: LayMath) {
    LAY.get_or_init(|| lay);
}

pub(crate) fn lay(ask: &MathAsk) -> Option<Arc<MathBox>> {
    LAY.get()?(ask)
}

/// Makes the characters `at` one cell as wide as the equation. A caret stands on either side of
/// it, and no line breaks inside.
pub(crate) fn stand_in(cells: &mut [Cell], at: std::ops::Range<usize>, math: &Arc<MathBox>) {
    let start = at.start;
    let Some(level) = cells.get(start).map(|c| c.level) else { return };
    for (i, c) in cells.iter_mut().enumerate().take(at.end).skip(start) {
        let first = i == start;
        c.glyphs.clear();
        c.adv = if first { math.width } else { 0.0 };
        c.head = start;
        c.boundary = first;
        c.level = level;
        c.upright = false;
        c.math = first.then(|| math.clone());
    }
}

/// The glyph runs and boxes of the equation standing at `x` on the baseline `y`. `chars` are its
/// characters in the paragraph; the first run answers for all of them, so that text taken from
/// the runs has the equation once.
pub(crate) fn emit(out: &mut super::TextLayout, math: &MathBox, st: &Style, para: usize, chars: (usize, usize), x: f64, y: f64) {
    for (i, g) in math.glyphs.iter().enumerate() {
        out.runs.push(super::GlyphRun {
            face: g.face.clone(),
            size: g.size,
            color: g.color.unwrap_or(st.color),
            glyphs: g.glyphs.iter().map(|(id, gx, gy)| (*id, x + gx, y + gy)).collect(),
            cells: vec![(chars.0, MATH_CHAR); g.glyphs.len()],
            fake_bold: g.fake_bold,
            fake_italic: g.fake_italic,
            outline: st.outline,
            para,
            chars: (chars.0, if i == 0 { chars.1 } else { chars.0 }),
            link: st.link,
            alpha: st.alpha,
            gradient: g.color.is_none().then(|| st.gradient.clone()).flatten(),
            effects: st.effects,
            upright: false,
        });
    }
    for b in &math.bars {
        out.decos.push(super::Deco {
            rect: super::Rect::new(x + b.rect.x0, y + b.rect.y0, x + b.rect.x1, y + b.rect.y1),
            color: b.color.unwrap_or(st.color),
            behind: false,
            para,
            line: super::DecoLine::Solid,
        });
    }
}
