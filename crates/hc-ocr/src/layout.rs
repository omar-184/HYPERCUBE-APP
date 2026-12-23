//! A read page: its lines grouped into rows, then into headings,
//! paragraphs and tables, in reading order.
//!
//! Nothing here assumes left to right. A page whose letters are mostly
//! Arabic is right to left: its rows are read from the right edge, and its
//! table columns are stored from the right (the first column is the one at
//! the start edge). Text stays in logical order.
//!
//! A tilted or upside-down page is measured along its own text: every line
//! is turned by the page's median text angle before rows are formed.

use hc_core::flow::{Block, Span};

use crate::engine::{Line, Word};

/// A page read by OCR.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Picture size in pixels.
    pub width: f32,
    /// Picture size in pixels.
    pub height: f32,
    /// Most letters are right to left (Arabic).
    pub rtl: bool,
    /// How far the text is turned, in degrees counter-clockwise from
    /// upright, measured from the lines (0 for a straight page).
    pub turn: f32,
    /// Every line the engine read, as it gave them.
    pub lines: Vec<Line>,
    /// Headings, paragraphs and tables in reading order.
    pub blocks: Vec<PageBlock>,
}

/// One part of a page.
#[derive(Debug, Clone, PartialEq)]
pub enum PageBlock {
    /// A line set larger than the page's usual text.
    Heading {
        /// 1 (largest) or 2.
        level: u8,
        /// The words.
        text: String,
        /// Which of [`Page::lines`] it came from.
        lines: Vec<usize>,
    },
    /// Lines of running text.
    Paragraph {
        /// The words, lines joined with spaces.
        text: String,
        /// Which of [`Page::lines`] it came from.
        lines: Vec<usize>,
    },
    /// Rows and columns. The first row is the header.
    Table(Table),
}

/// A table found on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// Rows of cells, each row in reading order (from the right on a
    /// right-to-left page). Every row has the same number of cells.
    pub rows: Vec<Vec<Cell>>,
    /// The table reads right to left.
    pub rtl: bool,
}

/// One table cell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    /// The words (empty for an empty cell).
    pub text: String,
    /// Which of [`Page::lines`] it came from.
    pub lines: Vec<usize>,
}

/// A line measured along the page's text direction.
#[derive(Debug, Clone, Copy)]
struct Placed {
    index: usize,
    /// Along the text (u) and across it (v), turned into the page frame.
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
}

impl Placed {
    fn h(&self) -> f32 {
        (self.v1 - self.v0).max(1.0)
    }
}

/// The lines measured along the page's text, which is turned by `turn`.
fn place(lines: &[Line], turn: f32) -> Vec<Placed> {
    // u runs along the text direction (cos t, -sin t) in picture
    // coordinates (y grows down); v runs across it, downwards.
    let (s, c) = turn.to_radians().sin_cos();
    lines
        .iter()
        .enumerate()
        .map(|(index, l)| {
            let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for [x, y] in l.quad {
                let u = x * c - y * s;
                let v = x * s + y * c;
                u0 = u0.min(u);
                u1 = u1.max(u);
                v0 = v0.min(v);
                v1 = v1.max(v);
            }
            Placed {
                index,
                u0,
                u1,
                v0,
                v1,
            }
        })
        .collect()
}

/// A box measured along the page's text.
fn along([x0, y0, x1, y1]: [f32; 4], turn: f32) -> Placed {
    let (s, c) = turn.to_radians().sin_cos();
    let middle = (y0 + y1) / 2.0;
    let (u0, u1) = (x0 * c - middle * s, x1 * c - middle * s);
    Placed {
        index: 0,
        u0,
        u1,
        v0: y0,
        v1: y1,
    }
}

/// The part of `line` that `words` are.
fn part_of(line: &Line, words: Vec<Word>) -> Line {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for w in &words {
        b[0] = b[0].min(w.bbox[0]);
        b[1] = b[1].min(w.bbox[1]);
        b[2] = b[2].max(w.bbox[2]);
        b[3] = b[3].max(w.bbox[3]);
    }
    let text: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    Line {
        text: text.join(" "),
        quad: [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]],
        bbox: b,
        score: line.score,
        words,
    }
}

