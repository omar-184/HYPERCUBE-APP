use super::*;

const DECK: &[u8] = include_bytes!("../../tests/data/deck.pptx");
const DECK_LO: &[u8] = include_bytes!("../../tests/data/deck-libreoffice.pptx");
const DECK_PANDOC: &[u8] = include_bytes!("../../tests/data/deck-pandoc.pptx");

fn english(k: Kept) -> String {
    k.english().to_string()
}

fn texts_of(c: &Canvas) -> Vec<String> {
    c.items
        .iter()
        .filter_map(|i| match i {
            Item::Text { paras, .. } => Some(
                paras
                    .iter()
                    .map(|p| {
                        p.runs
                            .iter()
                            .map(|r| r.span.text.as_str())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("|"),
            ),
            _ => None,
        })
        .filter(|t| !t.is_empty())
        .collect()
}

#[test]
fn slides_open_with_text_notes_and_size() {
    for bytes in [DECK, DECK_LO] {
        let p = Presentation::open(bytes).unwrap();
        assert_eq!(p.count(), 4);
        assert_eq!(p.size(), (720.0, 540.0));
        assert_eq!(p.title(0), "Lab results");
        assert_eq!(p.title(2), "Picture and Arabic");
        let t = p.texts(1);
        assert_eq!(t[0].role, Role::Title);
        assert_eq!(t[1].role, Role::Body);
        assert_eq!(
            t[1].text,
            "Haemoglobin 12.5 g/dL\nBelow range\nGlucose normal"
        );
        assert_eq!(p.notes(1), "Speaker note here");
        let all = p.text();
        assert!(all.contains("--- 4 ---\nChart and table\n"), "{all}");
        assert!(all.contains("Na\n140\n"), "{all}");
        assert!(all.contains("النتيجة طبيعية"), "{all}");
    }
    let p = Presentation::open(DECK_PANDOC).unwrap();
    assert!(p.count() >= 2);
    assert!(p.text().contains("Hello world"), "{}", p.text());
}

#[test]
fn slides_draw_with_their_layouts_styles_and_kept_things() {
    let p = Presentation::open(DECK).unwrap();
    // Title slide: centred title from the layout's place.
    let c = p.canvas(0, &english);
    assert_eq!(c.background, Some([255, 255, 255]));
    let title = c
        .items
        .iter()
        .find_map(|i| match i {
            Item::Text { rect, paras, .. }
                if !paras.is_empty()
                    && paras[0]
                        .runs
                        .first()
                        .is_some_and(|r| r.span.text == "Lab results") =>
            {
                Some((rect, paras[0].clone()))
            }
            _ => None,
        })
        .unwrap();
    assert!(title.0[0] > 0.0 && title.0[2] > 300.0, "{:?}", title.0);
    assert_eq!(title.1.align, TextAlign::Center);
    assert_eq!(title.1.runs[0].size, 44.0);
    // Body: bullets, levels, bold red run.
    let c = p.canvas(1, &english);
    let body = c
        .items
        .iter()
        .find_map(|i| match i {
            Item::Text { paras, .. } if paras.len() == 3 => Some(paras.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(body[0].bullet.as_deref(), Some("•"));
    assert!(body[1].indent > body[0].indent);
    assert!(body[1].runs[0].size < body[0].runs[0].size);
    let normal = &body[2].runs[1];
    assert!(normal.span.bold);
    assert_eq!(normal.color, [0xC0, 0, 0]);
    // Picture, Arabic box set to the right, filled shape with white text.
    let c = p.canvas(2, &english);
    assert!(
        c.items
            .iter()
            .any(|i| matches!(i, Item::Picture { data, .. } if data.starts_with(b"\x89PNG")))
    );
    let arabic = c
        .items
        .iter()
        .find_map(|i| match i {
            Item::Text { paras, .. }
                if paras.first().is_some_and(|p| {
                    p.runs
                        .first()
                        .is_some_and(|r| r.span.text.contains("النتيجة"))
                }) =>
            {
                Some(paras[0].clone())
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(arabic.align, TextAlign::Right);
    let boxed = c
        .items
        .iter()
        .find_map(|i| match i {
            Item::Text {
                fill: Some(f),
                paras,
                ..
            } if !paras.is_empty() => Some((*f, paras[0].runs[0].color)),
            _ => None,
        })
        .unwrap();
    assert_eq!(boxed, ([0xFF, 0xCC, 0x00], [255, 255, 255]));
    // The chart is drawn (bars, from the values kept in the file); the
    // table cell by cell.
    let c = p.canvas(3, &english);
    assert!(
        !c.items
            .iter()
            .any(|i| matches!(i, Item::Placeholder { label, .. } if label == "Chart"))
    );
    assert!(
        c.items
            .iter()
            .filter(|i| matches!(i, Item::Shape { fill: Some(_), .. }))
            .count()
            >= 3
    );
    let texts = texts_of(&c);
    for want in ["Test", "Value", "Na", "140"] {
        assert!(texts.iter().any(|t| t == want), "{texts:?}");
    }
    // Every deck draws to a PDF with one page per slide.
    for bytes in [DECK, DECK_LO, DECK_PANDOC] {
        let p = Presentation::open(bytes).unwrap();
        let doc = hc_pdf::Document::draw_canvases(&p.canvases(&english)).unwrap();
        assert_eq!(doc.page_count(), p.count());
    }
}

#[test]
fn text_edits_keep_untouched_paragraphs_exactly() {
    let mut p = Presentation::open(DECK).unwrap();
    let body = p.texts(1)[1].clone();
    let old_xml = p.package.text(&p.slides[1].part).unwrap();
    let red = "<a:r><a:rPr b=\"1\"><a:solidFill><a:srgbClr val=\"C00000\"/></a:solidFill></a:rPr><a:t>normal</a:t></a:r>";
    assert!(old_xml.contains(red));
    p.set_text(
        1,
        body.id,
        "Haemoglobin 11.0 g/dL\nBelow range\nGlucose normal\nسكر 5.3 & <ok>",
    )
    .unwrap();
    let back = Presentation::open(&p.to_pptx().unwrap()).unwrap();
    assert_eq!(
        back.texts(1)[1].text,
        "Haemoglobin 11.0 g/dL\nBelow range\nGlucose normal\nسكر 5.3 & <ok>"
    );
    let xml = back.package.text(&back.slides[1].part).unwrap();
    assert!(xml.contains(red), "unchanged run kept: {xml}");
    assert!(
        xml.contains("<a:pPr lvl=\"1\"/><a:r><a:t>Below range"),
        "{xml}"
    );
    // A title set to two lines and an empty line.
    let title = back.texts(1)[0].id;
    let mut back = back;
    back.set_text(1, title, "New\n\nTitle").unwrap();
    assert_eq!(back.texts(1)[0].text, "New\n\nTitle");
    assert!(back.set_text(1, 999, "x").is_err());
}

#[test]
fn slides_are_added_copied_moved_hidden_and_deleted() {
    let mut p = Presentation::open(DECK).unwrap();
    let new = p.add_slide(1).unwrap();
    assert_eq!(new, 2);
    assert_eq!(p.count(), 5);
    let boxes = p.texts(2);
    assert_eq!(
        boxes.iter().map(|b| b.role).collect::<Vec<_>>(),
        [Role::Title, Role::Body]
    );
    p.set_text(2, boxes[0].id, "Added").unwrap();
    let copy = p.duplicate(0).unwrap();
    assert_eq!(copy, 1);
    assert_eq!(p.title(1), "Lab results");
    p.move_slide(1, 5).unwrap();
    p.set_hidden(0, true).unwrap();
    p.delete(4).unwrap(); // "Chart and table"
    let bytes = p.to_pptx().unwrap();
    let back = Presentation::open(&bytes).unwrap();
    let titles: Vec<String> = (0..back.count()).map(|i| back.title(i)).collect();
    assert_eq!(
        titles,
        [
            "Lab results",
            "Findings",
            "Added",
            "Picture and Arabic",
            "Lab results"
        ]
    );
    assert!(back.hidden(0) && !back.hidden(1));
    // The added slide draws from its layout.
    let c = back.canvas(2, &english);
    assert!(texts_of(&c).contains(&"Added".to_string()));
    // Notes went with the copy? No: copies leave notes behind.
    assert_eq!(back.notes(1), "Speaker note here");
    assert_eq!(back.notes(4), "");
    // The deleted slide's part and the chart part's slide are gone, the
    // package still lists only parts it has.
    let pkg = Package::read(&bytes).unwrap();
    let types = pkg.text("[Content_Types].xml").unwrap();
    for part in pkg.names().filter(|n| n.starts_with("ppt/slides/slide")) {
        assert!(types.contains(&format!("/{part}\"")), "{part}");
    }
    assert!(
        pkg.text("docProps/app.xml")
            .unwrap()
            .contains("<Slides>5</Slides>")
    );
    let mut one = Presentation::open(DECK).unwrap();
    for _ in 0..3 {
        one.delete(0).unwrap();
    }
    assert!(one.delete(0).is_err());
}

#[test]
fn colours_and_numbers() {
    assert_eq!(auto_number("arabicPeriod", 3), "3.");
    assert_eq!(auto_number("alphaUcParenR", 2), "B)");
    assert_eq!(auto_number("romanLcPeriod", 4), "iv.");
    let (h, s, l) = to_hsl([79, 129, 189]);
    assert_eq!(from_hsl(h, s, l), [79, 129, 189]);
    assert_eq!(
        relative("ppt/slides/slide9.xml", "ppt/slideLayouts/slideLayout2.xml"),
        "../slideLayouts/slideLayout2.xml"
    );
}

/// Writes the test decks' slides to PDFs to look at:
/// `cargo test -p hc-office -- --ignored slides_dump`.
#[test]
#[ignore]
fn slides_dump() {
    std::fs::create_dir_all("/tmp/pp/out").unwrap();
    for (name, bytes) in [("deck", DECK), ("lo", DECK_LO), ("pandoc", DECK_PANDOC)] {
        let p = Presentation::open(bytes).unwrap();
        let doc = hc_pdf::Document::draw_canvases(&p.canvases(&english)).unwrap();
        doc.save(std::path::Path::new(&format!("/tmp/pp/out/{name}.pdf")))
            .unwrap();
    }
}

#[test]
fn pictures_are_added_in_the_middle_of_a_slide() {
    let mut png = Vec::new();
    image::RgbImage::from_pixel(300, 100, image::Rgb([20, 120, 220]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    for deck in [DECK, DECK_LO, DECK_PANDOC] {
        let mut p = Presentation::open(deck).unwrap();
        let (sw, sh) = p.size();
        let id = p.add_picture(0, &png, "Logo & mark").unwrap();
        let fresh = p.add_slide(0).unwrap();
        p.add_picture(fresh, &png, "second").unwrap();
        assert!(p.add_picture(0, b"not a picture", "x").is_err());
        let bytes = p.to_pptx().unwrap();
        let back = Presentation::open(&bytes).unwrap();
        for i in [0, fresh] {
            let c = back.canvas(i, &english);
            let rect = c
                .items
                .iter()
                .find_map(|it| match it {
                    Item::Picture { rect, .. } if (rect[2] - sw * 2.0 / 3.0).abs() < 1.0 => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no added picture on slide {i}"));
            assert!((rect[0] - sw / 6.0).abs() < 1.0, "{rect:?}");
            assert!((rect[3] - sw * 2.0 / 9.0).abs() < 1.0 && rect[1] > 0.0 && rect[1] < sh);
        }
        let pkg = Package::read(&bytes).unwrap();
        let slide = pkg.text("ppt/slides/slide1.xml").unwrap();
        assert!(slide.contains(&format!("id=\"{id}\"")) && slide.contains("Logo &amp; mark"));
        assert!(
            pkg.text("[Content_Types].xml")
                .unwrap()
                .contains("Extension=\"png\"")
        );
    }
}

#[test]
fn pictures_move_and_keep_everything_else() {
    let mut p = Presentation::open(DECK).unwrap();
    let png = {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 0, 0]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    let id = p.add_picture(1, &png, "red").unwrap();
    let before = p.slide_xml(1).unwrap();
    let pics = p.pictures(1);
    let pic = pics.iter().find(|q| q.id == id).unwrap();
    assert_eq!(pic.name, "red");
    assert!((pic.rect[2] / pic.rect[3] - 2.0).abs() < 0.01);
    p.place_picture(1, id, [10.0, 20.0, 100.0, 50.0]).unwrap();
    let moved = p.pictures(1).into_iter().find(|q| q.id == id).unwrap();
    assert_eq!(moved.rect, [10.0, 20.0, 100.0, 50.0]);
    // Only the two numbers' elements changed.
    let after = p.slide_xml(1).unwrap();
    let (a, b) = (
        before.find("<a:off").unwrap(),
        after.find("<a:off").unwrap(),
    );
    assert_eq!(before[..a], after[..b]);
    assert!(p.place_picture(1, id, [0.0, 0.0, 0.0, 5.0]).is_err());
    assert!(p.place_picture(1, 9999, [0.0, 0.0, 5.0, 5.0]).is_err());
    // It survives saving.
    let back = Presentation::open(&p.to_pptx().unwrap()).unwrap();
    assert!(
        back.pictures(1)
            .iter()
            .any(|q| q.rect == [10.0, 20.0, 100.0, 50.0])
    );
}
