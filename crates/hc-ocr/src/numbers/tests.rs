use super::*;
use crate::engine::Line;

fn line(text: &str, b: [f32; 4], score: f32) -> Line {
    let [x0, y0, x1, y1] = b;
    Line {
        text: text.into(),
        quad: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
        bbox: b,
        score,
        words: Vec::new(),
    }
}

/// A table page from rows of cells (left to right on the picture).
fn table(rows: &[&[&str]]) -> Page {
    let mut v = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let y = 100. + 60. * r as f32;
        for (c, t) in row.iter().enumerate() {
            let x = 100. + 300. * c as f32;
            v.push(line(t, [x, y, x + 200., y + 40.], 0.99));
        }
    }
    Page::build(v, 1400., 600.)
}

fn flags_of<'a>(n: &'a [Number], text: &str) -> &'a [Flag] {
    &n.iter()
        .find(|n| n.text == text)
        .unwrap_or_else(|| panic!("{text} listed"))
        .flags
}

#[test]
fn arabic_range_that_lost_its_dash() {
    // spike: `5.1 - 3.5` read as `3.1 3.5`
    let p = table(&[
        &["المعدل", "النتيجة", "الفحص"],
        &["17.0 - 13.0", "13.8", "الهيموغلوبين"],
        &["3.1 3.5", "5.3", "البوتاسيوم"],
        &["1.7 0.7", "0.6", "الكرياتينين"],
    ]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "3.1"), [Flag::NoRangeSeparator]);
    assert_eq!(flags_of(&n, "0.7"), [Flag::NoRangeSeparator]);
    assert!(flags_of(&n, "13.8").is_empty());
    assert!(flags_of(&n, "5.3").is_empty());
}

#[test]
fn range_ten_times_apart() {
    // spike: `99 - 70` read as `799 - 70`
    let p = table(&[
        &["Test", "Result", "Range"],
        &["Glucose", "104", "799 - 70"],
        &["Platelets", "250", "150 - 400"],
        &["Potassium", "5.3", "3.5-5.1"],
    ]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "799"), [Flag::OutOfScale]);
    assert_eq!(flags_of(&n, "70"), [Flag::OutOfScale]);
    assert!(flags_of(&n, "150").is_empty());
    assert!(
        flags_of(&n, "3.5").is_empty(),
        "a range without spaces is split"
    );
}

#[test]
fn lost_decimal_point_against_its_row_range() {
    // HYPER-OCR: `5.3` read as `53`, `0.6` read as `06`
    let p = table(&[
        &["Test", "Result", "Range"],
        &["Potassium", "53", "3.5 - 5.1"],
        &["Creatinine", "06", "0.7 - 1.3"],
        &["Haemoglobin", "13.8", "13.0 - 17.0"],
    ]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "53"), [Flag::DecimalShift]);
    assert_eq!(flags_of(&n, "06"), [Flag::DecimalShift]);
    assert!(flags_of(&n, "13.8").is_empty());
}

#[test]
fn whole_number_among_decimals_in_a_column() {
    let p = table(&[
        &["Day", "K"],
        &["Mon", "5.1"],
        &["Tue", "4.8"],
        &["Wed", "53"],
        &["Thu", "4.9"],
    ]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "53"), [Flag::DecimalShift]);
    assert!(flags_of(&n, "4.8").is_empty());
}

#[test]
fn garbled_units() {
    let p = table(&[
        &["Test", "Result", "Unit"],
        &["Platelets", "250", "1049/L"],
        &["B12", "5 m4", "dose"],
        &["الصفائح", "250", "9٨10ال"],
    ]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "1049/L"), [Flag::UnitGarbled]);
    assert_eq!(flags_of(&n, "m4"), [Flag::UnitGarbled]);
    assert_eq!(flags_of(&n, "9٨10ال"), [Flag::UnitGarbled]);
}

#[test]
fn a_cell_with_a_dot_and_no_digit_after_it() {
    // spike, tilted Arabic page: `0.6` read as `0.`
    let p = table(&[&["a", "b"], &["x", "0."], &["y", "1.2"], &["z", "0.4"]]);
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "0."), [Flag::DecimalShift]);
}

#[test]
fn low_score_is_flagged_but_a_high_score_is_not_trust() {
    let p = Page::build(
        vec![
            line("Total 1,250.75", [0., 0., 400., 40.], 0.70),
            line("Date 2026-12-16 ref HC-0042", [0., 100., 600., 140.], 0.99),
        ],
        800.,
        200.,
    );
    let n = numbers(&p);
    assert_eq!(flags_of(&n, "1,250.75"), [Flag::LowScore]);
    assert_eq!(n[0].value, Some(1250.75));
    // dates and ids are listed whole, not split or compared
    assert!(flags_of(&n, "2026-12-16").is_empty());
    assert!(flags_of(&n, "HC-0042").is_empty());
}

