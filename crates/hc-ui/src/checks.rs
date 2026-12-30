//! The number check: every number OCR read, flagged ones first, each
//! confirmed (Enter) or fixed (typed) by the person. Advised, never
//! required: exports carry a "numbers not checked" note until it is done.

use crate::Language;

/// What the person did with one number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Not looked at yet.
    Open,
    /// Looked at and right as read.
    Confirmed,
    /// Corrected to this text.
    Fixed(String),
}

/// One number to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Which read page (position in the run's page list).
    pub page: usize,
    /// Which number on that page (position in its number list).
    pub number: usize,
    /// The number as read.
    pub read: String,
    /// Flag codes (`hc_ocr::Flag::code`); empty when no rule fired.
    pub flags: Vec<&'static str>,
    /// What the person did.
    pub status: Status,
}

impl Item {
    /// Whether a rule flagged it.
    pub fn flagged(&self) -> bool {
        !self.flags.is_empty()
    }

    /// The text it has now: the fix, or as read.
    pub fn text(&self) -> &str {
        match &self.status {
            Status::Fixed(t) => t,
            _ => &self.read,
        }
    }
}

/// The check list.
#[derive(Debug, Clone, Default)]
pub struct Checks {
    items: Vec<Item>,
    /// Position in [`Self::shown`] of the number on screen.
    at: usize,
    /// Show only flagged numbers.
    pub flagged_only: bool,
}

impl Checks {
    /// A list from numbers in reading order; flagged ones move first, each
    /// group keeping reading order.
    pub fn new(mut items: Vec<Item>) -> Self {
        items.sort_by_key(|i| !i.flagged());
        Self {
            items,
            at: 0,
            flagged_only: false,
        }
    }

    /// Every number, flagged first.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Positions in [`Self::items`] currently listed.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|&i| !self.flagged_only || self.items[i].flagged())
            .collect()
    }

    /// The number on screen, as a position in [`Self::items`].
    pub fn current(&self) -> Option<usize> {
        self.shown().get(self.at).copied()
    }

    /// Where the screen is: (place from 1, how many listed).
    pub fn place(&self) -> (usize, usize) {
        let n = self.shown().len();
        ((self.at + 1).min(n), n)
    }

    /// Show only flagged numbers, or all.
    pub fn set_flagged_only(&mut self, on: bool) {
        let keep = self.current();
        self.flagged_only = on;
        let shown = self.shown();
        self.at = keep
            .and_then(|k| shown.iter().position(|&i| i == k))
            .unwrap_or(0);
    }

    /// Move to the next listed number (stays on the last).
    pub fn next(&mut self) {
        if self.at + 1 < self.shown().len() {
            self.at += 1;
        }
    }

    /// Move to the previous listed number.
    pub fn previous(&mut self) {
        self.at = self.at.saturating_sub(1);
    }

    /// Accept what is typed for the number on screen (the read text
    /// confirms it, other text fixes it), then go to the next one still
    /// open, if any.
    pub fn accept(&mut self, typed: &str) {
        let Some(i) = self.current() else { return };
        let typed = typed.trim();
        let item = &mut self.items[i];
        item.status = if typed.is_empty() || typed == item.read {
            Status::Confirmed
        } else {
            Status::Fixed(typed.to_string())
        };
        let shown = self.shown();
        let after = (self.at + 1..shown.len()).chain(0..self.at);
        if let Some(p) = after
            .into_iter()
            .find(|&p| self.items[shown[p]].status == Status::Open)
        {
            self.at = p;
        } else {
            self.next();
        }
    }

    /// (handled, all) numbers, and how many flagged ones are still open.
    pub fn counts(&self) -> (usize, usize, usize) {
        let done = self
            .items
            .iter()
            .filter(|i| i.status != Status::Open)
            .count();
        let open_flagged = self
            .items
            .iter()
            .filter(|i| i.flagged() && i.status == Status::Open)
            .count();
        (done, self.items.len(), open_flagged)
    }

    /// Every number has been confirmed or fixed.
    pub fn done(&self) -> bool {
        self.items.iter().all(|i| i.status != Status::Open)
    }

    /// The fixes: (page, number, new text).
    pub fn fixes(&self) -> Vec<(usize, usize, String)> {
        self.items
            .iter()
            .filter_map(|i| match &i.status {
                Status::Fixed(t) => Some((i.page, i.number, t.clone())),
                _ => None,
            })
            .collect()
    }
}

