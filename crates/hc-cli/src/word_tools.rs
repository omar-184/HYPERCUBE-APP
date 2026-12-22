//! `hc office word`, `pages` and `page`: Word files changed on their
//! pages, with the same steps as the buttons above a page in the app.

use std::path::Path;

use hc_office::word::{Copied, Edit, Word};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Word files on their pages (IN is .docx or .doc; nothing overwrites IN):
  hc office pages IN                        How many pages, their size, words
  hc office page IN PAGE OUT.png            A picture of a page, as printed
  hc office word IN OUT.docx STEP...        Does the steps in order, as keys
                                            and buttons would. Where:
      start, end, select-all, find:TEXT
    typing: type:TEXT, paragraph, line, page-break, tab, backspace, delete
    looks: bold, italic, underline, strike, subscript, superscript,
      font:NAME, size:12, larger, smaller, color:FF0000, color:auto,
      highlight:yellow, highlight:none, clear-format
    paragraphs: style:\"Heading 1\", left, center, right, justify, rtl, ltr,
      bullets, numbers, indent, outdent, spacing:1.5
    tables: table:3x4 (rows x columns), row-above, row-below, column-left,
      column-right, delete-row, delete-column, delete-table
    more: picture:FILE, link:ADDRESS, replace:OLD=>NEW (everywhere), undo,
      copy, cut, paste (within the file),
      tool:NAME (any other tool, see `hc office tools word`)
    a locked file: password:TEXT as the first step
";

fn open(path: &str) -> Result<Word, String> {
    open_with(path, None)
}

fn open_with(path: &str, password: Option<&str>) -> Result<Word, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    let lower = path.to_lowercase();
    if !lower.ends_with(".docx") && !lower.ends_with(".doc") {
        return Err(format!("{path}: not a Word file (.docx or .doc)\n"));
    }
    Word::open_with(path, &bytes, password).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(out, data).map_err(|e| format!("{out}: {e}\n"))
}

/// Writes the pages of a Word file as a PDF.
pub fn to_pdf(input: &str, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let mut w = open(input)?;
    let pdf = w.to_pdf().map_err(|e| format!("{input}: {e}\n"))?;
    write(out, &pdf)?;
    Ok(format!("wrote {out} ({} pages)\n", w.pages().len()))
}

/// One step. Says what it did when that is not plain from the step.
fn step(w: &mut Word, step: &str) -> Result<Option<String>, String> {
    use hc_office::word::Move;
    match step {
        "start" => w.go(Move::Start, false),
        "end" => w.go(Move::End, false),
        "select-all" => w.select_all(),
        "copy" | "cut" => {
            w.copy(step == "cut").ok_or("nothing is selected")?;
        }
        "paste" => w.paste(&Copied::default()).map_err(|e| e.0)?,
        "undo" => {
            if !w.undo() {
                return Err("there is nothing to undo".into());
            }
        }
        _ => {
            if let Some(text) = step.strip_prefix("find:") {
                let (n, of) = w.find(text, false).ok_or(format!("{text}: not found"))?;
                return Ok(Some(format!("found {text} ({n} of {of})")));
            }
            if let Some(both) = step.strip_prefix("replace:") {
                let (old, new) = both.split_once("=>").ok_or("give replace:OLD=>NEW")?;
                let n = w.replace_all(old, new).map_err(|e| e.0)?;
                return Ok(Some(format!("replaced {old} {n} times")));
            }
            if let Some(tool) = step.strip_prefix("tool:") {
                let (name, given) = crate::all_tools::parse(tool)?;
                let answer = w.use_tool(name, &given).map_err(|e| e.0)?;
                return Ok(crate::all_tools::said(name, answer));
            }
            let edit = match step.strip_prefix("picture:") {
                Some(file) => {
                    Edit::Picture(std::fs::read(file).map_err(|e| format!("{file}: {e}"))?)
                }
                None => Edit::named(step).ok_or(format!("{step}: no such step"))?,
            };
            w.edit(&edit).map_err(|e| format!("{step}: {e}"))?;
        }
    }
    Ok(None)
}

/// Runs the commands above; `None` for other commands.
pub fn run(args: &[&str]) -> Option<Result<String, String>> {
    Some(match args {
        ["pages", input] => pages(input),
        ["page", input, page, out] => picture(input, page, out),
        ["word", input, out, steps @ ..] if !steps.is_empty() => change(input, out, steps),
        _ => return None,
    })
}

