//! `hc office`: Word files shown, converted and edited through Markdown;
//! spreadsheets in `sheet_tools`, presentations in `slide_tools`.

use std::path::Path;

use hc_office::docx::Docx;

use crate::edit_tools::guard;

pub const HELP: &str = "\
Office tools (nothing overwrites IN):
  hc office info IN.docx                    Paragraphs, tables and kept items
  hc office to-text IN.docx OUT.txt         The text, a paragraph a line
  hc office to-md IN.docx OUT.md            The file as editable Markdown
  hc office to-pdf IN.docx OUT.pdf          Pages, at the file's paper size
  hc office edit IN.docx EDITED.md OUT.docx Write the Markdown back; what did
                                            not change is kept exactly
  hc office new IN.md OUT.docx              A new Word file from Markdown
  hc office add-table IN.docx ROWS COLS OUT.docx
                                            An empty table at the end
  hc office add-picture IN.docx PICTURE OUT.docx
                                            A picture (PNG, JPEG, GIF) at the end
  hc convert IN.docx OUT.pdf|OUT.txt|OUT.md, hc convert IN.md OUT.docx
";

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(path: &str) -> Result<Docx, String> {
    if ext(path) != "docx" {
        return Err(format!(
            "{path}: this kind of file cannot be opened here; see `hc office`\n"
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    Docx::open(&bytes).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8], inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    hc_core::files::write(out, data).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

/// Runs `hc office ...`.
pub fn run(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(done) = crate::all_tools::run(&all) {
        return done;
    }
    if let Some(done) = crate::legacy_tools::run(&all) {
        return done;
    }
    if let Some(done) = crate::slide_tools::run(&all) {
        return done;
    }
    if let Some(done) = crate::excel_tools::run(&all) {
        return done;
    }
    if let Some(done) = crate::word_tools::run(&all) {
        return done;
    }
    if let Some(done) = crate::sheet_tools::run(&all) {
        return done;
    }
    match all.as_slice() {
        ["info", input] => {
            let d = open(input)?;
            let md = d.markdown();
            let kept: Vec<&str> = md.lines().filter(|l| l.starts_with("[[keep ")).collect();
            let mut out = format!(
                "{input}: {}, {} kept as they are\n",
                crate::many(hc_office::markdown::units(&md).len(), "block"),
                kept.len()
            );
            if let Some((w, h, m)) = d.page() {
                out.push_str(&format!(
                    "page {:.0} x {:.0} mm, margin {:.0} mm\n",
                    w / 72.0 * 25.4,
                    h / 72.0 * 25.4,
                    m / 72.0 * 25.4
                ));
            }
            for k in kept {
                out.push_str(&format!("  {k}\n"));
            }
            Ok(out)
        }
        ["to-text", input, out] => write(out, open(input)?.text().as_bytes(), &[input]),
        ["to-md", input, out] => write(out, open(input)?.markdown().as_bytes(), &[input]),
        ["to-pdf", input, out] => {
            guard(out, &[input])?;
            open(input)?;
            crate::word_tools::to_pdf(input, out)
        }
        ["edit", input, md, out] => {
            let d = open(input)?;
            let text = std::fs::read_to_string(md).map_err(|e| format!("{md}: {e}\n"))?;
            let bytes = d
                .with_markdown(&text, Path::new(md).parent())
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &bytes, &[input, md])
        }
        ["new", md, out] => new(md, out),
        ["add-table", input, rows, cols, out] => {
            let n = |v: &str| {
                v.parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(format!("{v}: give a whole number above 0\n"))
            };
            let (rows, cols) = (n(rows)?, n(cols)?);
            let d = open(input)?;
            let md = d.markdown();
            let (md, _, _) = hc_office::markdown::insert_table(&md, md.len(), rows, cols);
            let bytes = d
                .with_markdown(&md, Path::new(input).parent())
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &bytes, &[input])
        }
        ["add-picture", input, picture, out] => {
            let d = open(input)?;
            let full = std::path::absolute(picture).map_err(|e| format!("{picture}: {e}\n"))?;
            let alt = Path::new(picture)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let md = d.markdown();
            let (md, _, _) =
                hc_office::markdown::insert_picture(&md, md.len(), &full.to_string_lossy(), &alt);
            let bytes = d
                .with_markdown(&md, Path::new(input).parent())
                .map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &bytes, &[input, picture])
        }
        _ => Err(format!(
            "wrong arguments for `hc office`\n\n{HELP}\n{}\n{}\n{}\n{}\n{}\n{}",
            crate::word_tools::HELP,
            crate::excel_tools::HELP,
            crate::sheet_tools::HELP,
            crate::slide_tools::HELP,
            crate::all_tools::HELP,
            crate::legacy_tools::HELP
        )),
    }
}

