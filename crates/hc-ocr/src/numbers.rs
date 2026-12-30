//! Every number on a read page, with automatic flags for readings that
//! are likely wrong (spec section 3).
//!
//! The rules come from real failures: the Phase 0 spike read Arabic
//! reference ranges `5.1 - 3.5` as `3.1  3.5` and `99 - 70` as `799 - 70`;
//! HYPER-OCR read `5.3` as `53`, `0.6` as `06` and `5 mg` as `5 9`, with
//! high scores. So a good score never counts as checked.

use crate::engine::Line;
use crate::layout::{Cell, Page, PageBlock, Table, is_rtl_char, mostly_rtl};
use crate::ocria::signs::UNREAD;

/// Why a number is listed first for checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Flag {
    /// Two numbers side by side where a range is expected, with no `-`
    /// between them (`3.1  3.5`).
    NoRangeSeparator,
    /// The two ends of a range are ten times or more apart (`799 - 70`).
    OutOfScale,
    /// A decimal point looks lost or added: a leading zero (`06`), a dot
    /// with no digits after it (`0.`), a value ten times outside its own
    /// row's range, or a whole number among decimals in its column.
    DecimalShift,
    /// A unit split from its number or garbled (`1049/L`, `5 m4`, mixed
    /// digit systems).
    UnitGarbled,
    /// A sign beside the number was seen and could not be read (`[?]`), or
    /// was read as a letter that arrows are taken for (`K † 5.6`).
    SignLost,
    /// Another cell of its table row, in a column of results, is empty.
    EmptyCell,
    /// It is written like a date, and there is no such day (`12026-12-16`,
    /// `2026-13-05`).
    NoSuchDate,
    /// The engine itself was unsure.
    LowScore,
}

impl Flag {
    /// A short stable code, used by `hc ocr numbers` and for translations.
    pub fn code(self) -> &'static str {
        match self {
            Flag::NoRangeSeparator => "range-separator",
            Flag::OutOfScale => "out-of-scale",
            Flag::DecimalShift => "decimal",
            Flag::UnitGarbled => "unit",
            Flag::SignLost => "sign",
            Flag::EmptyCell => "empty-cell",
            Flag::NoSuchDate => "date",
            Flag::LowScore => "low-score",
        }
    }
}

/// Lines the engine scored below this are flagged.
pub const LOW_SCORE: f32 = 0.90;

/// One number found on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    /// The token as read (an id or a date is listed whole).
    pub text: String,
    /// Its value, when it is a plain number (Arabic-Indic digits included).
    pub value: Option<f64>,
    /// Where it is on the picture: [left, top, right, bottom] pixels.
    pub bbox: [f32; 4],
    /// Which of [`Page::lines`] it is in.
    pub line: usize,
    /// Where it is in that line's text: character offsets `start..end`.
    pub start: usize,
    /// End of the character range.
    pub end: usize,
    /// The engine's score for that line.
    pub score: f32,
    /// The line's whole text, to show around it.
    pub context: String,
    /// Why it should be checked; empty when no rule fired.
    pub flags: Vec<Flag>,
}

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// A plain number.
    Value(f64),
    /// `-`, `–` or a word meaning "to" between two numbers.
    Sep,
    /// A date, an id or a code: listed, never compared.
    Code,
    /// A word or a token with digits that is not a number.
    Other,
}

#[derive(Debug, Clone)]
struct Token {
    text: String,
    kind: Kind,
    /// Character offsets in the line, for an estimated box.
    start: usize,
    end: usize,
    has_digit: bool,
    flags: Vec<Flag>,
}

/// Western value of a digit in any script we read.
fn digit(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '\u{0660}'..='\u{0669}' => Some(c as u32 - 0x0660),
        '\u{06F0}'..='\u{06F9}' => Some(c as u32 - 0x06F0),
        _ => None,
    }
}

fn is_dash(c: char) -> bool {
    matches!(c, '-' | '–' | '—' | '\u{2212}')
}

