//! Finding the paragraphs of a page.
//!
//! A PDF only places letters. Letters on one baseline make a line; a wide
//! gap ends it, so that the cells of a table stay apart. Lines under each
//! other with the same size, an even space between them and a common edge
//! make a paragraph.

use super::content::Align;

/// The face of a font that stands in for another one: a line written with it
/// belongs to the lines around it.
pub(crate) const ANY_FACE: usize = usize::MAX;

/// A letter where it is drawn, measured along its line (`start`, `end`)
/// and across it (`line`, growing upwards).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spot {
    pub start: f32,
    pub end: f32,
    pub line: f32,
    pub size: f32,
    /// The direction its line runs in, in degrees.
    pub turn: f32,
    /// A number for its font and weight, to tell a heading from the text; or
    /// [`ANY_FACE`].
    pub face: usize,
    /// A letter or digit, not a sign or a bullet.
    pub word: bool,
}

/// Letters on one line, by their numbers, from the left.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub letters: Vec<usize>,
    pub start: f32,
    pub end: f32,
    pub line: f32,
    pub size: f32,
    turn: f32,
    face: usize,
    /// Another row stands beside it on the same line.
    beside: bool,
    /// Width of the first word as it is read.
    first: f32,
    words: usize,
}

/// A line drawn across the page, such as a table's rule: start, end, and
/// its place across the lines.
pub(crate) type Rule = (f32, f32, f32);

/// Puts letters into rows and rows into paragraphs, from the top. `rules`
/// are lines drawn along the text, `walls` those drawn across it.
pub(crate) fn paragraphs(
    spots: &[Spot],
    rules: &[Rule],
    walls: &[Rule],
    rtl: impl Fn(&[usize]) -> bool,
) -> Vec<Vec<Row>> {
    let mut out: Vec<Vec<Row>> = Vec::new();
    for row in rows(spots, walls) {
        let home = (0..out.len())
            .rev()
            .find(|&b| follows(&out[b], &row, rules));
        // Only the row right above counts: another one between them, in the
        // same place, ends the paragraph.
        match home {
            Some(b) if !between(&out, b, &row) => out[b].push(row),
            _ => out.push(vec![row]),
        }
    }
    let mut parts = Vec::new();
    for block in out {
        let right = block.iter().filter(|r| rtl(&r.letters)).count() * 2 > block.len();
        parts.extend(split(block, right));
    }
    parts
}

fn between(blocks: &[Vec<Row>], home: usize, row: &Row) -> bool {
    let above = blocks[home].last().expect("a block has rows");
    blocks.iter().enumerate().any(|(i, b)| {
        i != home
            && b.iter().any(|r| {
                (r.turn - row.turn).abs() < 1.0
                    && r.line < above.line - 0.3 * r.size
                    && r.line > row.line + 0.3 * r.size
                    && r.start < row.end
                    && r.end > row.start
            })
    })
}

/// Rows from the top down, then from the left.
fn rows(spots: &[Spot], walls: &[Rule]) -> Vec<Row> {
    let mut order: Vec<usize> = (0..spots.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&spots[a], &spots[b]);
        (a.turn.total_cmp(&b.turn))
            .then(b.line.total_cmp(&a.line))
            .then(a.start.total_cmp(&b.start))
    });
    // Baselines: letters a little above or below join, small ones (powers,
    // notes) from further away once the large ones are in place.
    let mut lines: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let s = &spots[i];
        let joined = lines.iter_mut().rev().take(12).find(|l| {
            let last = &spots[l[0]];
            (last.turn - s.turn).abs() < 1.0
                && (last.line - s.line).abs() < 0.12 * last.size.min(s.size)
        });
        match joined {
            Some(l) => l.push(i),
            None => lines.push(vec![i]),
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    for mut line in lines {
        line.sort_by(|&a, &b| spots[a].start.total_cmp(&spots[b].start));
        out.extend(cells(spots, line, walls));
    }
    raised(spots, &mut out);
    let mut rows: Vec<Row> = out.into_iter().map(|l| row(spots, l)).collect();
    rows.sort_by(|a, b| {
        (a.turn.total_cmp(&b.turn))
            .then(b.line.total_cmp(&a.line))
            .then(a.start.total_cmp(&b.start))
    });
    for i in 0..rows.len() {
        let near = rows[i.saturating_sub(12)..(i + 12).min(rows.len())].iter();
        rows[i].beside = near
            .filter(|r| (r.line - rows[i].line).abs() < 0.2 * r.size && r.turn == rows[i].turn)
            .count()
            > 1;
    }
    rows
}

