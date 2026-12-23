//! Words that go with a number. English has two forms; Arabic has one, two,
//! a few (3 to 10), many (11 to 99) and the rest (hundreds), and leaves the
//! number itself out for one and two.

/// A counted thing in Arabic.
#[derive(Debug, Clone, Copy)]
pub struct Counted {
    /// One of them, with its word for one: "ملف واحد".
    pub one: &'static str,
    /// Two of them: "ملفان".
    pub two: &'static str,
    /// Three to ten: "ملفات".
    pub few: &'static str,
    /// Eleven to ninety-nine: "ملفًا".
    pub many: &'static str,
    /// Hundreds, and none: "ملف".
    pub rest: &'static str,
}

impl Counted {
    /// "3 ملفات", "ملفان", "12 ملفًا".
    pub fn say(&self, n: usize) -> String {
        match (n, n % 100) {
            (1, _) => self.one.into(),
            (2, _) => self.two.into(),
            (_, 3..=10) => format!("{n} {}", self.few),
            (_, 11..=99) => format!("{n} {}", self.many),
            _ => format!("{n} {}", self.rest),
        }
    }
}

/// Files, as the object or after "أُرسلت".
pub const FILES: Counted = Counted {
    one: "ملف واحد",
    two: "ملفان",
    few: "ملفات",
    many: "ملفًا",
    rest: "ملف",
};

/// Pages.
pub const PAGES: Counted = Counted {
    one: "صفحة واحدة",
    two: "صفحتان",
    few: "صفحات",
    many: "صفحة",
    rest: "صفحة",
};

/// "1 page", "3 pages".
pub fn english(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_numbers_choose_their_form() {
        let said: Vec<String> = [0, 1, 2, 3, 10, 11, 99, 100, 102, 103, 111]
            .iter()
            .map(|n| FILES.say(*n))
            .collect();
        assert_eq!(
            said,
            [
                "0 ملف",
                "ملف واحد",
                "ملفان",
                "3 ملفات",
                "10 ملفات",
                "11 ملفًا",
                "99 ملفًا",
                "100 ملف",
                "102 ملف",
                "103 ملفات",
                "111 ملفًا"
            ]
        );
        assert_eq!(PAGES.say(2), "صفحتان");
        assert_eq!(english(1, "page", "pages"), "1 page");
    }
}
