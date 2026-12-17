//! Number formats: how a cell's value is shown (`0.00`, `#,##0`, `0%`,
//! dates like `dd/mm/yyyy`). The common format codes are covered; anything
//! else falls back to the plain number.

use super::Value;
use super::formula::serial_date;

/// The format codes Excel has built in, by number.
pub fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "#,##0;(#,##0)",
        6 => "#,##0;[Red](#,##0)",
        7 => "#,##0.00;(#,##0.00)",
        8 => "#,##0.00;[Red](#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// A number the way the General format shows it: whole numbers plainly,
/// others with up to 10 significant digits, very large or small ones as
/// powers of ten.
pub fn general(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    if !n.is_finite() {
        return "#NUM!".to_string();
    }
    let a = n.abs();
    if (1e-9..1e11).contains(&a) {
        if n.fract() == 0.0 {
            return format!("{n:.0}");
        }
        let digits = a.log10().floor() as i32 + 1;
        let places = (10 - digits).clamp(0, 15) as usize;
        let s = format!("{n:.places$}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        return if s == "-0" {
            "0".to_string()
        } else {
            s.to_string()
        };
    }
    let s = format!("{n:.5E}");
    // Rust writes 1.23450E11; Excel writes 1.2345E+11.
    let (m, e) = s.split_once('E').unwrap_or((&s, "0"));
    let m = m.trim_end_matches('0').trim_end_matches('.');
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}E{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// Splits a format code into its `;` sections (not inside quotes).
fn sections(code: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                if let Some(s) = out.last_mut() {
                    s.push(c);
                }
            }
            '\\' if !quoted => {
                let s = out.last_mut();
                if let (Some(s), Some(n)) = (s, chars.next()) {
                    s.push('\\');
                    s.push(n);
                }
            }
            ';' if !quoted => out.push(String::new()),
            c => {
                if let Some(s) = out.last_mut() {
                    s.push(c);
                }
            }
        }
    }
    out
}

/// Whether a format code shows a date or time.
pub fn is_date(code: &str) -> bool {
    let first = sections(code).into_iter().next().unwrap_or_default();
    let mut quoted = false;
    let mut bracket = false;
    let mut prev = '\0';
    for c in first.chars() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            _ if quoted || bracket || prev == '\\' => {}
            'y' | 'Y' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' | 'm' | 'M' => return true,
            _ => {}
        }
        prev = c;
    }
    // Elapsed hours like [h]:mm.
    first.contains("[h]") || first.contains("[mm]") || first.contains("[ss]")
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Shows a value with a format code.
pub fn display(value: &Value, code: &str, date1904: bool) -> String {
    match value {
        Value::Empty => String::new(),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Value::Error(e) => e.clone(),
        Value::Text(t) => {
            let secs = sections(code);
            match secs.get(3).or(secs.first().filter(|s| s.contains('@'))) {
                Some(s) => literal(s).replace('@', t),
                None => t.clone(),
            }
        }
        Value::Number(n) => number(*n, code, date1904),
    }
}

/// The literal text of a section with quotes and escapes taken out.
fn literal(s: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => out.extend(chars.next()),
            '_' if !quoted => {
                chars.next();
                out.push(' ');
            }
            '*' if !quoted => {
                chars.next();
            }
            c => out.push(c),
        }
    }
    out
}

fn number(n: f64, code: &str, date1904: bool) -> String {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("general") {
        return general(n);
    }
    let secs = sections(code);
    let (sec, value, sign) = match secs.len() {
        1 => (secs[0].as_str(), n, n < 0.0),
        2 if n < 0.0 => (secs[1].as_str(), -n, false),
        2 => (secs[0].as_str(), n, false),
        _ if n < 0.0 => (secs[1].as_str(), -n, false),
        _ if n == 0.0 => (secs[2].as_str(), n, false),
        _ => (secs[0].as_str(), n, false),
    };
    // Drop colours and conditions like [Red] and [<100]; keep [h] and
    // currency like [$€-x].
    let mut clean = String::new();
    let mut rest = sec;
    while let Some(at) = rest.find('[') {
        clean.push_str(&rest[..at]);
        let Some(close) = rest[at..].find(']') else {
            break;
        };
        let inner = &rest[at + 1..at + close];
        let lower = inner.to_lowercase();
        if lower == "h"
            || lower == "hh"
            || lower == "m"
            || lower == "mm"
            || lower == "s"
            || lower == "ss"
        {
            clean.push_str(&rest[at..=at + close]);
        } else if let Some(cur) = inner.strip_prefix('$') {
            let symbol = cur.split('-').next().unwrap_or_default();
            clean.push('"');
            clean.push_str(symbol);
            clean.push('"');
        }
        rest = &rest[at + close + 1..];
    }
    clean.push_str(rest);
    if clean.trim().eq_ignore_ascii_case("general") {
        let g = general(value.abs());
        return if sign { format!("-{g}") } else { g };
    }
    if is_date(&clean) {
        return date(value, &clean, date1904);
    }
    let s = numeric(value.abs(), &clean);
    if sign && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("-{s}")
    } else {
        s
    }
}

