//! Reading a page into blocks of text that can be changed.

use std::collections::HashMap;

use pdfium_render::prelude::*;

use super::blocks::{self, Row, Rule, Spot};
use super::content::{Align, Content, Letter, Look};
use super::fonts;
use crate::Result;
use crate::extract::in_order;
use crate::reading::{Drawn, read, turns};
use crate::textedit::Style;

fn engine(e: PdfiumError) -> crate::PdfError {
    crate::told::working(e)
}

/// How some text objects of the page are drawn.
#[derive(Debug, Clone)]
pub(crate) struct Drawing {
    /// The font's name in the file.
    pub font: String,
    /// The font size, before `matrix` scales it.
    pub unscaled: f32,
    /// Direction, scale and slant.
    pub matrix: [f32; 4],
    pub color: PdfColor,
    pub mode: PdfPageTextRenderMode,
    pub stroke: Option<(PdfColor, f32)>,
    pub style: Style,
    /// The font is in the file (else the reader's own is used).
    pub inside: bool,
    /// An object drawn this way, which has the font.
    pub object: usize,
    /// Space put between letters on purpose, in sizes.
    pub spread: f32,
}

impl Drawing {
    /// How much larger the letters are drawn than the font size says.
    pub fn scale(&self) -> f32 {
        (self.matrix[0].powi(2) + self.matrix[1].powi(2))
            .sqrt()
            .max(1e-4)
    }
}

/// A letter on the page.
#[derive(Debug, Clone)]
pub(crate) struct Mark {
    pub c: char,
    /// The text object it belongs to.
    pub object: usize,
    /// An index into [`PageText::looks`] and [`PageText::drawings`].
    pub look: usize,
    pub spot: Spot,
    pub order: usize,
}

/// A line of a block.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    /// Its letters in the text of the block, without the space after it.
    pub from: usize,
    pub to: usize,
    pub start: f32,
    pub end: f32,
    /// Its place across the lines, growing upwards.
    pub base: f32,
    /// Both ends of each letter, the one it is read from first.
    pub places: Vec<(f32, f32)>,
    /// The text objects its letters are in.
    pub objects: Vec<usize>,
    /// Underlines and lines through its letters: objects of the page.
    pub strokes: Vec<usize>,
}

/// A paragraph of the page.
#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub content: Content,
    pub lines: Vec<Line>,
    /// The direction of its lines, as a unit vector on the page.
    pub along: (f32, f32),
    /// Where the lines begin and end, along the lines.
    pub start: f32,
    pub end: f32,
    /// The place of the first line across the lines.
    pub first: f32,
    /// Why it cannot be changed.
    pub locked: Option<String>,
}

/// The text of a page.
pub(crate) struct PageText {
    pub blocks: Vec<Block>,
    pub looks: Vec<Look>,
    pub drawings: Vec<Drawing>,
    pub marks: Vec<Mark>,
    /// The spaces the page has among its letters: direction, line, and the
    /// middle of each.
    spaces: Vec<(f32, f32, f32)>,
    /// The width of each letter seen, in sizes, by font.
    pub widths: HashMap<String, HashMap<char, f32>>,
}

/// Where a point of the page is along and across lines.
pub(crate) fn local(along: (f32, f32), (x, y): (f32, f32)) -> (f32, f32) {
    (x * along.0 + y * along.1, y * along.0 - x * along.1)
}

/// The way back from [`local`].
pub(crate) fn on_page(along: (f32, f32), (at, line): (f32, f32)) -> (f32, f32) {
    (at * along.0 - line * along.1, at * along.1 + line * along.0)
}

fn unit(x: f32, y: f32) -> (f32, f32) {
    let n = (x * x + y * y).sqrt();
    if n > 1e-6 { (x / n, y / n) } else { (1.0, 0.0) }
}

type Key = [u32; 7];

fn key(m: &PdfMatrix, size: f32) -> Key {
    [m.a(), m.b(), m.c(), m.d(), m.e(), m.f(), size].map(f32::to_bits)
}

