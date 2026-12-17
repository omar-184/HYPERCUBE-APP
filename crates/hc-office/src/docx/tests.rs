use super::*;

/// A small Word file made by hand: a styled heading, a red paragraph, a
/// list, a table, a picture paragraph and a bookmark between paragraphs.
fn sample() -> Vec<u8> {
    let mut pkg = Package::read(&Docx::blank().pkg.write().unwrap()).unwrap();
    let styles = format!(
        "<w:styles xmlns:w=\"{W}\"><w:style w:type=\"paragraph\" w:styleId=\"Titre1\"><w:name w:val=\"heading 1\"/></w:style></w:styles>"
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    let numbering = format!(
        "<w:numbering xmlns:w=\"{W}\"><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/></w:lvl></w:abstractNum><w:num w:numId=\"5\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>"
    );
    pkg.set("word/numbering.xml", numbering.into_bytes());
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p><w:p><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">Red </w:t></w:r><w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>words</w:t></w:r><w:r><w:t>*not* bold.</w:t></w:r></w:p><w:bookmarkStart w:id="0" w:name="mark"/><w:bookmarkEnd w:id="0"/><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>first</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>second</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblStyle w:val="Grid"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>Test</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Hb</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12.0</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"/></w:drawing></w:r></w:p><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>النتيجة طبيعية</w:t></w:r></w:p>"#;
    let doc = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"{W}\" xmlns:r=\"{R}\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1134\"/></w:sectPr></w:body></w:document>"
    );
    pkg.set("word/document.xml", doc.into_bytes());
    pkg.write().unwrap()
}

#[test]
fn shows_a_word_file_as_markdown() {
    let d = Docx::open(&sample()).unwrap();
    assert_eq!(
        d.markdown(),
        "# Report\n\nRed **words**\\*not\\* bold.\n\n- first\n- second\n\n| Test | Value |\n| --- | --- |\n| Hb | 12.0 |\n\n[[keep 1: picture]]\n\nالنتيجة طبيعية\n"
    );
    let text = d.text();
    assert!(
        text.starts_with("Report\nRed words*not* bold.\nfirst\nsecond\nTest\tValue\nHb\t12.0\n"),
        "{text}"
    );
    let (w, h, m) = d.page().unwrap();
    assert_eq!((w.round(), h.round(), m.round()), (595.0, 842.0, 57.0));
    // The Markdown reads back to the same blocks the pages show.
    let kinds = markdown::blocks(&d.markdown()).len();
    assert_eq!(kinds, 7);
}