/// `13.8`, `1,250.75`, `٥٫٣` → value. `None` if anything else is in it.
fn parse_value(t: &str) -> Option<f64> {
    let mut s = String::new();
    let mut seen_digit = false;
    for c in t.chars() {
        if let Some(d) = digit(c) {
            s.push(char::from_digit(d, 10)?);
            seen_digit = true;
        } else if c == '.' || c == '\u{066B}' {
            s.push('.');
        } else if c == ',' || c == '\u{066C}' {
            // thousands separator: only between digit groups of three
            continue;
        } else {
            return None;
        }
    }
    if !seen_digit || s.matches('.').count() > 1 {
        return None;
    }
    s.parse().ok()
}

fn is_date(t: &str) -> bool {
    let parts: Vec<&str> = t.split(['-', '/']).collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| digit(c).is_some()))
        && (parts[0].chars().count() == 4 || parts[2].chars().count() == 4)
}

/// Written like a date with a whole year, but no day has it.
fn no_such_date(t: &str) -> bool {
    let read = |p: &str| -> Option<(usize, u32)> {
        let digits: Option<Vec<u32>> = p.chars().map(digit).collect();
        let digits = digits.filter(|d| (1..=6).contains(&d.len()))?;
        Some((digits.len(), digits.iter().fold(0, |v, d| v * 10 + d)))
    };
    let parts: Option<Vec<(usize, u32)>> = t
        .trim_end_matches('.')
        .split(['-', '/'])
        .map(read)
        .collect();
    let (year, others) = match parts.as_deref() {
        Some([y @ (4.., _), a @ (..=2, _), b @ (..=2, _)]) => (y, [a.1, b.1]),
        Some([a @ (..=2, _), b @ (..=2, _), y @ (4.., _)]) => (y, [a.1, b.1]),
        _ => return false,
    };
    let [low, high] = [others[0].min(others[1]), others[0].max(others[1])];
    // Islamic years count, too.
    let possible = year.0 == 4 && (1300..2200).contains(&year.1);
    !(possible && (1..=12).contains(&low) && high <= 31)
}

/// Break one line into tokens, splitting `a-b` ranges and `-b` after a
/// number into separator and value.
fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let push = |out: &mut Vec<Token>, s: &str, start: usize| {
        let has_digit = s.chars().any(|c| digit(c).is_some());
        let kind = if s.chars().all(is_dash) || s == "to" || s == "إلى" || s == "الى" {
            Kind::Sep
        } else if let Some(v) = parse_value(s) {
            Kind::Value(v)
        } else if has_digit {
            Kind::Code
        } else {
            Kind::Other
        };
        out.push(Token {
            text: s.to_string(),
            kind,
            start,
            end: start + s.chars().count(),
            has_digit,
            flags: Vec::new(),
        });
    };
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let raw: String = chars[start..i].iter().collect();
        if raw == UNREAD {
            push(&mut out, &raw, start);
            continue;
        }
        // strip wrapping punctuation, keeping a dot that follows a digit
        // in a bare token (`0.` is a lost digit, not the end of a sentence,
        // when it stands alone in a cell; prose dots are dropped below)
        let lead = raw
            .chars()
            .take_while(|c| matches!(c, '(' | '[' | '"' | '«' | '“'))
            .count();
        let mut core: String = raw.chars().skip(lead).collect();
        while core.ends_with([',', ';', ':', ')', ']', '"', '»', '”', '،', '؛']) {
            core.pop();
        }
        let s0 = start + lead;
        if core.is_empty() {
            continue;
        }
        let has_digit = core.chars().any(|c| digit(c).is_some());
        let prev_is_value = matches!(out.last().map(|t| t.kind), Some(Kind::Value(_)));
        let first = core.chars().next().unwrap_or(' ');
        if has_digit && is_dash(first) && prev_is_value {
            // `70 -99`: a separator glued to the second number
            push(&mut out, &first.to_string(), s0);
            push(&mut out, &core[first.len_utf8()..], s0 + 1);
            continue;
        }
        if has_digit && !is_date(&core) {
            // `13.0-17.0`: a range written without spaces
            let pieces: Vec<&str> = core.splitn(2, is_dash).collect();
            if pieces.len() == 2
                && parse_value(pieces[0]).is_some()
                && parse_value(pieces[1].trim_end_matches('.')).is_some()
            {
                let n0 = pieces[0].chars().count();
                push(&mut out, pieces[0], s0);
                push(&mut out, "-", s0 + n0);
                push(&mut out, pieces[1], s0 + n0 + 1);
                continue;
            }
        }
        push(&mut out, &core, s0);
    }
    out
}

