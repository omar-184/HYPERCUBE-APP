//! Tables whose lines are drawn on the page: the lines are the borders of
//! the cells, whatever the gaps between the words are, and a name wrapped
//! onto two lines stays in its cell.

use pdfium_render::prelude::*;

/// How far apart two drawn lines may be and still be one border, in points.
const NEAR: f32 = 3.0;
/// Pages with more line pieces than this are drawings, not tables.
const MOST: usize = 6000;

/// A line across or down the page: `at` is its place on the other axis.
#[derive(Debug, Clone, Copy)]
struct Rule {
    at: f32,
    from: f32,
    to: f32,
}

impl Rule {
    fn covers(&self, p: f32) -> bool {
        self.from - NEAR <= p && p <= self.to + NEAR
    }
}

/// One letter and where it stands, as the page counts (from the bottom).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Letter {
    pub ch: char,
    pub left: f32,
    pub right: f32,
    pub base: f32,
    pub size: f32,
    /// A space the reader made up; kept only between letters apart.
    pub made_up: bool,
}

/// A line of text in a cell.
#[derive(Debug, Clone)]
struct Written {
    base: f32,
    text: String,
    left: f32,
    right: f32,
    size: f32,
}

/// Whether `next` goes on in the middle of the word that `line` ends with:
/// a long number or word that filled a narrow cell to its edge.
fn broken(line: &Written, next: &str, width: f32) -> bool {
    let text = line.text.trim();
    let (Some(end), Some(start)) = (text.chars().last(), next.chars().next()) else {
        return false;
    };
    let goes_on = (end.is_ascii_digit() && start.is_ascii_digit())
        || (end.is_alphabetic() && start.is_lowercase());
    // Room left after the text, with as much space at the end as at the
    // start (cells have some of their own).
    goes_on && !text.contains(' ') && width - (line.right - line.left) < line.size * 0.55 + 6.0
}

/// A table found from its lines.
#[derive(Debug, Clone)]
pub(crate) struct Ruled {
    /// Borders of the columns from the left, and of the rows from the top.
    xs: Vec<f32>,
    ys: Vec<f32>,
    /// The cell each square belongs to (joined cells share one), by row.
    owner: Vec<usize>,
}

type Matrix = [f32; 6];

/// `inner` first, then `outer`.
fn then(inner: Matrix, outer: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = inner;
    let [oa, ob, oc, od, oe, of] = outer;
    [
        a * oa + b * oc,
        a * ob + b * od,
        c * oa + d * oc,
        c * ob + d * od,
        e * oa + f * oc + oe,
        e * ob + f * od + of,
    ]
}

fn matrix(object: &PdfPageObject) -> Matrix {
    object.matrix().map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |m| {
        [m.a(), m.b(), m.c(), m.d(), m.e(), m.f()]
    })
}

/// Collects the straight lines of an object, also inside a form.
fn collect(object: &PdfPageObject, outer: Matrix, down: &mut Vec<Rule>, across: &mut Vec<Rule>) {
    if down.len() + across.len() > MOST {
        return;
    }
    let m = then(matrix(object), outer);
    if let Some(form) = object.as_x_object_form_object() {
        for inner in form.iter() {
            collect(&inner, m, down, across);
        }
        return;
    }
    let Some(path) = object.as_path_object() else {
        return;
    };
    let filled = !matches!(path.fill_mode(), Ok(PdfPathFillMode::None) | Err(_));
    if !filled && !path.is_stroked().unwrap_or(false) {
        return;
    }
    let place = |s: &PdfPathSegment| {
        let (x, y) = (s.x().value, s.y().value);
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    };
    let mut add = |a: (f32, f32), b: (f32, f32)| {
        let (w, h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        if w < 1.0 && h > 4.0 {
            down.push(Rule {
                at: (a.0 + b.0) / 2.0,
                from: a.1.min(b.1),
                to: a.1.max(b.1),
            });
        } else if h < 1.0 && w > 4.0 {
            across.push(Rule {
                at: (a.1 + b.1) / 2.0,
                from: a.0.min(b.0),
                to: a.0.max(b.0),
            });
        }
    };
    let (mut start, mut last) = ((0.0, 0.0), (0.0, 0.0));
    for s in path.segments().iter() {
        let p = place(&s);
        match s.segment_type() {
            PdfPathSegmentType::MoveTo => start = p,
            PdfPathSegmentType::LineTo => add(last, p),
            _ => {}
        }
        last = p;
        if s.is_close() {
            add(p, start);
            last = start;
        }
    }
}

/// Values that are near each other as one, in order.
fn settle(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, f32, usize)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((sum, last, n)) if v - *last <= NEAR => {
                *sum += v;
                *last = v;
                *n += 1;
            }
            _ => out.push((v, v, 1)),
        }
    }
    out.iter().map(|(sum, _, n)| sum / *n as f32).collect()
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

