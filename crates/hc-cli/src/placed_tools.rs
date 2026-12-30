//! `hc link`, `hc header`, `hc bates` and `hc background`: what the app's
//! Insert tab puts on the pages of a PDF, and takes away again.

use hc_pdf::furniture::{Back, Band, Furniture, Kind, What};
use hc_pdf::links::{Links, Target};
use hc_pdf::ranges;

use crate::edit_tools::{Flags, err, open, read, write_bytes};
use crate::pdf_edit_tools::{color, lines, number, which};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Links, headers and backgrounds of a PDF (LINK is PAGE:NUMBER from `hc link list`;
WHERE is a web or mail address, or page:N; points count from the page's top left
corner; nothing overwrites IN):
  hc link list IN                     Where the links are and where they go
  hc link add IN OUT PAGE LEFT,TOP,RIGHT,BOTTOM WHERE
  hc link add IN OUT PAGE --words WORDS WHERE
                                      A link on the words wherever the page has them
  hc link change IN OUT LINK [WHERE] [--place LEFT,TOP,RIGHT,BOTTOM]
  hc link delete IN OUT LINKS         Several of a page: PAGE:NUMBER,NUMBER
  hc header list IN                   Headers, footers, Bates numbers and backgrounds
                                      that were made with Hypercube
  hc header set IN OUT [--top-left TEXT] [--top TEXT] [--top-right TEXT]
                [--bottom-left TEXT] [--bottom TEXT] [--bottom-right TEXT]
                                      {page} {pages} {date} {file} stand for the page's
                                      number, the last number, today and IN's name
  hc bates set IN OUT [--at bottom-right|top|...] [--before TEXT] [--after TEXT]
                [--digits N] [--start N]   Says the next number, for the next file
  hc background set IN OUT [--color RRGGBB] [--picture FILE] [--cover PERCENT]
                                      Pages that are scans or paint their own paper
                                      cover it
  hc header|bates|background remove IN OUT
  set replaces what was there and also takes --pages PAGES; the first two take
  --start N --size PT --color RRGGBB --margins PT,PT (top and bottom, sides)
  --date TEXT --file TEXT
";

fn usage() -> String {
    format!("wrong arguments\n\n{HELP}")
}

fn four(text: &str) -> Option<[f32; 4]> {
    let list: Vec<f32> = (text.split(',').map(|v| number(v).ok())).collect::<Option<_>>()?;
    list.try_into().ok()
}

fn place(text: &str) -> Result<[f32; 4], String> {
    four(text).ok_or_else(|| format!("`{text}`: give four numbers, as 10,20,30,40\n"))
}

fn target(text: &str) -> Result<Target, String> {
    match text.strip_prefix("page:") {
        Some(n) => (n.parse().map(Target::Page))
            .map_err(|_| format!("`{text}`: give the page as page:3\n")),
        None => hc_pdf::links::address(text).map(Target::Web).map_err(err),
    }
}

/// Runs `hc link ...`.
pub fn link(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let f = Flags::parse(&all)?;
    let load = |input: &str| Links::open(&read(input)?).map_err(|e| format!("{input}: {e}\n"));
    match f.rest.as_slice() {
        ["list", input] => {
            let mut out = String::new();
            let (mut page, mut n) = (0, 0);
            for l in load(input)?.all().map_err(err)? {
                n = if l.page == page { n + 1 } else { 1 };
                page = l.page;
                let [a, b, c, d] = l.bounds.map(|v| (v * 10.0).round() / 10.0);
                let to = match l.target {
                    Target::Page(p) => format!("page:{p}"),
                    Target::Web(to) => to,
                    Target::Other => "(something else)".into(),
                };
                out.push_str(&format!("{page}:{n}  {a},{b} to {c},{d}  {to}\n"));
            }
            Ok(if out.is_empty() {
                "no links\n".into()
            } else {
                out
            })
        }
        ["add", input, out, page, more @ ..] => {
            let page: usize =
                (page.parse()).map_err(|_| format!("`{page}` is not a page number\n"))?;
            let mut file = load(input)?;
            let (places, to) = match (more, f.get("--words")) {
                ([at, to], None) => (vec![place(at)?], to),
                ([to], Some(words)) => {
                    let (w, h) = file.page_size(page).map_err(err)?;
                    let found = open(input)?.find(page, words).map_err(err)?;
                    if found.is_empty() {
                        return Err(format!("`{words}` was not found on page {page}\n"));
                    }
                    let areas = found.iter().flat_map(|p| p.areas.iter());
                    let places =
                        areas.map(|[x, y, aw, ah]| [x * w, y * h, (x + aw) * w, (y + ah) * h]);
                    (places.collect(), to)
                }
                _ => return Err(usage()),
            };
            let to = target(to)?;
            for at in places {
                file.add(page, at, &to).map_err(err)?;
            }
            write_bytes(&file.to_bytes().map_err(err)?, out, &[input])
        }
        ["change" | "delete", input, out, link, to @ ..] => {
            let mut file = load(input)?;
            let (page, numbers) = which(link)?;
            let there = file.list(page).map_err(err)?;
            let picked = (numbers.iter())
                .map(|n| there.get(*n).map(|l| l.at))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    let has = crate::many(there.len(), "link");
                    format!("page {page} has {has}; see `hc link list`\n")
                })?;
            match (f.rest[0], to) {
                ("delete", []) => file.remove(page, &picked).map_err(err)?,
                ("change", to) if to.len() < 2 && picked.len() == 1 => {
                    let at = f.get("--place").map(place).transpose()?;
                    if to.is_empty() && at.is_none() {
                        return Err(usage());
                    }
                    if let [to] = to {
                        file.aim(page, picked[0], &target(to)?).map_err(err)?;
                    }
                    if let Some(at) = at {
                        file.place(page, picked[0], at).map_err(err)?;
                    }
                }
                _ => return Err(usage()),
            }
            write_bytes(&file.to_bytes().map_err(err)?, out, &[input])
        }
        _ => Err(usage()),
    }
}