/// A flag's explanation for the person.
pub fn flag_label(code: &str, lang: Language) -> &'static str {
    match (code, lang) {
        ("range-separator", Language::English) => "Range with no dash between its numbers",
        ("range-separator", Language::Arabic) => "مدى بلا شرطة بين رقميه",
        ("out-of-scale", Language::English) => "Range ends are ten times apart",
        ("out-of-scale", Language::Arabic) => "طرفا المدى متباعدان عشرة أضعاف",
        ("decimal", Language::English) => "Decimal point may be lost or added",
        ("decimal", Language::Arabic) => "ربما سقطت الفاصلة العشرية أو أُضيفت",
        ("unit", Language::English) => "Unit looks garbled",
        ("unit", Language::Arabic) => "الوحدة تبدو مشوّهة",
        ("sign", Language::English) => "A sign beside it could not be read",
        ("sign", Language::Arabic) => "علامة بجانبه تعذّرت قراءتها",
        ("empty-cell", Language::English) => "A result in this row is missing",
        ("empty-cell", Language::Arabic) => "نتيجة ناقصة في هذا الصف",
        ("date", Language::English) => "There is no such date",
        ("date", Language::Arabic) => "لا يوجد تاريخ كهذا",
        ("low-score", Language::English) => "The reader was unsure",
        ("low-score", Language::Arabic) => "القارئ لم يكن متأكدًا",
        (_, Language::English) => "Check this number",
        (_, Language::Arabic) => "راجع هذا الرقم",
    }
}

/// The line offering the check after OCR: "4 numbers to check".
pub fn offer(flagged: usize, all: usize, lang: Language) -> String {
    match lang {
        Language::English if flagged == 1 => format!("1 number to check, {all} read"),
        Language::English => format!("{flagged} numbers to check, {all} read"),
        Language::Arabic => format!("أرقام للمراجعة: {flagged}، من {all} رقمًا مقروءًا"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(page: usize, number: usize, read: &str, flags: &[&'static str]) -> Item {
        Item {
            page,
            number,
            read: read.into(),
            flags: flags.to_vec(),
            status: Status::Open,
        }
    }

    fn sample() -> Checks {
        Checks::new(vec![
            item(0, 0, "13.8", &[]),
            item(0, 1, "799", &["out-of-scale"]),
            item(0, 2, "70", &["out-of-scale"]),
            item(1, 0, "5.3", &[]),
        ])
    }

    #[test]
    fn flagged_first_in_reading_order() {
        let c = sample();
        let reads: Vec<&str> = c.items().iter().map(|i| i.read.as_str()).collect();
        assert_eq!(reads, ["799", "70", "13.8", "5.3"]);
        assert_eq!(c.place(), (1, 4));
        assert_eq!(c.counts(), (0, 4, 2));
    }

    #[test]
    fn enter_confirms_and_typing_fixes() {
        let mut c = sample();
        c.accept("99");
        c.accept("70");
        assert_eq!(c.items()[0].status, Status::Fixed("99".into()));
        assert_eq!(c.items()[1].status, Status::Confirmed);
        assert_eq!(c.counts(), (2, 4, 0));
        assert!(!c.done());
        c.accept("");
        c.accept("5.3");
        assert!(c.done());
        assert_eq!(c.fixes(), [(0, 1, "99".to_string())]);
        assert_eq!(c.items()[0].text(), "99");
    }

    #[test]
    fn accept_jumps_to_the_next_open_number() {
        let mut c = sample();
        c.next();
        c.accept("");
        assert_eq!(c.current(), Some(2), "forward first");
        c.accept("");
        c.accept("");
        // then back to the first, still open
        assert_eq!(c.current(), Some(0));
    }

    #[test]
    fn flagged_only_keeps_the_place() {
        let mut c = sample();
        c.next();
        c.set_flagged_only(true);
        assert_eq!(c.place(), (2, 2));
        c.next();
        assert_eq!(c.place(), (2, 2), "stays on the last");
        c.set_flagged_only(false);
        assert_eq!(c.current(), Some(1));
    }

    #[test]
    fn labels_in_both_languages() {
        assert!(flag_label("decimal", Language::Arabic).contains("العشرية"));
        assert_eq!(
            offer(4, 45, Language::English),
            "4 numbers to check, 45 read"
        );
    }
}
