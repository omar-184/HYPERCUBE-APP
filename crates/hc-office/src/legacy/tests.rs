use super::*;

fn data(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

#[test]
fn old_formats_are_known_by_name() {
    assert_eq!(Old::of("a.DOC"), Some(Old::Doc));
    assert_eq!(Old::of("b.xls"), Some(Old::Xls));
    assert_eq!(Old::of("c.ppt"), Some(Old::Ppt));
    assert_eq!(Old::of("d.docx"), None);
}

#[test]
fn not_a_compound_file_is_refused() {
    assert!(doc_markdown(b"hello").is_err());
    assert!(xls_workbook(b"hello").is_err());
    assert!(ppt_slides(b"hello").is_err());
}

#[test]
fn word_97_text_and_tables_are_read() {
    let md = doc_markdown(&data("old-report.doc")).unwrap();
    assert!(md.contains("Signed: Dr. Omar"), "{md}");
    assert!(md.contains('|'), "table expected: {md}");
    assert!(
        md.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
        "Arabic: {md}"
    );
}

#[test]
fn excel_97_values_are_read() {
    let wb = xls_workbook(&data("old-lab.xls")).unwrap();
    assert!(!wb.sheets.is_empty());
    let saved = wb.to_xlsx().unwrap();
    let again = Workbook::open(&saved, "copy.xlsx").unwrap();
    assert_eq!(again.sheets.len(), wb.sheets.len());
    for (i, s) in wb.sheets.iter().enumerate() {
        for &(r, c) in s.cells.keys() {
            assert_eq!(
                again.shown(i, r, c),
                wb.shown(i, r, c),
                "{} {r} {c}",
                s.name
            );
        }
    }
}

#[test]
fn powerpoint_97_slide_text_is_read() {
    let (slides, size) = ppt_slides(&data("old-deck.ppt")).unwrap();
    assert!(slides.len() >= 2, "{slides:?}");
    assert!(!slides[0].title.is_empty(), "{slides:?}");
    assert!(size.0 > size.1);
    assert_eq!(ppt_canvases(&slides, size).len(), slides.len());
}

/// Makes the small .ppt fixture from a full one: only the two streams the
/// reader needs are kept. Run by hand with --ignored.
#[test]
#[ignore]
fn shrink_ppt() {
    use std::io::Write;
    let src = std::env::var("HC_PPT").unwrap();
    let bytes = std::fs::read(&src).unwrap();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/old-deck.ppt");
    let mut file = cfb::create(out).unwrap();
    for name in ["PowerPoint Document", "Current User"] {
        let s = stream(&bytes, &[name]).unwrap();
        let mut w = file.create_stream(format!("/{name}")).unwrap();
        w.write_all(&s).unwrap();
    }
}