/// The places of a header or a footer, in the order of [`Band::texts`].
const PLACES: [&str; 6] = [
    "top-left",
    "top",
    "top-right",
    "bottom-left",
    "bottom",
    "bottom-right",
];

fn band(f: &Flags, input: &str) -> Result<Band, String> {
    let usual = Band::default();
    let name = std::path::Path::new(input).file_stem().unwrap_or_default();
    let margins = match f.get("--margins") {
        None => usual.margins,
        Some(v) => (v.split_once(','))
            .and_then(|(a, b)| Some([number(a).ok()?, number(b).ok()?]))
            .ok_or_else(|| format!("`{v}`: give two numbers, as 28,40\n"))?,
    };
    let text = |flag: &str| f.get(flag).map(lines);
    Ok(Band {
        texts: PLACES.map(|p| text(&format!("--{p}")).unwrap_or_default()),
        size: f.num("--size", usual.size)?,
        color: f.get("--color").map_or(Ok(usual.color), color)?,
        margins,
        start: f.num("--start", 1)?,
        date: text("--date").unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string()),
        file: text("--file").unwrap_or_else(|| name.to_string_lossy().into_owned()),
        before: text("--before").unwrap_or_default(),
        after: text("--after").unwrap_or_default(),
        digits: f.num("--digits", usual.digits)?,
    })
}

/// Runs `hc header ...`, `hc bates ...` and `hc background ...`.
pub fn standing(kind: Kind, args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let f = Flags::parse(&all)?;
    let load = |input: &str| Furniture::open(&read(input)?).map_err(|e| format!("{input}: {e}\n"));
    match f.rest.as_slice() {
        ["list", input] => {
            let found = load(input)?.list();
            let out: String = found.iter().map(|f| told(&f.what, &f.pages)).collect();
            Ok(match out.is_empty() {
                true => "nothing that Hypercube has put there\n".into(),
                false => out,
            })
        }
        ["remove", input, out] => {
            let mut file = load(input)?;
            if file.remove(kind).map_err(err)? == 0 {
                return Err(format!(
                    "{input}: Hypercube has put no {} there\n",
                    kind.name()
                ));
            }
            write_bytes(&file.to_bytes().map_err(err)?, out, &[input])
        }
        ["set", input, out] => {
            let mut file = load(input)?;
            let mut pages = match f.get("--pages") {
                Some(list) => ranges::parse(list, file.pages()).map_err(err)?,
                None => (1..=file.pages()).collect(),
            };
            pages.sort_unstable();
            pages.dedup();
            let mut next = String::new();
            let what = match kind {
                Kind::Header => What::Header(band(&f, input)?),
                Kind::Bates => {
                    let mut b = band(&f, input)?;
                    let at = f.get("--at").unwrap_or("bottom-right");
                    let at = PLACES.iter().position(|p| *p == at).ok_or_else(usage)?;
                    b.texts[at] = "{bates}".into();
                    next = format!("the next number is {}\n", b.start + pages.len());
                    What::Bates(b)
                }
                Kind::Background => What::Background(Back {
                    color: f.get("--color").map(color).transpose()?,
                    picture: f.get("--picture").map(read).transpose()?,
                    cover: f.get("--cover").map_or(Ok(100.0), number)? / 100.0,
                }),
            };
            file.put(&what, &pages).map_err(err)?;
            let done = write_bytes(&file.to_bytes().map_err(err)?, out, &[input])?;
            Ok(done + &next)
        }
        _ => Err(usage()),
    }
}

