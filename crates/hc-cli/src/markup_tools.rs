//! `hc pdf` markup tools: overlay, sign, redact, comments and compare.

use std::path::Path;

use hc_pdf::Document;
use hc_pdf::markup::{Area, Comment, compare};
use hc_pdf::private::What;

use crate::edit_tools::{Flags, err, guard, open, pages};
use crate::form_tools::options;

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Markup tools (AREA is PAGE:X,Y,W,H in fractions or % of the page as seen,
from its top-left corner, e.g. 1:60%,85%,30%,8%; nothing overwrites IN):
  hc pdf overlay IN STAMP.pdf OUT [--stamp-page N] [--under] [--pages PAGES]
                                      Draw a page of STAMP on IN's pages
  hc pdf sign IN OUT AREA (--image PIC | --text NAME | --strokes \"x,y x,y; x,y ...\")
  hc pdf redact IN OUT AREA [AREA ...] [--dpi N]
                                      Blacken areas; what is under them is removed
                                      (those pages become pictures of themselves)
  hc pdf redact IN --find WHAT[,WHAT] Show the places of emails, phones, cards
                                      or any other words, each as an AREA
  hc pdf redact IN OUT --find WHAT[,WHAT]
                                      Blacken all of them (look at them first)
  hc pdf annotate IN                  List comments
  hc pdf annotate IN OUT AREA highlight|underline|strike|box|note TEXT|text TEXT
  hc pdf compare A.pdf B.pdf OUT.pdf  Side-by-side sheets, changes outlined in red
";

fn save(doc: &Document, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    doc.save(Path::new(out))
        .map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!(
        "wrote {out} ({})\n",
        crate::many(doc.page_count(), "page")
    ))
}

/// Reads strokes written as "x,y x,y; x,y x,y" (fractions of the box).
fn parse_strokes(text: &str) -> Result<hc_pdf::markup::Strokes, String> {
    text.split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|stroke| {
            stroke
                .split_whitespace()
                .map(|p| {
                    let (x, y) = p.split_once(',').ok_or(format!("`{p}` is not x,y"))?;
                    Ok((
                        x.parse().map_err(|_| format!("`{p}` is not x,y"))?,
                        y.parse().map_err(|_| format!("`{p}` is not x,y"))?,
                    ))
                })
                .collect()
        })
        .collect()
}

/// Runs a markup tool; `None` when `args` names none of them.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let (&tool, rest) = all.split_first()?;
    if !matches!(tool, "overlay" | "sign" | "redact" | "annotate" | "compare") {
        return None;
    }
    Some(run_tool(tool, rest))
}

