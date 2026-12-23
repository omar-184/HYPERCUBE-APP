//! `hc office` for the text files that are read but not written: old Word
//! files (.doc, Word 97 to 2003), .docm, .dotx, .rtf, .odt and .txt. They
//! are shown, turned into PDF or text, or saved as a new .docx file. Old
//! Excel files are in `sheet_tools`.

use std::path::Path;

use hc_office::word::Word;
use hc_office::{kinds, legacy};
use hc_pdf::Document;

use crate::edit_tools::guard;

pub const HELP: &str = "\
Old Word files, .doc, and .docm, .dotx, .rtf, .odt and .txt (read only):
  hc office info IN.doc                      What the file holds
  hc office to-text IN.doc OUT.txt           Its text
  hc office to-pdf IN.doc OUT.pdf            Its pages
  hc office to-md IN.doc OUT.md              The file as Markdown
  hc convert IN.doc OUT.docx|OUT.pdf|OUT.txt|OUT.md
";

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8], input: &str) -> Result<String, String> {
    guard(out, &[input])?;
    hc_core::files::write(out, data).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

/// Whether the app reads this Word or text file but does not write its kind.
fn read_only(path: &str) -> bool {
    let path = Path::new(path);
    kinds::is_word(path) && kinds::saved_as(path).is_some()
}

fn markdown(path: &str) -> Result<String, String> {
    if legacy::is_doc(path) {
        return legacy::doc_markdown(&read(path)?).map_err(|e| format!("{path}: {e}\n"));
    }
    word(path)?
        .to_docx()
        .and_then(|b| hc_office::docx::Docx::open(&b))
        .map(|d| d.markdown())
        .map_err(|e| format!("{path}: {e}\n"))
}

fn word(path: &str) -> Result<Word, String> {
    Word::open(path, &read(path)?).map_err(|e| format!("{path}: {e}\n"))
}

/// Runs an `hc office ...` command on an old file; None for other files.
pub fn run(all: &[&str]) -> Option<Result<String, String>> {
    read_only(all.get(1)?).then(|| run_old(all))
}

fn run_old(all: &[&str]) -> Result<String, String> {
    match all {
        ["info", input] => {
            let md = markdown(input)?;
            let blocks = hc_office::markdown::units(&md).len();
            let tables = md.lines().filter(|l| l.starts_with("| ---")).count();
            Ok(format!(
                "{input}: Word or text file, read only here; {}, {}\n",
                crate::many(blocks, "block"),
                crate::many(tables, "table")
            ))
        }
        ["to-text", input, out] => {
            let md = markdown(input)?;
            let text = hc_office::docx::Docx::blank()
                .with_markdown(&md, None)
                .and_then(|b| hc_office::docx::Docx::open(&b))
                .map(|d| d.text())
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, text.as_bytes(), input)
        }
        ["to-md", input, out] => write(out, markdown(input)?.as_bytes(), input),
        ["to-pdf", input, out] => {
            let pdf = word(input)?
                .to_pdf()
                .map_err(|e| format!("{input}: {e}\n"))?;
            let said = write(out, &pdf, input)?;
            let doc = Document::from_bytes(pdf).map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!(
                "{} ({})\n",
                said.trim_end(),
                crate::many(doc.page_count(), "page")
            ))
        }
        ["to-docx", input, out] => {
            let bytes = word(input)?
                .to_docx()
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &bytes, input)
        }
        [cmd, input, ..] => Err(format!(
            "{input}: this kind of file is read only here (`{cmd}` is not offered); \
             save it as a new file first, like `hc convert {input} OUT.docx`\n\n{HELP}"
        )),
        _ => Err(HELP.to_string()),
    }
}

/// `hc convert` from an old file; None for other files.
pub fn convert(input: &str, out: &str) -> Option<Result<String, String>> {
    if !read_only(input) {
        return None;
    }
    let cmd = match ext(out).as_str() {
        "pdf" => "to-pdf",
        "txt" => "to-text",
        "md" | "markdown" => "to-md",
        "docx" => "to-docx",
        _ => return None,
    };
    Some(run_old(&[cmd, input, out]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str) -> String {
        format!(
            "{}/../hc-office/tests/data/{name}",
            env!("CARGO_MANIFEST_DIR")
        )
    }

    #[test]
    fn text_files_become_word_and_pdf() {
        let dir = std::env::temp_dir().join(format!("hc-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.rtf"), br"{\rtf1\ansi Hb {\b 12.0}\par}").unwrap();
        std::fs::write(p("b.txt"), "Hb 12.0\nالنتيجة طبيعية\n").unwrap();
        for input in ["a.rtf", "b.txt"] {
            for out in ["out.docx", "out.pdf", "out.md"] {
                convert(&p(input), &p(out)).unwrap().unwrap();
            }
            let md = std::fs::read_to_string(p("out.md")).unwrap();
            assert!(md.contains("12.0"), "{input}: {md}");
            for made in ["out.docx", "out.pdf", "out.md"] {
                std::fs::remove_file(p(made)).unwrap();
            }
        }
        assert!(convert(&p("a.docx"), &p("a.pdf")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_files_are_read_and_saved_as_new_ones() {
        let dir = std::env::temp_dir().join(format!("hc-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let doc = data("old-report.doc");

        assert!(run(&["info", &doc]).unwrap().unwrap().contains("read only"));
        convert(&doc, &p("r.docx")).unwrap().unwrap();
        let d = hc_office::docx::Docx::open(&std::fs::read(p("r.docx")).unwrap()).unwrap();
        assert!(d.text().contains("Signed: Dr. Omar"));
        convert(&doc, &p("r.txt")).unwrap().unwrap();
        assert!(
            std::fs::read_to_string(p("r.txt"))
                .unwrap()
                .contains("Signed")
        );

        let said = convert(&doc, &p("r.pdf")).unwrap().unwrap();
        assert!(said.contains(" page"), "{said}");

        // Nothing is written in the old formats.
        assert!(convert(&doc, &p("x.doc")).is_none());
        let err = run(&["replace", &doc, "a", "b", &p("x.doc")])
            .unwrap()
            .unwrap_err();
        assert!(err.contains("read only"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
