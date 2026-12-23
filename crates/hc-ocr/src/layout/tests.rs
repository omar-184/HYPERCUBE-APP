use super::*;

/// A straight line at `[x0, y0, x1, y1]`.
pub(crate) fn line(text: &str, b: [f32; 4]) -> Line {
    let [x0, y0, x1, y1] = b;
    Line {
        text: text.into(),
        quad: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
        bbox: b,
        score: 0.99,
        words: Vec::new(),
    }
}

/// The same line turned 180° inside a `w` x `h` picture.
fn upside(l: Line, w: f32, h: f32) -> Line {
    let [x0, y0, x1, y1] = l.bbox;
    let q = l.quad.map(|[x, y]| [w - x, h - y]);
    Line {
        quad: q,
        bbox: [w - x1, h - y1, w - x0, h - y0],
        ..l
    }
}

fn lab_en() -> Vec<Line> {
    let mut v = vec![
        line("Lab Results", [100., 40., 500., 120.]),
        line("Patient: Test Patient", [100., 150., 520., 190.]),
    ];
    let rows = [
        ["Test", "Result", "Unit", "Reference range"],
        ["Haemoglobin", "13.8", "g/dL", "13.0 - 17.0"],
        ["Potassium", "5.3", "mmol/L", "3.5 - 5.1"],
        ["Creatinine", "0.6", "mg/dL", "0.7 - 1.3"],
    ];
    for (r, row) in rows.iter().enumerate() {
        let y = 250. + 60. * r as f32;
        for (c, t) in row.iter().enumerate() {
            let x = 100. + 300. * c as f32;
            v.push(line(t, [x, y, x + 20. * t.len() as f32, y + 40.]));
        }
    }
    v.push(line(
        "Note: potassium is above range.",
        [100., 600., 720., 640.],
    ));
    v
}

#[test]
fn heading_table_and_paragraphs_in_order() {
    let p = Page::build(lab_en(), 1300., 800.);
    assert!(!p.rtl);
    assert_eq!(p.turn, 0.0);
    let md = p.markdown();
    assert_eq!(
        md,
        "# Lab Results\n\nPatient: Test Patient\n\n\
         | Test | Result | Unit | Reference range |\n|---|---|---|---|\n\
         | Haemoglobin | 13.8 | g/dL | 13.0 - 17.0 |\n\
         | Potassium | 5.3 | mmol/L | 3.5 - 5.1 |\n\
         | Creatinine | 0.6 | mg/dL | 0.7 - 1.3 |\n\n\
         Note: potassium is above range."
    );
    assert_eq!(p.tables().count(), 1);
    assert!(p.text().contains("Potassium\t5.3\tmmol/L\t3.5 - 5.1"));
}

#[test]
fn upside_down_page_reads_the_same() {
    let (w, h) = (1300., 800.);
    let lines: Vec<Line> = lab_en().into_iter().map(|l| upside(l, w, h)).collect();
    let p = Page::build(lines, w, h);
    assert!((p.turn.abs() - 180.0).abs() < 0.01, "turn {}", p.turn);
    assert_eq!(p.markdown(), Page::build(lab_en(), w, h).markdown());
}

#[test]
fn arabic_table_columns_start_at_the_right() {
    let rows = [
        ["الفحص", "النتيجة", "الوحدة"],
        ["الهيموغلوبين", "13.8", "غ/دل"],
        ["البوتاسيوم", "5.3", "ملمول/ل"],
    ];
    let mut v = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let y = 100. + 60. * r as f32;
        for (c, t) in row.iter().enumerate() {
            // reading order is right to left: column 0 is at the right
            let x1 = 1200. - 350. * c as f32;
            v.push(line(t, [x1 - 200., y, x1, y + 40.]));
        }
    }
    let p = Page::build(v, 1300., 400.);
    assert!(p.rtl);
    let t = p.tables().next().expect("a table");
    assert!(t.rtl);
    assert_eq!(t.rows[1][0].text, "الهيموغلوبين");
    assert_eq!(t.rows[1][1].text, "13.8");
    assert_eq!(t.rows[2][2].text, "ملمول/ل");
}