impl PageText {
    pub fn read(page: &PdfPage) -> Result<PageText> {
        let text = page.text().map_err(engine)?;
        let chars = text.chars();
        // The page's own text objects by where they are drawn: asking the
        // engine for the letters of each one takes too long on a page with
        // an object for every letter.
        let mut places: HashMap<Key, Vec<usize>> = HashMap::new();
        let mut lines: Vec<(usize, [f32; 4])> = Vec::new();
        let count = page.objects().len();
        for index in 0..count {
            let object = page.objects().get(index).map_err(engine)?;
            if let Some(t) = object.as_text_object() {
                let m = object.matrix().map_err(engine)?;
                (places.entry(key(&m, t.unscaled_font_size().value)))
                    .or_default()
                    .push(index);
            } else if object.as_path_object().is_some()
                && let Ok(b) = object.bounds()
            {
                let b = b.to_rect();
                let b = [b.left(), b.bottom(), b.right(), b.top()].map(|p| p.value);
                lines.push((index, b));
            }
        }
        let mut doubles: HashMap<usize, usize> = HashMap::new();
        for same in places.values().filter(|v| v.len() > 1) {
            for &index in same {
                let object = page.objects().get(index).map_err(engine)?;
                if let Some(t) = object.as_text_object()
                    && let Ok(own) = text.chars_for_object(t)
                {
                    doubles.extend(own.iter().map(|c| (c.index(), index)));
                }
            }
        }

        let mut looks: Vec<Look> = Vec::new();
        let mut drawings: Vec<Drawing> = Vec::new();
        let mut marks: Vec<Mark> = Vec::new();
        let mut spaces: Vec<(f32, f32, f32)> = Vec::new();
        // The width of a written space, by look.
        let mut blanks: HashMap<usize, f32> = HashMap::new();
        let mut turned: Vec<(f32, f32)> = Vec::new();
        // Letters of one object follow each other; its look is read once.
        let mut known: HashMap<usize, Option<usize>> = HashMap::new();
        let listed: Vec<usize> = chars.iter().map(|c| c.index()).collect();
        for (ch, order) in in_order(&chars).into_iter().zip(listed) {
            if ch.is_generated().unwrap_or(false) {
                continue;
            }
            let Some(c) = ch.unicode_char() else { continue };
            // The engine's sign for a hyphen that ends a line.
            let c = if matches!(c, '\u{2}' | '\u{ad}') {
                '-'
            } else {
                c
            };
            if c.is_whitespace() {
                if let (Ok(b), Ok((x, y))) = (ch.loose_bounds(), ch.origin())
                    && let Ok(turn) = ch.angle_degrees()
                {
                    let middle = (
                        (b.left().value + b.right().value) / 2.0,
                        (b.bottom().value + b.top().value) / 2.0,
                    );
                    let turn = turn.round() % 360.0;
                    let along = (turn.to_radians().cos(), turn.to_radians().sin());
                    let line = local(along, (x.value, y.value)).1;
                    spaces.push((turn, line, local(along, middle).0));
                }
                if let (Ok(own), Ok(b)) = (ch.text_object(), ch.loose_bounds())
                    && let Ok(m) = own.matrix()
                    && let Some(&[object]) =
                        (places.get(&key(&m, own.unscaled_font_size().value))).map(Vec::as_slice)
                    && let Some(Some(look)) = known.get(&object)
                {
                    let size = looks[*look].size;
                    let wide = b.right().value - b.left().value;
                    if m.b() == 0.0 && wide > 0.1 * size && wide < 0.8 * size {
                        blanks.entry(*look).or_insert(wide / size);
                    }
                }
                continue;
            }
            if c.is_control() {
                continue;
            }
            let Ok(own) = ch.text_object() else { continue };
            let Ok(m) = own.matrix() else { continue };
            let size = own.unscaled_font_size().value;
            // Text inside a drawing of its own is not among the page's.
            let object = match places.get(&key(&m, size)).map(Vec::as_slice) {
                Some([one]) => *one,
                Some(_) => match doubles.get(&ch.index()) {
                    Some(one) => *one,
                    None => continue,
                },
                None => continue,
            };
            let look = *(known.entry(object))
                .or_insert_with(|| look_of(&own, &m, size, object, &mut looks, &mut drawings));
            let Some(look) = look else { continue };
            let (Ok((x, y)), Ok(b)) = (ch.origin(), ch.loose_bounds()) else {
                continue;
            };
            let along = unit(m.a(), m.b());
            let turn = along.1.atan2(along.0).to_degrees().round();
            let along = match turn as i32 {
                0 => (1.0, 0.0),
                90 => (0.0, 1.0),
                -90 => (0.0, -1.0),
                180 | -180 => (-1.0, 0.0),
                _ => along,
            };
            let turn = if turn == -180.0 { 180.0 } else { turn };
            let (_, line) = local(along, (x.value, y.value));
            let ends = [
                (b.left(), b.bottom()),
                (b.right(), b.bottom()),
                (b.left(), b.top()),
                (b.right(), b.top()),
            ]
            .map(|(x, y)| local(along, (x.value, y.value)).0);
            let low = ends.iter().copied().fold(f32::MAX, f32::min);
            let high = ends.iter().copied().fold(f32::MIN, f32::max);
            // A turned letter's box is larger than the letter.
            let (start, end) = if turn % 90.0 == 0.0 {
                (low, high)
            } else {
                let at = local(along, (x.value, y.value)).0;
                (at, at + 0.5 * looks[look].size)
            };
            turned.push(along);
            marks.push(Mark {
                c,
                object,
                look,
                spot: Spot {
                    start,
                    end,
                    line,
                    size: looks[look].size,
                    turn,
                    face: 0,
                    word: c.is_alphanumeric(),
                },
                order,
            });
        }
        // A heading is told from the text by its font and weight.
        let mut faces: Vec<(String, bool)> = Vec::new();
        for mark in &mut marks {
            let look = &looks[mark.look];
            if super::write::STAND_INS.contains(&look.font.as_str()) {
                mark.spot.face = super::blocks::ANY_FACE;
                continue;
            }
            let face = (look.font.clone(), look.bold);
            mark.spot.face = match faces.iter().position(|f| *f == face) {
                Some(i) => i,
                None => {
                    faces.push(face);
                    faces.len() - 1
                }
            };
        }
        let mut widths = widths(&marks, &drawings);
        for (look, wide) in blanks {
            (widths.entry(drawings[look].font.clone()).or_default())
                .entry(' ')
                .or_insert(wide);
        }
        let mut out = PageText {
            blocks: Vec::new(),
            spaces,
            widths,
            looks,
            drawings,
            marks,
        };
        out.spread();
        out.find_blocks(&turned, &lines);
        Ok(out)
    }

