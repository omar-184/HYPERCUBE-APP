//! Dates as a PDF writes them: `D:20261229185800+03'00'`.

/// Seconds since 1970, now.
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Days from 1970 to a day (Howard Hinnant's way of counting).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The date of a time, in Greenwich.
pub(crate) fn write(when: i64) -> String {
    let (day, second) = (when.div_euclid(86_400), when.rem_euclid(86_400));
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let mp = (5 * of_year + 2) / 153;
    let d = of_year - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = year + era * 400 + i64::from(m <= 2);
    let (h, min, s) = (second / 3600, second / 60 % 60, second % 60);
    format!("D:{y:04}{m:02}{d:02}{h:02}{min:02}{s:02}Z")
}

/// Reads a date; what is left out counts as the first day, midnight and
/// Greenwich.
pub(crate) fn read(text: &str) -> Option<i64> {
    let text = text.trim();
    let text = text.strip_prefix("D:").unwrap_or(text);
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let part = |from: usize, to: usize, other: i64| match digits.get(from..to) {
        Some(d) => d.parse::<i64>().ok(),
        None => Some(other),
    };
    let year = digits.get(0..4)?.parse::<i64>().ok()?;
    let (m, d) = (part(4, 6, 1)?, part(6, 8, 1)?);
    let (h, min, s) = (part(8, 10, 0)?, part(10, 12, 0)?, part(12, 14, 0)?);
    let good = (1..=12).contains(&m) && (1..=31).contains(&d) && h < 24 && min < 60 && s < 61;
    if !good {
        return None;
    }
    let zone = &text[digits.len()..];
    let away = match zone.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let mut parts = zone[1..].split('\'').map(|p| p.parse::<i64>().unwrap_or(0));
            let away = parts.next().unwrap_or(0) * 3600 + parts.next().unwrap_or(0) * 60;
            if sign == '+' { away } else { -away }
        }
        _ => 0,
    };
    Some(days(year, m, d) * 86_400 + h * 3600 + min * 60 + s - away)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_and_read() {
        assert_eq!(write(0), "D:19700101000000Z");
        for when in [0, 951_782_400, 1_798_570_680, 4_102_444_799, -86_401] {
            assert_eq!(read(&write(when)), Some(when), "{}", write(when));
        }
        let noon = read("D:20261229120000Z").unwrap();
        assert_eq!(read("D:20261229150000+03'00'"), Some(noon));
        assert_eq!(read("D:20261229063000-05'30'"), Some(noon));
        assert_eq!(read("20261229120000"), Some(noon));
        assert_eq!(read("D:2026"), read("D:20260101"));
        assert_eq!(read("yesterday"), None);
        assert_eq!(read("D:20261340"), None);
    }
}
