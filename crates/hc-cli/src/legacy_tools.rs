//! `hc office` for old Office files (.doc, .xls, .ppt, Office 97 to 2003):
//! read only. They are shown, turned into PDF or text, or saved as a new
//! .docx or .xlsx file; nothing is written in the old formats.

use std::path::Path;

use hc_office::legacy::{self, Old};
use hc_office::sheet::Workbook;
use hc_pdf::Document;

use crate::edit_tools::guard;

pub const HELP: &str = "\
Old Office files, .doc, .xls and .ppt (read only):
  hc office info IN.doc|IN.xls|IN.ppt        What the file holds
  hc office to-text IN OUT.txt               Its text
  hc office to-pdf IN OUT.pdf                Its pages, sheets or slides
  hc office to-md IN.doc OUT.md              A Word file as Markdown
  hc office to-csv IN.xls [SHEET] OUT.csv    One sheet as CSV
  hc convert IN.doc OUT.docx|OUT.pdf|OUT.txt|OUT.md
  hc convert IN.xls OUT.xlsx|OUT.csv|OUT.pdf|OUT.txt
  hc convert IN.ppt OUT.pdf|OUT.txt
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
    std::fs::write(out, data).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

fn save_pdf(doc: hc_pdf::Result<Document>, out: &str, input: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let doc = doc.map_err(|e| format!("{input}: {e}\n"))?;
    doc.save(Path::new(out))
        .map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out} ({} pages)\n", doc.page_count()))
}

fn word(path: &str) -> Result<String, String> {
    legacy::doc_markdown(&read(path)?).map_err(|e| format!("{path}: {e}\n"))
}

fn workbook(path: &str) -> Result<Workbook, String> {
    legacy::xls_workbook(&read(path)?).map_err(|e| format!("{path}: {e}\n"))
}

fn slides(path: &str) -> Result<(Vec<legacy::OldSlide>, (f32, f32)), String> {
    legacy::ppt_slides(&read(path)?).map_err(|e| format!("{path}: {e}\n"))
}

