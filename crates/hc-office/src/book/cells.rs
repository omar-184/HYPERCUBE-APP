//! What each cell of a sheet looks like: its own style, that of the table
//! it is in, and what conditional formats add.

use gridcraft_core::{CellRef, RangeRef, Value};
use gridcraft_engine::cf::{CfCache, CfLook};
use gridcraft_engine::{display, tables};
use gridcraft_model::{
    BorderLine, BorderStyle, Color, HAlign, PatternType, ReadingOrder, Sheet, Style, Underline,
    VertAlign, Workbook,
};

use super::{Area, Book, area, at, range, rgb, upright};

/// A side of a cell, as seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The left.
    Left,
    /// In the middle.
    Center,
    /// The right.
    Right,
}

/// Where text sits in a cell from top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upright {
    /// At the top.
    Top,
    /// In the middle.
    Middle,
    /// At the bottom.
    Bottom,
}

/// A cell with something to draw in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The cells it covers: more than one when it is merged.
    pub at: Area,
    /// The cells its text runs over: past its own where the next are empty.
    pub over: Area,
    /// The text, as shown.
    pub text: String,
    /// The side it stands at.
    pub side: Side,
    /// Where it stands from top to bottom.
    pub upright: Upright,
    /// The font's name.
    pub font: String,
    /// Its size in points.
    pub size: f32,
    /// Thick letters.
    pub bold: bool,
    /// Slanted letters.
    pub italic: bool,
    /// Lines under the letters: 0, 1 or 2.
    pub underline: u8,
    /// A line through the letters.
    pub strike: bool,
    /// Goes on to a new line at the cell's side.
    pub wrap: bool,
    /// Kept from the side it stands at, in pixels.
    pub indent: f32,
    /// Turned by this many degrees, counter-clockwise; 255 is letter under
    /// letter.
    pub turn: i16,
    /// The colour of the letters.
    pub color: [u8; 3],
    /// The colour behind them.
    pub fill: Option<[u8; 3]>,
    /// A bar for the value: how much of the cell, and its colour.
    pub bar: Option<(f32, [u8; 3])>,
    /// A sign for the value: a dot of this colour, or an arrow turned by
    /// this many degrees from up.
    pub sign: Option<([u8; 3], Option<i16>)>,
    /// A box to tick, and whether it is.
    pub tick: Option<bool>,
    /// The button of a filter.
    pub filter: bool,
    /// A comment or note belongs to it.
    pub note: bool,
    /// The value is an error (`#DIV/0!`).
    pub error: bool,
}

/// How the line of a border is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// One line.
    Whole,
    /// Two thin lines.
    Double,
    /// Broken into short lines or dots.
    Broken,
}

/// A line at a side of a cell (or of a merged one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// The cell's row.
    pub row: u32,
    /// The cell's column.
    pub col: u32,
    /// Which side: top, next to the column before, bottom, next to the
    /// column after.
    pub side: usize,
    /// How wide, in pixels.
    pub width: f32,
    /// Its colour.
    pub color: [u8; 3],
    /// How it is drawn.
    pub line: Line,
}

/// A cell's style with its table's and its conditional formats'.
fn look(
    wb: &Workbook,
    si: usize,
    sh: &Sheet,
    c: CellRef,
    cf: &mut CfCache,
) -> (Style, Option<CfLook>) {
    let mut style = match sh.table_at(c) {
        Some(t) => tables::table_cell_shown_style(wb, si, t, cf.table_edges(sh, t), c),
        None => wb.styles.get(sh.style_id(c)).clone(),
    };
    let found = cf.look(wb, si, c);
    if let Some(over) = found.as_ref().and_then(|l| l.style.as_ref()) {
        if over.fill.pattern != PatternType::None {
            style.fill = over.fill;
        }
        if over.font.color != Color::Auto {
            style.font.color = over.font.color;
        }
        style.font.bold |= over.font.bold;
        style.font.italic |= over.font.italic;
        style.font.strike |= over.font.strike;
        if over.font.underline != Underline::None {
            style.font.underline = over.font.underline;
        }
        // General means "not said" in a conditional format.
        if over.num_fmt.as_str() != "General" {
            style.num_fmt = over.num_fmt.clone();
        }
        for (to, from) in [
            (&mut style.borders.left, over.borders.left),
            (&mut style.borders.right, over.borders.right),
            (&mut style.borders.top, over.borders.top),
            (&mut style.borders.bottom, over.borders.bottom),
        ] {
            if !from.is_none() {
                *to = from;
            }
        }
    }
    (style, found)
}