/// How big a line's letters are: the geometric mean of its height and its
/// width per character. Height alone misleads (Arabic lines are tall for
/// their size because of their descenders; digits are short).
fn size_of(p: &Placed, lines: &[Line]) -> f32 {
    let n = lines[p.index]
        .text
        .chars()
        .filter(|c| !c.is_whitespace())
        .count()
        .max(1) as f32;
    (p.h() * (p.u1 - p.u0).max(1.0) / n).sqrt()
}

/// Lines that sit side by side, in reading order.
#[derive(Debug, Clone)]
struct Row {
    cells: Vec<Placed>,
    v0: f32,
    v1: f32,
}

impl Row {
    fn h(&self) -> f32 {
        median(self.cells.iter().map(Placed::h).collect()).unwrap_or(1.0)
    }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Whether a character is written right to left (Hebrew and Arabic blocks).
pub fn is_rtl_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether more letters in `text` are right to left than left to right.
pub fn mostly_rtl<'a>(texts: impl IntoIterator<Item = &'a str>) -> bool {
    let (mut r, mut l) = (0usize, 0usize);
    for t in texts {
        for c in t.chars().filter(|c| c.is_alphabetic()) {
            if is_rtl_char(c) {
                r += 1;
            } else {
                l += 1;
            }
        }
    }
    r > l
}

/// Rows closer than this many line heights may form one table.
const TABLE_ROW_GAP: f32 = 2.5;
/// Paragraph lines closer than this many line heights are joined.
const PARA_GAP: f32 = 0.7;
/// A row whose letters are this many times the usual size is a heading.
const HEADING: f32 = 1.25;
/// … and this many, a level 1 heading.
const HEADING_1: f32 = 1.45;
/// Tables need at least this many rows.
const TABLE_ROWS: usize = 3;
/// Table cells are short: a run whose median cell is longer is text in
/// columns, not a table.
const CELL_CHARS: usize = 40;

impl Page {
    /// Group a picture's lines into a page. A line that runs over the
    /// border of two table columns is split there first.
    pub fn build(lines: Vec<Line>, width: f32, height: f32) -> Self {
        let page = Self::grouped(lines, width, height);
        match page.split_at_columns() {
            Some(lines) => Self::grouped(lines, width, height),
            None => page,
        }
    }

    fn grouped(lines: Vec<Line>, width: f32, height: f32) -> Self {
        let rtl = mostly_rtl(lines.iter().map(|l| l.text.as_str()));
        let turn = text_angle(&lines);
        let placed = place(&lines, turn);
        let usual_size = median(placed.iter().map(|p| size_of(p, &lines)).collect()).unwrap_or(1.0);
        let rows = rows_of(placed, rtl);
        let usual = median(rows.iter().map(Row::h).collect()).unwrap_or(1.0);
        let blocks = blocks_of(&rows, &lines, usual, usual_size, rtl);
        Self {
            width,
            height,
            rtl,
            turn,
            lines,
            blocks,
        }
    }

    /// The lines with those that run over the border of two table columns
    /// split there ("Haemoglobin 9.8" is a test and its result). None when
    /// there is nothing to split.
    fn split_at_columns(&self) -> Option<Vec<Line>> {
        // Word boxes are only measured on upright pages.
        if self.turn.abs() >= 10.0 {
            return None;
        }
        let rows = rows_of(place(&self.lines, self.turn), self.rtl);
        let usual = median(rows.iter().map(Row::h).collect()).unwrap_or(1.0);
        let mut pieces: Vec<Vec<Line>> = self.lines.iter().map(|l| vec![l.clone()]).collect();
        let near = |a: &Row, b: &Row| b.v0 - a.v1 < TABLE_ROW_GAP * usual;
        for run in rows.chunk_by(near) {
            self.split_run(run, usual, &mut pieces);
        }
        let split = pieces.iter().any(|p| p.len() > 1);
        split.then(|| pieces.into_iter().flatten().collect())
    }

