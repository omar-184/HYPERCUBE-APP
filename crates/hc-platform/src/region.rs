//! How this computer writes dates. Windows says it outright (Settings >
//! Time & language > Region), whatever the language of Windows is; other
//! systems by the country of their language setting.

/// Whether this computer writes the month before the day (3/4 is 4 March).
pub fn month_first() -> bool {
    system::month_first()
        .unwrap_or_else(|| sys_locale::get_locale().is_some_and(|tag| writes_month_first(&tag)))
}

/// Whether this computer or phone speaks Arabic.
pub fn arabic() -> bool {
    sys_locale::get_locale().is_some_and(|tag| is_arabic(&tag))
}

fn is_arabic(tag: &str) -> bool {
    tag.split(['-', '_', '.', '@'])
        .next()
        .is_some_and(|l| l.eq_ignore_ascii_case("ar"))
}

/// Whether people in a place write the month first, by a language tag such
/// as `en-US` or `ar_EG.UTF-8`.
fn writes_month_first(tag: &str) -> bool {
    let tag = tag.split(['.', '@']).next().unwrap_or_default();
    tag.split(['-', '_'])
        .skip(1)
        .any(|p| ["US", "PH", "PW", "FM", "MH", "GU", "PR"].contains(&p.to_uppercase().as_str()))
}

/// `GetLocaleInfoEx` exists only as a Win32 function, which the `windows`
/// crate exposes as `unsafe`. It writes to the buffer it is given, whose
/// length it is passed with, and keeps nothing.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IDATE};
    use windows::core::PCWSTR;

    pub fn month_first() -> Option<bool> {
        let mut out = [0u16; 8];
        // SAFETY: a null name means the user's own settings; `out` lives
        // past the call, which is told its length.
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IDATE, Some(&mut out)) };
        // The digit and its ending zero: 0 is month, day, year.
        (n > 1).then(|| out[0] == u16::from(b'0'))
    }
}

#[cfg(not(windows))]
mod system {
    pub fn month_first() -> Option<bool> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_that_write_the_month_first() {
        assert!(writes_month_first("en-US"));
        assert!(writes_month_first("en_US.UTF-8"));
        for tag in ["ar-EG", "en-GB", "ar", "C", "", "fr_FR"] {
            assert!(!writes_month_first(tag), "{tag}");
        }
    }

    #[test]
    fn arabic_is_known_by_its_tag() {
        assert!(is_arabic("ar-EG") && is_arabic("ar") && is_arabic("ar_SA.UTF-8"));
        assert!(!is_arabic("en-US") && !is_arabic("arn") && !is_arabic(""));
    }

    #[test]
    fn the_computer_answers() {
        let _ = month_first();
    }
}