/// Estimated box of characters `start..end` of a line.
fn span_box(line: &Line, start: usize, end: usize, rtl: bool, straight: bool) -> [f32; 4] {
    let [x0, y0, x1, y1] = line.bbox;
    let n = line.text.chars().count().max(1) as f32;
    if !straight {
        return line.bbox;
    }
    let w = x1 - x0;
    let (a, b) = (start as f32 / n, end as f32 / n);
    if rtl {
        [x1 - b * w, y0, x1 - a * w, y1]
    } else {
        [x0 + a * w, y0, x0 + b * w, y1]
    }
}

/// Mixed digit systems (`9٨10`) are a reading error.
fn mixed_digits(t: &str) -> bool {
    let latin = t.chars().any(|c| c.is_ascii_digit());
    let arabic = t.chars().any(|c| digit(c).is_some() && !c.is_ascii_digit());
    latin && arabic
}

/// Letters of two scripts in one word (`وu`), or an Arabic letter glued to
/// digits (`19ر`): what is left of a unit. A vitamin (`ب12`) is neither.
fn mixed_scripts(t: &str) -> bool {
    let rtl = |c: char| c.is_alphabetic() && is_rtl_char(c);
    let latin = t.chars().any(|c| c.is_alphabetic() && !rtl(c));
    let arabic = t.chars().filter(|&c| rtl(c)).count();
    let glued = digit(t.chars().next().unwrap_or(' ')).is_some()
        && arabic == 1
        && t.chars().all(|c| rtl(c) || digit(c).is_some());
    (latin && arabic > 0) || glued
}

/// A sign that could not be read, or a lone letter where an arrow is
/// likely (`Na J 128`).
fn lost_sign(t: &str) -> bool {
    t == UNREAD || matches!(t, "†" | "‡" | "J" | "V" | "T" | "|")
}

/// Flag rules that need only the line itself.
fn line_flags(toks: &mut [Token], whole_cell: bool) {
    let n = toks.len();
    // exactly two numbers and nothing else: a range lost its separator
    let values: Vec<usize> = (0..n)
        .filter(|&i| matches!(toks[i].kind, Kind::Value(_)))
        .collect();
    if whole_cell && n == 2 && values.len() == 2 {
        for &i in &values {
            toks[i].flags.push(Flag::NoRangeSeparator);
        }
    }
    // a range whose ends are ten times apart
    for i in 0..n.saturating_sub(2) {
        if let (Kind::Value(a), Kind::Sep, Kind::Value(b)) =
            (toks[i].kind, toks[i + 1].kind, toks[i + 2].kind)
        {
            let (lo, hi) = (a.min(b), a.max(b));
            if lo > 0.0 && hi / lo >= 10.0 {
                toks[i].flags.push(Flag::OutOfScale);
                toks[i + 2].flags.push(Flag::OutOfScale);
            }
        }
    }
    for i in 0..n {
        let t = toks[i].text.clone();
        // What stands beside a number tells on the number.
        let beside = if lost_sign(&t) {
            Some(Flag::SignLost)
        } else if mixed_scripts(&t) {
            Some(Flag::UnitGarbled)
        } else {
            None
        };
        if let Some(flag) = beside {
            for j in [i.wrapping_sub(1), i, i + 1] {
                if j < n && (toks[j].has_digit || t == UNREAD && j == i) {
                    toks[j].has_digit = true;
                    toks[j].flags.push(flag);
                }
            }
        }
        if !toks[i].has_digit {
            continue;
        }
        // `5.6.1`: a sign read as a digit, or two numbers run together
        let dots = t.split(['.', '\u{066B}']).filter(|p| !p.is_empty());
        let last = dots.clone().next_back().map_or(0, |p| p.chars().count());
        if dots.count() == 3 && last != 4 && t.chars().all(|c| digit(c).is_some() || c == '.') {
            toks[i].flags.push(Flag::DecimalShift);
        }
        if no_such_date(&t) {
            toks[i].flags.push(Flag::NoSuchDate);
        }
        // `10/L`, `1/109`: 10⁹ lost its power
        if matches!(
            t.as_str(),
            "10/L" | "10/ل" | "1/109" | "L/109" | "1/1012" | "L/1012"
        ) {
            toks[i].flags.push(Flag::UnitGarbled);
        }
        if mixed_digits(&t) {
            toks[i].flags.push(Flag::UnitGarbled);
        }
        if let Kind::Value(_) = toks[i].kind {
            let digits: Vec<char> = t.chars().filter(|c| digit(*c).is_some()).collect();
            // `06`: a lost decimal point
            if !t.contains(['.', '\u{066B}', ','])
                && digits.len() >= 2
                && digit(digits[0]) == Some(0)
            {
                toks[i].flags.push(Flag::DecimalShift);
            }
            // `0.` alone in a cell: a lost digit
            if whole_cell && n == 1 && t.ends_with('.') {
                toks[i].flags.push(Flag::DecimalShift);
            }
        }
        // `109/L`, `1049/L`: a lost ×10⁹
        let head: String = t.chars().take_while(|c| digit(*c).is_some()).collect();
        let rest = &t[head.len()..];
        if head.starts_with("10") && (3..=4).contains(&head.len()) && rest.starts_with('/') {
            toks[i].flags.push(Flag::UnitGarbled);
        }
        // `5 m4`: a short letters-then-digit token right after a number
        let starts_letter = t.chars().next().is_some_and(char::is_alphabetic);
        if starts_letter
            && t.chars().count() <= 3
            && i > 0
            && matches!(toks[i - 1].kind, Kind::Value(_))
        {
            toks[i].flags.push(Flag::UnitGarbled);
        }
    }
}

