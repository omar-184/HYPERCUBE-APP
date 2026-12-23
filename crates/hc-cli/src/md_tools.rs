//! `hc md`: Markdown files to web pages and PDFs, and their outline.

use std::path::Path;

use hc_office::markdown;

use crate::edit_tools::guard;

pub const HELP: &str = "\
Markdown tools (nothing overwrites IN):
  hc md render IN.md OUT.html|OUT.pdf   A web page or an A4 PDF of the file
  hc md toc IN.md                       The headings, indented by level
  hc convert IN.md OUT.html|OUT.pdf     Same as hc md render
";

fn is_md(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "md" | "markdown"
        )
    })
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read(path)
        .map(|b| hc_core::text::decode(&b).into_owned())
        .map_err(|e| format!("{path}: {e}\n"))
}

/// Writes a Markdown file as a web page or a PDF, by `out`'s extension.
pub fn render(input: &str, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let md = read(input)?;
    let ext = Path::new(out)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => {
            let title = Path::new(input)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            hc_core::files::write(out, markdown::to_html(&md, &title))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("wrote {out}\n"))
        }
        "pdf" => {
            let doc = hc_office::convert::markdown_to_pdf(&md, Path::new(input).parent())
                .map_err(|e| format!("{input}: {e}\n"))?;
            doc.save(Path::new(out))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!(
                "wrote {out} ({})\n{}",
                crate::many(doc.page_count(), "page"),
                crate::missing_note(&doc)
            ))
        }
        _ => Err(format!("{out}: the result must end in .html or .pdf\n")),
    }
}

/// Runs `hc md ...`.
pub fn run(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    match all.as_slice() {
        ["render", input, out] => render(input, out),
        ["toc", input] => {
            let text = markdown::outline_text(&read(input)?);
            if text.is_empty() {
                Ok(format!("{input} has no headings\n"))
            } else {
                Ok(text)
            }
        }
        _ => Err(format!("wrong arguments for `hc md`\n\n{HELP}")),
    }
}

/// `hc convert IN.md OUT`; `None` when IN is not Markdown.
pub fn convert(args: &[String]) -> Option<Result<String, String>> {
    let [input, out] = args else { return None };
    is_md(input).then(|| render(input, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_pdf::Document;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn markdown_becomes_a_page_and_a_pdf() {
        let dir = std::env::temp_dir().join(format!("hc-md-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let md = dir.join("notes.md");
        std::fs::write(
            &md,
            "# Report\n\nHaemoglobin **12.0** g/dL.\n\n## الخلاصة\n\nالنتيجة طبيعية 12.0 g/dL.\n\n\
             | Test | Value |\n| --- | --- |\n| Hb | 12.0 |\n",
        )
        .unwrap();
        let md = md.to_string_lossy().into_owned();
        let html = dir.join("notes.html").to_string_lossy().into_owned();
        let pdf = dir.join("notes.pdf").to_string_lossy().into_owned();

        assert_eq!(run(&args(&["toc", &md])).unwrap(), "Report\n  الخلاصة\n");
        run(&args(&["render", &md, &html])).unwrap();
        assert!(
            std::fs::read_to_string(&html)
                .unwrap()
                .contains("<h2 dir=\"auto\">الخلاصة</h2>")
        );
        let said = convert(&args(&[&md, &pdf])).unwrap().unwrap();
        assert!(said.contains("1 page"), "{said}");
        let text = Document::open(Path::new(&pdf))
            .unwrap()
            .page_text(1)
            .unwrap();
        assert!(text.contains("Haemoglobin"), "{text}");
        assert!(text.contains("Hb"), "{text}");
        assert!(run(&args(&["render", &md, &md])).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