fn pages(input: &str) -> Result<String, String> {
    let mut w = open(input)?;
    let sizes = w.pages();
    let mm = |pt: f32| pt / 72.0 * 25.4;
    let mut out = format!("{input}: {} pages, {} words\n", sizes.len(), w.words());
    for (i, (width, height)) in sizes.iter().enumerate() {
        out.push_str(&format!(
            "  {}: {:.0} x {:.0} mm\n",
            i + 1,
            mm(*width),
            mm(*height)
        ));
    }
    Ok(out)
}

fn picture(input: &str, page: &str, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let mut w = open(input)?;
    let count = w.pages().len();
    let n = page
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=count).contains(n))
        .ok_or(format!("{page}: give a page from 1 to {count}\n"))?;
    // 150 dots to the inch.
    let drawn = w
        .draw(n - 1, 150.0 / 72.0)
        .ok_or(format!("{input}: page {n} could not be drawn\n"))?;
    write(out, &drawn.to_png())?;
    Ok(format!("wrote {out}\n"))
}

fn change(input: &str, out: &str, steps: &[&str]) -> Result<String, String> {
    guard(out, &[input])?;
    if !Path::new(out)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("docx"))
    {
        return Err(format!("{out}: Word files are written as .docx\n"));
    }
    let password = steps.first().and_then(|s| s.strip_prefix("password:"));
    let steps = &steps[usize::from(password.is_some())..];
    let mut w = open_with(input, password)?;
    let mut said = String::new();
    for s in steps {
        if let Some(line) = step(&mut w, s).map_err(|e| format!("{e}\n"))? {
            said.push_str(&line);
            said.push('\n');
        }
    }
    let bytes = w.to_docx().map_err(|e| format!("{input}: {e}\n"))?;
    write(out, &bytes)?;
    Ok(format!("{said}wrote {out}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_change_a_word_file_as_the_buttons_do() {
        let dir = std::env::temp_dir().join(format!("hc-word-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let blank = hc_office::new::blank(hc_office::new::Kind::Word, false).unwrap();
        std::fs::write(p("a.docx"), blank).unwrap();
        let (a, b) = (p("a.docx"), p("b.docx"));
        let said = run(&[
            "word",
            &a,
            &b,
            "type:Report",
            "style:Heading 1",
            "paragraph",
            "type:Sodium low, sodium repeated",
            "paragraph",
            "rtl",
            "type:النتيجة طبيعية",
            "find:low",
            "bold",
            "replace:sodium=>potassium",
            "end",
            "table:2x2",
            "type:Hb",
        ])
        .unwrap()
        .unwrap();
        assert!(said.contains("replaced sodium 2 times"), "{said}");
        let md = hc_office::docx::Docx::open(&std::fs::read(&b).unwrap())
            .unwrap()
            .markdown();
        for part in [
            "# Report",
            "**low**",
            "potassium repeated",
            "النتيجة",
            "| Hb",
        ] {
            assert!(md.contains(part), "{part} in {md}");
        }
        let c = p("c.docx");
        let said = run(&[
            "word",
            &b,
            &c,
            "end",
            "tool:insert.table rows=2 cols=2 style=\"Table Grid\"",
            "tool:review.wordCount",
        ])
        .unwrap()
        .unwrap();
        assert!(said.starts_with("review.wordCount: "), "{said}");
        let said = run(&["pages", &b]).unwrap().unwrap();
        assert!(said.contains("1 pages"), "{said}");
        run(&["page", &b, "1", &p("b.png")]).unwrap().unwrap();
        assert!(image::open(p("b.png")).unwrap().width() > 1000);
        assert!(to_pdf(&b, &p("b.pdf")).unwrap().contains("(1 pages)"));

        // Copied, pasted and locked; it opens only with its password.
        let d = p("d.docx");
        run(&[
            "word",
            &a,
            &c,
            "type:Hb",
            "select-all",
            "copy",
            "end",
            "paste",
            "tool:file.encrypt password=pw",
        ])
        .unwrap()
        .unwrap();
        let no = run(&["word", &c, &d, "end"]).unwrap().unwrap_err();
        assert!(no.contains("has a password"), "{no}");
        run(&["word", &c, &d, "password:pw", "tool:file.encrypt"])
            .unwrap()
            .unwrap();
        assert!(open(&d).unwrap().text().starts_with("HbHb"));

        for wrong in [
            &["word", &a, &a, "bold"][..],
            &["word", &a, &b, "dance"],
            &["word", &a, &b, "find:nothing"],
            &["word", &a, &b, "tool:nothing.here"],
            &["word", &a, &b, "tool:insert.table rows=x cols=2"],
            &["word", &a, &p("b.pdf"), "bold"],
            &["page", &b, "2", &p("c.png")],
        ] {
            assert!(run(wrong).unwrap().is_err(), "{wrong:?}");
        }
        assert!(run(&["cell", &a]).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
