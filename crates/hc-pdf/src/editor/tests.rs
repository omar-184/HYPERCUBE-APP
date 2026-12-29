//! Changing real files: made by a browser, by an office program, and by hand.

use super::*;
use crate::{Document, Result};

const BROWSER: &[u8] = include_bytes!("../../samples/browser.pdf");
const OFFICE: &[u8] = include_bytes!("../../samples/office.pdf");
const ARABIC: [&[u8]; 2] = [
    include_bytes!("../../samples/arabic-browser.pdf"),
    include_bytes!("../../samples/arabic-office.pdf"),
];
/// Written by hand: a table whose rows are one piece each, an underline, a
/// raised digit, turned text, and a turned page.
const MADE: &[u8] = include_bytes!("../../samples/made.pdf");

fn open(data: &[u8]) -> Document {
    assert!(
        crate::available(),
        "PDFium not found; set HC_PDFIUM_DIR to the folder holding it"
    );
    Document::from_bytes(data.to_vec()).unwrap()
}

fn find(doc: &Document, page: usize, text: &str) -> (usize, TextBlock) {
    let blocks = doc.text_blocks(page).unwrap();
    let at = (blocks.iter().position(|b| b.content.text().contains(text)))
        .unwrap_or_else(|| panic!("no block has {text:?}: {:#?}", texts(doc, page)));
    (at, blocks[at].clone())
}

/// Changes the block that has `text`, saves, and opens the file again.
fn change(
    data: &[u8],
    page: usize,
    text: &str,
    edit: impl Fn(&mut Content),
) -> Result<(Document, Outcome)> {
    let mut doc = open(data);
    let (at, block) = find(&doc, page, text);
    let mut content = block.content;
    edit(&mut content);
    let out = doc.write_block(page, at, &content)?;
    Ok((Document::from_bytes(doc.to_bytes()?)?, out))
}

fn swap(content: &mut Content, old: &str, new: &str) {
    let (from, to) = content.find(old, 0, true).unwrap();
    content.replace(from, to, new, None);
}

fn texts(doc: &Document, page: usize) -> Vec<String> {
    (doc.text_blocks(page).unwrap().iter())
        .map(|b| b.content.text())
        .collect()
}

/// The parts of two pictures that differ: top and bottom, of 1.
fn differs(a: &Document, b: &Document, page: usize) -> Option<(f32, f32)> {
    let (a, b) = (a.render(page, 600).unwrap(), b.render(page, 600).unwrap());
    let row = a.width as usize * 4;
    let rows: Vec<usize> = (a.rgba.chunks(row).zip(b.rgba.chunks(row)).enumerate())
        .filter(|(_, (x, y))| x.iter().zip(*y).any(|(p, q)| p.abs_diff(*q) > 24))
        .map(|(i, _)| i)
        .collect();
    let of = |i: usize| i as f32 / a.height as f32;
    Some((of(*rows.first()?), of(*rows.last()? + 1)))
}

#[test]
fn paragraphs_and_cells_are_found() {
    let doc = open(BROWSER);
    let found = doc.text_blocks(1).unwrap();
    let texts: Vec<String> = found.iter().map(|b| b.content.text()).collect();
    assert_eq!(texts[0], "Annual report of the clinic");
    assert!(texts[1].starts_with("The clinic opened") && texts[1].ends_with("most to them."));
    assert_eq!(
        texts[3],
        "Printed for the yearly meeting of all the members"
    );
    let mut cells = texts[4..].to_vec();
    cells.sort();
    assert_eq!(
        cells,
        [
            "12.5 g/dL",
            "13.0-17.0",
            "150-400",
            "250",
            "Haemoglobin",
            "Platelets"
        ]
    );
    let aligns: Vec<Align> = found[..4].iter().map(|b| b.content.align).collect();
    assert_eq!(
        aligns,
        [Align::Left, Align::Left, Align::Justify, Align::Center]
    );
    // The look is read too.
    let look = found[1].content.look_at(0);
    assert_eq!((look.font.as_str(), look.size), ("Carlito", 11.0));
    let bold = found[1].content.find("January", 0, true).unwrap().0;
    assert!(found[1].content.look_at(bold).bold && !look.bold);
}

