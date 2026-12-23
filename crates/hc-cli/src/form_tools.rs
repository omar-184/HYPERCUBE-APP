//! `hc pdf form` and `hc pdf edit`: form fields and page text.

use std::path::Path;

use hc_pdf::Document;
use hc_pdf::forms::{NewKind, add_field, fields, fill};
use hc_pdf::markup::Area;

use crate::edit_tools::{Flags, err, guard, open, pages, read, write_bytes};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Forms and text (AREA as for the markup tools):
  hc pdf form IN                      List form fields and their values
  hc pdf form IN OUT NAME=VALUE ...   Fill fields (check boxes take yes/no)
  hc pdf form IN OUT add text|lines|check NAME AREA
  hc pdf form IN OUT add choice NAME AREA \"Option 1, Option 2\"
                                      Add a field (lines = text on several lines)
  hc pdf edit IN OUT replace OLD NEW [--pages PAGES] [--parts]
                                      Replace words in the page text
                                      (--parts: also inside longer words and numbers)
  hc pdf edit IN OUT retype AREA [TEXT]
                                      Write TEXT in place of the text in AREA
                                      (no TEXT deletes it)
  hc pdf edit IN OUT add-text AREA TEXT
  hc pdf edit IN OUT picture AREA PIC Put a picture in AREA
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

/// Splits options on commas (the Arabic comma too).
pub fn options(text: &str) -> Vec<String> {
    text.split([',', '،'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Runs a form or text tool; `None` when `args` names neither.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let (&tool, rest) = all.split_first()?;
    match tool {
        "form" => Some(form(rest)),
        "edit" => Some(edit(rest)),
        _ => None,
    }
}

fn area(s: &str) -> Result<Area, String> {
    Area::parse(s).map_err(|e| format!("{e}\n"))
}

fn form(args: &[&str]) -> Result<String, String> {
    let usage = || Err(format!("wrong arguments for `hc pdf form`\n\n{HELP}"));
    match args {
        [input] => {
            let list = fields(&read(input)?).map_err(err)?;
            if list.is_empty() {
                return Ok(format!("{input} has no form fields\n"));
            }
            Ok(list
                .iter()
                .map(|f| {
                    let mut line = format!(
                        "page {}  {}  {} = {}",
                        f.page,
                        f.kind.name(),
                        f.name,
                        f.value
                    );
                    if !f.options.is_empty() {
                        line.push_str(&format!("  [{}]", f.options.join(" | ")));
                    }
                    if f.read_only {
                        line.push_str("  (read-only)");
                    }
                    line + "\n"
                })
                .collect())
        }
        [input, out, "add", kind, name, place, more @ ..] => {
            let kind = match (*kind, more) {
                ("text", []) => NewKind::Text(false),
                ("lines", []) => NewKind::Text(true),
                ("check", []) => NewKind::Check,
                ("choice", list) if !list.is_empty() => NewKind::Choice(options(&list.join(","))),
                _ => return usage(),
            };
            let bytes = add_field(&read(input)?, name, &kind, area(place)?).map_err(err)?;
            write_bytes(&bytes, out, &[input])
        }
        [input, out, values @ ..] if !values.is_empty() => {
            let values = values
                .iter()
                .map(|v| {
                    v.split_once('=')
                        .map(|(n, v)| (n.trim().to_string(), v.to_string()))
                        .ok_or_else(|| format!("`{v}`: write NAME=VALUE\n"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let bytes = fill(&read(input)?, &values).map_err(err)?;
            write_bytes(&bytes, out, &[input])
                .map(|s| format!("{s}{} filled\n", crate::many(values.len(), "field")))
        }
        _ => usage(),
    }
}

fn edit(args: &[&str]) -> Result<String, String> {
    let f = Flags::parse(args)?;
    let usage = || Err(format!("wrong arguments for `hc pdf edit`\n\n{HELP}"));
    let (input, out, what) = match f.rest.as_slice() {
        [input, out, what @ ..] => (*input, *out, what),
        _ => return usage(),
    };
    guard(out, &[input])?;
    let mut doc = open(input)?;
    match what {
        ["replace", old, new] => {
            let list = pages(&doc, &f)?;
            let n = doc
                .replace_text(&list, old, new, !f.has("--parts"))
                .map_err(err)?;
            if n == 0 {
                return Err(format!("`{old}` was not found in the page text\n"));
            }
            save(&doc, out, &[input]).map(|s| format!("{s}{} changed\n", crate::many(n, "line")))
        }
        ["retype", place, text @ ..] => {
            doc.retype(area(place)?, &text.join(" ")).map_err(err)?;
            save(&doc, out, &[input])
        }
        ["add-text", place, text @ ..] if !text.is_empty() => {
            doc.add_text(area(place)?, &text.join(" "), [0, 0, 0])
                .map_err(err)?;
            save(&doc, out, &[input])
        }
        ["picture", place, pic] => {
            doc.place_image_file(Path::new(pic), area(place)?)
                .map_err(err)?;
            save(&doc, out, &[input])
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
    fn options_split_on_both_commas() {
        assert_eq!(options("Cairo، Giza ,, Aswan"), ["Cairo", "Giza", "Aswan"]);
    }

    #[test]
    fn form_and_edit_tools_run_end_to_end() {
        let dir = std::env::temp_dir().join(format!("hc-cli-form-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        Document::blank(&[size])
            .unwrap()
            .save(Path::new(&p("in.pdf")))
            .unwrap();
        assert!(run_ok(&["form", &p("in.pdf")]).contains("no form fields"));
        run_ok(&[
            "form",
            &p("in.pdf"),
            &p("f1.pdf"),
            "add",
            "text",
            "name",
            "1:0.1,0.1,0.4,0.04",
        ]);
        run_ok(&[
            "form",
            &p("f1.pdf"),
            &p("f2.pdf"),
            "add",
            "choice",
            "city",
            "1:0.1,0.2,0.4,0.04",
            "Cairo,",
            "Giza",
        ]);
        run_ok(&["form", &p("f2.pdf"), &p("f3.pdf"), "name=Omar", "city=Giza"]);
        let list = run_ok(&["form", &p("f3.pdf")]);
        assert!(list.contains("text  name = Omar"), "{list}");
        assert!(list.contains("city = Giza  [Cairo | Giza]"), "{list}");

        run_ok(&[
            "edit",
            &p("in.pdf"),
            &p("e1.pdf"),
            "add-text",
            "1:0.1,0.5,0.4,0.03",
            "Total",
            "12.0",
        ]);
        assert!(
            run_ok(&[
                "edit",
                &p("e1.pdf"),
                &p("e2.pdf"),
                "replace",
                "12.0",
                "13.5"
            ])
            .contains("1 line")
        );
        run_ok(&[
            "edit",
            &p("e2.pdf"),
            &p("e3.pdf"),
            "retype",
            "1:0.05,0.48,0.6,0.07",
            "Sum",
            "9",
        ]);
        let text = open(&p("e3.pdf")).unwrap().page_text(1).unwrap();
        assert!(text.contains("Sum 9"), "{text}");
        let args: Vec<String> = ["edit", &p("e3.pdf"), &p("e4.pdf"), "replace", "zzz", "y"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(run(&args).unwrap().is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