#[test]
fn prose_dot_ends_the_sentence() {
    let p = Page::build(
        vec![line(
            "creatinine 0.6 is below range. Repeat in 2.",
            [0., 0., 900., 40.],
            0.99,
        )],
        900.,
        100.,
    );
    let n = numbers(&p);
    assert_eq!(
        n.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        ["0.6", "2"]
    );
    assert!(n.iter().all(|n| n.flags.is_empty()));
}

#[test]
fn arabic_indic_digits_have_values() {
    let p = Page::build(
        vec![line("النتيجة ٥٫٣", [0., 0., 400., 40.], 0.99)],
        400.,
        50.,
    );
    let n = numbers(&p);
    assert_eq!(n[0].value, Some(5.3));
}

#[test]
fn flagged_numbers_come_first() {
    let p = table(&[
        &["Test", "Result", "Range"],
        &["Glucose", "104", "799 - 70"],
        &["Platelets", "250", "150 - 400"],
        &["Urea", "30", "10 - 50"],
    ]);
    let n = numbers(&p);
    let order = check_order(&n);
    assert_eq!(n[order[0]].text, "799");
    assert_eq!(n[order[1]].text, "70");
}

#[test]
fn box_is_inside_its_line() {
    let p = Page::build(
        vec![line("Result 13.8 g/dL", [0., 0., 1600., 40.], 0.99)],
        1600.,
        50.,
    );
    let n = numbers(&p);
    let b = n[0].bbox;
    assert!(b[0] >= 600.0 && b[2] <= 1200.0, "{b:?}");
}

#[test]
fn fixes_go_back_into_the_page() {
    let p = table(&[
        &["Test", "Result", "Range"],
        &["Glucose", "104", "799 - 70"],
        &["Platelets", "250", "150 - 400"],
        &["Urea", "30", "10 - 50"],
    ]);
    let n = numbers(&p);
    let wrong = n.iter().find(|n| n.text == "799").unwrap();
    let fixed = apply_fixes(&p, &[(wrong, "99")]);
    assert!(
        fixed.markdown().contains("| Glucose | 104 | 99 - 70 |"),
        "{}",
        fixed.markdown()
    );
    let again = numbers(&fixed);
    assert!(again.iter().all(|n| n.flags.is_empty()), "{again:?}");
}

#[test]
fn signs_and_units_that_went_wrong_are_flagged() {
    let one = |text: &str| {
        let p = Page::build(
            vec![line(text, [100., 100., 900., 140.], 0.99)],
            1000.,
            300.,
        );
        numbers(&p)
    };
    assert_eq!(
        flags_of(&one("K 5.6.1 today"), "5.6.1"),
        [Flag::DecimalShift]
    );
    assert!(flags_of(&one("Seen 12.3.2026 again"), "12.3.2026").is_empty());
    assert_eq!(flags_of(&one("WBC 4.5 10/L"), "10/L"), [Flag::UnitGarbled]);
    assert_eq!(
        flags_of(&one("الصفائح 250 1/109"), "1/109"),
        [Flag::UnitGarbled]
    );
    assert_eq!(
        flags_of(&one("الجرعة 10 وu يوميا"), "10"),
        [Flag::UnitGarbled]
    );
    assert_eq!(
        flags_of(&one("الجرعة 19ر يوميا"), "19ر"),
        [Flag::UnitGarbled]
    );
    assert!(flags_of(&one("فيتامين ب12 منخفض"), "ب12").is_empty());
    assert_eq!(flags_of(&one("Na J 128 today"), "128"), [Flag::SignLost]);
    assert_eq!(
        flags_of(&one("البوتاسيوم [?] 5.6"), "5.6"),
        [Flag::SignLost]
    );
    // A lost half has no number beside it: the sign itself is listed.
    assert_eq!(flags_of(&one("[?] قرص مرتين"), "[?]"), [Flag::SignLost]);
}

#[test]
fn a_row_without_its_result_is_flagged() {
    let mut rows = table(&[
        &["Test", "Result", "Range"],
        &["Haemoglobin", "13.8", "13.0 - 17.0"],
        &["Potassium", "5.3", "3.5 - 5.1"],
        &["Sodium", "140", "135 - 145"],
    ])
    .lines;
    rows.retain(|l| l.text != "140");
    let n = numbers(&Page::build(rows, 1400., 600.));
    assert_eq!(flags_of(&n, "135"), [Flag::EmptyCell]);
    assert!(flags_of(&n, "5.3").is_empty());
}

#[test]
fn a_day_that_cannot_be_is_flagged() {
    let bad = [
        "12026-12-16",
        "2026-13-15",
        "2026-12-46",
        "16/00/2026",
        "0026-12-16.",
    ];
    for text in bad {
        assert!(no_such_date(text), "{text}");
    }
    let good = [
        "2026-12-16",
        "16/12/2026.",
        "12/16/2026",
        "1448/06/27",
        "3-4-5",
        "120/80",
        "1-800-5551234",
    ];
    for text in good {
        assert!(!no_such_date(text), "{text}");
    }
}