#[test]
fn a_word_is_changed_in_its_own_font_and_the_rest_stays() {
    for data in [BROWSER, OFFICE] {
        let before = open(data);
        let (after, out) =
            change(data, 1, "second half", |c| swap(c, "larger", "much larger")).unwrap();
        assert_eq!(out.replaced, []);
        assert!(!out.overflows);
        let all = texts(&after, 1);
        assert!(
            all.iter()
                .any(|t| t.contains("moved to a much larger building near"))
        );
        assert_eq!(all.len(), texts(&before, 1).len());
        // Only this paragraph looks different.
        let (top, bottom) = differs(&before, &after, 1).unwrap();
        let [_, a, _, b] = find(&before, 1, "second half").1.bounds;
        assert!(
            top > a - 0.01 && bottom < b + 0.01,
            "{top} {bottom} in {a} {b}"
        );
        // It is still spread to both edges, and in the same font.
        let (_, block) = find(&after, 1, "second half");
        assert_eq!(block.content.align, Align::Justify);
        assert!(
            block
                .content
                .all(0, 20, |l| l.font == "Carlito" && l.size == 11.0)
        );
    }
}

#[test]
fn the_first_lines_keep_every_dot() {
    let before = open(BROWSER);
    let (after, _) = change(BROWSER, 1, "The clinic opened", |c| {
        swap(c, "matters most", "matters");
    })
    .unwrap();
    let (top, _) = differs(&before, &after, 1).unwrap();
    let [_, a, _, b] = find(&before, 1, "The clinic opened").1.bounds;
    assert!(
        top > a + (b - a) * 0.6,
        "only the last of three lines changes"
    );
}

#[test]
fn looks_change() {
    let red = Restyle {
        color: Some([200, 0, 0]),
        size: Some(14.0),
        underline: Some(true),
        ..Restyle::default()
    };
    let (after, _) = change(OFFICE, 1, "second half", |c| {
        let (a, b) = c.find("laboratory", 0, true).unwrap();
        c.restyle(a, b, &red);
    })
    .unwrap();
    let (_, block) = find(&after, 1, "laboratory");
    let (a, b) = block.content.find("laboratory", 0, true).unwrap();
    let new = |l: &Look| l.color == [200, 0, 0] && l.size == 14.0 && l.underline;
    assert!(
        block.content.all(a, b, new),
        "{:?}",
        block.content.look_at(a)
    );
    assert!(!new(block.content.look_at(b + 2)));
}

#[test]
fn arabic_is_changed_and_reads_back() {
    for data in ARABIC {
        let (after, _) = change(data, 1, "الانتظار", |c| swap(c, "تسعة", "خمسة عشر")).unwrap();
        let (_, block) = find(&after, 1, "خمسة عشر");
        assert!(block.content.rtl);
        assert!(block.content.text().starts_with("افتتحت العيادة"));
        assert!(block.content.text().ends_with("إنه الأهم."));
        // Arabic and Latin on one line, with brackets and a number.
        let (after, _) = change(data, 1, "Vitamin", |c| swap(c, "25", "37.5 (Low)")).unwrap();
        find(&after, 1, "قيمة Vitamin D هي 37.5 (Low) وحدة.");
    }
}

#[test]
fn a_cell_changes_without_its_row() {
    // The whole row is one piece in the file.
    let before = open(MADE);
    let (after, _) = change(MADE, 1, "4.1", |c| c.set_text("4.75")).unwrap();
    let place = |doc: &Document, text| find(doc, 1, text).1.bounds[0];
    for text in ["Potassium", "Sodium", "140"] {
        assert!(
            (place(&before, text) - place(&after, text)).abs() < 0.002,
            "{text}"
        );
    }
    assert_eq!(
        texts(&after, 1).iter().filter(|t| *t == "mmol/L").count(),
        2
    );
    assert!(texts(&after, 1).contains(&"4.75".to_string()));
}

#[test]
fn underlines_and_raised_digits_belong_to_the_text() {
    let doc = open(MADE);
    let (_, block) = find(&doc, 1, "underlined");
    let (a, b) = block.content.find("underlined", 0, true).unwrap();
    assert!(block.content.all(a, b, |l| l.underline));
    assert!(!block.content.look_at(0).underline);
    let (_, area) = find(&doc, 1, "Area of");
    assert_eq!(area.content.text(), "Area of 25 m2 in all");
    assert_eq!(area.content.look_at(12).rise, 4.0);
    // The line goes away with its word.
    let (after, _) = change(MADE, 1, "underlined", |c| {
        swap(c, "An underlined word", "A word")
    })
    .unwrap();
    let (_, block) = find(&after, 1, "A word here");
    assert!(block.content.all(0, 11, |l| !l.underline));
}