fn new(md: &str, out: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(md).map_err(|e| format!("{md}: {e}\n"))?;
    let bytes = Docx::blank()
        .with_markdown(&text, Path::new(md).parent())
        .map_err(|e| format!("{md}: {e}\n"))?;
    write(out, &bytes, &[md])
}

/// `hc convert` for Word files and Markdown to Word; `None` otherwise.
pub fn convert(args: &[String]) -> Option<Result<String, String>> {
    let [input, out] = args else { return None };
    if let Some(done) = crate::legacy_tools::convert(input, out) {
        return Some(done);
    }
    if let Some(done) = crate::sheet_tools::convert(input, out) {
        return Some(done);
    }
    if let Some(done) = crate::slide_tools::convert(input, out) {
        return Some(done);
    }
    match (ext(input).as_str(), ext(out).as_str()) {
        ("docx", "pdf") => Some(run(&["to-pdf".into(), input.clone(), out.clone()])),
        ("docx", "txt") => Some(run(&["to-text".into(), input.clone(), out.clone()])),
        ("docx", "md" | "markdown") => Some(run(&["to-md".into(), input.clone(), out.clone()])),
        ("md" | "markdown", "docx") => Some(new(input, out)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_pdf::Document;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn word_files_round_trip_through_markdown() {
        let dir = std::env::temp_dir().join(format!("hc-office-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(
            p("a.md"),
            "# Report\n\nHaemoglobin **12.0** g/dL.\n\n## الخلاصة\n\nالنتيجة طبيعية.\n\n- one\n- two\n",
        )
        .unwrap();
        convert(&args(&[&p("a.md"), &p("a.docx")]))
            .unwrap()
            .unwrap();
        let info = run(&args(&["info", &p("a.docx")])).unwrap();
        assert!(info.contains("6 blocks, 0 kept"), "{info}");
        run(&args(&["to-md", &p("a.docx"), &p("b.md")])).unwrap();
        let md = std::fs::read_to_string(p("b.md")).unwrap();
        assert_eq!(
            md,
            "# Report\n\nHaemoglobin **12.0** g/dL.\n\n## الخلاصة\n\nالنتيجة طبيعية.\n\n- one\n- two\n"
        );
        std::fs::write(p("b.md"), md.replace("12.0", "11.5")).unwrap();
        run(&args(&["edit", &p("a.docx"), &p("b.md"), &p("c.docx")])).unwrap();
        let said = convert(&args(&[&p("c.docx"), &p("c.pdf")]))
            .unwrap()
            .unwrap();
        assert!(said.contains("1 page"), "{said}");
        let text = Document::open(Path::new(&p("c.pdf")))
            .unwrap()
            .page_text(1)
            .unwrap();
        assert!(text.contains("Haemoglobin 11.5"), "{text}");
        assert!(run(&args(&["edit", &p("a.docx"), &p("b.md"), &p("a.docx")])).is_err());
        assert!(run(&args(&["info", &p("b.md")])).is_err());

        // a table and a picture at the end
        run(&args(&["add-table", &p("c.docx"), "3", "2", &p("d.docx")])).unwrap();
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30]))
            .save(p("red dot.png"))
            .unwrap();
        run(&args(&[
            "add-picture",
            &p("d.docx"),
            &p("red dot.png"),
            &p("e.docx"),
        ]))
        .unwrap();
        run(&args(&["to-md", &p("e.docx"), &p("e.md")])).unwrap();
        let md = std::fs::read_to_string(p("e.md")).unwrap();
        assert!(md.contains("| Column 1 | Column 2 |"), "{md}");
        assert!(md.contains("[[keep 1: picture]]"), "{md}");
        assert!(md.contains("Haemoglobin **11.5**"), "{md}");
        let zip = std::fs::read(p("e.docx")).unwrap();
        assert!(zip.windows(11).any(|w| w == b"word/media/"));
        assert!(run(&args(&["add-table", &p("c.docx"), "0", "2", &p("f.docx")])).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
