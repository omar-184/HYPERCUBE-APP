//! `hc pdf` structure and extraction tools: bookmarks, viewer preferences,
//! compress, repair, pictures out, text and Markdown out.

use std::path::Path;

use hc_pdf::extract::repair;
use hc_pdf::look::Target;
use hc_pdf::structure::{
    Layout, Panel, Strength, ViewerPrefs, bookmarks, compress, format_bookmarks, parse_bookmarks,
    set_bookmarks, set_viewer_prefs, viewer_prefs,
};

use crate::edit_tools::{Flags, err, guard, open, pages, read, write_bytes};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Structure and extraction tools (nothing overwrites IN):
  hc pdf bookmarks IN                 List bookmarks as editable text
  hc pdf bookmarks IN OUT LIST.txt    Replace them; each line: PAGE TITLE,
                                      two spaces of indent per level
  hc pdf bookmarks IN OUT --clear     Remove all bookmarks
  hc pdf prefs IN                     Show how viewers will open the file
  hc pdf prefs IN OUT [--open-page N] [--layout single|continuous|facing|facing-continuous]
                [--panel none|bookmarks|thumbnails|full-screen]
                [--fit] [--center] [--hide-toolbar] [--hide-menu] [--title] [--rtl]
  hc pdf compress IN OUT [--level lossless|balanced|strong]   (default balanced)
  hc pdf repair IN OUT                Re-read a damaged file, write a clean copy
  hc pdf web-optimize IN OUT          Linearize: page one shows before the rest arrives
  hc pdf images IN OUTDIR [--pages PAGES]   Save the pictures in the file
  hc pdf text IN OUT [--pages PAGES] [--markdown]   OUT.md gives Markdown,
                                    OUT.docx a Word file, OUT.xlsx a workbook
  hc pdf find IN TEXT [--pages PAGES]   Where a text stands: page and line
  hc pdf links IN [--pages PAGES]     Links and where they go
  hc convert IN.pdf OUT.txt|OUT.md|OUT.docx|OUT.xlsx   The same as `hc pdf text`
";

fn size(bytes: usize) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

fn show_prefs(p: &ViewerPrefs) -> String {
    let mut out = String::new();
    let opt = |v: Option<&str>| v.unwrap_or("viewer default").to_string();
    out.push_str(&format!(
        "open page    {}\n",
        p.open_page
            .map_or_else(|| "viewer default".into(), |n| n.to_string())
    ));
    out.push_str(&format!(
        "layout       {}\n",
        opt(p.layout.map(Layout::name))
    ));
    out.push_str(&format!("panel        {}\n", opt(p.panel.map(Panel::name))));
    for (name, on) in [
        ("fit window", p.fit_window),
        ("center", p.center_window),
        ("hide toolbar", p.hide_toolbar),
        ("hide menu", p.hide_menubar),
        ("show title", p.show_title),
        ("right to left", p.right_to_left),
    ] {
        out.push_str(&format!("{name:<12} {}\n", if on { "yes" } else { "no" }));
    }
    out
}

fn text_out(input: &str, out: &str, f: &Flags) -> Result<String, String> {
    guard(out, &[input])?;
    let doc = open(input)?;
    let list = pages(&doc, f)?;
    let ext = Path::new(out)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext == "docx" || ext == "xlsx" {
        let bytes = if ext == "docx" {
            hc_office::convert::pdf_to_docx(&doc, &list)
        } else {
            hc_office::convert::pdf_to_xlsx(&doc, &list, &|n| format!("Page {n}"))
        }
        .map_err(|e| format!("{input}: {e}\n"))?;
        hc_core::files::write(out, &bytes).map_err(|e| format!("{out}: {e}\n"))?;
        return Ok(format!(
            "wrote {out} ({})\n",
            crate::many(list.len(), "page")
        ));
    }
    let markdown = f.has("--markdown")
        || Path::new(out)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"));
    let text = if markdown {
        doc.to_markdown(&list)
    } else {
        doc.text(&list)
    }
    .map_err(err)?;
    hc_core::files::write(out, &text).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!(
        "wrote {out} ({}, {})\n",
        crate::many(list.len(), "page"),
        crate::many(text.chars().count(), "character")
    ))
}