    /// Notes the space put between letters on purpose.
    fn spread(&mut self) {
        let mut gaps: HashMap<usize, Vec<f32>> = HashMap::new();
        for w in self.marks.windows(2) {
            let gap = (w[1].spot.start - w[0].spot.end) / w[0].spot.size;
            if w[0].object == w[1].object
                && !turns(w[0].c)
                && w[1].spot.line == w[0].spot.line
                && gap.abs() < 0.3
            {
                gaps.entry(w[0].look).or_default().push(gap);
            }
        }
        for (look, mut gaps) in gaps {
            gaps.sort_by(f32::total_cmp);
            let usual = gaps[gaps.len() / 2];
            if gaps.len() >= 6 && usual.abs() > 0.008 && usual.abs() < 0.15 {
                self.drawings[look].spread = usual;
            }
        }
    }

    fn find_blocks(&mut self, turned: &[(f32, f32)], lines: &[(usize, [f32; 4])]) {
        let spots: Vec<Spot> = self.marks.iter().map(|m| m.spot).collect();
        // Thin things and the edges of boxes are rules, for level text.
        let mut rules: Vec<Rule> = Vec::new();
        let mut walls: Vec<Rule> = Vec::new();
        for (_, [l, b, r, t]) in lines {
            if t - b > 5.0 {
                walls.push((*b, *t, *l));
                if r - l > 3.0 {
                    walls.push((*b, *t, *r));
                }
            }
            if r - l > 20.0 {
                rules.push((*l, *r, *b));
                if t - b > 3.0 {
                    rules.push((*l, *r, *t));
                }
            }
        }
        let right = |letters: &[usize]| {
            let (mut rtl, mut ltr) = (0, 0);
            for &i in letters {
                let c = self.marks[i].c;
                rtl += usize::from(turns(c));
                ltr += usize::from(c.is_alphabetic() && !turns(c));
            }
            rtl > 0 && rtl >= ltr
        };
        let found = blocks::paragraphs(&spots, &rules, &walls, right);
        for rows in &found {
            let along = turned[rows[0].letters[0]];
            let rtl = rows.iter().filter(|r| right(&r.letters)).count() * 2 > rows.len();
            // The column: as wide as the widest text that begins (or, right
            // to left, ends) at the same edge.
            let near = |r: &[Row]| {
                if rtl {
                    r.iter().map(|r| -r.end).fold(f32::MAX, f32::min)
                } else {
                    r.iter().map(|r| r.start).fold(f32::MAX, f32::min)
                }
            };
            let edge = near(rows);
            let column = (found.iter())
                .filter(|o| turned[o[0].letters[0]] == along && (near(o) - edge).abs() < 2.0)
                .flatten()
                .map(|r| if rtl { -r.start - edge } else { r.end - edge })
                .reduce(f32::max);
            let block = self.block(rows, along, rtl, column, lines);
            self.blocks.push(block);
        }
        self.widen(&walls);
        // In the order they are read: from the top, level text first.
        self.blocks.sort_by(|a, b| {
            let level = |b: &Block| b.along != (1.0, 0.0);
            (level(a).cmp(&level(b))).then(b.lines[0].base.total_cmp(&a.lines[0].base))
        });
    }