#[test]
fn text_is_moved_and_deleted() {
    let before = open(BROWSER);
    let (after, _) = change(BROWSER, 1, "Printed for", |c| c.moved = (100.0, 40.0)).unwrap();
    let (a, b) = (find(&before, 1, "Printed").1, find(&after, 1, "Printed").1);
    assert!((b.bounds[0] - a.bounds[0] - 100.0 / 594.96).abs() < 0.002);
    assert!((b.bounds[1] - a.bounds[1] - 40.0 / 841.92).abs() < 0.002);
    let (gone, _) = change(BROWSER, 1, "Printed for", |c| c.set_text("")).unwrap();
    assert_eq!(texts(&gone, 1).len(), texts(&before, 1).len() - 1);
}

#[test]
fn turned_text_and_turned_pages() {
    let (after, _) = change(MADE, 1, "Turned text", |c| {
        swap(c, "at the side", "by the edge")
    })
    .unwrap();
    let (_, block) = find(&after, 1, "Turned text by the edge");
    let [l, t, r, b] = block.bounds;
    assert!((b - t) * 300.0 > (r - l) * 400.0, "it still runs upwards");
    // Page 2 is shown turned; right and down are as the reader sees them.
    let before = open(MADE);
    let (after, _) = change(MADE, 2, "The pages", |c| {
        c.set_text("The pages lie in the drawer quietly");
        c.moved = (30.0, 10.0);
    })
    .unwrap();
    let (a, b) = (
        find(&before, 2, "The pages").1,
        find(&after, 2, "The pages").1,
    );
    assert_eq!(b.content.text(), "The pages lie in the drawer quietly");
    assert!(
        (b.bounds[0] - a.bounds[0] - 30.0 / 400.0).abs() < 0.005,
        "{a:?} {b:?}"
    );
    assert!((b.bounds[1] - a.bounds[1] - 10.0 / 300.0).abs() < 0.005);
}

#[test]
fn letters_of_other_pages_are_known() {
    // "quietly" needs letters only page 2 has.
    let (after, out) = change(MADE, 1, "A small box", |c| c.set_text("A quiet box")).unwrap();
    assert_eq!(out.replaced, []);
    let (_, block) = find(&after, 1, "A quiet box");
    assert_eq!(block.content.look_at(3).font, "Carlito");
}

#[test]
fn new_text_is_added() {
    for page in [1, 2] {
        let mut doc = open(MADE);
        let mut content = Content::new(Look::plain(14.0), 90.0);
        content.replace(0, 0, "Checked and signed today", None);
        let out = doc.write_new(page, (0.5, 0.6), &content).unwrap();
        assert_eq!(out.lines.len(), 2);
        assert!((out.bounds[0] - 0.5).abs() < 0.01 && (out.bounds[1] - 0.6).abs() < 0.01);
        let after = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
        let (_, block) = find(&after, page, "Checked and signed today");
        assert!((block.bounds[0] - 0.5).abs() < 0.01);
    }
}

#[test]
fn typing_can_be_shown_and_taken_back() {
    for data in [BROWSER, ARABIC[0], MADE] {
        let mut doc = open(data);
        let page = 1;
        let blocks = doc.text_blocks(page).unwrap();
        let before = doc.render(page, 500).unwrap();
        for (at, block) in blocks.iter().enumerate().take(5) {
            let mut editing = doc.edit_block(page, at).unwrap();
            let mut content = block.content.clone();
            for c in "12 a".chars() {
                let end = content.len();
                content.replace(end, end, &c.to_string(), None);
                let out = editing.show(&mut doc, &content).unwrap();
                let last = out.lines.last().unwrap();
                // A place for the caret before and after every letter.
                assert_eq!(last.to, content.len());
                assert!(
                    out.lines
                        .iter()
                        .all(|l| l.carets.len() == l.to - l.from + 1)
                );
            }
            assert!(editing.render(500).unwrap().rgba != before.rgba);
            editing.show(&mut doc, &block.content).unwrap();
            assert!(
                editing.render(500).unwrap().rgba == before.rgba,
                "block {at}"
            );
        }
    }
}

#[test]
fn a_text_that_grows_over_the_next_one_is_told() {
    let long = "and it went on for a very long time without any end in sight ".repeat(3);
    let (_, out) = change(BROWSER, 1, "The clinic opened", |c| {
        let end = c.len();
        c.replace(end, end, &long, None);
    })
    .unwrap();
    assert!(out.overflows);
}

#[test]
fn letters_no_font_has_are_refused() {
    let refused = change(MADE, 1, "A small box", |c| c.set_text("A \u{e123} box"));
    let error = refused.err().expect("no font has this letter");
    assert!(error.to_string().contains("U+E123"), "{error}");
}

