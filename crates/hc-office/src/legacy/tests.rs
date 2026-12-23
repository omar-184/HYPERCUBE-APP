use super::*;

fn data(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

#[test]
fn old_word_files_are_known_by_name() {
    assert!(is_doc("a.DOC"));
    assert!(!is_doc("d.docx") && !is_doc("b.xls"));
}

#[test]
fn not_a_compound_file_is_refused() {
    assert!(doc_markdown(b"hello").is_err());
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