    /// Lets a text of one line grow up to what stands beside it, or to the
    /// edge the page's text keeps to.
    fn widen(&mut self, walls: &[Rule]) {
        let level = |b: &Block| b.along == (1.0, 0.0);
        let ends = |b: &Block| (b.start, b.end);
        let all: Vec<(f32, f32)> = self.blocks.iter().filter(|b| level(b)).map(ends).collect();
        let left = all.iter().map(|e| e.0).fold(f32::MAX, f32::min);
        let right = all.iter().map(|e| e.1).fold(f32::MIN, f32::max);
        for i in 0..self.blocks.len() {
            let b = &self.blocks[i];
            if b.lines.len() != 1 || !level(b) || b.locked.is_some() {
                continue;
            }
            let size = b.content.largest();
            let beside =
                |o: &Block| level(o) && (o.lines.iter()).any(|l| (l.base - b.first).abs() < size);
            // An Arabic line that begins at the left edge of the text, as
            // some are, grows to the right.
            let back =
                b.content.align == Align::Right && !(b.start - left < 2.0 && b.end < right - 2.0);
            let side = if back { Align::Right } else { Align::Left };
            let others = self
                .blocks
                .iter()
                .enumerate()
                .filter(|(j, o)| *j != i && beside(o));
            let across = (walls.iter())
                .filter(|(low, high, _)| *low < b.first && *high > b.first + 0.3 * size)
                .map(|w| w.2);
            let width = if back {
                let near = others
                    .map(|(_, o)| o.end + 0.4 * size)
                    .chain(across.map(|w| w + 2.0));
                let edge = near.filter(|e| *e <= b.start + 1.0).fold(left, f32::max);
                b.end - edge
            } else {
                let near = others
                    .map(|(_, o)| o.start - 0.4 * size)
                    .chain(across.map(|w| w - 2.0));
                let edge = near.filter(|e| *e >= b.end - 1.0).fold(right, f32::min);
                edge - b.start
            };
            let width = width.max(b.end - b.start);
            self.blocks[i].content.width = width;
            self.blocks[i].content.align = side;
        }
    }