/// Many files put a little more room between the words of a whole line. The
/// engine forgets it when it writes a page again, and the lines would move.
#[test]
fn lines_with_more_room_between_words_stay() {
    use lopdf::{Object, Stream, dictionary};
    let mut file = lopdf::Document::with_version("1.5");
    let drawing = b"BT /F1 12 Tf 40 160 Td (Change this line) Tj 0 -60 Td 6 Tw 1 Tc \
        (These words stand far apart) Tj ET";
    let drawing = file.add_object(Stream::new(dictionary! {}, drawing.to_vec()));
    let font = dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    };
    let pages = file.new_object_id();
    let page = file.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => drawing,
        "MediaBox" => vec![0.into(), 0.into(), 300.into(), 200.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    let list = dictionary! {
        "Type" => "Pages", "Count" => 1, "Kids" => vec![Object::Reference(page)],
    };
    file.objects.insert(pages, Object::Dictionary(list));
    let root = file.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    file.trailer.set("Root", root);
    let mut data = Vec::new();
    file.save_to(&mut data).unwrap();

    let (doc, _) = change(&data, 1, "Change", |c| swap(c, "this", "that")).unwrap();
    let (top, bottom) = differs(&open(&data), &doc, 1).unwrap();
    assert!(top > 0.1 && bottom < 0.3, "{top} to {bottom}");
}

#[test]
fn words_are_replaced_on_every_page() {
    let mut doc = open(OFFICE);
    let pages: Vec<usize> = (1..=doc.page_count()).collect();
    let before: usize = (pages.iter())
        .flat_map(|&p| texts(&doc, p))
        .map(|t| t.to_lowercase().matches("clinic").count())
        .sum();
    assert!(before > 1, "{before}");
    let (n, _) = doc
        .replace_everywhere(&pages, "clinic", "ward", false, false)
        .unwrap();
    assert_eq!(n, before);
    let doc = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
    let all: Vec<String> = pages.iter().flat_map(|&p| texts(&doc, p)).collect();
    let all = all.join(" ").to_lowercase();
    assert!(!all.contains("clinic") && all.matches("ward").count() >= n);
}

#[test]
fn the_word_that_was_found_is_the_one_replaced() {
    let mut doc = open(OFFICE);
    // The second "clinic" of a page: found on it, then changed where it is.
    let (page, spot) = (1..=doc.page_count())
        .find_map(|p| Some((p, doc.find(p, "clinic").unwrap().into_iter().nth(1)?)))
        .unwrap();
    let area = spot.areas[0];
    let at = (area[0], (area[1] + area[3]) / 2.0);
    let done = doc.replace_near(page, at, "clinic", "ward", false).unwrap();
    assert!(done.is_some());
    let doc = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
    let new = doc.find(page, "ward").unwrap();
    assert!(new.iter().any(|f| {
        (f.areas[0][0] - at.0).abs() < 0.02 && (f.areas[0][1] - area[1]).abs() < 0.01
    }));
}

#[test]
fn each_letter_says_where_it_ends() {
    let mut doc = open(ARABIC[0]);
    let (page, block) = (1..=doc.page_count())
        .find_map(|p| {
            let all = doc.text_blocks(p).unwrap();
            let i = all
                .iter()
                .position(|b| b.content.reads_rtl() && b.content.len() > 8)?;
            Some((p, i))
        })
        .unwrap();
    let mut editing = doc.edit_block(page, block).unwrap();
    let content = editing.content().clone();
    let seen = editing.show(&mut doc, &content).unwrap();
    for line in &seen.lines {
        assert_eq!(line.ends.len() + 1, line.carets.len());
        // Arabic letters end at the left of where they begin.
        for (i, end) in line.ends.iter().enumerate() {
            let c = content.slice(line.from + i, line.from + i + 1);
            if c.chars().all(|c| ('\u{621}'..='\u{64a}').contains(&c)) {
                assert!(end[0] <= line.carets[i][0] + 1e-4, "{c}");
            }
        }
    }
}

#[test]
fn a_space_after_arabic_needs_no_other_font() {
    let mut doc = open(ARABIC[0]);
    let mut content = Content::new(Look::plain(12.0), 200.0);
    content.rtl = true;
    content.align = Align::Right;
    content.replace(0, 0, "نص 25 mg", None);
    let mut editing = doc.new_block(1, (0.2, 0.8), &content).unwrap();
    let seen = editing.show(&mut doc, &content).unwrap();
    assert_eq!(seen.replaced.len(), 1, "{:?}", seen.replaced);
}

#[test]
fn an_empty_page_is_no_scan() {
    let size = crate::PageSize {
        width: 300.0,
        height: 400.0,
    };
    assert!(!Document::blank(&[size]).unwrap().is_scan(1).unwrap());
}