/// Every number on the page, in reading order, with flags.
pub fn numbers(page: &Page) -> Vec<Number> {
    let straight = page.turn.abs() < 10.0;
    // table position of each line: (table, row, column)
    let mut place = vec![None::<(usize, usize, usize)>; page.lines.len()];
    let mut order: Vec<usize> = Vec::new();
    let mut tables = Vec::new();
    for b in &page.blocks {
        match b {
            PageBlock::Heading { lines, .. } | PageBlock::Paragraph { lines, .. } => {
                order.extend(lines)
            }
            PageBlock::Table(t) => {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        for &l in &cell.lines {
                            place[l] = Some((tables.len(), r, c));
                            order.push(l);
                        }
                    }
                }
                tables.push(t);
            }
        }
    }
    // per line tokens with the line-only rules
    let mut per_line: Vec<Vec<Token>> = vec![Vec::new(); page.lines.len()];
    for &l in &order {
        let line = &page.lines[l];
        let mut toks = tokens(&line.text);
        let whole_cell = place[l].is_some_and(|(t, r, c)| tables[t].rows[r][c].lines.len() == 1);
        // a dot at the very end of prose ends the sentence
        if !whole_cell {
            for t in &mut toks {
                if t.text.len() > 1 && t.text.ends_with('.') {
                    t.text.pop();
                    t.end -= 1;
                    if let Some(v) = parse_value(&t.text) {
                        t.kind = Kind::Value(v);
                    }
                }
            }
        }
        line_flags(&mut toks, whole_cell);
        if line.score < LOW_SCORE {
            for t in toks.iter_mut().filter(|t| t.has_digit) {
                t.flags.push(Flag::LowScore);
            }
        }
        per_line[l] = toks;
    }
    table_flags(&tables, &mut per_line);
    let mut out = Vec::new();
    for &l in &order {
        let line = &page.lines[l];
        let rtl = mostly_rtl([line.text.as_str()]);
        let words: Vec<&str> = line.text.split_whitespace().collect();
        let word_boxes = line.words.len() == words.len() && !line.words.is_empty();
        for t in &per_line[l] {
            if !t.has_digit {
                continue;
            }
            let bbox = if word_boxes && straight {
                // the word this token starts in
                let before: String = line.text.chars().take(t.start).collect();
                let w = before.split_whitespace().count()
                    - usize::from(!before.is_empty() && !before.ends_with(char::is_whitespace));
                line.words.get(w).map_or(line.bbox, |w| w.bbox)
            } else {
                span_box(line, t.start, t.end, rtl, straight)
            };
            let mut flags = t.flags.clone();
            flags.sort();
            flags.dedup();
            out.push(Number {
                text: t.text.clone(),
                value: match t.kind {
                    Kind::Value(v) => Some(v),
                    _ => None,
                },
                bbox,
                line: l,
                start: t.start,
                end: t.end,
                score: line.score,
                context: line.text.clone(),
                flags,
            });
        }
    }
    out
}