    /// Splits the lines of close rows that may be one table.
    fn split_run(&self, run: &[Row], usual: f32, pieces: &mut [Vec<Line>]) {
        // The columns, from the fullest rows that are not alone in that.
        let count = |n: usize| run.iter().filter(|r| r.cells.len() == n).count();
        let most = run.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let Some(full) = (2..=most).rev().find(|&n| count(n) >= 2) else {
            return;
        };
        let model: Vec<&Row> = run.iter().filter(|r| r.cells.len() == full).collect();
        let cols = columns_of(&model, self.rtl, 0.3 * usual);
        let text = |p: &Placed| self.lines[p.index].text.as_str();
        let long = model.iter().flat_map(|r| &r.cells);
        let long = median(long.map(|p| text(p).chars().count() as f32).collect());
        if cols.len() != full || long.unwrap_or(0.0) > CELL_CHARS as f32 {
            return;
        }
        let digits = |t: &str| t.chars().any(char::is_numeric);
        // Columns that mostly hold numbers.
        let numeric: Vec<bool> = (0..full)
            .map(|c| model.iter().filter(|r| digits(text(&r.cells[c]))).count() * 2 > model.len())
            .collect();
        let whole = |r: &Row| r.cells.len() == full;
        let first = run.iter().position(whole).unwrap_or(0);
        let last = run.iter().rposition(whole).unwrap_or(0);
        for (at, row) in run.iter().enumerate() {
            if row.cells.len() >= full {
                continue;
            }
            // One line above the table is its title and one below it a
            // note, not rows.
            if !(first..=last).contains(&at) && row.cells.len() < 2 {
                continue;
            }
            let taken: Vec<Option<usize>> = row.cells.iter().map(|p| column_of(p, &cols)).collect();
            for (k, p) in row.cells.iter().enumerate() {
                let line = &self.lines[p.index];
                let same = line.words.len() == line.text.split_whitespace().count();
                let Some(mut now) = taken[k].filter(|_| same && line.words.len() > 1) else {
                    continue;
                };
                let free = |c: usize| (0..taken.len()).all(|o| o == k || taken[o] != Some(c));
                let mut out: Vec<Vec<Word>> = vec![Vec::new()];
                for (w, word) in line.words.iter().enumerate() {
                    let c = column_of(&along(word.bbox, self.turn), &cols);
                    if w == 0 {
                        now = c.unwrap_or(now);
                    } else if let Some(c) = c
                        && c > now
                        && free(c)
                        // A long name may reach over a column of numbers.
                        && (at <= first || !numeric[c] || digits(&word.text))
                    {
                        now = c;
                        out.push(Vec::new());
                    }
                    if let Some(last) = out.last_mut() {
                        last.push(word.clone());
                    }
                }
                if out.len() > 1 {
                    let part = |words: Vec<Word>| part_of(line, words);
                    pieces[p.index] = out.into_iter().map(part).collect();
                }
            }
        }
    }

    /// Whether the engine found no text at all.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The page as Markdown: `#` headings, paragraphs and pipe tables.
    pub fn markdown(&self) -> String {
        let mut out = Vec::new();
        for b in &self.blocks {
            match b {
                PageBlock::Heading { level, text, .. } => {
                    out.push(format!("{} {}", "#".repeat(*level as usize), text))
                }
                PageBlock::Paragraph { text, .. } => out.push(text.clone()),
                PageBlock::Table(t) => out.push(t.markdown()),
            }
        }
        out.join("\n\n")
    }