    fn block(
        &self,
        rows: &[Row],
        along: (f32, f32),
        rtl: bool,
        column: Option<f32>,
        lines: &[(usize, [f32; 4])],
    ) -> Block {
        let align = blocks::aligned(rows, rtl);
        let start = rows.iter().map(|r| r.start).fold(f32::MAX, f32::min);
        let end = rows.iter().map(|r| r.end).fold(f32::MIN, f32::max);
        let steps: Vec<f32> = rows.windows(2).map(|w| w[0].line - w[1].line).collect();
        let size = rows[0].size;
        let leading = match steps.len() {
            0 => 1.2 * size,
            n => steps.iter().sum::<f32>() / n as f32,
        };
        let indent = match align {
            Align::Left | Align::Justify if rows.len() > 1 && !rtl => {
                let others = rows[1..].iter().map(|r| r.start).fold(f32::MAX, f32::min);
                rows[0].start - others
            }
            Align::Right | Align::Justify if rows.len() > 1 && rtl => {
                rows[1..].iter().map(|r| r.end).fold(f32::MIN, f32::max) - rows[0].end
            }
            _ => 0.0,
        };
        let indent = if indent.abs() > 0.3 * size {
            indent
        } else {
            0.0
        };
        let mut content = Content {
            letters: Vec::new(),
            looks: self.looks.clone(),
            align,
            leading,
            width: blocks::room(rows, column, align),
            rtl,
            moved: (0.0, 0.0),
            indent,
        };
        let mut locked = None;
        let mut out = Vec::new();
        for row in rows {
            let read = self.read_row(row);
            let Some(read) = read else {
                locked = Some(
                    "this text mixes Arabic and other letters in a way that cannot be changed \
                     safely"
                        .to_string(),
                );
                break;
            };
            // The space between this line and the one before.
            if let Some(last) = content.letters.last().copied()
                && last.c != '-'
            {
                content.letters.push(Letter { c: ' ', ..last });
            }
            let from = content.letters.len();
            let mut line = Line {
                from,
                to: from,
                start: row.start,
                end: row.end,
                base: row.line,
                places: Vec::new(),
                objects: Vec::new(),
                strokes: Vec::new(),
            };
            let under = self.strokes(row, along, lines);
            for (i, (c, mark)) in read.iter().enumerate() {
                // A space takes the look of the letter before it.
                let own = mark
                    .or_else(|| read[..i].iter().rev().find_map(|(_, m)| *m))
                    .map_or(0, |m| m);
                let mark_of = &self.marks[own];
                let place = match mark {
                    Some(_) => {
                        let s = mark_of.spot;
                        if turns(*c) {
                            (s.end, s.start)
                        } else {
                            (s.start, s.end)
                        }
                    }
                    None => {
                        let next = read[i..].iter().find_map(|(_, m)| *m);
                        let (a, b) = (
                            mark_of.spot,
                            next.map_or(mark_of.spot, |n| self.marks[n].spot),
                        );
                        if b.start >= a.end {
                            (a.end, b.start)
                        } else {
                            (a.start, b.end)
                        }
                    }
                };
                let mut look = self.looks[mark_of.look].clone();
                let rise = mark_of.spot.line - row.line;
                if rise.abs() > 0.05 * row.size {
                    look.rise = rise;
                }
                let middle = (place.0 + place.1) / 2.0;
                for u in under.iter().filter(|u| u.1 <= middle && middle <= u.2) {
                    if u.3 {
                        look.underline = true
                    } else {
                        look.strike = true
                    }
                }
                let look = match content.looks.iter().position(|l| *l == look) {
                    Some(i) => i,
                    None => {
                        content.looks.push(look);
                        content.looks.len() - 1
                    }
                };
                content.letters.push(Letter {
                    c: *c,
                    look,
                    was: None,
                });
                line.places.push(place);
            }
            line.to = content.letters.len();
            line.strokes = under.iter().map(|u| u.0).collect();
            line.objects = row.letters.iter().map(|&i| self.marks[i].object).collect();
            line.objects.sort_unstable();
            line.objects.dedup();
            out.push(line);
        }
        if locked.is_some() {
            // Shown and moved as it is.
            content.letters.clear();
            out = (rows.iter())
                .map(|r| Line {
                    from: 0,
                    to: 0,
                    start: r.start,
                    end: r.end,
                    base: r.line,
                    places: Vec::new(),
                    objects: r.letters.iter().map(|&i| self.marks[i].object).collect(),
                    strokes: Vec::new(),
                })
                .collect();
        }
        for (i, l) in content.letters.iter_mut().enumerate() {
            l.was = Some(i);
        }
        // Lines begin where most of them do, not where the first one does.
        let (start, end) = match (align, rtl) {
            (Align::Left | Align::Justify, false) if indent < 0.0 => (start - indent, end),
            _ => (start, end),
        };
        Block {
            content,
            lines: out,
            along,
            start,
            end,
            first: rows[0].line,
            locked,
        }
    }