fn run_tool(tool: &str, args: &[&str]) -> Result<String, String> {
    let f = Flags::parse(args)?;
    let usage = || Err(format!("wrong arguments for `hc pdf {tool}`\n\n{HELP}"));
    let area = |s: &str| Area::parse(s).map_err(|e| format!("{e}\n"));
    match (tool, f.rest.as_slice()) {
        ("overlay", [input, stamp, out]) => {
            guard(out, &[input, stamp])?;
            let mut doc = open(input)?;
            let stamp_doc = open(stamp)?;
            let list = pages(&doc, &f)?;
            doc.overlay(
                &stamp_doc,
                f.num("--stamp-page", 1usize)?,
                &list,
                f.has("--under"),
            )
            .map_err(err)?;
            save(&doc, out, &[input, stamp])
        }
        ("sign", [input, out, place]) => {
            guard(out, &[input])?;
            let mut doc = open(input)?;
            let place = area(place)?;
            match (f.get("--image"), f.get("--text"), f.get("--strokes")) {
                (Some(pic), None, None) => {
                    doc.place_image_file(Path::new(pic), place).map_err(err)?;
                }
                (None, Some(name), None) => doc.place_typed_signature(name, place).map_err(err)?,
                (None, None, Some(strokes)) => {
                    let strokes = parse_strokes(strokes).map_err(|e| format!("{e}\n"))?;
                    // Points given on the command line are fractions of a square.
                    doc.place_strokes(&strokes, 1.0, place).map_err(err)?;
                }
                _ => return Err("give one of --image, --text or --strokes\n".into()),
            }
            save(&doc, out, &[input])
        }
        ("redact", [input, more @ ..]) if f.get("--find").is_some() && more.len() < 2 => {
            let mut doc = open(input)?;
            let what: Vec<What> = (options(f.get("--find").unwrap_or_default()).into_iter())
                .map(|w| match w.as_str() {
                    "emails" => What::Emails,
                    "phones" => What::Phones,
                    "cards" => What::Cards,
                    _ => What::Words(w),
                })
                .collect();
            let hits = doc.private(&what).map_err(err)?;
            let mut told = match more {
                [out] if !hits.areas.is_empty() => {
                    guard(out, &[input])?;
                    let n = doc
                        .redact(&hits.areas, f.num("--dpi", 200u32)?)
                        .map_err(err)?;
                    save(&doc, out, &[input])?
                        + &format!(
                            "{} on {} blackened\n",
                            crate::many(hits.count, "place"),
                            crate::many(n, "page")
                        )
                }
                [_] => return Err("nothing found, no file written\n".into()),
                _ if hits.areas.is_empty() => "nothing found\n".into(),
                _ => (hits.areas.iter())
                    .map(|a| format!("{}:{:.4},{:.4},{:.4},{:.4}\n", a.page, a.x, a.y, a.w, a.h))
                    .collect(),
            };
            if !hits.pictures.is_empty() {
                let pages = hits.pictures_written();
                told += &format!("scanned pages could not be searched, look at them: {pages}\n");
            }
            Ok(told)
        }
        ("redact", [input, out, places @ ..]) if !places.is_empty() => {
            guard(out, &[input])?;
            let mut doc = open(input)?;
            let areas = places
                .iter()
                .map(|p| area(p))
                .collect::<Result<Vec<_>, _>>()?;
            let n = doc.redact(&areas, f.num("--dpi", 200u32)?).map_err(err)?;
            save(&doc, out, &[input]).map(|s| format!("{s}{} blackened\n", crate::many(n, "page")))
        }
        ("annotate", [input]) => {
            let doc = open(input)?;
            let found = doc
                .comments(&(1..=doc.page_count()).collect::<Vec<_>>())
                .map_err(err)?;
            if found.is_empty() {
                return Ok(format!("{input} has no comments\n"));
            }
            Ok(found
                .iter()
                .map(|c| format!("page {}  {}  {}\n", c.page, c.kind, c.text))
                .collect())
        }
        ("annotate", [input, out, place, kind, text @ ..]) => {
            guard(out, &[input])?;
            let mut doc = open(input)?;
            let text = text.join(" ");
            let (comment, color) = match *kind {
                "highlight" => (Comment::Highlight, [255, 220, 0]),
                "underline" => (Comment::Underline, [0, 120, 255]),
                "strike" => (Comment::StrikeOut, [230, 30, 30]),
                "box" => (Comment::Rectangle, [230, 30, 30]),
                "note" if !text.is_empty() => (Comment::Note(text), [255, 200, 0]),
                "text" if !text.is_empty() => (Comment::Text(text), [0, 0, 0]),
                _ => return usage(),
            };
            doc.comment(area(place)?, &comment, color).map_err(err)?;
            save(&doc, out, &[input])
        }
        ("compare", [a, b, out]) => {
            guard(out, &[a, b])?;
            let (sheets, found) = compare(&open(a)?, &open(b)?).map_err(err)?;
            let mut report = save(&sheets, out, &[a, b])?;
            if found.changed.is_empty() && found.text.is_empty() {
                report.push_str("no differences found\n");
            } else {
                let list: Vec<String> = found.changed.iter().map(usize::to_string).collect();
                report.push_str(&format!("pages that look different: {}\n", list.join(", ")));
                for (page, lines) in &found.text {
                    report.push_str(&format!("text on page {page}:\n"));
                    for l in lines {
                        report.push_str(&format!("  {l}\n"));
                    }
                }
            }
            Ok(report)
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_ok(args: &[&str]) -> String {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        run(&args).unwrap().unwrap()
    }

    #[test]
    fn strokes_parse() {
        let s = parse_strokes("0.1,0.5 0.9,0.5; 0.5,0.2").unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0][1], (0.9, 0.5));
        assert!(parse_strokes("0.1;0.2").is_err());
    }

    #[test]
    fn every_markup_tool_runs_end_to_end() {
        let dir = std::env::temp_dir().join(format!("hc-cli-markup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let mut doc = Document::blank(&[size; 2]).unwrap();
        doc.number_pages(&[1, 2], hc_pdf::edit::Numbering::default())
            .unwrap();
        doc.save(Path::new(&p("in.pdf"))).unwrap();

        run_ok(&[
            "overlay",
            &p("in.pdf"),
            &p("in.pdf"),
            &p("o.pdf"),
            "--under",
        ]);
        run_ok(&[
            "sign",
            &p("in.pdf"),
            &p("s.pdf"),
            "1:60%,85%,30%,8%",
            "--text",
            "Omar",
        ]);
        run_ok(&[
            "sign",
            &p("in.pdf"),
            &p("s2.pdf"),
            "1:0.6,0.85,0.3,0.08",
            "--strokes",
            "0.1,0.5 0.9,0.5",
        ]);
        assert!(
            run_ok(&["redact", &p("in.pdf"), &p("r.pdf"), "2:0.3,0.85,0.4,0.15"])
                .contains("1 page blackened")
        );
        run_ok(&[
            "annotate",
            &p("in.pdf"),
            &p("a.pdf"),
            "1:0.1,0.1,0.3,0.05",
            "note",
            "check",
            "this",
        ]);
        assert!(run_ok(&["annotate", &p("a.pdf")]).contains("check this"));
        let report = run_ok(&["compare", &p("in.pdf"), &p("r.pdf"), &p("c.pdf")]);
        assert!(report.contains("look different: 2"), "{report}");
        // The typed signature is the only text.
        assert_eq!(
            run_ok(&["redact", &p("s.pdf"), "--find", "phones"]),
            "nothing found\n"
        );
        let places = run_ok(&["redact", &p("s.pdf"), "--find", "emails, omar"]);
        assert!(places.starts_with("1:0."), "{places}");
        let done = run_ok(&["redact", &p("s.pdf"), &p("f.pdf"), "--find", "omar"]);
        assert!(done.contains("1 place on 1 page blackened"), "{done}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
