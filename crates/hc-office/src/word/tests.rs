use super::*;
use crate::docx::Docx;

/// A new empty Word file.
fn blank() -> Word {
    let bytes = crate::new::blank(crate::new::Kind::Word, false).unwrap();
    Word::open("a.docx", &bytes).unwrap()
}

/// A Word file made from Markdown.
fn from(md: &str) -> Word {
    let bytes = Docx::blank().with_markdown(md, None).unwrap();
    Word::open("a.docx", &bytes).unwrap()
}

fn typed(w: &mut Word, text: &str) {
    w.edit(&Edit::Type(text.into())).unwrap();
}

/// Saves and opens again.
fn again(w: &Word) -> Word {
    Word::open("b.docx", &w.to_docx().unwrap()).unwrap()
}

#[test]
fn typing_shows_on_the_page_and_is_saved() {
    let mut w = blank();
    let start = w.caret().unwrap();
    typed(&mut w, "Discharge summary");
    let after = w.caret().unwrap();
    assert!(after.x > start.x + 50.0 && after.page == 0, "{after:?}");
    w.edit(&Edit::Paragraph).unwrap();
    typed(&mut w, "النتيجة طبيعية 12.5");
    assert!(w.caret().unwrap().y > after.y);
    let text = again(&w).text();
    assert!(
        text.contains("Discharge summary\nالنتيجة طبيعية 12.5"),
        "{text:?}"
    );
    // The page shows ink where the text is, and only there.
    let page = w.draw(0, 1.0).unwrap();
    let dark = |y0: f32, y1: f32| {
        (y0 as u32..y1 as u32)
            .flat_map(|y| (0..page.width).map(move |x| (x, y)))
            .filter(|(x, y)| page.rgba[((y * page.width + x) * 4) as usize] < 128)
            .count()
    };
    assert!(dark(after.y, after.y + after.h) > 100);
    assert_eq!(dark(after.y + 200.0, after.y + 400.0), 0);
}

#[test]
fn text_is_selected_by_pressing_and_dragging() {
    let mut w = blank();
    typed(&mut w, "one two three");
    let end = w.caret().unwrap();
    w.go(Move::LineStart, false);
    let start = w.caret().unwrap();
    let y = start.y + start.h / 2.0;
    w.press(0, start.x + 1.0, y, false);
    assert!(!w.has_selection());
    w.drag(0, end.x + 5.0, y);
    assert_eq!(w.selected_text(), "one two three");
    let marked = w.selection();
    assert_eq!(marked.len(), 1);
    assert!((marked[0].w - (end.x - start.x)).abs() < 1.0);
    // A double press takes the word, and a drag then goes by... letters
    // from its far end, never less than the word.
    w.press_word(0, start.x + 2.0, y);
    assert_eq!(w.selected_text().trim_end(), "one");
    w.press_paragraph(0, start.x + 2.0, y);
    assert_eq!(w.selected_text().trim_end(), "one two three");
    // Shift and a press extend from the caret.
    w.press(0, start.x + 1.0, y, false);
    w.press(0, end.x + 5.0, y, true);
    assert_eq!(w.selected_text(), "one two three");
    // Taking its start moves that end only.
    w.hold(true);
    w.drag(0, end.x + 5.0, y);
    assert!(!w.has_selection());
    w.select_all();
    // Typing takes the place of the selection.
    typed(&mut w, "four");
    assert_eq!(w.text().trim_end(), "four");
}

#[test]
fn looks_are_set_shown_and_saved() {
    let mut w = blank();
    assert!(!w.changed());
    typed(&mut w, "Urgent");
    assert!(w.changed());
    w.mark_saved();
    w.select_all();
    assert!(!w.changed());
    assert!(!w.looks().bold);
    for e in [
        Edit::Bold,
        Edit::Italic,
        Edit::Underline,
        Edit::Size(20.0),
        Edit::Color("FF0000".into()),
        Edit::Highlight("yellow".into()),
        Edit::Align(Align::Center),
    ] {
        w.edit(&e).unwrap();
    }
    let mut w = again(&w);
    w.select_all();
    let l = w.looks();
    assert!(l.bold && l.italic && l.underline && !l.strike);
    assert_eq!((l.size, l.align), (Some(20.0), Align::Center));
    // The same key takes it off, and undo brings it back.
    w.edit(&Edit::Bold).unwrap();
    assert!(!w.looks().bold);
    assert!(w.can_undo() && w.undo());
    assert!(w.looks().bold);
    assert!(w.redo());
    assert!(!w.looks().bold);
}

#[test]
fn paragraphs_take_styles_lists_and_direction() {
    let mut w = blank();
    // Every style offered can be used, listed in the file or not.
    for style in w.styles() {
        w.edit(&Edit::Style(style.clone())).unwrap();
        assert!(w.looks().style.eq_ignore_ascii_case(&style), "{style}");
    }
    typed(&mut w, "Findings");
    w.edit(&Edit::Style("Heading 1".into())).unwrap();
    assert!(w.looks().style.eq_ignore_ascii_case("heading 1"));
    w.edit(&Edit::Paragraph).unwrap();
    typed(&mut w, "first");
    w.edit(&Edit::Bullets).unwrap();
    assert_eq!(w.looks().list, List::Bullets);
    w.edit(&Edit::Numbers).unwrap();
    assert_eq!(w.looks().list, List::Numbers);
    w.edit(&Edit::Numbers).unwrap();
    assert_eq!(w.looks().list, List::None);
    // Right to left: the text stands at the right, and "left" still
    // means the left of the page.
    w.edit(&Edit::RightToLeft(true)).unwrap();
    let l = w.looks();
    assert!(l.rtl);
    assert_eq!(l.align, Align::Right);
    w.edit(&Edit::Align(Align::Left)).unwrap();
    assert_eq!(w.looks().align, Align::Left);
    let md = Docx::open(&w.to_docx().unwrap()).unwrap().markdown();
    assert!(md.contains("# Findings"), "{md}");
}