    /// Where each letter of a row ends. A small gap is a space or not by
    /// the spaces the page itself has, when this row has any: the letter
    /// before such a gap is taken to reach the next one, or to end early.
    fn ends(&self, row: &Row) -> Vec<f32> {
        let mut ends: Vec<f32> = (row.letters.iter())
            .map(|&i| self.marks[i].spot.end)
            .collect();
        let turn = self.marks[row.letters[0]].spot.turn.rem_euclid(360.0);
        let own: Vec<f32> = (self.spaces.iter())
            .filter(|s| (s.0.rem_euclid(360.0) - turn).abs() < 1.5)
            .filter(|s| (s.1 - row.line).abs() < 0.3 * row.size)
            .filter(|s| s.2 > row.start && s.2 < row.end)
            .map(|s| s.2)
            .collect();
        if own.is_empty() {
            return ends;
        }
        for i in 1..ends.len() {
            let start = self.marks[row.letters[i]].spot.start;
            let gap = start - ends[i - 1];
            if gap < 0.04 * row.size || gap > 0.4 * row.size {
                continue;
            }
            let slack = 0.05 * row.size;
            let space = (own.iter()).any(|&s| s > ends[i - 1] - slack && s < start + slack);
            if space {
                ends[i - 1] = ends[i - 1].min(start - 0.16 * row.size);
            } else if gap < 0.24 * row.size {
                ends[i - 1] = start;
            }
        }
        ends
    }

    /// The letters of a row as they are read, spaces without a mark.
    fn read_row(&self, row: &Row) -> Option<Vec<(char, Option<usize>)>> {
        let marks: Vec<usize> = row.letters.clone();
        let ends = self.ends(row);
        if !marks.iter().any(|&i| turns(self.marks[i].c)) {
            let mut out: Vec<(char, Option<usize>)> = Vec::new();
            let mut reach = f32::MAX;
            for (i, end) in marks.into_iter().zip(ends) {
                let m = &self.marks[i];
                if m.spot.start - reach > 0.15 * m.spot.size {
                    out.push((' ', None));
                }
                reach = if reach == f32::MAX {
                    end
                } else {
                    reach.max(end)
                };
                out.push((m.c, Some(i)));
            }
            return Some(out);
        }
        let drawn: Vec<Drawn> = (marks.iter().map(|&i| &self.marks[i]).zip(&ends))
            .map(|(m, end)| Drawn {
                c: m.c,
                start: m.spot.start,
                end: *end,
                order: m.order,
            })
            .collect();
        let reading = read(&drawn, 0.15 * row.size)?;
        Some(
            (reading.text.chars().zip(&reading.from))
                .map(|(c, from)| (c, from.map(|i| marks[i])))
                .collect(),
        )
    }

    /// Lines drawn under or through a row: the object, where it begins and
    /// ends, and whether it is under the letters.
    fn strokes(
        &self,
        row: &Row,
        along: (f32, f32),
        lines: &[(usize, [f32; 4])],
    ) -> Vec<(usize, f32, f32, bool)> {
        let size = row.size;
        (lines.iter())
            .filter_map(|&(index, [l, b, r, t])| {
                let (a, b) = (local(along, (l, b)), local(along, (r, t)));
                let (from, to) = (a.0.min(b.0), a.0.max(b.0));
                let (low, high) = (a.1.min(b.1), a.1.max(b.1));
                let middle = (low + high) / 2.0 - row.line;
                let under = (-0.3 * size..0.02 * size).contains(&middle);
                let through = (0.15 * size..0.45 * size).contains(&middle);
                if high - low > 0.15 * size || to - from < 0.15 * size || !(under || through) {
                    return None;
                }
                // It begins with a letter and ends with one, unlike the
                // rules of a table.
                let near = |at: f32, end: bool| {
                    row.letters.iter().any(|&i| {
                        let s = self.marks[i].spot;
                        let edge = if end { s.end } else { s.start };
                        (edge - at).abs() < 0.3 * size
                    })
                };
                (near(from, false) && near(to, true)).then_some((index, from, to, under))
            })
            .collect()
    }
}