#[test]
fn unchanged_blocks_are_written_back_exactly() {
    let original = sample();
    let d = Docx::open(&original).unwrap();
    let md = d
        .markdown()
        .replace("second", "second, changed")
        .replace("12.0", "11.5");
    let md = md.replace(
        "# Report\n",
        "# Report\n\n## نتائج جديدة\n\n1. one\n2. two\n",
    );
    let out = Docx::open(&d.with_markdown(&md, None).unwrap()).unwrap();
    let xml = &out.xml;
    // Kept byte for byte: the red paragraph, the bookmark, the picture.
    assert!(xml.contains(
        r#"<w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">Red </w:t></w:r>"#
    ));
    assert!(xml.contains(r#"<w:bookmarkStart w:id="0" w:name="mark"/>"#));
    assert!(xml.contains("<w:drawing>"));
    // The changed item keeps its list; the changed table keeps its style.
    assert!(xml.contains("<w:numId w:val=\"5\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">second, changed</w:t>"), "{xml}");
    assert!(xml.contains("<w:tblStyle w:val=\"Grid\"/>"));
    // New heading uses the file's own heading style; Arabic reads right
    // to left; a numbered list is added to the numbering part.
    assert!(xml.contains("<w:pStyle w:val=\"Titre1\"/>"));
    assert!(
        xml.contains("<w:pStyle w:val=\"Heading2\"/><w:bidi/>"),
        "{xml}"
    );
    assert!(
        xml.contains(
            "<w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space=\"preserve\">نتائج جديدة"
        ),
        "{xml}"
    );
    assert!(
        out.pkg
            .text("word/styles.xml")
            .unwrap()
            .contains("heading 2")
    );
    assert!(
        out.pkg
            .text("word/numbering.xml")
            .unwrap()
            .contains("decimal")
    );
    // Reading the result gives back the edited text.
    let again = out.markdown();
    assert!(
        again.contains("## نتائج جديدة\n\n1. one\n1. two"),
        "{again}"
    );
    assert!(again.contains("- second, changed") && again.contains("| Hb | 11.5 |"));
    // Saving with no change gives the same body.
    let same = Docx::open(&d.with_markdown(&d.markdown(), None).unwrap()).unwrap();
    assert_eq!(same.xml, d.xml);
}

#[test]
fn new_files_take_links_pictures_and_tables() {
    let dir = std::env::temp_dir().join(format!("hc-docx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A 2x1 PNG.
    let png: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0,
        0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0,
    ];
    std::fs::write(dir.join("p.png"), png).unwrap();
    let md = "# Title\n\nSee [the site](https://example.com) and **bold**.\n\n![logo](p.png)\n\n| A | B |\n| - | - |\n| 1 | 2 |\n";
    let bytes = Docx::blank().with_markdown(md, Some(&dir)).unwrap();
    let d = Docx::open(&bytes).unwrap();
    assert!(d.xml.contains("<w:hyperlink r:id="));
    assert!(d.xml.contains("<wp:extent cx=\"19050\" cy=\"9525\"/>"));
    assert!(d.pkg.get("word/media/hc_picture1001.png").is_some());
    assert!(
        d.pkg
            .text("[Content_Types].xml")
            .unwrap()
            .contains("Extension=\"png\"")
    );
    assert!(d.xml.contains("xmlns:wp="));
    let again = d.markdown();
    assert!(again.starts_with("# Title\n\nSee [the site](https://example.com) and **bold**.\n\n[[keep 1: picture]]\n\n| A | B |"), "{again}");
    let blocks = d.blocks(Some(&dir.join("media")));
    assert!(blocks.iter().any(
        |b| matches!(b, Block::Picture { source, .. } if source.ends_with("hc_picture1001.png"))
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn markdown_marks_are_kept_as_text() {
    let spans = [
        Span::plain("1. not a list # and * stars"),
        Span {
            text: " bold ".into(),
            bold: true,
            ..Span::default()
        },
    ];
    let md = guard_start(spans_markdown(&spans));
    assert_eq!(md, "1\\. not a list \\# and \\* stars **bold** ");
    let back = markdown::blocks(&md);
    let Block::Paragraph { spans, .. } = &back[0] else {
        panic!("{back:?}")
    };
    assert_eq!(
        hc_core::flow::text_of(spans),
        "1. not a list # and * stars bold"
    );
}

#[test]
fn alignment_keeps_order() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let steps = align(&s(&["a", "b", "c", "d"]), &s(&["a", "x", "c", "d", "e"]));
    assert_eq!(
        steps,
        vec![
            Step::Same(0, 0),
            Step::New(1),
            Step::Old(1),
            Step::Same(2, 2),
            Step::Same(3, 3),
            Step::New(4)
        ]
    );
}

#[test]
fn changed_paragraphs_keep_each_runs_look() {
    let d = Docx::open(&sample()).unwrap();
    let md = d.markdown().replace(
        "Red **words**\\*not\\* bold.",
        "Very red **words**\\*not\\* bold at all.",
    );
    let out = Docx::open(&d.with_markdown(&md, None).unwrap()).unwrap();
    let xml = &out.xml;
    // A word added at the start takes the red of the old first run.
    assert!(
        xml.contains(r#"<w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">Very red </w:t></w:r>"#),
        "{xml}"
    );
    // Bold red stays bold red.
    assert!(
        xml.contains(r#"<w:rPr><w:b/><w:bCs/><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">words</w:t>"#),
        "{xml}"
    );
    // Text added after plain text is plain.
    assert!(
        xml.contains(r#"<w:r><w:t xml:space="preserve">*not* bold at all.</w:t></w:r>"#),
        "{xml}"
    );
    assert!(
        out.markdown()
            .contains("Very red **words**\\*not\\* bold at all.")
    );
}