    /// The page as plain text: one paragraph a line, table cells split by tabs.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        for b in &self.blocks {
            match b {
                PageBlock::Heading { text, .. } | PageBlock::Paragraph { text, .. } => {
                    out.push(text.clone())
                }
                PageBlock::Table(t) => {
                    for r in &t.rows {
                        out.push(
                            r.iter()
                                .map(|c| c.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\t"),
                        );
                    }
                }
            }
        }
        out.join("\n")
    }

    /// The page as flowing blocks, for Word output and PDF typesetting.
    pub fn flow(&self) -> Vec<Block> {
        self.blocks
            .iter()
            .map(|b| match b {
                PageBlock::Heading { level, text, .. } => Block::Heading {
                    level: *level,
                    spans: vec![Span::plain(text)],
                },
                PageBlock::Paragraph { text, .. } => Block::Paragraph {
                    depth: 0,
                    quote: false,
                    spans: vec![Span::plain(text)],
                },
                PageBlock::Table(t) => Block::Table {
                    rows: t
                        .rows
                        .iter()
                        .map(|r| r.iter().map(|c| vec![Span::plain(&c.text)]).collect())
                        .collect(),
                    header: true,
                },
            })
            .collect()
    }

    /// Which of [`Page::lines`] to read one after the other: row by row
    /// from the top, each row in its reading direction.
    pub fn reading_order(&self) -> Vec<usize> {
        rows_of(place(&self.lines, self.turn), self.rtl)
            .iter()
            .flat_map(|r| r.cells.iter().map(|c| c.index))
            .collect()
    }

    /// The tables on this page.
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.blocks.iter().filter_map(|b| match b {
            PageBlock::Table(t) => Some(t),
            _ => None,
        })
    }

    /// Only the lines whose middle lies inside `[x, y, w, h]` (picture
    /// pixels), grouped again: the "copy text from an area" tool.
    pub fn area(&self, rect: [f32; 4]) -> Page {
        let [x, y, w, h] = rect;
        let inside = |l: &Line| {
            let cx = (l.bbox[0] + l.bbox[2]) / 2.0;
            let cy = (l.bbox[1] + l.bbox[3]) / 2.0;
            cx >= x && cx <= x + w && cy >= y && cy <= y + h
        };
        let lines = self.lines.iter().filter(|l| inside(l)).cloned().collect();
        Page::build(lines, self.width, self.height)
    }
}