/// Formats a number (not negative) with a pattern like `#,##0.00 "kg"`.
fn numeric(n: f64, code: &str) -> String {
    // Find the run of digit placeholders.
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    let mut quoted = false;
    let mut start = None;
    let mut end = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            quoted = !quoted;
        } else if c == '\\' {
            i += 1;
        } else if !quoted && matches!(c, '0' | '#' | '?') {
            start.get_or_insert(i);
            end = i + 1;
        }
        i += 1;
    }
    let Some(start) = start else {
        return literal(code);
    };
    let pattern: String = chars[start..end].iter().collect();
    let before: String = chars[..start].iter().collect();
    let after: String = chars[end..].iter().collect();
    let percent = code.chars().filter(|c| *c == '%').count() as i32;
    let n = n * 100f64.powi(percent);
    let body = if let Some(epos) = pattern.find(['E', 'e']) {
        let mant = &pattern[..epos];
        let exp_digits = pattern[epos + 2..]
            .chars()
            .filter(|c| *c == '0')
            .count()
            .max(1);
        let places = mant.split_once('.').map_or(0, |(_, f)| f.len());
        let s = format!("{n:.places$E}");
        let (m, e) = s.split_once('E').unwrap_or((&s, "0"));
        let e: i32 = e.parse().unwrap_or(0);
        format!(
            "{m}E{}{:0w$}",
            if e < 0 { '-' } else { '+' },
            e.abs(),
            w = exp_digits
        )
    } else {
        let (int_p, frac_p) = pattern.split_once('.').unwrap_or((&pattern, ""));
        let grouping = int_p.contains(',');
        let min_int = int_p.chars().filter(|c| *c == '0').count();
        let need = frac_p.chars().filter(|c| *c == '0').count();
        let places = frac_p
            .chars()
            .filter(|c| matches!(c, '0' | '#' | '?'))
            .count();
        // Halves round away from zero, as in Excel (not to even).
        let f = 10f64.powi(places as i32);
        let scaled: f64 = format!("{:.6}", n * f).parse().unwrap_or(n * f);
        let n = scaled.round() / f;
        let s = format!("{n:.places$}");
        let (int_s, frac_s) = s.split_once('.').unwrap_or((&s, ""));
        let mut frac = frac_s.to_string();
        while frac.len() > need && frac.ends_with('0') {
            frac.pop();
        }
        let mut int = int_s.trim_start_matches('0').to_string();
        while int.len() < min_int {
            int.insert(0, '0');
        }
        if grouping {
            let digits: Vec<char> = int.chars().collect();
            let mut g = String::new();
            for (k, c) in digits.iter().enumerate() {
                if k > 0 && (digits.len() - k).is_multiple_of(3) {
                    g.push(',');
                }
                g.push(*c);
            }
            int = g;
        }
        if frac.is_empty() {
            if pattern.ends_with('.') {
                format!("{int}.")
            } else {
                int
            }
        } else {
            format!("{int}.{frac}")
        }
    };
    format!("{}{body}{}", literal(&before), literal(&after))
}

