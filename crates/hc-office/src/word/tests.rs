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