/// Reads how a text object is drawn; none for text that is not seen.
fn look_of(
    own: &PdfPageTextObject,
    m: &PdfMatrix,
    size: f32,
    object: usize,
    looks: &mut Vec<Look>,
    drawings: &mut Vec<Drawing>,
) -> Option<usize> {
    let mode = own.render_mode();
    if matches!(
        mode,
        PdfPageTextRenderMode::Invisible | PdfPageTextRenderMode::InvisibleClipping
    ) {
        return None;
    }
    // Mirrored letters are a drawing, not text to change.
    if m.a() * m.d() - m.b() * m.c() <= 0.0 {
        return None;
    }
    let font = own.font();
    let style = Style::of(&font);
    let color = own.fill_color().unwrap_or(PdfColor::BLACK);
    let stroke = matches!(
        mode,
        PdfPageTextRenderMode::FilledThenStroked | PdfPageTextRenderMode::StrokedUnfilled
    )
    .then(|| Some((own.stroke_color().ok()?, own.stroke_width().ok()?.value)))
    .flatten();
    let drawing = Drawing {
        font: font.name(),
        unscaled: size,
        matrix: [m.a(), m.b(), m.c(), m.d()],
        color,
        mode,
        stroke,
        inside: font.is_embedded().unwrap_or(true),
        style,
        object,
        spread: 0.0,
    };
    let same = drawings.iter().position(|d| {
        d.font == drawing.font
            && d.unscaled == drawing.unscaled
            && d.matrix == drawing.matrix
            && rgba(d.color) == rgba(drawing.color)
            && d.mode == drawing.mode
    });
    if same.is_some() {
        return same;
    }
    let family = font.family();
    // The engine draws the fonts every reader has with its own ("Chrom ...").
    let stands_in = family.trim().is_empty() || family.starts_with("Chrom ");
    let named = if stands_in || fonts::is_part(&family) {
        &drawing.font
    } else {
        &family
    };
    let look = Look {
        font: fonts::family_name(named),
        size: ((size * drawing.scale()) * 100.0).round() / 100.0,
        color: [color.red(), color.green(), color.blue()],
        bold: style.bold,
        italic: style.italic,
        from: Some(looks.len()),
        ..Look::plain(size)
    };
    if look.size < 0.5 {
        return None;
    }
    looks.push(look);
    drawings.push(drawing);
    Some(looks.len() - 1)
}

fn rgba(c: PdfColor) -> [u8; 4] {
    [c.red(), c.green(), c.blue(), c.alpha()]
}

/// How far the pen moves after each letter, by font.
fn widths(marks: &[Mark], drawings: &[Drawing]) -> HashMap<String, HashMap<char, f32>> {
    let mut out: HashMap<String, HashMap<char, f32>> = HashMap::new();
    for (i, m) in marks.iter().enumerate() {
        // Letters drawn as one shape cannot be written one by one.
        let together = |n: Option<&Mark>| {
            n.is_some_and(|n| n.object == m.object && n.spot.start == m.spot.start)
        };
        if together(i.checked_sub(1).map(|p| &marks[p])) || together(marks.get(i + 1)) {
            continue;
        }
        let width = (m.spot.end - m.spot.start) / m.spot.size;
        if width > 0.0 && m.spot.turn % 90.0 == 0.0 {
            (out.entry(drawings[m.look].font.clone()).or_default())
                .entry(m.c)
                .or_insert(width);
        }
    }
    out
}