/// Cuts a line where a gap is too wide for a space.
fn cells(spots: &[Spot], line: Vec<usize>, walls: &[Rule]) -> Vec<Vec<usize>> {
    let gap = |a: usize, b: usize| spots[b].start - spots[a].end;
    let size = |a: usize, b: usize| spots[a].size.max(spots[b].size);
    // The usual space of this line, in letter sizes.
    let mut spaces: Vec<f32> = line
        .windows(2)
        .map(|w| gap(w[0], w[1]) / size(w[0], w[1]))
        .filter(|g| *g > 0.12)
        .collect();
    spaces.sort_by(f32::total_cmp);
    // Spread lines have wide spaces throughout.
    let usual = match spaces.len() {
        0..=2 => 0.3,
        n => spaces[n / 4],
    };
    let wall = |i: usize, reach: f32| {
        let s = &spots[i];
        s.turn == 0.0
            && s.start - reach > 0.4 * s.size
            && walls.iter().any(|&(low, high, at)| {
                low < s.line + 0.1 * s.size
                    && high > s.line + 0.3 * s.size
                    && at > reach - 0.05 * s.size
                    && at < s.start + 0.05 * s.size
            })
    };
    let most = (1.9 * usual).clamp(0.6, 1.4);
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut reach = f32::MIN;
    for i in line {
        let s = &spots[i];
        match out.last_mut() {
            Some(cell)
                if s.start - reach < most * size(i, *cell.last().expect("not empty"))
                    && !wall(i, reach) =>
            {
                cell.push(i);
            }
            _ => {
                out.push(vec![i]);
                reach = f32::MIN;
            }
        }
        reach = reach.max(s.end);
    }
    out
}

/// Puts small raised or lowered letters into the line they stand in.
fn raised(spots: &[Spot], lines: &mut Vec<Vec<usize>>) {
    let size = |l: &[usize]| l.iter().map(|&i| spots[i].size).fold(0.0, f32::max);
    let edges = |l: &[usize]| {
        l.iter().fold((f32::MAX, f32::MIN), |(a, b), &i| {
            (a.min(spots[i].start), b.max(spots[i].end))
        })
    };
    let boxes: Vec<(f32, f32, f32, f32, f32)> = lines
        .iter()
        .map(|l| {
            let (a, b) = edges(l);
            (a, b, spots[l[0]].line, size(l), spots[l[0]].turn)
        })
        .collect();
    let mut moves: Vec<(usize, usize)> = Vec::new();
    for (i, small) in boxes.iter().enumerate() {
        if lines[i].len() > 12 {
            continue;
        }
        let home = boxes.iter().enumerate().find(|(j, big)| {
            let up = small.2 - big.2;
            *j != i
                && small.4 == big.4
                && small.3 < 0.8 * big.3
                && up > -0.3 * big.3
                && up < 0.6 * big.3
                && lines[*j].iter().any(|&l| {
                    let s = &spots[l];
                    small.0 - s.end < 0.25 * big.3 && small.0 - s.end > -0.15 * big.3
                })
        });
        if let Some((j, _)) = home {
            moves.push((i, j));
        }
    }
    let mut gone = Vec::new();
    for (i, j) in moves {
        if gone.contains(&j) {
            continue;
        }
        let small = std::mem::take(&mut lines[i]);
        lines[j].extend(small);
        lines[j].sort_by(|&a, &b| spots[a].start.total_cmp(&spots[b].start));
        gone.push(i);
    }
    // What stood after the raised letter may now be close enough to join.
    lines.retain(|l| !l.is_empty());
    let mut i = 0;
    while i < lines.len() {
        let (_, end) = edges(&lines[i]);
        let big = lines[i]
            .iter()
            .max_by(|&&a, &&b| spots[a].size.total_cmp(&spots[b].size))
            .map(|&l| spots[l]);
        let mixed = big.is_some_and(|b| lines[i].iter().any(|&l| spots[l].size < 0.8 * b.size));
        let next = (mixed)
            .then(|| {
                let b = big.expect("mixed lines have letters");
                (0..lines.len()).find(|&j| {
                    let f = &spots[lines[j][0]];
                    j != i
                        && f.turn == b.turn
                        && (f.line - b.line).abs() < 0.12 * b.size
                        && (f.size - b.size).abs() < 0.1 * b.size
                        && f.start - end > -0.2 * b.size
                        && f.start - end < 0.6 * b.size
                })
            })
            .flatten();
        match next {
            Some(j) => {
                let tail = std::mem::take(&mut lines[j]);
                lines[i].extend(tail);
                lines.remove(j);
                i = if j < i { i - 1 } else { i };
            }
            None => i += 1,
        }
    }
}

