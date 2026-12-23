//! Numbers as people type them, with Arabic or Persian digits and signs.

/// The same text with Western digits and signs: `٢٫٥` is `2.5`, `١–٣، ٥` is
/// `1-3, 5`. Marks that only set the direction are dropped. For boxes that
/// take numbers, not for words.
pub fn western(text: &str) -> String {
    text.chars()
        .filter_map(|c| {
            Some(match c {
                '\u{660}'..='\u{669}' => char::from(b'0' + (c as u32 - 0x660) as u8),
                '\u{6F0}'..='\u{6F9}' => char::from(b'0' + (c as u32 - 0x6F0) as u8),
                '\u{66B}' => '.',
                '\u{60C}' => ',',
                '\u{61B}' => ';',
                '\u{66A}' => '%',
                '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
                // Thousands separator and direction marks.
                '\u{66C}' | '\u{200E}' | '\u{200F}' | '\u{61C}' => return None,
                _ => c,
            })
        })
        .collect()
}

/// A number typed in either kind of digits.
pub fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    western(text).trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_and_persian_numbers_are_read() {
        assert_eq!(number::<f32>("٢٫٥"), Some(2.5));
        assert_eq!(number::<usize>(" ۱۲ "), Some(12));
        assert_eq!(number::<i64>("١٬٢٣٤"), Some(1234));
        assert_eq!(western("١–٣، ٥؛ ٧"), "1-3, 5; 7");
        assert_eq!(number::<usize>("ثلاثة"), None);
    }
}
