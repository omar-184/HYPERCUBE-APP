//! `hc pdf` edit and security tools: page numbers, watermark, flatten,
//! protect, unlock, metadata, pictures to PDF and PDF to pictures.

use std::path::Path;

use hc_pdf::edit::{NumberFormat, Numbering, PictureMark, Position, Watermark};
use hc_pdf::pages::Paper;
use hc_pdf::{Document, ranges, secure};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Edit and security tools (nothing overwrites IN):
  hc pdf number IN OUT [--at bottom|bottom-left|bottom-right|top|top-left|top-right]
                [--style plain|of-total|dashes] [--start N] [--pages PAGES]
  hc pdf watermark IN OUT TEXT [--size PT] [--opacity 0-1] [--angle DEG] [--pages PAGES]
  hc pdf watermark IN OUT --picture FILE [--size PERCENT] [--opacity 0-1] [--angle DEG]
                                             A logo in the middle, 60% of the page wide
  hc pdf flatten IN OUT               Merge form fields and comments into the pages
  hc pdf protect IN OUT PASSWORD [--owner PASSWORD] [--no-print] [--no-copy] [--no-edit]
  hc pdf unlock IN OUT PASSWORD       Remove the password (you must know it)
  hc pdf meta IN                      Show title, author, ...
  hc pdf meta IN OUT --set Title=... [--set Author=...]   (empty value removes it)
  hc pdf meta IN OUT --clear          Remove all document information
  hc pdf from-images OUT PIC1 PIC2 ... [--paper a4|letter|...] [--margin MM]
  hc pdf to-images IN OUTDIR [--dpi N] [--jpg] [--pages PAGES]
";

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    format!("{e}\n")
}

pub(crate) fn read(file: &str) -> Result<Vec<u8>, String> {
    std::fs::read(file).map_err(|e| format!("{file}: {e}\n"))
}

pub(crate) fn open(file: &str) -> Result<Document, String> {
    Document::open(Path::new(file)).map_err(|e| format!("{file}: {e}\n"))
}

pub(crate) fn same_file(a: &str, b: &str) -> bool {
    matches!(
        (std::fs::canonicalize(a), std::fs::canonicalize(b)),
        (Ok(a), Ok(b)) if a == b
    )
}

/// How strongly a watermark shows, checked.
fn opacity(n: f32) -> Result<f32, String> {
    if n > 0.0 && n <= 1.0 {
        Ok(n)
    } else {
        Err(format!(
            "--opacity {n}: give a number above 0 (invisible) up to 1 (solid), such as 0.25\n"
        ))
    }
}

pub(crate) fn guard(out: &str, inputs: &[&str]) -> Result<(), String> {
    if inputs.iter().any(|i| same_file(i, out)) {
        return Err(format!(
            "{out}: refusing to overwrite an input file; pick another name\n"
        ));
    }
    Ok(())
}

fn save(doc: &Document, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    doc.save(Path::new(out))
        .map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!(
        "wrote {out} ({})\n",
        crate::many(doc.page_count(), "page")
    ))
}

pub(crate) fn write_bytes(bytes: &[u8], out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    hc_core::files::write(out, bytes).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

/// Splits `--flag value` pairs and bare `--switch`es from the rest.
pub(crate) struct Flags<'a> {
    pub(crate) rest: Vec<&'a str>,
    pairs: Vec<(&'a str, &'a str)>,
    switches: Vec<&'a str>,
}

const SWITCHES: [&str; 15] = [
    "--no-print",
    "--no-copy",
    "--no-edit",
    "--jpg",
    "--clear",
    "--fit",
    "--center",
    "--hide-toolbar",
    "--hide-menu",
    "--title",
    "--rtl",
    "--markdown",
    "--under",
    "--parts",
    "--case",
];

impl<'a> Flags<'a> {
    pub(crate) fn parse(args: &'a [&'a str]) -> Result<Self, String> {
        let mut f = Flags {
            rest: Vec::new(),
            pairs: Vec::new(),
            switches: Vec::new(),
        };
        let mut it = args.iter();
        while let Some(&a) = it.next() {
            if SWITCHES.contains(&a) {
                f.switches.push(a);
            } else if a.starts_with("--") {
                let v = it.next().ok_or_else(|| format!("{a} needs a value\n"))?;
                f.pairs.push((a, v));
            } else {
                f.rest.push(a);
            }
        }
        Ok(f)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&'a str> {
        self.pairs
            .iter()
            .rev()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
    }

    fn all(&self, name: &str) -> Vec<&'a str> {
        self.pairs
            .iter()
            .filter(|(k, _)| *k == name)
            .map(|(_, v)| *v)
            .collect()
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.switches.contains(&name)
    }

    pub(crate) fn num<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        match self.get(name) {
            None => Ok(default),
            Some(v) => v
                .parse()
                .map_err(|_| format!("{name}: `{v}` is not a number\n")),
        }
    }
}