/// A line of the list.
fn told(what: &What, pages: &[usize]) -> String {
    let mut out = what.kind().name().to_string();
    match what {
        What::Header(b) | What::Bates(b) => {
            for (place, text) in PLACES.iter().zip(&b.texts) {
                if !text.is_empty() {
                    out.push_str(&format!("  {place}: {}", text.replace('\n', "\\n")));
                }
            }
            if what.kind() == Kind::Bates {
                out.push_str(&format!("  from {}{}{}", b.before, b.start, b.after));
            }
        }
        What::Background(b) => {
            if let Some([r, g, blue]) = b.color {
                out.push_str(&format!("  {r:02x}{g:02x}{blue:02x}"));
            }
            if b.picture.is_some() {
                out.push_str("  a picture");
            }
        }
    }
    let list: Vec<String> = pages.iter().map(usize::to_string).collect();
    format!("{out}  on {}\n", list.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn links_headers_numbers_and_backgrounds() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-placed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let input = p("in.pdf");
        let mut doc = hc_pdf::Document::blank(&[size; 3]).unwrap();
        let area = hc_pdf::markup::Area {
            page: 1,
            x: 0.1,
            y: 0.1,
            w: 0.6,
            h: 0.05,
        };
        doc.add_text(area, "See the report and the report", [0; 3])
            .unwrap();
        doc.save(std::path::Path::new(&input)).unwrap();
        let go = |args: &[&str]| link(&all(args));
        assert_eq!(go(&["list", &input]).unwrap(), "no links\n");
        let (a, b, c) = (p("a.pdf"), p("b.pdf"), p("c.pdf"));
        go(&["add", &input, &a, "1", "--words", "report", "example.org"]).unwrap();
        go(&["add", &a, &b, "2", "10,20,30,40", "page:3"]).unwrap();
        let list = go(&["list", &b]).unwrap();
        assert_eq!(list.lines().count(), 3, "{list}");
        assert!(list.contains("https://example.org\n"), "{list}");
        assert!(list.contains("2:1  10,20 to 30,40  page:3\n"), "{list}");
        go(&[
            "change",
            &b,
            &c,
            "2:1",
            "sam@example.org",
            "--place",
            "1,2,3,4",
        ])
        .unwrap();
        let list = go(&["list", &c]).unwrap();
        assert!(list.contains("2:1  1,2 to 3,4  mailto:sam@"), "{list}");
        go(&["delete", &c, &a, "1:1,2"]).unwrap();
        assert_eq!(go(&["list", &a]).unwrap().lines().count(), 1);
        let x = p("x.pdf");
        for wrong in [
            &["add", &b, &x, "1", "--words", "zebra", "a.org"][..],
            &["add", &b, &x, "1", "1,2,3,4", "javascript:x"],
            &["add", &b, &x, "1", "1,2,3,4", "page:7"],
            &["add", &b, &b, "1", "1,2,3,4", "page:1"],
            &["change", &b, &x, "1:1"],
            &["change", &b, &x, "1:9", "a.org"],
            &["delete", &b, &x, "3:1"],
        ] {
            assert!(go(wrong).is_err(), "{wrong:?}");
        }

        let go = |kind, args: &[&str]| standing(kind, &all(args));
        let h = Kind::Header;
        let texts = ["--top-left", "{file}", "--bottom", "{page}/{pages}"];
        go(
            h,
            &[&["set", &input, &a, "--pages", "2-3"][..], &texts].concat(),
        )
        .unwrap();
        let said = go(
            Kind::Bates,
            &[
                "set", &a, &b, "--before", "HC", "--start", "7", "--digits", "4",
            ],
        );
        assert!(said.unwrap().ends_with("the next number is 10\n"));
        go(Kind::Background, &["set", &b, &c, "--color", "ffffcc"]).unwrap();
        let list = go(h, &["list", &c]).unwrap();
        assert_eq!(list.lines().count(), 3, "{list}");
        assert!(
            list.contains("header  top-left: {file}  bottom: {page}/{pages}  on 2,3\n"),
            "{list}"
        );
        assert!(list.contains("background  ffffcc  on 1,2,3\n"), "{list}");
        let text = hc_pdf::Document::open(std::path::Path::new(&c)).unwrap();
        let text = text.text(&[3]).unwrap();
        for has in ["in", "2/2", "HC0009"] {
            assert!(text.contains(has), "{text}");
        }
        for (i, kind) in Kind::ALL.into_iter().enumerate() {
            let (from, to) = (p(&format!("r{i}.pdf")), p(&format!("r{}.pdf", i + 1)));
            go(kind, &["remove", if i == 0 { &c } else { &from }, &to]).unwrap();
        }
        assert!(
            go(h, &["list", &p("r3.pdf")])
                .unwrap()
                .starts_with("nothing")
        );
        assert!(go(h, &["remove", &input, &x]).is_err());
        assert!(go(h, &["set", &input, &x]).is_err());
        assert!(go(Kind::Background, &["set", &input, &x]).is_err());
        assert!(!dir.join("x.pdf").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