fn slides_text(list: &[legacy::OldSlide]) -> String {
    let mut out = String::new();
    for (i, s) in list.iter().enumerate() {
        out.push_str(&format!("# {} {}\n", i + 1, s.title));
        for p in &s.body {
            out.push_str(p);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// Runs an `hc office ...` command on an old file; None for other files.
pub fn run(all: &[&str]) -> Option<Result<String, String>> {
    let input = *all.get(1)?;
    let old = Old::of(input)?;
    Some(run_old(all, old))
}

fn run_old(all: &[&str], old: Old) -> Result<String, String> {
    match (all, old) {
        (["info", input], Old::Doc) => {
            let md = word(input)?;
            let blocks = hc_office::markdown::units(&md).len();
            let tables = md.lines().filter(|l| l.starts_with("| ---")).count();
            Ok(format!(
                "{input}: old Word file, read only; {blocks} blocks, {tables} tables\n"
            ))
        }
        (["info", input], Old::Xls) => {
            let wb = workbook(input)?;
            let mut out = format!("{input}: old Excel file, read only\n");
            for s in &wb.sheets {
                let (r, c) = s.size();
                out.push_str(&format!("  {}: {r} rows, {c} columns\n", s.name));
            }
            Ok(out)
        }
        (["info", input], Old::Ppt) => {
            let (list, (w, h)) = slides(input)?;
            let mut out = format!(
                "{input}: old PowerPoint file, read only; {} slides, {:.0} x {:.0} mm\n",
                list.len(),
                w / 72.0 * 25.4,
                h / 72.0 * 25.4
            );
            for (i, s) in list.iter().enumerate() {
                out.push_str(&format!("  {}: {}\n", i + 1, s.title));
            }
            Ok(out)
        }
        (["to-text", input, out], Old::Doc) => {
            let md = word(input)?;
            let text = hc_office::docx::Docx::blank()
                .with_markdown(&md, None)
                .and_then(|b| hc_office::docx::Docx::open(&b))
                .map(|d| d.text())
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, text.as_bytes(), input)
        }
        (["to-text", input, out], Old::Xls) => write(
            out,
            hc_office::convert::workbook_text(&workbook(input)?).as_bytes(),
            input,
        ),
        (["to-text", input, out], Old::Ppt) => {
            write(out, slides_text(&slides(input)?.0).as_bytes(), input)
        }
        (["to-md", input, out], Old::Doc) => write(out, word(input)?.as_bytes(), input),
        (["to-pdf", input, out], Old::Doc) => save_pdf(
            hc_office::convert::markdown_to_pdf(&word(input)?, None),
            out,
            input,
        ),
        (["to-pdf", input, out], Old::Xls) => save_pdf(
            hc_office::convert::workbook_to_pdf(&workbook(input)?),
            out,
            input,
        ),
        (["to-pdf", input, out], Old::Ppt) => {
            let (list, size) = slides(input)?;
            save_pdf(
                Document::draw_canvases(&legacy::ppt_canvases(&list, size)),
                out,
                input,
            )
        }
        (["to-csv", input, out], Old::Xls) => csv(input, None, out),
        (["to-csv", input, sheet, out], Old::Xls) => csv(input, Some(sheet), out),
        (["to-docx", input, out], Old::Doc) => {
            let bytes = hc_office::docx::Docx::blank()
                .with_markdown(&word(input)?, None)
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &bytes, input)
        }
        (["to-xlsx", input, out], Old::Xls) => {
            let bytes = workbook(input)?
                .to_xlsx()
                .map_err(|e| format!("{out}: {e}\n"))?;
            write(out, &bytes, input)
        }
        ([cmd, input, ..], _) => Err(format!(
            "{input}: old Office files are read only here (`{cmd}` is not offered); \
             save it as a new file first, like `hc convert {input} {}`\n\n{HELP}",
            match old {
                Old::Doc => "OUT.docx",
                Old::Xls => "OUT.xlsx",
                Old::Ppt => "OUT.pdf",
            }
        )),
        _ => Err(HELP.to_string()),
    }
}

fn csv(input: &str, sheet: Option<&str>, out: &str) -> Result<String, String> {
    let wb = workbook(input)?;
    let i = match sheet {
        None => 0,
        Some(name) => wb
            .sheet_index(name)
            .ok_or_else(|| format!("{input}: no sheet named {name}\n"))?,
    };
    let delim = if ext(out) == "tsv" { '\t' } else { ',' };
    write(out, &wb.to_csv(i, delim, true), input)
}

/// `hc convert` from an old file; None for other files.
pub fn convert(input: &str, out: &str) -> Option<Result<String, String>> {
    let old = Old::of(input)?;
    let cmd = match (old, ext(out).as_str()) {
        (_, "pdf") => "to-pdf",
        (_, "txt") => "to-text",
        (Old::Doc, "md" | "markdown") => "to-md",
        (Old::Doc, "docx") => "to-docx",
        (Old::Xls, "xlsx") => "to-xlsx",
        (Old::Xls, "csv" | "tsv") => "to-csv",
        _ => return None,
    };
    Some(run_old(&[cmd, input, out], old))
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
    fn old_files_are_read_and_saved_as_new_ones() {
        let dir = std::env::temp_dir().join(format!("hc-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (doc, xls, ppt) = (
            data("old-report.doc"),
            data("old-lab.xls"),
            data("old-deck.ppt"),
        );

        assert!(
            run(&["info", &doc])
                .unwrap()
                .unwrap()
                .contains("old Word file")
        );
        assert!(run(&["info", &xls]).unwrap().unwrap().contains("rows"));
        assert!(run(&["info", &ppt]).unwrap().unwrap().contains("slides"));

        convert(&doc, &p("r.docx")).unwrap().unwrap();
        let d = hc_office::docx::Docx::open(&std::fs::read(p("r.docx")).unwrap()).unwrap();
        assert!(d.text().contains("Signed: Dr. Omar"));
        convert(&doc, &p("r.txt")).unwrap().unwrap();
        assert!(
            std::fs::read_to_string(p("r.txt"))
                .unwrap()
                .contains("Signed")
        );

        convert(&xls, &p("l.xlsx")).unwrap().unwrap();
        convert(&xls, &p("l.csv")).unwrap().unwrap();
        assert!(!std::fs::read(p("l.csv")).unwrap().is_empty());

        convert(&ppt, &p("d.txt")).unwrap().unwrap();
        assert!(
            std::fs::read_to_string(p("d.txt"))
                .unwrap()
                .starts_with("# 1 ")
        );

        // Nothing is written in the old formats.
        assert!(convert(&doc, &p("x.doc")).is_none());
        let err = run(&["cell", &xls, "A1", "5", &p("x.xls")])
            .unwrap()
            .unwrap_err();
        assert!(err.contains("read only"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