impl Table {
    /// The table as a Markdown pipe table, first row as the header.
    pub fn markdown(&self) -> String {
        let row = |r: &[Cell]| {
            format!(
                "| {} |",
                r.iter()
                    .map(|c| c.text.replace('|', "\\|"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            )
        };
        let mut out = Vec::new();
        if let Some(first) = self.rows.first() {
            out.push(row(first));
            out.push(format!("|{}", "---|".repeat(first.len())));
        }
        for r in self.rows.iter().skip(1) {
            out.push(row(r));
        }
        out.join("\n")
    }

    /// How many columns.
    pub fn columns(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }
}

/// The page's text angle in degrees (counter-clockwise): the median of
/// the long lines' top edges, weighted by length. Short boxes are left out
/// because the engine often gives them upright even on a tilted page.
fn text_angle(lines: &[Line]) -> f32 {
    let measured: Vec<(f32, f32)> = lines
        .iter()
        .filter_map(|l| {
            let [a, b, _, d] = l.quad;
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            let tall = (d[0] - a[0]).hypot(d[1] - a[1]);
            (len > 3.0 * tall && len > 0.0).then(|| ((-dy).atan2(dx).to_degrees(), len))
        })
        .collect();
    if measured.is_empty() {
        return 0.0;
    }
    // Angles near ±180 must not average to 0: centre on the mean of the
    // unit vectors, then take the weighted median offset from it.
    let (sx, sy) = measured.iter().fold((0f32, 0f32), |(x, y), (a, w)| {
        let (s, c) = a.to_radians().sin_cos();
        (x + w * c, y + w * s)
    });
    let mean = sy.atan2(sx).to_degrees();
    let mut off: Vec<(f32, f32)> = measured
        .iter()
        .map(|&(a, w)| ((a - mean + 540.0).rem_euclid(360.0) - 180.0, w))
        .collect();
    off.sort_by(|x, y| x.0.total_cmp(&y.0));
    let half = off.iter().map(|o| o.1).sum::<f32>() / 2.0;
    let mut acc = 0.0;
    let mut mid = off[0].0;
    for (d, w) in off {
        acc += w;
        if acc >= half {
            mid = d;
            break;
        }
    }
    let t = mean + mid;
    let t = (t + 540.0).rem_euclid(360.0) - 180.0;
    // Small wobble is noise: snap to 0 below a fifth of a degree.
    if t.abs() < 0.2 { 0.0 } else { t }
}

/// Put lines that share a band across the text into rows, top to bottom,
/// each row in reading order.
fn rows_of(mut placed: Vec<Placed>, rtl: bool) -> Vec<Row> {
    placed.sort_by(|a, b| (a.v0 + a.v1).total_cmp(&(b.v0 + b.v1)));
    let mut rows: Vec<Row> = Vec::new();
    for p in placed {
        let fits = |r: &Row| {
            let overlap = p.v1.min(r.v1) - p.v0.max(r.v0);
            overlap > 0.5 * p.h().min(r.h())
        };
        // the line may belong to one of the last two rows (a taller cell
        // can start a row whose neighbour sits slightly lower)
        let n = rows.len();
        let at = (n.saturating_sub(2)..n).rev().find(|&i| fits(&rows[i]));
        match at {
            Some(i) => {
                let r = &mut rows[i];
                r.v0 = r.v0.min(p.v0);
                r.v1 = r.v1.max(p.v1);
                r.cells.push(p);
            }
            None => rows.push(Row {
                cells: vec![p],
                v0: p.v0,
                v1: p.v1,
            }),
        }
    }
    for r in &mut rows {
        r.cells.sort_by(|a, b| a.u0.total_cmp(&b.u0));
        if rtl {
            r.cells.reverse();
        }
    }
    rows
}

fn row_text(r: &Row, lines: &[Line]) -> String {
    r.cells
        .iter()
        .map(|p| lines[p.index].text.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Column bands from the cells of `rows`: overlapping spans along the text
/// merge into one column. Returned in reading order.
fn columns_of(rows: &[&Row], rtl: bool, slack: f32) -> Vec<(f32, f32)> {
    // Rows that agree cell by cell say it best, even when a long header
    // stands close to the next one.
    let count = rows.first().map_or(0, |r| r.cells.len());
    if rows.len() > 1 && rows.iter().all(|r| r.cells.len() == count) {
        let bands: Vec<(f32, f32)> = (0..count)
            .map(|k| {
                rows.iter().fold((f32::MAX, f32::MIN), |(a, b), r| {
                    (a.min(r.cells[k].u0), b.max(r.cells[k].u1))
                })
            })
            .collect();
        let apart = |w: &[(f32, f32)]| {
            if rtl {
                w[1].1 <= w[0].0
            } else {
                w[0].1 <= w[1].0
            }
        };
        if bands.windows(2).all(apart) {
            return bands;
        }
    }
    let mut spans: Vec<(f32, f32)> = rows
        .iter()
        .flat_map(|r| r.cells.iter().map(|p| (p.u0, p.u1)))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cols: Vec<(f32, f32)> = Vec::new();
    for (a, b) in spans {
        match cols.last_mut() {
            Some(last) if a <= last.1 + slack => last.1 = last.1.max(b),
            _ => cols.push((a, b)),
        }
    }
    if rtl {
        cols.reverse();
    }
    cols
}

/// Which column a cell falls in: the one it overlaps most.
fn column_of(p: &Placed, cols: &[(f32, f32)]) -> Option<usize> {
    cols.iter()
        .enumerate()
        .map(|(i, &(a, b))| (i, p.u1.min(b) - p.u0.max(a)))
        .filter(|&(_, o)| o > 0.0)
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .map(|(i, _)| i)
}

/// Try to read `rows` as one table.
fn table_of(rows: &[&Row], lines: &[Line], usual: f32, rtl: bool) -> Option<Table> {
    if rows.len() < TABLE_ROWS {
        return None;
    }
    // columns come from the rows with the most common cell count
    let mut counts: Vec<usize> = rows.iter().map(|r| r.cells.len()).collect();
    counts.sort_unstable();
    let mode = counts
        .chunk_by(|a, b| a == b)
        .max_by_key(|c| (c.len(), c[0]))
        .map(|c| c[0])?;
    let model: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| r.cells.len() == mode)
        .collect();
    let cols = columns_of(&model, rtl, 0.3 * usual);
    if cols.len() < 2 {
        return None;
    }
    let lens: Vec<f32> = rows
        .iter()
        .flat_map(|r| r.cells.iter())
        .map(|p| lines[p.index].text.chars().count() as f32)
        .collect();
    if median(lens).unwrap_or(0.0) > CELL_CHARS as f32 {
        return None;
    }
    let mut out = Vec::new();
    for r in rows {
        let mut cells = vec![Cell::default(); cols.len()];
        for p in &r.cells {
            let c = column_of(p, &cols)?;
            let cell = &mut cells[c];
            if !cell.text.is_empty() {
                cell.text.push(' ');
            }
            cell.text.push_str(lines[p.index].text.trim());
            cell.lines.push(p.index);
        }
        out.push(cells);
    }
    Some(Table { rows: out, rtl })
}

fn blocks_of(
    rows: &[Row],
    lines: &[Line],
    usual: f32,
    usual_size: f32,
    rtl: bool,
) -> Vec<PageBlock> {
    // 1. find tables: runs of close rows with two or more cells, trimmed to
    //    the rows that fit one column grid
    let mut in_table = vec![None::<usize>; rows.len()];
    let mut tables: Vec<Table> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if rows[i].cells.len() < 2 {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < rows.len()
            && rows[j].cells.len() >= 2
            && rows[j].v0 - rows[j - 1].v1 < TABLE_ROW_GAP * usual
        {
            j += 1;
        }
        let run: Vec<&Row> = rows[i..j].iter().collect();
        if let Some(t) = table_of(&run, lines, usual, rtl) {
            for slot in &mut in_table[i..j] {
                *slot = Some(tables.len());
            }
            tables.push(t);
        }
        i = j;
    }
    // 2. everything else: headings and paragraphs
    let mut blocks = Vec::new();
    let mut tables = tables.into_iter();
    let mut last_table = None;
    let mut prev: Option<&Row> = None;
    for (k, r) in rows.iter().enumerate() {
        if let Some(t) = in_table[k] {
            if last_table != Some(t) {
                blocks.push(PageBlock::Table(tables.next().expect("table")));
                last_table = Some(t);
            }
            prev = None;
            continue;
        }
        let text = row_text(r, lines);
        let ids: Vec<usize> = r.cells.iter().map(|p| p.index).collect();
        let h = r.h();
        let size = r
            .cells
            .iter()
            .map(|p| size_of(p, lines))
            .fold(0.0, f32::max);
        if size > HEADING * usual_size && text.split_whitespace().count() <= 12 {
            let level = if size > HEADING_1 * usual_size { 1 } else { 2 };
            blocks.push(PageBlock::Heading {
                level,
                text,
                lines: ids,
            });
            prev = None;
            continue;
        }
        let joins = prev.is_some_and(|p| {
            let gap = r.v0 - p.v1;
            let ratio = h.max(p.h()) / h.min(p.h());
            gap < PARA_GAP * usual && ratio < 1.3 && p.cells.len() == 1 && r.cells.len() == 1
        });
        match (joins, blocks.last_mut()) {
            (true, Some(PageBlock::Paragraph { text: t, lines: l })) => {
                t.push(' ');
                t.push_str(&text);
                l.extend(ids);
            }
            _ => blocks.push(PageBlock::Paragraph { text, lines: ids }),
        }
        prev = Some(r);
    }
    blocks
}

#[cfg(test)]
mod tests;