pub(super) fn style_of(wb: &Workbook, si: usize, sh: &Sheet, c: CellRef) -> Style {
    look(wb, si, sh, c, &mut CfCache::new()).0
}

fn filled(wb: &Workbook, style: &Style, found: Option<&CfLook>) -> Option<[u8; 3]> {
    if let Some(scale) = found.and_then(|l| l.scale_fill) {
        return Some(scale);
    }
    match style.fill.pattern {
        PatternType::None => None,
        PatternType::Solid => rgb(style.fill.fg, wb),
        // A pattern of two colours, seen from afar.
        _ => {
            let fg = rgb(style.fill.fg, wb).unwrap_or([0; 3]);
            let bg = rgb(style.fill.bg, wb).unwrap_or([255; 3]);
            Some([0, 1, 2].map(|i| ((u16::from(fg[i]) + u16::from(bg[i]) * 3) / 4) as u8))
        }
    }
}

pub(super) fn is_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// How wide text is, in pixels, near enough to know what it runs over.
pub(super) fn width_of(text: &str, size: f32, bold: bool) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | '\'' | '.' | ',' | ':' | ';' | '!' | '|' => 0.28,
            'f' | 't' | 'r' | 'I' | ' ' | '(' | ')' | '-' => 0.36,
            'm' | 'w' | 'M' | 'W' => 0.86,
            c if c.is_ascii_uppercase() => 0.64,
            c if c.is_ascii() => 0.54,
            // Marks over Arabic letters take no room.
            '\u{064B}'..='\u{065F}' | '\u{0670}' => 0.0,
            '\u{0600}'..='\u{08FF}' | '\u{FB50}'..='\u{FEFF}' => 0.52,
            '\u{0080}'..='\u{05FF}' => 0.58,
            _ => 1.0,
        })
        .sum();
    em * size * 4.0 / 3.0 * if bold { 1.07 } else { 1.0 }
}

impl Book {
    /// What is drawn in the cells of a block of the sheet in view: every
    /// cell that shows something or has a colour. Text from cells beside
    /// the block that runs into it is not left out.
    pub fn cells(&self, block: Area) -> Vec<Shown> {
        let (wb, si, sh) = (self.wb(), self.at(), self.sheet());
        let mut cf = CfCache::new();
        let seen = range(block);
        let mut out = Vec::new();
        for m in sh.merges.iter().filter(|m| m.intersects(&seen)) {
            out.extend(self.shown_cell(m.start, *m, &mut cf));
        }
        let in_merge = |c: CellRef| sh.merges.iter().any(|m| m.contains(c));
        for row in seen.start.row..=seen.end.row {
            if sh.row_height(row) <= 0.0 {
                continue;
            }
            // The nearest filled cells beside the block may run into it.
            let filled = |c: &u32| {
                sh.value_ref(at(row, *c))
                    .is_some_and(|v| matches!(v, Value::Text(_)))
            };
            let before = (seen.start.col.saturating_sub(12)..seen.start.col)
                .rev()
                .find(filled);
            let after = (seen.end.col + 1..=(seen.end.col + 12).min(super::COLS - 1)).find(filled);
            let beside = [before, after];
            for col in (seen.start.col..=seen.end.col).chain(beside.into_iter().flatten()) {
                let c = at(row, col);
                if sh.col_width(col) <= 0.0 || in_merge(c) {
                    continue;
                }
                let mut one = self.shown_cell(c, RangeRef::cell(c), &mut cf);
                if beside.contains(&Some(col)) {
                    one = one.filter(|s| s.over != s.at);
                    if let Some(one) = &mut one {
                        one.fill = None;
                    }
                }
                out.extend(one);
            }
        }
        // `wb` and `si` are what the closure above reads through `self`.
        let _ = (wb, si);
        out
    }

