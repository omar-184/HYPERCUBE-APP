use super::*;

fn data(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

#[test]
fn old_formats_are_known_by_name() {
    assert_eq!(Old::of("a.DOC"), Some(Old::Doc));
    assert_eq!(Old::of("b.xls"), Some(Old::Xls));
    assert_eq!(Old::of("c.ppt"), None);
    assert_eq!(Old::of("d.docx"), None);
}

#[test]
fn not_a_compound_file_is_refused() {
    assert!(doc_markdown(b"hello").is_err());
    assert!(xls_workbook(b"hello").is_err());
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