#[test]
fn tables_and_pictures_are_put_in() {
    let mut w = blank();
    let page = w.draw(0, 1.0).unwrap();
    w.edit(&Edit::Table(2, 2)).unwrap();
    // Its lines show, also after saving.
    let dark = |p: &super::Picture| p.rgba.chunks(4).filter(|c| c[0] < 100).count();
    assert!(dark(&again(&w).draw(0, 1.0).unwrap()) > dark(&page) + 500);
    assert!(w.looks().table);
    typed(&mut w, "Test");
    w.edit(&Edit::Tab).unwrap();
    typed(&mut w, "Result");
    w.edit(&Edit::RowBelow).unwrap();
    w.edit(&Edit::ColumnRight).unwrap();
    let md = Docx::open(&w.to_docx().unwrap()).unwrap().markdown();
    assert!(md.contains("Test") && md.contains("Result"), "{md}");
    assert_eq!(md.lines().filter(|l| l.starts_with('|')).count(), 4, "{md}");
    let mut png = Vec::new();
    image::DynamicImage::new_rgb8(40, 20)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut w = blank();
    w.edit(&Edit::Picture(png)).unwrap();
    let size = w.to_docx().unwrap();
    let package = crate::package::Package::read(&size).unwrap();
    assert!(package.names().any(|n| n.contains("media/")));
    assert!(w.edit(&Edit::Picture(b"not a picture".to_vec())).is_err());
    // An SVG goes in as dots, at the size it asks for: 72 by 36 points.
    let mut w = blank();
    let red = crate::svg::tests::RED.to_vec();
    w.edit(&Edit::Picture(red)).unwrap();
    let package = crate::package::Package::read(&w.to_docx().unwrap()).unwrap();
    assert!(package.names().any(|n| n.ends_with(".png")));
    let xml = package.text("word/document.xml").unwrap();
    assert!(xml.contains(r#"cx="914400" cy="457200""#), "{xml}");
}

#[test]
fn text_is_copied_cut_and_pasted() {
    let mut w = blank();
    typed(&mut w, "bold");
    w.select_all();
    w.edit(&Edit::Bold).unwrap();
    let copied = w.copy(false).unwrap();
    assert_eq!(copied.text.trim_end(), "bold");
    assert!(copied.html.contains("bold"));
    // Back here it keeps its looks, also after a trip through a clipboard
    // that ends lines its own way.
    w.go(Move::End, false);
    w.paste(&Copied {
        text: format!("{}\r\n", copied.text),
        html: String::new(),
    })
    .unwrap();
    w.select_all();
    assert_eq!(w.text().trim_end().replace('\n', ""), "boldbold");
    assert!(w.looks().bold);
    // Text from elsewhere.
    let mut w = blank();
    w.paste(&Copied {
        text: "a\r\nb".into(),
        html: String::new(),
    })
    .unwrap();
    assert_eq!(w.text().trim_end(), "a\nb");
    assert!(w.paste(&Copied::default()).is_err());
    w.select_all();
    w.copy(true).unwrap();
    assert_eq!(w.text().trim(), "");
    assert_eq!(w.copy(false), None);
}

#[test]
fn text_is_found_and_replaced() {
    let mut w = from("Sodium low. Repeat sodium.\n\nالصوديوم منخفض");
    assert_eq!(w.find("sodium", false), Some((1, 2)));
    assert_eq!(w.selected_text(), "Sodium");
    assert_eq!(w.find("sodium", false), Some((2, 2)));
    assert_eq!(w.find("sodium", false), Some((1, 2)));
    assert_eq!(w.find("sodium", true), Some((2, 2)));
    assert_eq!(w.find("الصوديوم", false), Some((1, 1)));
    assert_eq!(w.find("potassium", false), None);
    assert_eq!(w.replace_all("sodium", "potassium").unwrap(), 2);
    assert!(w.text().contains("Repeat potassium."), "{}", w.text());
    assert_eq!(w.replace_all("", "x").unwrap(), 0);
}

#[test]
fn a_file_keeps_what_was_not_touched() {
    let mut w = from(
        "# Clinic report\n\nSeen on **Monday** with *mild* symptoms.\n\n- one\n- two\n\n| Test | Result |\n|---|---|\n| Hb | 12.5 |\n\nالنتيجة طبيعية",
    );
    w.go(Move::End, false);
    typed(&mut w, "!");
    let md = Docx::open(&w.to_docx().unwrap()).unwrap().markdown();
    for part in [
        "# Clinic report",
        "**Monday**",
        "*mild*",
        "- one",
        "| Hb",
        "النتيجة طبيعية!",
    ] {
        assert!(md.contains(part), "{part} in {md}");
    }
}

#[test]
fn old_word_files_open_and_a_pdf_is_made() {
    let mut w = Word::open("a.doc", include_bytes!("../../tests/data/old-report.doc")).unwrap();
    assert!(w.text().contains("Haemoglobin 12.5"), "{}", w.text());
    assert_eq!(w.pages().len(), 1);
    let pdf = w.to_pdf().unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert!(Word::open("a.docx", b"nothing").is_err());
}

#[test]
fn a_long_document_has_pages_the_caret_moves_through() {
    let mut w = blank();
    let long = (1..=120).map(|n| format!("Line {n}")).collect::<Vec<_>>();
    typed(&mut w, &long.join("\n"));
    assert!(w.pages().len() >= 3, "{:?}", w.pages());
    assert!(w.caret().unwrap().page >= 2);
    w.go(Move::Start, false);
    assert_eq!(w.caret().unwrap().page, 0);
    w.go(Move::End, true);
    let pages: std::collections::BTreeSet<usize> = w.selection().iter().map(|r| r.page).collect();
    assert!(pages.len() >= 3);
    assert_eq!(w.words(), 240);
}

#[test]
fn bytes_are_written_in_base64() {
    assert_eq!(base64(b"Man"), "TWFu");
    assert_eq!(base64(b"Ma"), "TWE=");
    assert_eq!(base64(b"M"), "TQ==");
}

/// Presses the middle of the picked thing after the caret left it, so that
/// only the press can have picked it.
fn picked_by_press(w: &mut Word) -> Frame {
    let f = w.frame().unwrap();
    let (a, c) = (f.corners[0], f.corners[f.corners.len() / 2]);
    w.go(Move::Start, false);
    assert!(!w.has_thing());
    let (x, y) = ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
    assert_eq!(w.over(f.page, x, y, 5.0), Hold::Move);
    assert!(w.take(f.page, x, y, 5.0, false));
    assert!(w.has_thing());
    let same = w.frame().unwrap();
    assert_eq!(same.corners, f.corners);
    same
}

#[test]
fn a_shape_is_picked_moved_sized_and_turned_by_dragging() {
    let mut w = from("One\n\nTwo\n\nThree\n");
    w.use_tool("insert.shape", &[("kind".into(), "rectangle".into())])
        .unwrap();
    w.use_tool("arrange.wrap", &[("wrap".into(), "square".into())])
        .unwrap();
    let f = picked_by_press(&mut w);
    assert_eq!((f.dots.len(), f.corners.len()), (8, 4));
    // Moved: nothing is written until it is let go.
    let (x, y) = (f.corners[0].0 + 20.0, f.corners[0].1 + 20.0);
    let rev = w.revision();
    w.take(0, x, y, 5.0, false);
    w.pull(0, x + 61.0, y + 47.0, 0.0, false);
    assert_eq!(w.revision(), rev);
    assert!((w.frame().unwrap().corners[0].0 - f.corners[0].0 - 61.0).abs() < 0.01);
    assert!(w.let_go(false).unwrap());
    let moved = w.frame().unwrap();
    assert!((moved.corners[0].0 - f.corners[0].0 - 61.0).abs() < 0.6);
    assert!((moved.corners[0].1 - f.corners[0].1 - 47.0).abs() < 0.6);
    // One undo takes the drag back.
    w.undo();
    let back = w.frame().map(|f| f.corners[0]);
    assert!(back.is_none_or(|b| (b.0 - f.corners[0].0).abs() < 0.6));
    w.redo();
    let f = w.frame().unwrap_or(moved);
    // Sized by the last corner: the first one stays.
    let c = f.corners[2];
    assert_eq!(w.over(0, c.0, c.1, 5.0), Hold::Size(4));
    w.take(0, c.0, c.1, 5.0, false);
    w.pull(0, c.0 + 30.0, c.1 + 10.0, 5.0, false);
    assert!(w.let_go(false).unwrap());
    let g = w.frame().unwrap();
    assert!((g.corners[0].0 - f.corners[0].0).abs() < 0.6);
    assert!((g.corners[2].0 - c.0 - 30.0).abs() < 0.6, "{g:?}");
    // Turned a quarter: straight is easy to find.
    let t = g.turn.unwrap();
    let (cx, cy) = (
        (g.corners[0].0 + g.corners[2].0) / 2.0,
        (g.corners[0].1 + g.corners[2].1) / 2.0,
    );
    assert_eq!(w.over(0, t.0, t.1, 5.0), Hold::Turn);
    w.take(0, t.0, t.1, 5.0, false);
    w.pull(0, cx + 80.0, cy + 1.0, 5.0, false);
    assert!(w.let_go(false).unwrap());
    let q = w.frame().unwrap();
    assert!((q.corners[0].1 - q.corners[3].1).abs() < 0.6, "{q:?}");
    // And all of it is in the saved file.
    let mut file = again(&w);
    file.run("select.objects", json!({})).unwrap();
    let kept = file.frame().unwrap();
    for (a, b) in kept.corners.iter().zip(&q.corners) {
        assert!((a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0);
    }
}

#[test]
fn a_press_or_a_forgotten_drag_changes_nothing() {
    let mut w = from("One\n\nTwo\n");
    w.use_tool("insert.shape", &[("kind".into(), "ellipse".into())])
        .unwrap();
    let f = picked_by_press(&mut w);
    let rev = w.revision();
    assert!(!w.let_go(false).unwrap());
    let c = f.corners[2];
    w.take(0, c.0, c.1, 5.0, false);
    w.pull(0, c.0 + 40.0, c.1 + 40.0, 5.0, false);
    w.forget();
    assert!(!w.let_go(false).unwrap());
    assert_eq!(w.revision(), rev);
    // Delete takes the picked thing out.
    w.edit(&Edit::Delete).unwrap();
    assert!(!w.has_thing());
    assert!(w.run("select.objects", json!({})).is_err());
}

#[test]
fn a_picture_in_the_text_is_dragged_to_another_place_in_it() {
    let mut w = from("First line\n\nLast line\n");
    let mut png = Vec::new();
    image::RgbImage::from_pixel(40, 40, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    w.edit(&Edit::Picture(png)).unwrap();
    w.run("select.objects", json!({})).unwrap();
    // A picture's corner keeps its shape.
    let f = picked_by_press(&mut w);
    let (c, wide) = (f.corners[2], f.corners[1].0 - f.corners[0].0);
    w.take(0, c.0, c.1, 1.0, false);
    w.pull(0, f.corners[0].0 + 72.0, c.1, 1.0, false);
    w.let_go(false).unwrap();
    let f = w.frame().unwrap();
    let size = (
        f.corners[2].0 - f.corners[0].0,
        f.corners[2].1 - f.corners[0].1,
    );
    assert!(size.0 > wide && (size.0 - size.1).abs() < 0.6, "{size:?}");
    let mid = (f.corners[0].0 + 30.0, f.corners[0].1 + 30.0);
    w.take(0, mid.0, mid.1, 2.0, false);
    w.pull(0, 500.0, f.corners[2].1 + 60.0, 2.0, false);
    assert!(w.frame().unwrap().lands.is_some());
    assert!(w.let_go(false).unwrap());
    let g = w.frame().unwrap();
    assert!(g.corners[0].1 > f.corners[0].1 + 5.0, "{f:?} {g:?}");
}

#[test]
fn text_boxes_are_gone_into_and_left_with_a_press() {
    let mut w = from("Above\n\nBelow\n");
    w.use_tool("insert.textBox", &[]).unwrap();
    let f = w.frame().unwrap();
    let mid = (
        (f.corners[0].0 + f.corners[2].0) / 2.0,
        (f.corners[0].1 + f.corners[2].1) / 2.0,
    );
    w.go(Move::Start, false);
    assert_eq!(w.over(0, mid.0, mid.1, 4.0), Hold::Text);
    w.press(0, mid.0, mid.1, false);
    assert!(w.frame().unwrap().writing);
    typed(&mut w, "In the box");
    // Its edge picks it, and leaving goes back to the text.
    let edge = (
        (f.corners[0].0 + f.corners[1].0) / 2.0 + 9.0,
        f.corners[0].1,
    );
    assert!(w.take(0, edge.0, edge.1, 4.0, false));
    assert!(w.has_thing() && !w.frame().unwrap().writing);
    assert!(w.enter_box());
    typed(&mut w, "!");
    let mut file = again(&w);
    file.run("select.objects", json!({})).unwrap();
    assert!(file.enter_box());
    file.go(Move::LineStart, true);
    assert_eq!(file.selected_text(), "In the box!");
    w.press(0, 80.0, 700.0, false);
    assert!(w.frame().is_none());
}

fn using(w: &mut Word, id: &str, given: &[(&str, &str)]) -> String {
    let given: Vec<(String, String)> = given
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    w.use_tool(id, &given)
        .unwrap_or_else(|e| panic!("{id} {given:?}: {}", e.0))
}

#[test]
fn a_style_is_changed_in_all_its_looks() {
    let mut w = from("# Findings\n\nText\n");
    using(
        &mut w,
        "styles.modify",
        &[
            ("style", "Heading 1"),
            ("chr.font", "Arial"),
            ("chr.size", "31"),
            ("chr.bold", "yes"),
            ("chr.underline", "double"),
            ("chr.color", "C00000"),
            ("chr.sizeCs", "33"),
            ("para.align", "center"),
            ("para.spaceBefore", "18"),
            ("para.lineSpacing", "1.5"),
            ("para.shading", "FFF2CC"),
        ],
    );
    let mut file = again(&w);
    file.go(Move::Start, false);
    let looks = file.looks();
    assert_eq!((looks.size, looks.bold), (Some(31.0), true));
    assert_eq!(looks.align, Align::Center);
}

#[test]
fn lists_offer_what_the_tools_take() {
    let mut w = from("One\n\nTwo\n");
    // Every table style in the list is one the table takes.
    let styles = w.choices("insert.table", "style");
    assert!(styles.len() >= 10, "{styles:?}");
    using(&mut w, "insert.table", &[("rows", "2"), ("cols", "2")]);
    for style in &styles {
        using(&mut w, "table.style", &[("style", style)]);
    }
    assert!(w.choices("table.deleteStyle", "style").is_empty());
    using(
        &mut w,
        "table.newStyle",
        &[("name", "Lab"), ("fill", "DDEEFF"), ("bold", "yes")],
    );
    assert_eq!(w.choices("table.deleteStyle", "style"), ["Lab"]);
    w.go(Move::End, false);
    for style in w.choices("format.charStyle", "style") {
        using(&mut w, "format.charStyle", &[("style", &style)]);
    }
    for (id, key) in [("insert.icon", "id"), ("equation.insertStructure", "id")] {
        let all = w.choices(id, key);
        assert!(all.len() > 10, "{id}: {all:?}");
        for one in &all {
            using(&mut w, id, &[(key, one)]);
            w.undo();
        }
    }
    using(&mut w, "insert.bookmark", &[("name", "here")]);
    assert_eq!(w.choices("edit.goto", "bookmark"), ["here"]);
    using(
        &mut w,
        "references.sources",
        &[
            ("add.kind", "book"),
            ("add.author", "Harrison"),
            ("add.year", "2022"),
        ],
    );
    let tags = w.choices("references.citation", "tag");
    assert_eq!(tags.len(), 1);
    using(&mut w, "references.citation", &[("tag", &tags[0])]);
}

#[test]
fn answers_become_the_shapes_the_engine_reads() {
    let mut w = from("One teh\n\nTwo\n");
    using(
        &mut w,
        "tools.autocorrect",
        &[("add.from", "pt"), ("add.to", "patient")],
    );
    using(&mut w, "tools.autocorrect", &[("smartQuotes", "no")]);
    using(
        &mut w,
        "file.properties",
        &[
            ("title", "Ward"),
            ("custom.name", "Unit"),
            ("custom.value", "ICU"),
        ],
    );
    using(&mut w, "file.inspect", &[("remove", "properties")]);
    using(
        &mut w,
        "para.tabs",
        &[("set.pos", "72"), ("set.align", "right")],
    );
    using(&mut w, "para.tabs", &[("clear", "72")]);
    using(
        &mut w,
        "mailings.envelopes",
        &[("delivery", "Ward 4"), ("size", "Envelope #10")],
    );
    using(&mut w, "insert.wordArt", &[("text", "Hi")]);
    using(&mut w, "wordArt.transform", &[("preset", "textWave1")]);
}

/// Presses, goes through the points and lets go.
fn drawn(w: &mut Word, points: &[(f32, f32)]) {
    let (first, rest) = points.split_first().unwrap();
    assert!(w.take(0, first.0, first.1, 4.0, false));
    for p in rest {
        w.pull(0, p.0, p.1, 4.0, false);
    }
    w.let_go(false).unwrap();
}

fn ink(w: &mut Word) -> usize {
    let layout = w.layout();
    wordcraft_engine::cmd::draw::ink_on(&w.s, &layout, 0).len()
}

#[test]
fn ink_is_drawn_picked_moved_and_taken_out_on_the_page() {
    let mut w = from("One\n");
    let looks = [
        ("tool".to_string(), "highlighter".to_string()),
        ("color".into(), "00FF00".into()),
        ("width".into(), "9".into()),
    ];
    w.pick_up("draw.stroke", &looks).unwrap();
    assert_eq!(w.over(0, 100.0, 300.0, 4.0), Hold::Use);
    w.take(0, 100.0, 300.0, 4.0, false);
    w.pull(0, 150.0, 310.0, 4.0, false);
    let t = w.trace().unwrap();
    assert_eq!((t.color, t.width, t.clear), (Some([0, 255, 0]), 9.0, true));
    assert_eq!(t.lines, [vec![(100.0, 300.0), (150.0, 310.0)]]);
    assert!(w.let_go(false).unwrap());
    drawn(&mut w, &[(100.0, 500.0), (160.0, 520.0), (200.0, 500.0)]);
    assert_eq!(ink(&mut w), 2);
    // A loop around one picks it; inside the loop's frame it is moved.
    w.pick_up("draw.lasso", &[]).unwrap();
    drawn(
        &mut w,
        &[(80.0, 270.0), (180.0, 270.0), (180.0, 340.0), (80.0, 340.0)],
    );
    let before = w.trace().unwrap().lines[0][0];
    drawn(&mut w, &[(125.0, 305.0), (145.0, 345.0)]);
    let after = w.trace().unwrap().lines[0][0];
    assert!(
        (after.0 - before.0 - 20.0).abs() < 1.0,
        "{before:?} {after:?}"
    );
    assert!((after.1 - before.1 - 40.0).abs() < 1.0);
    // The eraser takes out what it touches, and the file keeps the rest.
    w.pick_up("draw.erase", &[]).unwrap();
    drawn(&mut w, &[(145.0, 400.0), (145.0, 350.0), (145.0, 330.0)]);
    assert_eq!(ink(&mut w), 1);
    w.put_down();
    assert_eq!(w.over(0, 300.0, 700.0, 4.0), Hold::Text);
    assert_eq!(ink(&mut again(&w)), 1);
}

fn grid(w: &Word) -> (usize, usize) {
    let doc = &w.s.doc;
    let blocks = doc.body.iter();
    let t = blocks
        .filter_map(|b| match &**b {
            wordcraft_engine::doc::Block::Table(t) => Some(t),
            _ => None,
        })
        .next()
        .unwrap();
    (t.rows.len(), t.rows[0].cells.len())
}

#[test]
fn a_table_is_drawn_split_and_joined_by_hand() {
    let mut w = from("One\n");
    w.pick_up("table.draw", &[]).unwrap();
    drawn(&mut w, &[(80.0, 100.0), (200.0, 150.0), (280.0, 180.0)]);
    assert_eq!(grid(&w), (1, 1));
    let g = place(&mut w);
    let mid = (g.0 + g.2) / 2.0;
    drawn(&mut w, &[(mid, g.1 + 3.0), (mid, g.3 - 3.0)]);
    assert_eq!(grid(&w), (1, 2));
    w.pick_up("table.eraser", &[]).unwrap();
    drawn(&mut w, &[(mid, (g.1 + g.3) / 2.0)]);
    assert_eq!(grid(&w), (1, 1));
}

/// The left, top, right and bottom of the first table.
fn place(w: &mut Word) -> (f32, f32, f32, f32) {
    let layout = w.layout();
    let mut all: Option<(f32, f32, f32, f32)> = None;
    for it in &layout.pages[0].items {
        if let wordcraft_engine::layout::Placed::Cell { rect: r, .. } = it {
            let (a, b, c, d) = (r.x, r.y, r.x + r.w, r.y + r.h);
            all = Some(all.map_or((a, b, c, d), |o| {
                (o.0.min(a), o.1.min(b), o.2.max(c), o.3.max(d))
            }));
        }
    }
    all.unwrap()
}

#[test]
fn a_tables_lines_and_edges_are_taken_without_a_tool() {
    let mut w = from("One\n\n| a | b |\n|---|---|\n| c | d |\n\nTwo\n");
    w.go(Move::Start, false);
    let g = place(&mut w);
    let (mid, down) = ((g.0 + g.2) / 2.0, (g.1 + g.3) / 2.0);
    // The line between the columns.
    assert_eq!(w.over(0, mid, down + 4.0, 5.0), Hold::Column);
    let rev = w.revision();
    w.take(0, mid, down + 4.0, 5.0, false);
    w.pull(0, mid - 50.0, down + 4.0, 5.0, false);
    assert_eq!(w.revision(), rev);
    let shown = w.trace().unwrap().lines[0][0].0;
    assert!((shown - mid + 50.0).abs() < 1.0, "{shown} {mid}");
    assert!(w.let_go(false).unwrap());
    assert_eq!(w.over(0, mid - 50.0, down + 4.0, 5.0), Hold::Column);
    // The table's lower side makes the last row taller.
    assert_eq!(w.over(0, mid + 20.0, g.3, 5.0), Hold::Row);
    drawn(&mut w, &[(mid + 20.0, g.3), (mid + 20.0, g.3 + 40.0)]);
    let tall = place(&mut w);
    assert!((tall.3 - g.3 - 40.0).abs() < 1.5, "{g:?} {tall:?}");
    // The far corner makes all of it wider.
    assert_eq!(
        w.over(0, tall.2 + 3.0, tall.3 + 3.0, 5.0),
        Hold::Corner(false)
    );
    drawn(
        &mut w,
        &[(tall.2 + 3.0, tall.3 + 3.0), (tall.2 - 57.0, tall.3 + 3.0)],
    );
    let slim = place(&mut w);
    assert!((tall.2 - slim.2 - 60.0).abs() < 2.0, "{tall:?} {slim:?}");
    // Two presses fit a column to what is in it.
    let line = slim.0 + (mid - 50.0 - g.0) * (slim.2 - slim.0) / (tall.2 - tall.0);
    assert!(w.fit_column(0, line, slim.1 + 8.0, 5.0));
    let fit = place(&mut w);
    assert!(fit.2 < slim.2 - 30.0, "{slim:?} {fit:?}");
    w.undo();
    // Above a column it is selected, between two a press adds one.
    let over = w.over(0, slim.0 + 30.0, slim.1 - 3.0, 5.0);
    assert_eq!(over, Hold::Cells);
    drawn(&mut w, &[(slim.0 + 30.0, slim.1 - 3.0)]);
    assert_eq!(w.selected_text().trim(), "a\nc", "{:?}", w.selected_text());
}

#[test]
fn a_picture_is_cropped_by_its_edges() {
    let mut w = from("Line\n");
    let mut png = Vec::new();
    image::RgbImage::from_pixel(100, 80, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    w.edit(&Edit::Picture(png)).unwrap();
    w.go(Move::Start, false);
    assert!(w.pick_up("picture.crop", &[]).is_err());
    w.run("select.objects", json!({})).unwrap();
    w.pick_up("picture.crop", &[]).unwrap();
    let f = w.frame().unwrap();
    assert!(f.turn.is_none());
    let wide = f.corners[1].0 - f.corners[0].0;
    let right = f.dots[3];
    drawn(&mut w, &[right, (right.0 - wide / 4.0, right.1)]);
    let g = w.frame().unwrap();
    assert!((g.corners[1].0 - g.corners[0].0 - wide * 0.75).abs() < 0.6);
    let crop = hands::objects_picture(&w).unwrap();
    assert!((crop[2] - 0.25).abs() < 0.01, "{crop:?}");
    // Pulled out again, it stops at the picture's own edge.
    let right = g.dots[3];
    drawn(&mut w, &[right, (right.0 + wide, right.1)]);
    let crop = hands::objects_picture(&w).unwrap();
    assert!(crop[2].abs() < 0.01, "{crop:?}");
    let g = w.frame().unwrap();
    assert!((g.corners[1].0 - g.corners[0].0 - wide).abs() < 0.6);
}

#[test]
fn equations_are_typed_in_place() {
    let mut w = from("Rate: \n");
    w.go(Move::End, false);
    using(&mut w, "insert.equation", &[]);
    assert!(w.in_equation());
    let empty = w.caret().unwrap();
    typed(&mut w, "a/b ");
    // The fraction is built, and the caret goes among its parts.
    let end = w.caret().unwrap();
    assert!(end.x > empty.x, "{empty:?} {end:?}");
    assert!(w.frame().unwrap().writing);
    w.go(Move::Left, false);
    let under = w.caret().unwrap();
    assert!(under.h < end.h || under.y > end.y, "{end:?} {under:?}");
    w.edit(&Edit::Type("c".into())).unwrap();
    // Out at the end, and writing goes on in the text.
    for _ in 0..12 {
        if w.in_equation() {
            w.go(Move::Right, false);
        }
    }
    assert!(!w.in_equation());
    typed(&mut w, " after");
    assert!(w.text().contains(" after"), "{}", w.text());
    // A press goes back in, in the saved file too.
    let mut file = again(&w);
    let (page, x, y) = (under.page, under.x, under.y + under.h / 2.0);
    file.press(page, x, y, false);
    assert!(file.in_equation());
    file.edit(&Edit::Backspace).unwrap();
    file.press(0, 80.0, 700.0, false);
    assert!(!file.in_equation() && file.changed());
}

#[test]
fn comments_are_answered_changed_and_closed() {
    let mut w = from("Dose of the drug\n");
    w.select_all();
    using(&mut w, "review.newComment", &[("text", "Which dose?")]);
    w.go(Move::Start, false);
    let ask = w.choices("review.reply", "id");
    assert_eq!(ask.len(), 1);
    assert!(ask[0].ends_with("Hypercube, Which dose?"), "{ask:?}");
    using(
        &mut w,
        "review.reply",
        &[("id", ask[0].as_str()), ("text", "5 mg")],
    );
    let all = w.choices("review.editComment", "id");
    assert_eq!(all.len(), 2);
    let reply = all.iter().find(|l| l.ends_with("5 mg")).unwrap().clone();
    using(
        &mut w,
        "review.editComment",
        &[("id", reply.as_str()), ("text", "10 mg")],
    );
    using(&mut w, "review.resolveComment", &[("id", ask[0].as_str())]);
    let mut file = again(&w);
    let kept = file.run_quiet("review.comments");
    let texts: Vec<&str> = kept
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .map(str::trim)
        .collect();
    assert_eq!(texts, ["Which dose?", "10 mg"]);
    assert_eq!(kept[0]["resolved"], true);
    let no = [("id".into(), "first".into()), ("text".into(), "x".into())];
    assert!(w.use_tool("review.reply", &no).is_err());
}

#[test]
fn what_was_copied_is_pasted_in_other_ways() {
    let mut w = from("**One**\n\nTwo\n");
    let none = w.use_tool("edit.pasteMerge", &[]);
    assert!(none.is_err());
    w.go(Move::LineEnd, true);
    w.copy(false).unwrap();
    w.go(Move::End, false);
    w.go(Move::LineStart, true);
    w.copy(false).unwrap();
    w.go(Move::End, false);
    let kept = w.choices("edit.pasteClipboardItem", "index");
    assert_eq!(kept, ["1: Two", "2: One"]);
    using(&mut w, "edit.pasteClipboardItem", &[("index", &kept[1])]);
    assert!(w.text().trim_end().ends_with("TwoOne"), "{}", w.text());
    // Merged, text takes the looks of where it lands.
    w.clipboard(Copied {
        text: "Three".into(),
        html: "<b>Three</b>".into(),
    });
    w.edit(&Edit::Paragraph).unwrap();
    using(&mut w, "edit.pasteSpecial", &[("as", "text")]);
    assert!(w.text().trim_end().ends_with("Three"));
    using(&mut w, "edit.clearClipboard", &[]);
    assert!(w.choices("edit.pasteClipboardItem", "index").is_empty());
}

#[test]
fn a_list_is_numbered_as_the_person_says() {
    let mut w = from("One\n\nTwo\n");
    w.select_all();
    using(
        &mut w,
        "list.define",
        &[("levels", "upperRoman Part %1:\nlowerLetter (%2)")],
    );
    let list = again(&w).run_quiet("list.get");
    assert_eq!(list["levels"][0]["format"], "upperRoman");
    assert_eq!(list["levels"][0]["text"], "Part %1:");
    let bad = [("levels".to_string(), "Part %1".to_string())];
    assert!(w.use_tool("list.define", &bad).is_err());
}

#[test]
fn a_file_is_locked_with_a_password_and_stays_so() {
    let mut w = from("Patient notes\n");
    using(&mut w, "file.encrypt", &[("password", "s3cret")]);
    assert!(w.locked());
    let bytes = w.to_docx().unwrap();
    let no = Word::open("a.docx", &bytes).map(|_| ()).unwrap_err();
    assert_eq!(crate::asks_password(&no), Some(false));
    let no = Word::open_with("a.docx", &bytes, Some("other"));
    let no = no.map(|_| ()).unwrap_err();
    assert_eq!(crate::asks_password(&no), Some(true));
    let mut open = Word::open_with("a.docx", &bytes, Some("s3cret")).unwrap();
    typed(&mut open, "More ");
    let bytes = open.to_docx().unwrap();
    assert!(Word::open("a.docx", &bytes).is_err());
    // Taken off, it opens for all.
    using(&mut open, "file.encrypt", &[]);
    assert!(!open.locked());
    let bytes = open.to_docx().unwrap();
    let w = Word::open_with("a.docx", &bytes, None).unwrap();
    assert!(w.text().starts_with("More Patient"));
}

/// The colour in a page's corner, where nothing is printed.
fn corner(w: &mut Word) -> [u8; 3] {
    let p = w.draw(0, 0.5).unwrap();
    [p.rgba[0], p.rgba[1], p.rgba[2]]
}

#[test]
fn the_reading_view_fits_the_screen_and_changes_nothing() {
    let mut w = from(&"A line of the report to read. ".repeat(200));
    let (file, printed) = (w.to_docx().unwrap(), w.pages());
    assert!(!w.fit_to(300.0, 400.0), "printed pages keep their size");
    using(&mut w, "view.readMode", &[]);
    assert!(w.reading() && w.flows());
    assert!(w.fit_to(300.0, 400.0));
    assert!(!w.fit_to(300.2, 400.0));
    let pages = w.pages();
    assert!(pages.len() > printed.len());
    assert!(pages.iter().all(|p| p.0 == 300.0), "{pages:?}");
    // A wide screen gets lines short enough to follow.
    w.fit_to(2000.0, 800.0);
    assert_eq!(w.pages()[0].0, 500.0);
    // The text is found again after the lines moved.
    let mark = w.mark(1, 20.0, 40.0).unwrap();
    using(&mut w, "view.readTextSize", &[("value", "150")]);
    assert_eq!(w.read_zoom(), 1.5);
    w.fit_to(200.0, 300.0);
    assert!(w.find_mark(&mark).unwrap().page > 1);
    // The page's colour.
    let plain = w.look();
    using(&mut w, "view.readPageColor", &[("value", "sepia")]);
    assert_eq!(corner(&mut w), [0xE2, 0xD9, 0xD0]);
    assert_ne!(w.look(), plain);
    using(&mut w, "view.readPageColor", &[("value", "inverse")]);
    assert_eq!(corner(&mut w), [0x33; 3]);
    w.stop_reading();
    assert_eq!(w.pages(), printed);
    assert_eq!(corner(&mut w), [255; 3]);
    // Asking how to read begins reading.
    using(&mut w, "view.readLineSpacing", &[("value", "1.5")]);
    assert!(w.reading());
    w.stop_reading();
    assert!(!w.changed());
    assert_eq!(w.to_docx().unwrap(), file);
}

#[test]
fn two_parts_are_for_the_screen_only() {
    let mut w = from("Text");
    let file = w.to_docx().unwrap();
    using(&mut w, "view.split", &[]);
    assert!(w.split());
    // The reading view has the screen to itself, until it ends.
    using(&mut w, "view.readMode", &[]);
    assert!(!w.split());
    w.stop_reading();
    assert!(w.split());
    using(&mut w, "view.split", &[]);
    assert!(!w.split() && !w.changed());
    using(&mut w, "view.readMode", &[]);
    using(&mut w, "view.split", &[]);
    assert!(w.split() && !w.reading());
    assert_eq!(w.to_docx().unwrap(), file);
}

#[test]
fn paper_and_lines_are_for_the_screen_only() {
    let mut w = from("| a | b |\n|---|---|\n| c | d |\n");
    using(&mut w, "view.paperColor", &[("value", "cream")]);
    assert_eq!((corner(&mut w), w.paper()), ([0xFA, 0xF0, 0xDC], "cream"));
    w.set_paper("");
    assert_eq!((corner(&mut w), w.paper()), ([255; 3], "document"));
    assert_eq!(w.screen_lines(0, 1.0), Default::default());
    using(&mut w, "view.gridlines", &[]);
    let lines = w.screen_lines(0, 1.0);
    let (wide, _) = w.pages()[0];
    assert!(lines.grid.len() > 50 && lines.cells.is_empty());
    assert!(lines.grid.iter().all(|r| r.x >= 0.0 && r.x + r.w <= wide));
    // Seen from far they stand further apart.
    assert!(w.screen_lines(0, 0.2).grid.len() < lines.grid.len() / 2);
    using(&mut w, "view.gridlines", &[]);
    using(&mut w, "table.viewGridlines", &[]);
    // The table prints its lines, so there is nothing to add, until it
    // does not.
    let printed = w.screen_lines(0, 1.0).cells;
    w.press(0, 80.0, 80.0, false);
    using(&mut w, "table.borders", &[("kind", "none")]);
    let bare = w.screen_lines(0, 1.0).cells;
    assert!(printed.is_empty(), "{printed:?}");
    assert!(bare.len() >= 16, "{bare:?}");
}

#[test]
fn pages_run_together_until_a_header_is_written() {
    let mut w = from("one\n\ntwo\n");
    assert_eq!(w.bodies(), None);
    using(&mut w, "view.hideWhiteSpace", &[]);
    let all = w.bodies().unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].0 > 50.0 && all[0].1 > all[0].0);
    using(&mut w, "insert.header", &[]);
    assert_eq!(w.bodies(), None);
}

#[test]
fn ink_is_drawn_again_stroke_by_stroke() {
    let mut w = from("Text\n");
    let none: &[(String, String)] = &[];
    assert!(w.use_tool("draw.replay", none).is_err(), "no ink yet");
    w.pick_up("draw.stroke", &[("tool".into(), "pen".into())])
        .unwrap();
    drawn(&mut w, &[(100.0, 200.0), (300.0, 200.0)]);
    drawn(&mut w, &[(100.0, 300.0), (100.0, 400.0)]);
    w.put_down();
    using(&mut w, "draw.replay", &[]);
    assert!(w.replaying());
    let end = |ink: &[Trace]| *ink.last().unwrap().lines.last().unwrap().last().unwrap();
    let ink = w.replay(0.25).unwrap();
    assert_eq!(ink.len(), 1);
    let (x, y) = end(&ink);
    assert!(
        (x - 200.0).abs() < 3.0 && (y - 200.0).abs() < 1.0,
        "{x} {y}"
    );
    let ink = w.replay(0.75).unwrap();
    assert_eq!(ink.len(), 2);
    assert!((end(&ink).1 - 350.0).abs() < 20.0, "{ink:?}");
    assert!(w.replay(5.0).is_none());
    // The pages show no ink of their own meanwhile.
    let look = w.look();
    w.stop_replay();
    assert!(!w.replaying() && w.look() != look);
}

#[test]
fn a_long_page_is_drawn_in_parts() {
    // Web layout has the whole file on one page.
    let mut w = from(&"A line of the report to read.\n\n".repeat(2000));
    using(&mut w, "view.webLayout", &[]);
    let pages = w.pages();
    assert!(pages.len() == 1 && pages[0].1 > 20_000.0, "{pages:?}");
    let part = w.draw_part(0, 30_000.0, 100.0, 2.0).unwrap();
    assert_eq!((part.width, part.height), (1600, 200));
    assert!(part.rgba.chunks(4).any(|p| p[0] < 80), "it has its text");
    // The part under it goes on where this one ends.
    let both = w.draw_part(0, 30_000.0, 200.0, 2.0).unwrap();
    let next = w.draw_part(0, 30_100.0, 100.0, 2.0).unwrap();
    let joined = [part.rgba, next.rgba].concat();
    // So far down a long page the letters' soft edges are rounded a little
    // differently by each kind of processor. A seam, such as a row drawn
    // twice, turns dark dots light.
    let off = |other: &[u8]| {
        let far = both.rgba.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
        far.max().unwrap_or(0)
    };
    assert_eq!(both.rgba.len(), joined.len());
    assert!(off(&joined) <= 8, "a seam: {} off", off(&joined));
    let row = 1600 * 4;
    let mut slipped = joined.clone();
    slipped.copy_within(200 * row..399 * row, 201 * row);
    assert!(off(&slipped) > 100, "a slip of one row is noticed");
}