/// `hc convert IN OUT`; `None` when the pair is not one this module does.
pub fn convert(args: &[String]) -> Option<Result<String, String>> {
    let [input, out] = args else { return None };
    let ext = |p: &str| {
        Path::new(p)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    if ext(input) != "pdf"
        || !matches!(
            ext(out).as_str(),
            "txt" | "md" | "markdown" | "docx" | "xlsx"
        )
    {
        return None;
    }
    let none: [&str; 0] = [];
    let f = Flags::parse(&none).ok()?;
    Some(text_out(input, out, &f))
}

/// Runs a structure tool; `None` when `args` names none of them.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let (&tool, rest) = all.split_first()?;
    if !matches!(
        tool,
        "bookmarks"
            | "prefs"
            | "compress"
            | "repair"
            | "images"
            | "text"
            | "find"
            | "links"
            | "web-optimize"
    ) {
        return None;
    }
    Some(run_tool(tool, rest))
}

fn run_tool(tool: &str, args: &[&str]) -> Result<String, String> {
    let f = Flags::parse(args)?;
    let usage = || Err(format!("wrong arguments for `hc pdf {tool}`\n\n{HELP}"));
    match (tool, f.rest.as_slice()) {
        ("bookmarks", [input]) => {
            let list = bookmarks(&read(input)?).map_err(err)?;
            if list.is_empty() {
                return Ok(format!("{input} has no bookmarks\n"));
            }
            Ok(format_bookmarks(&list))
        }
        ("bookmarks", [input, out, rest @ ..]) => {
            let list = match rest {
                [] if f.has("--clear") => Vec::new(),
                [file] if !f.has("--clear") => {
                    let text =
                        std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}\n"))?;
                    parse_bookmarks(&text).map_err(|e| format!("{file}: {e}\n"))?
                }
                _ => return usage(),
            };
            let bytes = set_bookmarks(&read(input)?, &list).map_err(err)?;
            write_bytes(&bytes, out, &[input])
                .map(|s| format!("{s}{}\n", crate::many(list.len(), "bookmark")))
        }
        ("find", [input, what]) => {
            let doc = open(input)?;
            let mut out = String::new();
            let mut count = 0;
            for page in pages(&doc, &f)? {
                for found in doc.find(page, what).map_err(err)? {
                    count += 1;
                    out.push_str(&format!("page {page}: {}\n", found.line));
                }
            }
            Ok(format!("{out}{count} found\n"))
        }
        ("links", [input]) => {
            let doc = open(input)?;
            let mut out = String::new();
            for page in pages(&doc, &f)? {
                for link in doc.links(page).map_err(err)? {
                    let to = match link.target {
                        Target::Page(n) => format!("page {n}"),
                        Target::Web(address) => address,
                    };
                    out.push_str(&format!("page {page}: {to}\n"));
                }
            }
            if out.is_empty() {
                out = format!("{input} has no links\n");
            }
            Ok(out)
        }
        ("prefs", [input]) => Ok(show_prefs(&viewer_prefs(&read(input)?).map_err(err)?)),
        ("prefs", [input, out]) => {
            let layout = match f.get("--layout") {
                None => None,
                Some(name) => Some(
                    Layout::from_name(name).ok_or_else(|| format!("unknown layout `{name}`\n"))?,
                ),
            };
            let panel = match f.get("--panel") {
                None => None,
                Some(name) => Some(
                    Panel::from_name(name).ok_or_else(|| format!("unknown panel `{name}`\n"))?,
                ),
            };
            let open_page = match f.get("--open-page") {
                None => None,
                Some(_) => Some(f.num("--open-page", 1usize)?),
            };
            let prefs = ViewerPrefs {
                open_page,
                layout,
                panel,
                fit_window: f.has("--fit"),
                center_window: f.has("--center"),
                hide_toolbar: f.has("--hide-toolbar"),
                hide_menubar: f.has("--hide-menu"),
                show_title: f.has("--title"),
                right_to_left: f.has("--rtl"),
            };
            let bytes = set_viewer_prefs(&read(input)?, &prefs).map_err(err)?;
            write_bytes(&bytes, out, &[input])
        }
        ("compress", [input, out]) => {
            let level = f.get("--level").unwrap_or("balanced");
            let strength =
                Strength::from_name(level).ok_or_else(|| format!("unknown level `{level}`\n"))?;
            guard(out, &[input])?;
            let (bytes, r) = compress(&read(input)?, strength).map_err(err)?;
            write_bytes(&bytes, out, &[input])?;
            let saved = 100.0 - r.after as f64 * 100.0 / r.before.max(1) as f64;
            Ok(format!(
                "wrote {out}: {} -> {} ({saved:.0}% smaller, {} pictures re-saved)\n",
                size(r.before),
                size(r.after),
                r.pictures
            ))
        }
        ("repair", [input, out]) => {
            guard(out, &[input])?;
            let bytes = repair(&read(input)?).map_err(err)?;
            write_bytes(&bytes, out, &[input])
        }
        ("images", [input, folder]) => {
            let doc = open(input)?;
            let list = pages(&doc, &f)?;
            let stem = Path::new(input)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "picture".into());
            let files = doc
                .save_images(&list, Path::new(folder), &stem)
                .map_err(err)?;
            Ok(format!(
                "saved {} in {folder}\n",
                crate::many(files.len(), "picture")
            ))
        }
        ("text", [input, out]) => text_out(input, out, &f),
        ("web-optimize", [input, out]) => {
            let bytes = hc_pdf::linearize::linearize(&read(input)?).map_err(err)?;
            write_bytes(&bytes, out, &[input])
                .map(|s| format!("{s}first page first, for fast showing on the web\n"))
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(args: &[&str]) -> String {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        run(&args).unwrap().unwrap()
    }

    #[test]
    fn every_structure_tool_runs_end_to_end() {
        let dir = std::env::temp_dir().join(format!("hc-cli-structure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let mut doc = hc_pdf::Document::blank(&[size; 3]).unwrap();
        doc.number_pages(&[1, 2, 3], hc_pdf::edit::Numbering::default())
            .unwrap();
        doc.save(Path::new(&p("in.pdf"))).unwrap();

        // The page numbers are the only text.
        let hit = ok(&["find", &p("in.pdf"), "2"]);
        assert!(hit.contains('2') && hit.lines().count() <= 2, "{hit}");
        assert!(ok(&["find", &p("in.pdf"), "2", "--pages", "1"]).contains("0 found"));
        assert!(ok(&["links", &p("in.pdf")]).contains("no links"));

        std::fs::write(p("list.txt"), "1 One\n  2 Two\n3 Three\n").unwrap();
        ok(&["bookmarks", &p("in.pdf"), &p("b.pdf"), &p("list.txt")]);
        assert_eq!(ok(&["bookmarks", &p("b.pdf")]), "1 One\n  2 Two\n3 Three\n");
        ok(&["bookmarks", &p("b.pdf"), &p("nb.pdf"), "--clear"]);
        assert!(ok(&["bookmarks", &p("nb.pdf")]).contains("no bookmarks"));

        ok(&[
            "prefs",
            &p("in.pdf"),
            &p("v.pdf"),
            "--layout",
            "facing",
            "--rtl",
            "--open-page",
            "2",
        ]);
        let shown = ok(&["prefs", &p("v.pdf")]);
        assert!(
            shown.contains("facing") && shown.contains("right to left yes"),
            "{shown}"
        );

        assert!(ok(&["compress", &p("in.pdf"), &p("c.pdf"), "--level", "lossless"]).contains("->"));
        ok(&["repair", &p("in.pdf"), &p("r.pdf")]);
        assert!(ok(&["images", &p("in.pdf"), &p("pics")]).starts_with("saved 0"));
        ok(&["web-optimize", &p("in.pdf"), &p("w.pdf")]);
        assert!(hc_pdf::linearize::is_linearized(
            &std::fs::read(p("w.pdf")).unwrap()
        ));

        ok(&["text", &p("in.pdf"), &p("t.txt")]);
        assert!(std::fs::read_to_string(p("t.txt")).unwrap().contains('3'));
        let args = vec![p("in.pdf"), p("t.md")];
        convert(&args).unwrap().unwrap();
        assert!(std::fs::read_to_string(p("t.md")).unwrap().contains('2'));
        for out in ["t.docx", "t.xlsx"] {
            let args = vec![p("in.pdf"), p(out)];
            assert!(convert(&args).unwrap().unwrap().contains("3 pages"));
        }
        let wb = std::fs::read(p("t.xlsx")).unwrap();
        let wb = hc_office::book::Book::open("t.xlsx", &wb, None).unwrap();
        assert!(wb.sheet_index("Page 3").is_some());

        // Never overwrite the input.
        let args: Vec<String> = ["repair", &p("in.pdf"), &p("in.pdf")]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(run(&args).unwrap().is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