    fn shown_cell(&self, c: CellRef, covers: RangeRef, cf: &mut CfCache) -> Option<Shown> {
        let (wb, si, sh) = (self.wb(), self.at(), self.sheet());
        let (style, found) = look(wb, si, sh, c, cf);
        let value = sh.value(c);
        let fill = filled(wb, &style, found.as_ref());
        let note = sh.comments.contains_key(&c);
        let filter = sh.has_filter_button(c);
        let tick = (style.num_fmt.as_str() == "checkbox"
            && matches!(value, Value::Bool(_) | Value::Empty))
        .then_some(value == Value::Bool(true));
        let hide = tick.is_some() || found.as_ref().is_some_and(|l| l.hide_value);
        let mut color = rgb(style.font.color, wb).unwrap_or([0; 3]);
        let width: f32 = (covers.start.col..=covers.end.col)
            .map(|c| sh.col_width(c))
            .sum();
        let size = match style.font.vert {
            VertAlign::Baseline => style.font.size,
            _ => style.font.size * 0.65,
        };
        let mut text = String::new();
        let mut number = false;
        if !hide {
            let zero = !sh.show_zeros && value.as_f64() == Some(0.0);
            let formula = sh.show_formulas && sh.cell(c).is_some_and(|x| x.formula.is_some());
            if formula {
                text = display::cell_text(wb, sh, c);
            } else if !zero && !value.is_empty() {
                let code = style.num_fmt.as_str();
                let f = display::format(&value, code, wb);
                number = f.numeric || matches!(value, Value::Number(_));
                if let Some(c) = f.color.and_then(|c| c.rgb()) {
                    color = c;
                }
                text = f.text;
                if number && style.align.h != HAlign::Fill && style.align.rotation == 0 {
                    text = fitted(text, &value, code, width - 5.0, size, style.font.bold);
                }
            }
        }
        if style.align.h == HAlign::Fill && !text.is_empty() {
            let one = width_of(&text, size, style.font.bold).max(1.0);
            text = text.repeat(((width - 5.0) / one).floor().clamp(1.0, 200.0) as usize);
        }
        if text.is_empty()
            && fill.is_none()
            && tick.is_none()
            && !filter
            && !note
            && found
                .as_ref()
                .is_none_or(|l| l.bar.is_none() && l.icon.is_none())
        {
            return None;
        }
        let rtl_text = match style.align.reading_order {
            Some(ReadingOrder::RightToLeft) => true,
            Some(ReadingOrder::LeftToRight) => false,
            _ => is_rtl(&text),
        };
        let side = match style.align.h {
            HAlign::Left => Side::Left,
            HAlign::Right => Side::Right,
            HAlign::Center | HAlign::CenterAcross | HAlign::Distributed => Side::Center,
            _ => match value {
                Value::Bool(_) | Value::Error(_) => Side::Center,
                _ if number => start(!sh.right_to_left),
                _ if rtl_text => Side::Right,
                _ => start(sh.right_to_left),
            },
        };
        let wrap = matches!(value, Value::Text(_))
            && (style.align.wrap || style.align.h == HAlign::Justify);
        let over = if number || wrap || text.is_empty() || !covers.is_single() {
            covers
        } else {
            self.runs_over(c, &style, side, width_of(&text, size, style.font.bold))
        };
        let sign = found.as_ref().and_then(|l| l.icon.as_ref()).map(sign);
        if !wrap {
            text.retain(|c| c != '\n' && c != '\r');
        }
        Some(Shown {
            at: area(covers),
            over: area(over),
            text,
            side,
            upright: upright(style.align.v),
            font: style.font.name.clone(),
            size,
            bold: style.font.bold,
            italic: style.font.italic,
            underline: match style.font.underline {
                Underline::None => 0,
                Underline::Double | Underline::DoubleAccounting => 2,
                _ => 1,
            },
            strike: style.font.strike,
            wrap,
            indent: f32::from(style.align.indent) * 9.0,
            turn: style.align.rotation,
            color,
            fill,
            bar: found
                .as_ref()
                .and_then(|l| l.bar)
                .map(|(share, color, _)| (share.clamp(0.0, 1.0), color)),
            sign,
            tick,
            filter,
            note,
            error: matches!(value, Value::Error(_)),
        })
    }

