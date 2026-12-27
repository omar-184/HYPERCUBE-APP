//! What typed text means: dates in the order this computer writes them,
//! Arabic digits as numbers, and codes (IDs, phone numbers) kept as typed.
//! The engine by itself reads everything the American way.

use std::sync::atomic::{AtomicBool, Ordering};

static MONTH_FIRST: AtomicBool = AtomicBool::new(false);

/// Reads and shows dates with the month first (3/4 is 4 March), as in the
/// United States. Everyone else writes the day first, which is how the app
/// starts. Workbooks opened after this follow it.
pub fn set_month_first(on: bool) {
    MONTH_FIRST.store(on, Ordering::Relaxed);
}

/// Whether dates are read with the month first.
pub fn month_first() -> bool {
    MONTH_FIRST.load(Ordering::Relaxed)
}

/// A typed entry as the engine is to be told it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// The text to give the engine.
    pub input: String,
    /// The number format for a cell that has none yet.
    pub format: Option<&'static str>,
}

/// How a typed date is shown: with the month in letters, so that a date
/// read the wrong way round is seen at once.
const DATE: &str = "d mmm yyyy";
const DATE_TIME: &str = "d mmm yyyy hh:mm";

/// Arabic and Persian digits and signs of a number or date as ASCII; None
/// when the text holds anything else.
pub(super) fn latin(text: &str) -> Option<String> {
    let mut any = false;
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{0660}'..='\u{0669}' => out.push((b'0' + (c as u32 - 0x660) as u8) as char),
            '\u{06F0}'..='\u{06F9}' => out.push((b'0' + (c as u32 - 0x6F0) as u8) as char),
            '\u{066B}' => out.push('.'),
            '\u{066C}' => out.push(','),
            '\u{066A}' => out.push('%'),
            // Marks that only set the direction.
            '\u{200E}' | '\u{200F}' | '\u{061C}' => {}
            '0'..='9' | '.' | ',' | '/' | '-' | ':' | '%' | '+' | ' ' => out.push(c),
            _ => return None,
        }
        any |= out.ends_with(|c: char| c.is_ascii_digit());
    }
    any.then_some(out)
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn days(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn real(y: u32, m: u32, d: u32) -> bool {
    (1900..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days(y, m)).contains(&d)
}

/// The three parts of a date written with one kind of separator.
fn parts(s: &str) -> Option<[&str; 3]> {
    let sep = s.chars().find(|c| !c.is_ascii_digit())?;
    if !['/', '-', '.'].contains(&sep) {
        return None;
    }
    let mut it = s.split(sep);
    let three = [it.next()?, it.next()?, it.next()?];
    (it.next().is_none() && three.iter().all(|p| digits(p))).then_some(three)
}

/// Year, month and day of `3/4/2026`, `3.4.26` or `2026-04-03`. A date that
/// only makes sense the other way round (3/25/2026) is read that way.
fn date(s: &str, month_first: bool) -> Option<(u32, u32, u32)> {
    let [a, b, c] = parts(s)?;
    let n = |t: &str| t.parse::<u32>().ok();
    if a.len() == 4 && b.len() <= 2 && c.len() <= 2 {
        let (y, m, d) = (n(a)?, n(b)?, n(c)?);
        return real(y, m, d).then_some((y, m, d));
    }
    if a.len() > 2 || b.len() > 2 {
        return None;
    }
    let y = match c.len() {
        4 => n(c)?,
        // As Excel does: 00 to 29 is this century.
        2 if n(c)? < 30 => 2000 + n(c)?,
        2 => 1900 + n(c)?,
        _ => return None,
    };
    let (a, b) = (n(a)?, n(b)?);
    let (d, m) = if month_first { (b, a) } else { (a, b) };
    if real(y, m, d) {
        Some((y, m, d))
    } else {
        real(y, d, m).then_some((y, d, m))
    }
}

/// Reads what a person typed in a cell.
pub(super) fn read(text: &str, month_first: bool) -> Entry {
    let as_is = || Entry {
        input: text.to_string(),
        format: None,
    };
    let kept = || Entry {
        input: format!("'{text}"),
        format: None,
    };
    if text.starts_with(['=', '\'']) {
        return as_is();
    }
    let Some(plain) = latin(text) else {
        return as_is();
    };
    let t = plain.trim();
    let (day, time) = match t.split_once(' ') {
        Some((d, rest)) if rest.contains(':') => (d, Some(rest.trim())),
        _ => (t, None),
    };
    if let Some((y, m, d)) = date(day, month_first) {
        let iso = format!("{y:04}-{m:02}-{d:02}");
        return match time {
            Some(time) => Entry {
                input: format!("{iso} {time}"),
                format: Some(DATE_TIME),
            },
            None => Entry {
                input: iso,
                format: Some(DATE),
            },
        };
    }
    // Not a date, though the engine would make one of it: 1.2.3 is a list
    // number, 3-4 a range, 1/80 a titre.
    if parts(day).is_some() {
        return kept();
    }
    if let Some((a, b)) = t.split_once('/')
        && digits(a)
        && digits(b)
    {
        let (x, y) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
        let (d, m) = if month_first { (y, x) } else { (x, y) };
        // A day and a month of this year; 29 February only in one.
        return if a.len() <= 2 && b.len() <= 2 && real(2024, m, d) {
            Entry {
                input: format!("{m}/{d}"),
                format: Some(DATE),
            }
        } else {
            kept()
        };
    }
    if let Some((a, b)) = t.split_once('-')
        && digits(a)
        && digits(b)
    {
        return kept();
    }
    if is_code(t) {
        return kept();
    }
    Entry {
        input: t.to_string(),
        // Long whole numbers would show as 2.9901E+13.
        format: (digits(t) && t.len() > 11).then_some("0"),
    }
}

/// Digits that are a code and not an amount: 00123, 0101234567,
/// +20101234567, or more digits than a number can hold.
fn is_code(t: &str) -> bool {
    match t.strip_prefix('+') {
        Some(rest) => digits(&rest.replace([' ', '-'], "")) && rest.len() > 6,
        None => digits(t) && (t.len() > 15 || t.len() > 1 && t.starts_with('0')),
    }
}

/// Which way round the dates of a column of a text file are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    DayFirst,
    MonthFirst,
    /// It holds both, so none of them can be trusted.
    Mixed,
}