pub(crate) fn pages(doc: &Document, f: &Flags) -> Result<Vec<usize>, String> {
    match f.get("--pages") {
        Some(list) => ranges::parse(list, doc.page_count()).map_err(err),
        None => Ok((1..=doc.page_count()).collect()),
    }
}

/// Runs an edit tool; `None` when `args` names none of them.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let (&tool, rest) = all.split_first()?;
    if !matches!(
        tool,
        "number"
            | "watermark"
            | "flatten"
            | "protect"
            | "unlock"
            | "meta"
            | "from-images"
            | "to-images"
    ) {
        return None;
    }
    Some((|| {
        let f = Flags::parse(rest)?;
        let r = f.rest.as_slice();
        match (tool, r) {
            ("number", [input, out]) => {
                let mut doc = open(input)?;
                let n = Numbering {
                    position: match f.get("--at") {
                        None => Position::BottomCenter,
                        Some(p) => Position::from_name(p)
                            .ok_or_else(|| format!("unknown place `{p}`\n{HELP}"))?,
                    },
                    format: match f.get("--style") {
                        None => NumberFormat::Plain,
                        Some(s) => NumberFormat::from_name(s)
                            .ok_or_else(|| format!("unknown style `{s}`\n{HELP}"))?,
                    },
                    start: f.num("--start", 1)?,
                    ..Numbering::default()
                };
                let list = pages(&doc, &f)?;
                doc.number_pages(&list, n).map_err(err)?;
                save(&doc, out, &[input])
            }
            ("watermark", [input, out, text]) => {
                if f.get("--picture").is_some() {
                    return Err("give a text or --picture, not both\n".into());
                }
                let mut doc = open(input)?;
                let d = Watermark::default();
                let mark = Watermark {
                    text: text.to_string(),
                    size: f.num("--size", d.size)?,
                    opacity: opacity(f.num("--opacity", d.opacity)?)?,
                    angle: f.num("--angle", d.angle)?,
                    ..d
                };
                let list = pages(&doc, &f)?;
                doc.watermark(&list, &mark).map_err(err)?;
                save(&doc, out, &[input])
            }
            ("watermark", [input, out]) if f.get("--picture").is_some() => {
                let mut doc = open(input)?;
                let d = PictureMark::default();
                let share: f32 = f.num("--size", d.share * 100.0)?;
                if !(share > 0.0 && share <= 100.0) {
                    return Err(format!(
                        "--size {share}: with a picture, give a percentage of the page up to 100\n"
                    ));
                }
                let mark = PictureMark {
                    share: share / 100.0,
                    opacity: opacity(f.num("--opacity", d.opacity)?)?,
                    angle: f.num("--angle", d.angle)?,
                };
                let list = pages(&doc, &f)?;
                let picture = f.get("--picture").unwrap_or_default();
                doc.watermark_picture(&list, Path::new(picture), mark)
                    .map_err(err)?;
                save(&doc, out, &[input, picture])
            }
            ("flatten", [input, out]) => {
                let mut doc = open(input)?;
                let list = pages(&doc, &f)?;
                doc.flatten(&list).map_err(err)?;
                save(&doc, out, &[input])
            }
            ("protect", [input, out, password]) => {
                let allow = secure::Allow {
                    print: !f.has("--no-print"),
                    copy: !f.has("--no-copy"),
                    edit: !f.has("--no-edit"),
                };
                let owner = f.get("--owner").unwrap_or("");
                let bytes = secure::protect(&read(input)?, password, owner, allow).map_err(err)?;
                write_bytes(&bytes, out, &[input])
            }
            ("unlock", [input, out, password]) => {
                let bytes = secure::unlock(&read(input)?, password).map_err(err)?;
                write_bytes(&bytes, out, &[input])
            }
            ("meta", [input]) => {
                let fields = secure::metadata(&read(input)?).map_err(err)?;
                if fields.is_empty() {
                    return Ok("no document information\n".into());
                }
                Ok(fields
                    .iter()
                    .map(|(k, v)| format!("{k:<12} {v}\n"))
                    .collect())
            }
            ("meta", [input, out]) => {
                let bytes = read(input)?;
                let bytes = if f.has("--clear") {
                    secure::clear_metadata(&bytes).map_err(err)?
                } else {
                    let sets = f.all("--set");
                    if sets.is_empty() {
                        return Err(format!("give --set Field=value or --clear\n\n{HELP}"));
                    }
                    let pairs: Vec<(&str, &str)> = sets
                        .iter()
                        .map(|s| {
                            s.split_once('=')
                                .ok_or_else(|| format!("`{s}` should be Field=value\n"))
                        })
                        .collect::<Result<_, _>>()?;
                    secure::set_metadata(&bytes, &pairs).map_err(err)?
                };
                write_bytes(&bytes, out, &[input])
            }
            ("from-images", [out, pictures @ ..]) if !pictures.is_empty() => {
                let paper = match f.get("--paper") {
                    None => None,
                    Some(p) => Some(
                        Paper::from_name(p)
                            .ok_or_else(|| format!("unknown paper `{p}`\n"))?
                            .size(),
                    ),
                };
                let margin_mm: f32 = f.num("--margin", 10.0)?;
                let paths: Vec<&Path> = pictures.iter().map(Path::new).collect();
                let doc =
                    Document::from_images(&paths, paper, margin_mm * 72.0 / 25.4).map_err(err)?;
                save(&doc, out, pictures)
            }
            ("to-images", [input, outdir]) => {
                let doc = open(input)?;
                let dpi: u32 = f.num("--dpi", 150)?;
                let ext = if f.has("--jpg") { "jpg" } else { "png" };
                std::fs::create_dir_all(outdir).map_err(|e| format!("{outdir}: {e}\n"))?;
                let stem = Path::new(input)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "page".into());
                let mut msg = String::new();
                for page in pages(&doc, &f)? {
                    let out = hc_core::files::unused(
                        &Path::new(outdir).join(format!("{stem} ({page}).{ext}")),
                    );
                    let (w, h) = doc.page_to_image(page, dpi, &out).map_err(err)?;
                    msg.push_str(&format!("wrote {} ({w} x {h} px)\n", out.display()));
                }
                Ok(msg)
            }
            _ => Err(format!("usage:\n{HELP}")),
        }
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_pdf::PageSize;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn every_edit_tool_runs_end_to_end() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-edit-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let a4 = PageSize {
            width: 595.0,
            height: 842.0,
        };
        Document::blank(&[a4, a4])
            .unwrap()
            .save(Path::new(&p("in.pdf")))
            .unwrap();
        let input = p("in.pdf");
        let ok = |v: &[&str]| run(&s(v)).expect("an edit tool").unwrap();

        ok(&[
            "number",
            &input,
            &p("n.pdf"),
            "--at",
            "bottom-right",
            "--style",
            "of-total",
        ]);
        ok(&[
            "watermark",
            &input,
            &p("w.pdf"),
            "DRAFT",
            "--opacity",
            "0.3",
            "--pages",
            "2",
        ]);
        for wrong in ["5", "0", "-1"] {
            let said = run(&s(&[
                "watermark",
                &input,
                &p("x.pdf"),
                "A",
                "--opacity",
                wrong,
            ]));
            assert!(said.unwrap().unwrap_err().contains("above 0"));
        }
        let logo = p("logo.png");
        image::RgbImage::new(40, 20).save(&logo).unwrap();
        let (out, line) = (p("logo.pdf"), ["--picture", &logo, "--size"]);
        ok(&["watermark", &input, &out, line[0], line[1], line[2], "40"]);
        let wrong = run(&s(&[
            "watermark",
            &input,
            &out,
            line[0],
            line[1],
            line[2],
            "140",
        ]));
        assert!(wrong.unwrap().unwrap_err().contains("up to 100"));
        ok(&["flatten", &input, &p("f.pdf")]);

        ok(&["protect", &input, &p("locked.pdf"), "open-me", "--no-copy"]);
        assert!(Document::open(Path::new(&p("locked.pdf"))).is_err());
        assert!(
            run(&s(&["unlock", &p("locked.pdf"), &p("u.pdf"), "nope"]))
                .unwrap()
                .is_err()
        );
        ok(&["unlock", &p("locked.pdf"), &p("u.pdf"), "open-me"]);
        assert_eq!(
            Document::open(Path::new(&p("u.pdf"))).unwrap().page_count(),
            2
        );

        ok(&[
            "meta",
            &input,
            &p("m.pdf"),
            "--set",
            "Title=نتائج",
            "--set",
            "Author=Omar",
        ]);
        let shown = ok(&["meta", &p("m.pdf")]);
        assert!(shown.contains("نتائج") && shown.contains("Omar"), "{shown}");
        ok(&["meta", &p("m.pdf"), &p("c.pdf"), "--clear"]);
        assert!(ok(&["meta", &p("c.pdf")]).contains("no document information"));

        let msg = ok(&[
            "to-images",
            &input,
            &p("pics"),
            "--dpi",
            "72",
            "--jpg",
            "--pages",
            "2",
        ]);
        assert!(
            msg.contains("in (2).jpg") && msg.contains("595 x 842"),
            "{msg}"
        );
        // A second time keeps the first pictures.
        let again = ok(&["to-images", &input, &p("pics"), "--jpg", "--pages", "2"]);
        assert!(again.contains("in (2) (2).jpg"), "{again}");
        ok(&[
            "from-images",
            &p("back.pdf"),
            &dir.join("pics").join("in (2).jpg").to_string_lossy(),
            "--paper",
            "a4",
        ]);
        assert_eq!(
            Document::open(Path::new(&p("back.pdf")))
                .unwrap()
                .page_count(),
            1
        );

        let e = run(&s(&["flatten", &input, &input])).unwrap().unwrap_err();
        assert!(e.contains("refusing to overwrite"), "{e}");
        assert!(run(&s(&["number"])).unwrap().is_err());
        assert!(run(&s(&["merge"])).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