fn row(spots: &[Spot], letters: Vec<usize>) -> Row {
    let size = letters.iter().map(|&i| spots[i].size).fold(0.0, f32::max);
    // The baseline of the large letters.
    let main = (letters.iter())
        .find(|&&i| spots[i].size > 0.95 * size)
        .expect("a row has letters");
    let start = (letters.iter().map(|&i| spots[i].start)).fold(f32::MAX, f32::min);
    let end = (letters.iter().map(|&i| spots[i].end)).fold(f32::MIN, f32::max);
    let mut first = end - start;
    let mut words = 1;
    let mut reach = spots[letters[0]].end;
    for w in letters.windows(2) {
        if spots[w[1]].start - reach > 0.15 * size {
            if words == 1 {
                first = reach - start;
            }
            words += 1;
        }
        reach = reach.max(spots[w[1]].end);
    }
    // The face most letters have.
    let mut faces: Vec<usize> = letters.iter().map(|&i| spots[i].face).collect();
    faces.sort_unstable();
    let face = (faces.chunk_by(|a, b| a == b))
        .max_by_key(|c| c.len())
        .map_or(0, |c| c[0]);
    let signs = !letters.iter().any(|&i| spots[i].word);
    Row {
        start,
        end,
        line: spots[*main].line,
        size,
        turn: spots[*main].turn,
        face,
        beside: false,
        first,
        // A bullet stands for itself.
        words: if signs { 0 } else { words },
        letters,
    }
}

/// Whether `row` goes on the paragraph.
fn follows(block: &[Row], row: &Row, rules: &[Rule]) -> bool {
    let last = block.last().expect("a block has rows");
    let step = last.line - row.line;
    let size = last.size.max(row.size);
    if (last.turn - row.turn).abs() >= 1.0
        || (last.size - row.size).abs() > 0.1 * size
        || last.words == 0
        || row.words == 0
        || step < 0.75 * size
        || (last.face != row.face && last.face != ANY_FACE && row.face != ANY_FACE)
    {
        return false;
    }
    let most = match block.len() {
        1 => 2.0 * size,
        n => 1.3 * (block[0].line - last.line) / (n - 1) as f32,
    };
    let least = match block.len() {
        1 => 0.0,
        n => 0.7 * (block[0].line - last.line) / (n - 1) as f32,
    };
    if step > most || step < least {
        return false;
    }
    // The cells of a table: short pieces with others beside them.
    let short = |r: &Row| r.beside && r.letters.len() < 25;
    if short(last) && short(row) {
        return false;
    }
    let common = last.end.min(row.end) - last.start.max(row.start);
    if common < 0.6 * (last.end - last.start).min(row.end - row.start) {
        return false;
    }
    !rules.iter().any(|&(a, b, y)| {
        y < last.line - 0.3 * size
            && y > row.line + 0.7 * size
            && a.max(row.start) < b.min(row.end) - 0.5 * (row.end - row.start)
    })
}