#[test]
fn close_single_lines_join_into_one_paragraph() {
    let v = vec![
        line("The first line of a paragraph", [100., 100., 900., 140.]),
        line("goes on here.", [100., 150., 400., 190.]),
        line("A new paragraph after a gap.", [100., 300., 800., 340.]),
    ];
    let p = Page::build(v, 1000., 400.);
    assert_eq!(
        p.text(),
        "The first line of a paragraph goes on here.\nA new paragraph after a gap."
    );
}

#[test]
fn long_text_in_two_columns_is_not_a_table() {
    let long = "a long run of words that clearly belongs to a paragraph of prose text";
    let v: Vec<Line> = (0..4)
        .flat_map(|r| {
            let y = 100. + 50. * r as f32;
            [
                line(long, [50., y, 600., y + 40.]),
                line(long, [700., y, 1250., y + 40.]),
            ]
        })
        .collect();
    let p = Page::build(v, 1300., 400.);
    assert_eq!(p.tables().count(), 0);
}

#[test]
fn area_keeps_only_lines_inside() {
    let p = Page::build(lab_en(), 1300., 800.);
    let a = p.area([90., 240., 1200., 110.]);
    assert_eq!(
        a.text(),
        "Test Result Unit Reference range\nHaemoglobin 13.8 g/dL 13.0 - 17.0"
    );
}

#[test]
fn flow_has_a_header_table() {
    let p = Page::build(lab_en(), 1300., 800.);
    let flow = p.flow();
    assert!(matches!(flow[0], Block::Heading { level: 1, .. }));
    assert!(matches!(flow[2], Block::Table { header: true, .. }));
}

/// A row whose longest name touches its result is read as one line.
#[test]
fn a_line_over_two_columns_is_split_at_the_border() {
    let word = |text: &str, x0: f32, x1: f32, y: f32| Word {
        text: text.into(),
        bbox: [x0, y, x1, y + 40.],
    };
    for rtl in [false, true] {
        let (name, short) = if rtl {
            (["الهيموغلوبين", "الكلي"], ["الصوديوم", "البوتاسيوم"])
        } else {
            (["Haemoglobin", "total"], ["Sodium", "Potassium"])
        };
        // On a right-to-left page the same places count from the right.
        let at = |x0: f32, x1: f32| {
            if rtl {
                (1400. - x1, 1400. - x0)
            } else {
                (x0, x1)
            }
        };
        let line = |parts: &[(&str, f32, f32)], y: f32| {
            let words: Vec<Word> = (parts.iter())
                .map(|&(t, a, b)| {
                    let (x0, x1) = at(a, b);
                    word(t, x0, x1, y)
                })
                .collect();
            let x0 = words.iter().map(|w| w.bbox[0]).fold(f32::MAX, f32::min);
            let x1 = words.iter().map(|w| w.bbox[2]).fold(f32::MIN, f32::max);
            Line {
                text: parts.iter().map(|p| p.0).collect::<Vec<_>>().join(" "),
                quad: [[x0, y], [x1, y], [x1, y + 40.], [x0, y + 40.]],
                bbox: [x0, y, x1, y + 40.],
                score: 0.99,
                words,
            }
        };
        let lines = vec![
            line(&[(short[0], 100., 260.)], 100.),
            line(&[("140", 500., 560.)], 100.),
            line(&[("135-145", 800., 940.)], 100.),
            line(
                &[
                    (name[0], 100., 330.),
                    (name[1], 345., 490.),
                    ("9.8", 505., 555.),
                ],
                160.,
            ),
            line(&[("12-16", 800., 900.)], 160.),
            line(&[(short[1], 100., 300.)], 220.),
            line(&[("4.5", 500., 555.)], 220.),
            line(&[("3.5-5.1", 800., 940.)], 220.),
        ];
        let page = Page::build(lines, 1400., 400.);
        assert_eq!(page.rtl, rtl);
        let t = page.tables().next().expect("a table");
        let row: Vec<&str> = t.rows[1].iter().map(|c| c.text.as_str()).collect();
        assert_eq!(row, [&name.join(" "), "9.8", "12-16"]);
    }
}