    /// The cells a text runs over: its own, and the empty ones beside it as
    /// far as it needs.
    fn runs_over(&self, c: CellRef, style: &Style, side: Side, wide: f32) -> RangeRef {
        let sh = self.sheet();
        let free = |col: u32| {
            let n = at(c.row, col);
            sh.value_ref(n).is_none_or(Value::is_empty) && sh.merge_at(n).is_none()
        };
        let mut r = RangeRef::cell(c);
        if style.align.h == HAlign::CenterAcross {
            let across = |col: u32| {
                self.wb().styles.get(sh.style_id(at(c.row, col))).align.h == HAlign::CenterAcross
            };
            while r.end.col + 1 < super::COLS && free(r.end.col + 1) && across(r.end.col + 1) {
                r.end.col += 1;
            }
        }
        if sh.has_filter_button(c) {
            return r;
        }
        let own = sh.col_width(c.col);
        let need = wide + 6.0 + f32::from(style.align.indent) * 9.0;
        // Forward is to the next column, on the left in a right-to-left sheet.
        let on = side == start(sh.right_to_left);
        let (ahead, behind) = match side {
            Side::Center => ((need - own) / 2.0, (need - own) / 2.0),
            _ if on => (need - own, 0.0),
            _ => (0.0, need - own),
        };
        let mut got = 0.0;
        while got < ahead && r.end.col + 1 < super::COLS && r.end.col - c.col < 40 {
            if !free(r.end.col + 1) {
                break;
            }
            r.end.col += 1;
            got += sh.col_width(r.end.col);
        }
        got = 0.0;
        while got < behind && r.start.col > 0 && c.col - r.start.col < 40 {
            if !free(r.start.col - 1) {
                break;
            }
            r.start.col -= 1;
            got += sh.col_width(r.start.col);
        }
        r
    }

    /// The lines round the cells of a block. Where two cells name the line
    /// between them, the stronger one counts.
    pub fn borders(&self, block: Area) -> Vec<Border> {
        let (wb, si, sh) = (self.wb(), self.at(), self.sheet());
        let mut cf = CfCache::new();
        let mut out: Vec<Border> = Vec::new();
        let mut put = |row, col, side, line: BorderLine| {
            if line.is_none() {
                return;
            }
            out.push(Border {
                row,
                col,
                side,
                width: line.style.width().max(1.0),
                color: rgb(line.color, wb).unwrap_or([0; 3]),
                line: match line.style {
                    BorderStyle::Double => Line::Double,
                    BorderStyle::Thin | BorderStyle::Medium | BorderStyle::Thick => Line::Whole,
                    _ => Line::Broken,
                },
            });
        };
        for row in block.top..=block.bottom {
            if sh.row_height(row) <= 0.0 {
                continue;
            }
            for col in block.left..=block.right {
                if sh.col_width(col) <= 0.0 {
                    continue;
                }
                let c = at(row, col);
                let b = look(wb, si, sh, c, &mut cf).0.borders;
                let m = sh.merge_at(c).unwrap_or_else(|| RangeRef::cell(c));
                for (side, line, outer) in [
                    (0, b.top, row == m.start.row),
                    (1, b.left, col == m.start.col),
                    (2, b.bottom, row == m.end.row),
                    (3, b.right, col == m.end.col),
                ] {
                    if outer {
                        put(row, col, side, line);
                    }
                }
            }
        }
        out
    }
}

/// The side a sheet's lines of text start from.
fn start(rtl: bool) -> Side {
    if rtl { Side::Right } else { Side::Left }
}

/// A number that does not fit: with fewer decimals when its format leaves
/// that open, else `####`.
fn fitted(text: String, value: &Value, code: &str, room: f32, size: f32, bold: bool) -> String {
    if width_of(&text, size, bold) <= room.max(1.0) + 3.0 {
        return text;
    }
    let digit = width_of("0", size, bold).max(1.0);
    let fit = (room / digit).floor().max(1.0) as usize;
    if code == "General"
        && let Value::Number(n) = value
        && let Some(short) = gridcraft_engine::numfmt::format_general_fit(*n, fit.min(11))
    {
        return short;
    }
    "#".repeat((room / width_of("#", size, bold).max(1.0)).floor().max(1.0) as usize)
}

/// The sign of an icon set: which one, from the lowest value's up.
fn sign((set, which): &(String, usize)) -> ([u8; 3], Option<i16>) {
    let n = gridcraft_engine::cf::icon_count(set).max(1);
    let color = if n <= 3 {
        [[0xD1, 0x3B, 0x2F], [0xF2, 0xB8, 0x2E], [0x2E, 0x9E, 0x4F]][(*which).min(2)]
    } else {
        let t = *which as f32 / (n - 1) as f32;
        let mix = |a: f32, b: f32| (a * (1.0 - t) + b * t) as u8;
        [mix(209.0, 46.0), mix(59.0, 158.0), mix(47.0, 79.0)]
    };
    let arrow = set.to_ascii_lowercase().contains("arrow").then(|| {
        // Down for the lowest, up for the highest.
        180 - (180 * *which / (n - 1).max(1)) as i16
    });
    (color, arrow)
}
