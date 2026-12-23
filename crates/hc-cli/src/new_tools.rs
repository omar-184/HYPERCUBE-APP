//! `hc new`: blank files to start from, the same ones Home's New makes.

use std::path::Path;

use hc_office::new::{Kind, blank};

pub const HELP: &str = "\
New files (blank, like Home's New in the app):
  hc new word|excel|powerpoint|markdown|pdf OUT [--rtl]
                                             A blank Word document (A4), Excel
                                             workbook, PowerPoint presentation
                                             (16:9, one title slide), Markdown note
                                             or PDF (one A4 page); --rtl reads right
                                             to left (not for PDF)
";

/// The bytes of a blank file: `kind` is `pdf` or an office kind.
pub fn bytes(kind: &str, rtl: bool) -> Result<Vec<u8>, String> {
    if kind.eq_ignore_ascii_case("pdf") {
        let a4 = hc_pdf::PageSize {
            width: 595.28,
            height: 841.89,
        };
        return hc_pdf::Document::blank(&[a4])
            .and_then(|d| d.to_bytes())
            .map_err(|e| format!("{e}\n"));
    }
    let kind = Kind::parse(kind).ok_or_else(|| format!("unknown kind `{kind}`\n\n{HELP}"))?;
    blank(kind, rtl).map_err(|e| format!("{e}\n"))
}

pub fn run(args: &[String]) -> Result<String, String> {
    let rtl = args.iter().any(|a| a == "--rtl");
    let rest: Vec<&String> = args.iter().filter(|a| *a != "--rtl").collect();
    let [kind, out] = rest.as_slice() else {
        return Err(format!("usage:\n{HELP}"));
    };
    if Path::new(out.as_str()).exists() {
        return Err(format!("{out} is already there; pick another name\n"));
    }
    let data = bytes(kind, rtl)?;
    hc_core::files::write(out.as_str(), &data).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn makes_every_kind_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("hc-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, name) in [
            ("word", "a.docx"),
            ("excel", "a.xlsx"),
            ("powerpoint", "a.pptx"),
            ("markdown", "a.md"),
            ("pdf", "a.pdf"),
        ] {
            let out = dir.join(name).to_string_lossy().to_string();
            assert_eq!(run(&args(&[kind, &out])).unwrap(), format!("wrote {out}\n"));
            assert!(
                run(&args(&[kind, &out]))
                    .unwrap_err()
                    .contains("already there")
            );
        }
        let pdf = hc_pdf::Document::open(&dir.join("a.pdf")).unwrap();
        assert_eq!(pdf.page_count(), 1);
        let rtl = dir.join("r.xlsx").to_string_lossy().to_string();
        run(&args(&["excel", &rtl, "--rtl"])).unwrap();
        let bytes = std::fs::read(&rtl).unwrap();
        let b = hc_office::book::Book::open("r.xlsx", &bytes, None).unwrap();
        assert!(b.view().rtl);
        assert!(run(&args(&["video", "x.mp4"])).is_err());
        assert!(run(&args(&["word"])).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