/// Looks through a column for dates that can only be one way round; the
/// computer's own order when there are none.
pub(super) fn order<'a>(column: impl Iterator<Item = &'a str>, month_first: bool) -> Order {
    let (mut day, mut month) = (false, false);
    for f in column {
        let Some([a, b, c]) = parts(f.trim()) else {
            continue;
        };
        if a.len() > 2 || b.len() > 2 || c.len() != 4 {
            continue;
        }
        let n = |t: &str| t.parse::<u32>().unwrap_or(0);
        day |= n(a) > 12;
        month |= n(b) > 12;
    }
    match (day, month) {
        (true, true) => Order::Mixed,
        (true, false) => Order::DayFirst,
        (false, true) => Order::MonthFirst,
        (false, false) if month_first => Order::MonthFirst,
        (false, false) => Order::DayFirst,
    }
}

/// What a field of a text file holds besides text.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Field {
    Number(f64, String),
    /// Year, month, day and the format it is written in.
    Date(u32, u32, u32, &'static str),
    Bool(bool),
}

/// Reads a field of a text file, only where the cell will be written again
/// exactly as the field was: anything else stays text.
pub(super) fn field(f: &str, order: Order) -> Option<Field> {
    match f {
        "TRUE" => return Some(Field::Bool(true)),
        "FALSE" => return Some(Field::Bool(false)),
        _ => {}
    }
    if let Some([a, b, c]) = parts(f) {
        let n = |t: &str| t.parse::<u32>().ok();
        if (a.len(), b.len(), c.len()) == (4, 2, 2) && f.contains('-') {
            let (y, m, d) = (n(a)?, n(b)?, n(c)?);
            return real(y, m, d).then_some(Field::Date(y, m, d, "yyyy-mm-dd"));
        }
        if c.len() != 4 || !f.contains('/') || a.len() > 2 || b.len() > 2 {
            return None;
        }
        let padded = (a.len(), b.len()) == (2, 2);
        if !padded && (a.starts_with('0') || b.starts_with('0')) {
            return None;
        }
        // A one-digit day beside a two-digit month and the like: the short
        // form writes both.
        let (a, b, y) = (n(a)?, n(b)?, n(c)?);
        let (d, m, code) = match order {
            Order::DayFirst if padded => (a, b, "dd/mm/yyyy"),
            Order::DayFirst => (a, b, "d/m/yyyy"),
            Order::MonthFirst if padded => (b, a, "mm/dd/yyyy"),
            // The bare code means "this computer's own way".
            Order::MonthFirst => (b, a, "[$-409]m/d/yyyy"),
            Order::Mixed => return None,
        };
        return real(y, m, d).then_some(Field::Date(y, m, d, code));
    }
    let (body, percent) = match f.strip_suffix('%') {
        Some(b) => (b, true),
        None => (f, false),
    };
    let unsigned = body.strip_prefix('-').unwrap_or(body);
    let (whole, part) = match unsigned.split_once('.') {
        Some((w, p)) if digits(p) => (w, p),
        Some(_) => return None,
        None => (unsigned, ""),
    };
    let grouped = whole.contains(',');
    if grouped {
        let mut g = whole.split(',');
        let first = g.next()?;
        if !digits(first) || first.len() > 3 || !g.all(|p| p.len() == 3 && digits(p)) {
            return None;
        }
    }
    let whole = whole.replace(',', "");
    let zero = whole.trim_start_matches('0').is_empty();
    if !digits(&whole)
        || whole.len() > 1 && whole.starts_with('0')
        || whole.len() + part.len() > 15
        || zero && part.bytes().all(|b| b == b'0') && body.starts_with('-')
    {
        return None;
    }
    let n: f64 = body.replace(',', "").parse().ok()?;
    let mut code = if grouped { "#,##0" } else { "0" }.to_string();
    if !part.is_empty() {
        code.push('.');
        code.extend(std::iter::repeat_n('0', part.len()));
    }
    if percent {
        code.push('%');
        return Some(Field::Number(n / 100.0, code));
    }
    // A plain cell writes these as they are.
    if !grouped && !part.ends_with('0') && f.len() < 12 {
        code = "General".into();
    }
    Some(Field::Number(n, code))
}