/// Cuts a block where a paragraph ends: after a line that had room for the
/// next word, and before a line that begins further in.
fn split(block: Vec<Row>, rtl: bool) -> Vec<Vec<Row>> {
    if block.len() < 2 {
        return vec![block];
    }
    let size = block[0].size;
    // Measured from the side the lines begin at.
    let near = |r: &Row| if rtl { -r.end } else { r.start };
    let far = |r: &Row| if rtl { -r.start } else { r.end };
    let edge = (block.iter().map(near)).fold(f32::MAX, f32::min);
    let reach = (block.iter().map(far)).fold(f32::MIN, f32::max);
    let align = aligned(&block, rtl);
    let set = align == Align::Justify || align == if rtl { Align::Right } else { Align::Left };
    if !set {
        return vec![block];
    }
    let mut out: Vec<Vec<Row>> = vec![Vec::new()];
    let steps: Vec<f32> = block.windows(2).map(|w| w[0].line - w[1].line).collect();
    let mut sorted = steps.clone();
    sorted.sort_by(f32::total_cmp);
    let usual = sorted[(sorted.len() - 1) / 2];
    for (i, row) in block.into_iter().enumerate() {
        if let Some(last) = out.last().and_then(|b| b.last()) {
            let room = reach - far(last);
            let ended = room > row.first + 1.5 * size;
            let indented = near(&row) - edge > 0.8 * size
                && near(last) - edge < 0.3 * size
                && near(&row) - edge < 5.0 * size;
            if ended || indented || steps[i - 1] > 1.2 * usual + 0.1 {
                out.push(Vec::new());
            }
        }
        out.last_mut().expect("never empty").push(row);
    }
    out
}

/// How the lines of a paragraph are set.
pub(crate) fn aligned(rows: &[Row], rtl: bool) -> Align {
    let side = if rtl { Align::Right } else { Align::Left };
    if rows.len() < 2 {
        return side;
    }
    let slack = 0.35 * rows[0].size;
    let even = |values: Vec<f32>| {
        let low = values.iter().copied().fold(f32::MAX, f32::min);
        let high = values.iter().copied().fold(f32::MIN, f32::max);
        high - low <= slack
    };
    let n = rows.len();
    // The first line may be indented, the last one may be short.
    let from = usize::from(n > 2);
    let (near, far): (Vec<f32>, Vec<f32>) = if rtl {
        (
            rows[from..].iter().map(|r| r.end).collect(),
            rows[..n - 1].iter().map(|r| r.start).collect(),
        )
    } else {
        (
            rows[from..].iter().map(|r| r.start).collect(),
            rows[..n - 1].iter().map(|r| r.end).collect(),
        )
    };
    let near = even(near);
    if near && n > 2 && even(far) {
        return Align::Justify;
    }
    if near {
        return side;
    }
    if even(rows.iter().map(|r| (r.start + r.end) / 2.0).collect()) {
        return Align::Center;
    }
    let other = if rtl {
        rows.iter().map(|r| r.start).collect()
    } else {
        rows.iter().map(|r| r.end).collect()
    };
    match (even(other), rtl) {
        (true, false) => Align::Right,
        (true, true) => Align::Left,
        _ => side,
    }
}