/// Rules that compare a number with its own row and column.
fn table_flags(tables: &[&Table], per_line: &mut [Vec<Token>]) {
    for t in tables {
        // an empty cell in a column of numbers: its result may have been
        // read into another cell, or not at all
        for c in 0..t.columns() {
            let counts = |row: &[Cell]| {
                (row[c].lines.iter())
                    .any(|&l| (per_line[l].iter()).any(|t| matches!(t.kind, Kind::Value(_))))
            };
            let body = t.rows.iter().skip(1);
            let full = body.clone().filter(|r| counts(r)).count();
            if full * 2 <= body.clone().count() {
                continue;
            }
            for row in body.filter(|r| r[c].text.trim().is_empty()) {
                for &l in row.iter().flat_map(|cell| &cell.lines) {
                    for tok in per_line[l].iter_mut().filter(|t| t.has_digit) {
                        tok.flags.push(Flag::EmptyCell);
                    }
                }
            }
        }
        // each row's range, if one cell holds `a - b`
        for row in &t.rows {
            let mut range = None;
            for cell in row {
                for &l in &cell.lines {
                    let toks = &per_line[l];
                    for w in toks.windows(3) {
                        if let (Kind::Value(a), Kind::Sep, Kind::Value(b)) =
                            (w[0].kind, w[1].kind, w[2].kind)
                        {
                            range = Some((a.min(b), a.max(b)));
                        }
                    }
                }
            }
            let Some((lo, hi)) = range else { continue };
            for cell in row {
                for &l in &cell.lines {
                    let toks = &mut per_line[l];
                    if toks.len() != 1 {
                        continue;
                    }
                    if let Kind::Value(v) = toks[0].kind
                        && v > 0.0
                        && (v > 10.0 * hi || v * 10.0 < lo)
                    {
                        toks[0].flags.push(Flag::DecimalShift);
                    }
                }
            }
        }
        // a whole number among decimals in its column, ten times bigger
        for c in 0..t.columns() {
            let mut vals: Vec<(usize, f64, bool)> = Vec::new();
            for row in t.rows.iter().skip(1) {
                for &l in &row[c].lines {
                    if let [one] = per_line[l].as_slice()
                        && let Kind::Value(v) = one.kind
                    {
                        vals.push((l, v, one.text.contains(['.', '\u{066B}'])));
                    }
                }
            }
            let dec: Vec<f64> = vals.iter().filter(|v| v.2).map(|v| v.1).collect();
            if vals.len() < 3 || dec.len() * 3 < vals.len() * 2 {
                continue;
            }
            let mut d = dec.clone();
            d.sort_by(f64::total_cmp);
            let mid = d[d.len() / 2];
            for &(l, v, has_dot) in &vals {
                if !has_dot && mid > 0.0 && v >= 10.0 * mid {
                    per_line[l][0].flags.push(Flag::DecimalShift);
                }
            }
        }
    }
}

/// The page with corrected numbers put into its lines, grouped again.
/// Each fix is a number as listed by [`numbers`] for this page and the
/// text that replaces it.
pub fn apply_fixes(page: &Page, fixes: &[(&Number, &str)]) -> Page {
    let mut lines = page.lines.clone();
    let mut by_line: Vec<Vec<(usize, usize, &str)>> = vec![Vec::new(); lines.len()];
    for (n, new) in fixes {
        if n.line < lines.len() {
            by_line[n.line].push((n.start, n.end, new));
        }
    }
    for (line, mut edits) in lines.iter_mut().zip(by_line) {
        // from the end, so earlier offsets stay right
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        let mut chars: Vec<char> = line.text.chars().collect();
        for (start, end, new) in edits {
            if start <= end && end <= chars.len() {
                chars.splice(start..end, new.chars());
            }
        }
        let text: String = chars.into_iter().collect();
        if text != line.text {
            line.text = text;
            // the word boxes no longer match the words
            line.words.clear();
        }
    }
    Page::build(lines, page.width, page.height)
}

/// The numbers to check first: flagged ones, then the rest, each group in
/// reading order.
pub fn check_order(numbers: &[Number]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..numbers.len()).collect();
    idx.sort_by_key(|&i| numbers[i].flags.is_empty());
    idx
}

#[cfg(test)]
mod tests;