/// A formula with its parts divided by commas, as the engine wants. Excel
/// divides them with `;` where the comma is the decimal sign, and Arabic
/// keyboards type `؛`, `،` and their own digits. Texts in quotes and `{1;2}` lists stay.
pub(super) fn commas(text: &str) -> std::borrow::Cow<'_, str> {
    let foreign = |c: char| matches!(c, ';' | '؛' | '،' | '٠'..='٩' | '۰'..='۹' | '٫');
    if !text.starts_with('=') || !text.contains(foreign) {
        return text.into();
    }
    let mut quote = None;
    let mut list = false;
    text.chars()
        .map(|c| {
            match (quote, c) {
                (Some(q), _) if q == c => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '{') => list = true,
                (None, '}') => list = false,
                (None, ';' | '؛' | '،') if !list => return ',',
                (None, '٫') => return '.',
                (None, '٠'..='٩') => return char::from(b'0' + (c as u32 - '٠' as u32) as u8),
                (None, '۰'..='۹') => return char::from(b'0' + (c as u32 - '۰' as u32) as u8),
                _ => {}
            }
            c
        })
        .collect::<String>()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_take_semicolons_between_their_parts() {
        assert_eq!(commas("=SUM(A1;B1)"), "=SUM(A1,B1)");
        assert_eq!(commas("=SUM(A1؛B1،C1)"), "=SUM(A1,B1,C1)");
        assert_eq!(
            commas("=IF(A1=\";\";{1;2};'a;b'!A1)"),
            "=IF(A1=\";\",{1;2},'a;b'!A1)"
        );
        assert_eq!(commas("one; two"), "one; two");
        assert_eq!(commas("=A١*٢٫٥&\"٣\""), "=A1*2.5&\"٣\"");
    }

    fn typed(text: &str) -> String {
        let e = read(text, false);
        format!("{} {}", e.input, e.format.unwrap_or("-"))
    }

    #[test]
    fn dates_are_read_day_first() {
        assert_eq!(typed("3/4/2026"), "2026-04-03 d mmm yyyy");
        assert_eq!(typed("25/12/2026"), "2026-12-25 d mmm yyyy");
        assert_eq!(typed("1.5.2026"), "2026-05-01 d mmm yyyy");
        assert_eq!(typed("1-5-85"), "1985-05-01 d mmm yyyy");
        assert_eq!(typed("٣/٤/٢٠٢٦"), "2026-04-03 d mmm yyyy");
        assert_eq!(typed("2026-04-03"), "2026-04-03 d mmm yyyy");
        assert_eq!(typed("3/4/2026 10:30"), "2026-04-03 10:30 d mmm yyyy hh:mm");
        // Only possible the other way round.
        assert_eq!(typed("3/25/2026"), "2026-03-25 d mmm yyyy");
        assert_eq!(typed("1/2"), "2/1 d mmm yyyy");
        assert_eq!(read("3/4/2026", true).input, "2026-03-04");
    }

    #[test]
    fn what_is_no_date_stays_as_typed() {
        for text in ["1.2.3", "3-4", "1/80", "120/80", "31/2/2026", "00123"] {
            assert_eq!(typed(text), format!("'{text} -"));
        }
        for code in ["01012345678", "+201012345678", "12345678901234567890"] {
            assert_eq!(typed(code), format!("'{code} -"));
        }
        for same in ["=1/2", "'5", "Sodium", "5.3", "-4", "0.5", "10:30", "12%"] {
            assert_eq!(typed(same), format!("{same} -"));
        }
        assert_eq!(typed("29901011234567"), "29901011234567 0");
        assert_eq!(typed("١٢٣"), "123 -");
        assert_eq!(typed("٥٫٣"), "5.3 -");
        assert_eq!(typed("حالة ٣"), "حالة ٣ -");
    }

    #[test]
    fn a_column_tells_its_own_order() {
        let of = |c: &[&str]| order(c.iter().copied(), false);
        assert_eq!(of(&["3/4/2026", "Date"]), Order::DayFirst);
        assert_eq!(of(&["3/4/2026", "12/25/2026"]), Order::MonthFirst);
        assert_eq!(of(&["25/12/2026", "12/25/2026"]), Order::Mixed);
    }
}