/// How wide the lines of a paragraph may get: as wide as the widest, and
/// up to the edge of the column when no line shows that it had less room.
pub(crate) fn room(rows: &[Row], column: Option<f32>, align: Align) -> f32 {
    let start = rows.iter().map(|r| r.start).fold(f32::MAX, f32::min);
    let end = rows.iter().map(|r| r.end).fold(f32::MIN, f32::max);
    let widest = end - start;
    if align == Align::Justify || align == Align::Center {
        return widest;
    }
    let mut most = f32::MAX;
    for w in rows.windows(2) {
        most = most.min(w[0].end - w[0].start + 0.25 * w[0].size + w[1].first);
    }
    match column {
        Some(c) if c > widest && c < most => c,
        _ => widest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `text` with letters 5 wide at size 10; double spaces are gaps
    /// of 40.
    fn write(out: &mut Vec<Spot>, text: &str, x: f32, line: f32) {
        let mut at = x;
        let mut last = 'a';
        for c in text.chars() {
            if c == ' ' {
                at += if last == ' ' { 37.0 } else { 3.0 };
            } else {
                out.push(Spot {
                    start: at,
                    end: at + 5.0,
                    line,
                    size: 10.0,
                    turn: 0.0,
                    face: 0,
                    word: c.is_alphanumeric(),
                });
                at += 5.0;
            }
            last = c;
        }
    }

    fn shape(spots: &[Spot], rules: &[Rule]) -> Vec<usize> {
        (paragraphs(spots, rules, &[], |_| false).iter())
            .map(Vec::len)
            .collect()
    }

    #[test]
    fn lines_make_paragraphs() {
        let mut s = Vec::new();
        write(&mut s, "A heading of the page", 50.0, 750.0);
        write(&mut s, "the first line of the text is long", 50.0, 700.0);
        write(&mut s, "and the second one goes on about", 50.0, 688.0);
        write(&mut s, "it all.", 50.0, 676.0);
        write(&mut s, "another paragraph starts right here", 50.0, 664.0);
        write(&mut s, "without any space above it.", 50.0, 652.0);
        assert_eq!(shape(&s, &[]), [1, 3, 2]);
    }

    #[test]
    fn cells_of_a_table_stay_apart() {
        let mut s = Vec::new();
        for (i, row) in ["Sodium  140  mmol", "Potassium  4.1  mmol", "Urea  5  mmol"]
            .iter()
            .enumerate()
        {
            write(&mut s, row, 50.0, 700.0 - 14.0 * i as f32);
        }
        assert_eq!(shape(&s, &[]), [1; 9]);
        // A cell of its own column, cut by the table's rules.
        let mut s = Vec::new();
        write(&mut s, "Sodium", 50.0, 700.0);
        write(&mut s, "Potassium", 50.0, 684.0);
        assert_eq!(shape(&s, &[]), [2]);
        assert_eq!(shape(&s, &[(40.0, 300.0, 696.0)]), [1, 1]);
    }

    #[test]
    fn two_columns_of_text_stay_two_paragraphs() {
        let mut s = Vec::new();
        for i in 0..4 {
            let y = 700.0 - 12.0 * i as f32;
            write(&mut s, "the left column of the page has text", 50.0, y);
            write(&mut s, "and the right one has as much of it", 300.0, y);
        }
        assert_eq!(shape(&s, &[]), [4, 4]);
    }

    #[test]
    fn a_raised_digit_stays_in_its_line() {
        let mut s = Vec::new();
        write(&mut s, "about 25 m", 50.0, 700.0);
        let end = s.last().unwrap().end;
        s.push(Spot {
            start: end,
            end: end + 3.0,
            line: 704.0,
            size: 6.0,
            turn: 0.0,
            face: 0,
            word: true,
        });
        write(&mut s, "of floor", end + 6.0, 700.0);
        let found = paragraphs(&s, &[], &[], |_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0][0].letters.len(), s.len());
        assert_eq!(found[0][0].line, 700.0);
    }

    #[test]
    fn alignment_is_seen() {
        let lines = |edges: &[(f32, f32)]| -> Vec<Row> {
            let spots: Vec<Spot> = (edges.iter().enumerate())
                .map(|(i, &(start, end))| Spot {
                    start,
                    end,
                    line: 700.0 - 12.0 * i as f32,
                    size: 10.0,
                    turn: 0.0,
                    face: 0,
                    word: true,
                })
                .collect();
            rows(&spots, &[])
        };
        let of = |edges: &[(f32, f32)]| aligned(&lines(edges), false);
        assert_eq!(
            of(&[(50.0, 200.0), (50.0, 180.0), (50.0, 90.0)]),
            Align::Left
        );
        assert_eq!(
            of(&[(70.0, 200.0), (50.0, 200.0), (50.0, 90.0)]),
            Align::Justify
        );
        assert_eq!(of(&[(50.0, 200.0), (70.0, 180.0)]), Align::Center);
        assert_eq!(of(&[(50.0, 200.0), (90.0, 200.0)]), Align::Right);
        let back = aligned(&lines(&[(50.0, 200.0), (90.0, 200.0)]), true);
        assert_eq!(back, Align::Right);
    }
}