fn date(n: f64, code: &str, date1904: bool) -> String {
    let serial = if date1904 { n + 1462.0 } else { n };
    let (y, mo, d) = serial_date(serial);
    let secs_total = ((serial.fract()) * 86_400.0).round() as i64;
    let (h, mi, s) = (
        secs_total / 3600 % 24,
        secs_total / 60 % 60,
        secs_total % 60,
    );
    let weekday = ((serial.floor() as i64 + 6) % 7) as usize;
    let lower = code.to_lowercase();
    let ampm = lower.contains("am/pm") || lower.contains("a/p");
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut last_was_hour = false;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..]
            .iter()
            .take_while(|x| x.eq_ignore_ascii_case(&c))
            .count();
        match c.to_ascii_lowercase() {
            '"' => {
                let close = chars[i + 1..]
                    .iter()
                    .position(|x| *x == '"')
                    .map_or(chars.len(), |p| i + 1 + p);
                out.extend(&chars[i + 1..close.min(chars.len())]);
                i = close + 1;
                continue;
            }
            '\\' => {
                out.extend(chars.get(i + 1));
                i += 2;
                continue;
            }
            '[' => {
                let close = chars[i..]
                    .iter()
                    .position(|x| *x == ']')
                    .map_or(chars.len(), |p| i + p);
                let inner: String = chars[i + 1..close]
                    .iter()
                    .collect::<String>()
                    .to_lowercase();
                let total_h = (n * 24.0).floor() as i64;
                match inner.chars().next() {
                    Some('h') => out.push_str(&format!("{total_h:0w$}", w = inner.len())),
                    Some('m') => out.push_str(&format!(
                        "{:0w$}",
                        (n * 1440.0).floor() as i64,
                        w = inner.len()
                    )),
                    _ => out.push_str(&format!(
                        "{:0w$}",
                        (n * 86_400.0).round() as i64,
                        w = inner.len()
                    )),
                }
                last_was_hour = inner.starts_with('h');
                i = close + 1;
                continue;
            }
            'y' => {
                out.push_str(&if run <= 2 {
                    format!("{:02}", y % 100)
                } else {
                    format!("{y:04}")
                });
            }
            'm' => {
                // Minutes after hours or before seconds; months otherwise.
                let next_s = chars[i + run..]
                    .iter()
                    .find(|x| x.is_ascii_alphabetic())
                    .is_some_and(|x| x.eq_ignore_ascii_case(&'s'));
                if last_was_hour || next_s {
                    out.push_str(&if run >= 2 {
                        format!("{mi:02}")
                    } else {
                        mi.to_string()
                    });
                } else {
                    let name = MONTHS[(mo - 1) as usize];
                    out.push_str(&match run {
                        1 => mo.to_string(),
                        2 => format!("{mo:02}"),
                        3 => name[..3].to_string(),
                        5 => name[..1].to_string(),
                        _ => name.to_string(),
                    });
                }
            }
            'd' => {
                out.push_str(&match run {
                    1 => d.to_string(),
                    2 => format!("{d:02}"),
                    3 => DAYS[weekday][..3].to_string(),
                    _ => DAYS[weekday].to_string(),
                });
            }
            'h' => {
                let hh = if ampm { (h + 11) % 12 + 1 } else { h };
                out.push_str(&if run >= 2 {
                    format!("{hh:02}")
                } else {
                    hh.to_string()
                });
                last_was_hour = true;
                i += run;
                continue;
            }
            's' => out.push_str(&if run >= 2 {
                format!("{s:02}")
            } else {
                s.to_string()
            }),
            'a' if lower[char_offset(&chars, i)..].starts_with("am/pm") => {
                out.push_str(if h < 12 { "AM" } else { "PM" });
                i += 5;
                continue;
            }
            'a' if lower[char_offset(&chars, i)..].starts_with("a/p") => {
                out.push(if h < 12 { 'A' } else { 'P' });
                i += 3;
                continue;
            }
            '_' => {
                out.push(' ');
                i += 2;
                continue;
            }
            '.' if chars.get(i + 1) == Some(&'0') => {
                // Tenths of a second: rarely used; shown as .0
                out.push_str(".0");
                i += 1 + chars[i + 1..].iter().take_while(|x| **x == '0').count();
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n(c, run));
            }
        }
        if c.is_ascii_alphabetic() {
            last_was_hour = false;
        }
        i += run;
    }
    out
}

fn char_offset(chars: &[char], i: usize) -> usize {
    chars[..i].iter().map(|c| c.len_utf8()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(n: f64, code: &str) -> String {
        display(&Value::Number(n), code, false)
    }

    #[test]
    fn numbers_show_like_excel() {
        assert_eq!(general(3.0), "3");
        assert_eq!(general(0.1 + 0.2), "0.3");
        assert_eq!(general(1.0 / 3.0), "0.3333333333");
        assert_eq!(general(123_456_789_012.0), "1.23457E+11");
        assert_eq!(show(1234.5, "#,##0.00"), "1,234.50");
        assert_eq!(show(-1234.5, "#,##0;(#,##0)"), "(1,235)");
        assert_eq!(show(0.256, "0.0%"), "25.6%");
        assert_eq!(show(5.0, "0.00 \"kg\""), "5.00 kg");
        assert_eq!(show(12.0, "[$€-x-euro2] #,##0.00"), "€ 12.00");
        assert_eq!(show(0.5, "#.##"), ".5");
        assert_eq!(show(-3.0, "0"), "-3");
        assert_eq!(show(1234.0, "0.00E+00"), "1.23E+03");
    }

    #[test]
    fn dates_and_times_show_like_excel() {
        let d = 46_373.75; // 17 December 2026, 18:00
        assert_eq!(show(d, "dd/mm/yyyy"), "17/12/2026");
        assert_eq!(show(d, "m/d/yyyy"), "12/17/2026");
        assert_eq!(show(d, "d-mmm-yy"), "17-Dec-26");
        assert_eq!(show(d, "dddd, mmmm d"), "Thursday, December 17");
        assert_eq!(show(d, "h:mm AM/PM"), "6:00 PM");
        assert_eq!(show(d, "hh:mm:ss"), "18:00:00");
        assert_eq!(show(1.5, "[h]:mm"), "36:00");
        assert!(is_date("yyyy-mm-dd") && !is_date("0.00") && !is_date("\"d\"0"));
        assert_eq!(display(&Value::Text("x".into()), "@", false), "x");
    }
}