fn join(parents: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parents, a), root(parents, b));
    // The first square, at the top left, stands for the whole cell.
    parents[a.max(b)] = a.min(b);
}

/// The tables among a page's lines.
fn build(down: &[Rule], across: &[Rule]) -> Vec<Ruled> {
    if down.len() + across.len() > MOST {
        return Vec::new();
    }
    // Lines that touch belong to one table.
    let mut parents: Vec<usize> = (0..down.len() + across.len()).collect();
    for (i, v) in down.iter().enumerate() {
        for (j, h) in across.iter().enumerate() {
            if v.covers(h.at) && h.covers(v.at) {
                join(&mut parents, i, down.len() + j);
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, (Vec<Rule>, Vec<Rule>)> =
        std::collections::BTreeMap::new();
    for (i, rule) in down.iter().chain(across).enumerate() {
        let group = groups.entry(root(&mut parents, i)).or_default();
        if i < down.len() {
            group.0.push(*rule);
        } else {
            group.1.push(*rule);
        }
    }
    let mut out = Vec::new();
    for (v, h) in groups.into_values() {
        let xs = settle(v.iter().map(|r| r.at).collect());
        let mut ys = settle(h.iter().map(|r| r.at).collect());
        ys.reverse();
        if xs.len() < 3 || ys.len() < 2 {
            continue;
        }
        let (cols, rows) = (xs.len() - 1, ys.len() - 1);
        let mut owner: Vec<usize> = (0..cols * rows).collect();
        for r in 0..rows {
            let y = (ys[r] + ys[r + 1]) / 2.0;
            for c in 0..cols {
                let x = (xs[c] + xs[c + 1]) / 2.0;
                let line = |rules: &[Rule], at: f32, p: f32| {
                    rules
                        .iter()
                        .any(|l| (l.at - at).abs() <= NEAR * 1.5 && l.from <= p && p <= l.to)
                };
                if c > 0 && !line(&v, xs[c], y) {
                    join(&mut owner, r * cols + c - 1, r * cols + c);
                }
                if r > 0 && !line(&h, ys[r], x) {
                    join(&mut owner, (r - 1) * cols + c, r * cols + c);
                }
            }
        }
        for i in 0..owner.len() {
            owner[i] = root(&mut owner, i);
        }
        out.push(Ruled { xs, ys, owner });
    }
    // From the top of the page.
    out.sort_by(|a, b| b.ys[0].total_cmp(&a.ys[0]));
    out
}

/// The tables drawn with lines on a page.
pub(crate) fn find(page: &PdfPage) -> Vec<Ruled> {
    let (mut down, mut across) = (Vec::new(), Vec::new());
    for object in page.objects().iter() {
        collect(
            &object,
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            &mut down,
            &mut across,
        );
    }
    build(&down, &across)
}

impl Ruled {
    fn cols(&self) -> usize {
        self.xs.len() - 1
    }

    /// The table's top, from the bottom of the page.
    pub(crate) fn top(&self) -> f32 {
        self.ys[0]
    }

    /// The square at a place, by row and column.
    fn square(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let c = self.xs.windows(2).position(|w| w[0] <= x && x < w[1])?;
        let r = self.ys.windows(2).position(|w| w[1] <= y && y < w[0])?;
        Some((r, c))
    }

    /// Whether a letter stands in the table.
    pub(crate) fn holds(&self, l: &Letter) -> bool {
        self.square((l.left + l.right) / 2.0, l.base + l.size * 0.25)
            .is_some()
    }

    /// The width of a cell, joined ones as a whole.
    fn width(&self, cell: usize) -> f32 {
        let cols = self.cols();
        let last = (0..cols)
            .filter(|c| self.owner[cell / cols * cols + c] == cell)
            .max()
            .unwrap_or(cell % cols);
        self.xs[last + 1] - self.xs[cell % cols]
    }

    /// The lines of a cell as one text.
    fn text(&self, cell: usize, lines: &[Written]) -> String {
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            let words = line.text.trim();
            if i > 0 && !broken(&lines[i - 1], words, self.width(cell)) {
                out.push(' ');
            }
            out.push_str(words);
        }
        out.trim().to_string()
    }

    /// The rows of cells, from the left. None when it is not a table after
    /// all: a frame or a drawing.
    pub(crate) fn rows(&self, letters: &[Letter]) -> Option<Vec<Vec<String>>> {
        let cols = self.cols();
        // Each cell's lines of text, with their height on the page.
        let mut cells: Vec<Vec<Written>> = vec![Vec::new(); self.owner.len()];
        let mut ends: Vec<Option<(f32, f32)>> = vec![None; self.owner.len()];
        let mut gap: Vec<bool> = vec![false; self.owner.len()];
        for l in letters {
            let Some((r, c)) = self.square((l.left + l.right) / 2.0, l.base + l.size * 0.25) else {
                continue;
            };
            let at = self.owner[r * cols + c];
            if l.ch.is_whitespace() {
                gap[at] = true;
                if !l.made_up {
                    ends[at] = None;
                }
                continue;
            }
            let new_line = cells[at]
                .last()
                .is_none_or(|w| (w.base - l.base).abs() > l.size * 0.6);
            if new_line {
                cells[at].push(Written {
                    base: l.base,
                    text: String::new(),
                    left: l.left,
                    right: l.right,
                    size: l.size,
                });
            } else {
                let apart = ends[at].map(|(pl, pr)| (l.left - pr).max(pl - l.right));
                let wide = apart.is_some_and(|a| a > l.size * 0.25);
                let touching = apart.is_some_and(|a| a < l.size * 0.1);
                if wide || (gap[at] && !touching) {
                    cells[at].last_mut()?.text.push(' ');
                }
            }
            gap[at] = false;
            ends[at] = Some((l.left, l.right));
            let line = cells[at].last_mut()?;
            line.text.push(l.ch);
            line.left = line.left.min(l.left);
            line.right = line.right.max(l.right);
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        let bands = self.ys.len() - 1;
        for r in 0..bands {
            let band: Vec<&[Written]> = (0..cols)
                .map(|c| {
                    let i = r * cols + c;
                    // A joined cell is told once, at its first square.
                    if self.owner[i] == i {
                        cells[i].as_slice()
                    } else {
                        &[]
                    }
                })
                .collect();
            // Only a frame and column lines: every line of text is a row.
            if bands <= 2
                && let Some(lines) = by_line(&band)
            {
                rows.extend(lines);
                continue;
            }
            rows.push(
                band.iter()
                    .enumerate()
                    .map(|(c, cell)| self.text(r * cols + c, cell))
                    .collect(),
            );
        }
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        let table = rows
            .iter()
            .any(|r| r.iter().filter(|c| !c.is_empty()).count() > 1);
        table.then_some(rows)
    }
}

/// The rows of a tall band without lines between them: at least three
/// lines of text that two columns share.
fn by_line(band: &[&[Written]]) -> Option<Vec<Vec<String>>> {
    let mut heights = settle(band.iter().flat_map(|c| c.iter().map(|w| w.base)).collect());
    heights.reverse();
    let near = |a: f32, b: f32| (a - b).abs() <= NEAR;
    let shared = heights
        .iter()
        .filter(|&&h| {
            band.iter()
                .filter(|c| c.iter().any(|w| near(w.base, h)))
                .count()
                > 1
        })
        .count();
    (shared >= 3).then(|| {
        heights
            .iter()
            .map(|&h| {
                band.iter()
                    .map(|c| {
                        let on: Vec<&str> = c
                            .iter()
                            .filter(|w| near(w.base, h))
                            .map(|w| w.text.trim())
                            .collect();
                        on.join(" ")
                    })
                    .collect()
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f32, base: f32) -> Vec<Letter> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| Letter {
                ch,
                left: x + i as f32 * 5.0,
                right: x + i as f32 * 5.0 + 5.0,
                base,
                size: 10.0,
                made_up: false,
            })
            .collect()
    }

    fn rule(at: f32, from: f32, to: f32) -> Rule {
        Rule { at, from, to }
    }

    #[test]
    fn a_wrapped_name_stays_with_its_result() {
        let down = [
            rule(0.0, 0.0, 90.0),
            rule(80.0, 0.0, 90.0),
            rule(160.0, 0.0, 90.0),
        ];
        let across = [
            rule(90.0, 0.0, 160.0),
            rule(60.0, 0.0, 160.0),
            rule(0.0, 0.0, 160.0),
        ];
        let found = build(&down, &across);
        assert_eq!(found.len(), 1);
        let mut letters = word("Test", 5.0, 70.0);
        letters.extend(word("Result", 85.0, 70.0));
        letters.extend(word("Haemoglobin", 5.0, 40.0));
        letters.extend(word("(Hb)", 5.0, 28.0));
        // Close beside the line: no wide gap to go by.
        letters.extend(word("9.8 LOW", 82.0, 34.0));
        assert_eq!(
            found[0].rows(&letters).unwrap(),
            [["Test", "Result"], ["Haemoglobin (Hb)", "9.8 LOW"]]
        );
        assert!(letters.iter().all(|l| found[0].holds(l)));
    }

    #[test]
    fn a_number_that_filled_its_cell_stays_whole() {
        let down = [
            rule(0.0, 0.0, 40.0),
            rule(60.0, 0.0, 40.0),
            rule(160.0, 0.0, 40.0),
        ];
        let across = [rule(40.0, 0.0, 160.0), rule(0.0, 0.0, 160.0)];
        // Ten digits fill the first cell; the second has room to spare.
        let mut letters = word("1234567890", 3.0, 25.0);
        letters.extend(word("1234", 3.0, 12.0));
        letters.extend(word("120", 65.0, 25.0));
        letters.extend(word("80", 65.0, 12.0));
        assert_eq!(
            build(&down, &across)[0].rows(&letters).unwrap(),
            [["12345678901234", "120 80"]]
        );
    }

    #[test]
    fn joined_cells_are_told_once() {
        let down = [
            rule(0.0, 0.0, 60.0),
            rule(80.0, 0.0, 30.0),
            rule(160.0, 0.0, 60.0),
        ];
        let across = [
            rule(60.0, 0.0, 160.0),
            rule(30.0, 0.0, 160.0),
            rule(0.0, 0.0, 160.0),
        ];
        let mut letters = word("Blood results 2026", 40.0, 40.0);
        letters.extend(word("Na", 5.0, 10.0));
        letters.extend(word("140", 85.0, 10.0));
        assert_eq!(
            build(&down, &across)[0].rows(&letters).unwrap(),
            [["Blood results 2026", ""], ["Na", "140"]]
        );
    }

    #[test]
    fn a_frame_with_columns_gives_a_row_for_each_line() {
        let down = [
            rule(0.0, 0.0, 80.0),
            rule(80.0, 0.0, 80.0),
            rule(160.0, 0.0, 80.0),
        ];
        let across = [rule(80.0, 0.0, 160.0), rule(0.0, 0.0, 160.0)];
        let mut letters = Vec::new();
        for (i, (a, b)) in [("Na", "140"), ("K", "4.5"), ("Cl", "101")]
            .iter()
            .enumerate()
        {
            letters.extend(word(a, 5.0, 60.0 - i as f32 * 14.0));
            letters.extend(word(b, 85.0, 60.0 - i as f32 * 14.0));
        }
        assert_eq!(
            build(&down, &across)[0].rows(&letters).unwrap(),
            [["Na", "140"], ["K", "4.5"], ["Cl", "101"]]
        );
    }

    #[test]
    fn a_frame_is_no_table() {
        let down = [rule(0.0, 0.0, 80.0), rule(160.0, 0.0, 80.0)];
        let across = [rule(80.0, 0.0, 160.0), rule(0.0, 0.0, 160.0)];
        assert!(build(&down, &across).is_empty());
    }
}
