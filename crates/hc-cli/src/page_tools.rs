//! `hc pdf` page tools: merge, split, rotate, remove, extract, organize,
//! sort, crop, nup, resize and blank. Every tool writes a new file and
//! refuses to overwrite its input.

use std::path::{Path, PathBuf};

use hc_pdf::pages::{Margins, Paper};
use hc_pdf::ranges::{self, Sort};
use hc_pdf::{Document, PageSize};

/// Help text for the page tools, appended to `hc --help`.
pub const HELP: &str = "\
Page tools (PAGES is a list like \"1-3, 5, 8-\" or \"last-1\"; nothing overwrites IN):
  hc pdf merge OUT IN1 IN2 ...        Join files in this order
  hc pdf split IN OUTDIR [--every N | --ranges \"1-3;4-9\"]
                                      Split into files (default: every page)
  hc pdf rotate IN OUT DEGREES [PAGES]
                                      Turn pages 90, 180 or 270 (negative: other way)
  hc pdf remove IN OUT PAGES          Delete pages
  hc pdf extract IN OUT PAGES         Copy pages to a new file
  hc pdf organize IN OUT PAGES        New page order, e.g. \"3,1,2,4-\"; \"5r90\"
                                      also turns page 5 a quarter right
  hc pdf sort IN OUT reverse|odd-even|interleave
  hc pdf crop IN OUT TOP,RIGHT,BOTTOM,LEFT [PAGES]
                                      Crop margins in mm
  hc pdf nup IN OUT 2|4|6|9|16 [PAPER] [--rtl]
                                      Pages per sheet (PAPER: a3 a4 a5 letter legal; default a4)
  hc pdf resize IN OUT PAPER          Scale every page to fit a paper size
  hc pdf blank IN OUT AFTER [PAPER]   Insert a blank page after page AFTER (0 = first)
";

fn open(file: &str) -> Result<Document, String> {
    Document::open(Path::new(file)).map_err(|e| format!("{file}: {e}\n"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn save(doc: &Document, out: &str, inputs: &[&str]) -> Result<String, String> {
    let path = Path::new(out);
    if inputs.iter().any(|i| same_file(Path::new(i), path)) {
        return Err(format!(
            "{out}: refusing to overwrite an input file; pick another name\n"
        ));
    }
    doc.save(path).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!(
        "wrote {out} ({})\n",
        crate::many(doc.page_count(), "page")
    ))
}

fn pages_or_all(doc: &Document, list: Option<&String>) -> Result<Vec<usize>, String> {
    match list {
        Some(text) => ranges::parse(text, doc.page_count()).map_err(|e| format!("{e}\n")),
        None => Ok((1..=doc.page_count()).collect()),
    }
}

fn paper(name: Option<&String>) -> Result<PageSize, String> {
    match name {
        None => Ok(Paper::A4.size()),
        Some(n) => Paper::from_name(n)
            .map(Paper::size)
            .ok_or_else(|| format!("unknown paper `{n}` (a3, a4, a5, letter, legal)\n")),
    }
}

fn mm_list(text: &str) -> Result<Margins, String> {
    let v: Vec<f32> = text
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("`{text}` should be four numbers in mm: top,right,bottom,left\n"))?;
    let pt = |mm: f32| mm * 72.0 / 25.4;
    match v[..] {
        [t, r, b, l] => Ok(Margins {
            top: pt(t),
            right: pt(r),
            bottom: pt(b),
            left: pt(l),
        }),
        _ => Err(format!(
            "`{text}` should be four numbers in mm: top,right,bottom,left\n"
        )),
    }
}

/// Runs a page tool; `None` when `args` names none of them.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match a[..] {
        ["merge", out, ref inputs @ ..] if inputs.len() >= 2 => (|| {
            let docs = inputs
                .iter()
                .map(|i| open(i))
                .collect::<Result<Vec<_>, _>>()?;
            let refs: Vec<&Document> = docs.iter().collect();
            let merged = Document::merge(&refs).map_err(|e| format!("{e}\n"))?;
            save(&merged, out, inputs)
        })(),
        ["split", input, outdir, ref rest @ ..] => (|| {
            let doc = open(input)?;
            let count = doc.page_count();
            let parts = match rest {
                [] => ranges::chunks(count, 1),
                ["--every", n] => {
                    let n: usize = n.parse().map_err(|_| format!("`{n}` is not a number\n"))?;
                    if n == 0 {
                        return Err("--every needs 1 page or more\n".into());
                    }
                    ranges::chunks(count, n)
                }
                ["--ranges", list] => list
                    .split(';')
                    .map(|part| ranges::parse(part, count))
                    .collect::<Result<_, _>>()
                    .map_err(|e| format!("{e}\n"))?,
                _ => return Err(format!("usage:\n{HELP}")),
            };
            std::fs::create_dir_all(outdir).map_err(|e| format!("{outdir}: {e}\n"))?;
            let stem = Path::new(input)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "part".into());
            let docs = doc.split(&parts).map_err(|e| format!("{e}\n"))?;
            let mut msg = String::new();
            for (i, part) in docs.iter().enumerate() {
                let out: PathBuf = hc_core::files::unused(
                    &Path::new(outdir).join(format!("{stem} ({}).pdf", i + 1)),
                );
                msg.push_str(&save(part, &out.to_string_lossy(), &[input])?);
            }
            Ok(msg)
        })(),
        ["rotate", input, out, degrees, ref rest @ ..] if rest.len() <= 1 => (|| {
            let mut doc = open(input)?;
            let degrees: i32 = degrees
                .parse()
                .map_err(|_| format!("`{degrees}` is not a number of degrees\n"))?;
            let pages = pages_or_all(&doc, args.get(4))?;
            doc.rotate(&pages, degrees).map_err(|e| format!("{e}\n"))?;
            save(&doc, out, &[input])
        })(),
        ["organize", input, out, list] => (|| {
            let doc = open(input)?;
            let pages =
                ranges::parse_turned(list, doc.page_count()).map_err(|e| format!("{e}\n"))?;
            save(
                &doc.arrange(&pages).map_err(|e| format!("{e}\n"))?,
                out,
                &[input],
            )
        })(),
        [tool @ ("remove" | "extract"), input, out, list] => (|| {
            let doc = open(input)?;
            let pages = ranges::parse(list, doc.page_count()).map_err(|e| format!("{e}\n"))?;
            let result = if tool == "remove" {
                doc.remove(&pages)
            } else {
                doc.select(&pages)
            };
            save(&result.map_err(|e| format!("{e}\n"))?, out, &[input])
        })(),
        ["sort", input, out, how] => (|| {
            let sort = Sort::from_name(how).ok_or_else(|| {
                format!("unknown order `{how}` (reverse, odd-even, interleave)\n")
            })?;
            let doc = open(input)?;
            let sorted = doc
                .select(&sort.order(doc.page_count()))
                .map_err(|e| format!("{e}\n"))?;
            save(&sorted, out, &[input])
        })(),
        ["crop", input, out, margins, ref rest @ ..] if rest.len() <= 1 => (|| {
            let mut doc = open(input)?;
            let margins = mm_list(margins)?;
            let pages = pages_or_all(&doc, args.get(4))?;
            doc.crop(&pages, margins).map_err(|e| format!("{e}\n"))?;
            save(&doc, out, &[input])
        })(),
        ["nup", input, out, n, ref rest @ ..] if rest.len() <= 2 => (|| {
            let from_right = rest.contains(&"--rtl");
            let name = rest.iter().find(|a| **a != "--rtl").map(|a| a.to_string());
            let n: u8 = n.parse().map_err(|_| format!("`{n}` is not a number\n"))?;
            let doc = open(input)?;
            let sheet = doc
                .pages_per_sheet(n, paper(name.as_ref())?, from_right)
                .map_err(|e| format!("{e}\n"))?;
            save(&sheet, out, &[input])
        })(),
        ["resize", input, out, name] => (|| {
            let doc = open(input)?;
            let resized = doc
                .resize(paper(Some(&name.to_string()))?)
                .map_err(|e| format!("{e}\n"))?;
            save(&resized, out, &[input])
        })(),
        ["blank", input, out, after, ref rest @ ..] if rest.len() <= 1 => (|| {
            let after: usize = after
                .parse()
                .map_err(|_| format!("`{after}` is not a page number\n"))?;
            let mut doc = open(input)?;
            doc.insert_blank(after, paper(args.get(4))?)
                .map_err(|e| format!("{e}\n"))?;
            save(&doc, out, &[input])
        })(),
        [
            "merge" | "split" | "rotate" | "remove" | "extract" | "organize" | "sort" | "crop"
            | "nup" | "resize" | "blank",
            ..,
        ] => Err(format!("usage:\n{HELP}")),
        _ => return None,
    };
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn widths(file: &Path) -> Vec<f32> {
        let d = Document::open(file).unwrap();
        (1..=d.page_count())
            .map(|p| d.page_size(p).unwrap().width)
            .collect()
    }

    #[test]
    fn every_page_tool_runs_end_to_end() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-page-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let sizes: Vec<PageSize> = [100.0, 200.0, 300.0, 400.0]
            .iter()
            .map(|&w| PageSize {
                width: w,
                height: 500.0,
            })
            .collect();
        Document::blank(&sizes)
            .unwrap()
            .save(Path::new(&p("in.pdf")))
            .unwrap();
        let input = p("in.pdf");

        let ok = |v: &[&str]| run(&s(v)).expect("a page tool").unwrap();

        ok(&["merge", &p("m.pdf"), &input, &input]);
        assert_eq!(widths(Path::new(&p("m.pdf"))).len(), 8);

        ok(&["extract", &input, &p("e.pdf"), "4, 1-2"]);
        assert_eq!(widths(Path::new(&p("e.pdf"))), vec![400.0, 100.0, 200.0]);

        ok(&["organize", &input, &p("o.pdf"), "2, 1r90, 4"]);
        assert_eq!(widths(Path::new(&p("o.pdf"))), vec![200.0, 500.0, 400.0]);

        ok(&["remove", &input, &p("r.pdf"), "2-3"]);
        assert_eq!(widths(Path::new(&p("r.pdf"))), vec![100.0, 400.0]);

        ok(&["sort", &input, &p("s.pdf"), "reverse"]);
        assert_eq!(
            widths(Path::new(&p("s.pdf"))),
            vec![400.0, 300.0, 200.0, 100.0]
        );

        let msg = ok(&["split", &input, &p("parts"), "--every", "3"]);
        assert!(msg.contains("in (2).pdf"), "{msg}");
        assert_eq!(widths(&dir.join("parts").join("in (2).pdf")), vec![400.0]);

        ok(&["rotate", &input, &p("rot.pdf"), "90", "1"]);
        assert_eq!(
            Document::open(Path::new(&p("rot.pdf")))
                .unwrap()
                .rotation(1)
                .unwrap(),
            90
        );

        ok(&["crop", &input, &p("c.pdf"), "10,10,10,10", "4"]);
        let w = widths(Path::new(&p("c.pdf")))[3];
        assert!((w - (400.0 - 20.0 * 72.0 / 25.4)).abs() < 0.5, "{w}");

        ok(&["nup", &input, &p("n.pdf"), "4"]);
        assert_eq!(widths(Path::new(&p("n.pdf"))).len(), 1);

        ok(&["resize", &input, &p("a5.pdf"), "a5"]);
        assert_eq!(widths(Path::new(&p("a5.pdf"))).len(), 4);

        ok(&["blank", &input, &p("b.pdf"), "0", "letter"]);
        assert_eq!(widths(Path::new(&p("b.pdf")))[0], 612.0);

        // Never overwrites the input, and explains bad page lists.
        let err = run(&s(&["extract", &input, &input, "1"]))
            .unwrap()
            .unwrap_err();
        assert!(err.contains("refusing to overwrite"), "{err}");
        let err = run(&s(&["extract", &input, &p("x.pdf"), "9"]))
            .unwrap()
            .unwrap_err();
        assert!(err.contains("page 9 does not exist"), "{err}");
        assert!(run(&s(&["unknown-tool"])).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
