//! `hc comment`: the comments on the pages of a PDF, as the app's Comment tab
//! and its list of comments work with them.

use std::path::Path;

use hc_pdf::comments::{Change, Comment, Comments, Kind, New, stamp_ratio, text_box};

use crate::edit_tools::{Flags, err, guard, open};
use crate::pdf_edit_tools::{color, lines, number, which};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Comments on a PDF, those made in other programs too (COMMENT is PAGE:NUMBER from
`hc comment list`; points count from the page's top left corner; nothing
overwrites IN):
  hc comment list IN                  List comments with their answers
  hc comment add IN OUT PAGE highlight|underline|strike|squiggly --words WORDS
                                      Mark words wherever the page has them
  hc comment add IN OUT PAGE note|text|stamp X,Y TEXT
  hc comment add IN OUT PAGE stamp X,Y --picture FILE [--size HEIGHT]
  hc comment add IN OUT PAGE box|ellipse|line|arrow|pen|marker|polygon|polyline
                 \"X,Y X,Y ...\"        Two points, or more for the last four kinds
  hc comment answer IN OUT COMMENT TEXT
  hc comment change IN OUT COMMENT [--text TEXT] [--move RIGHT,DOWN]
  hc comment delete IN OUT COMMENTS   A comment goes with its answers; give several
                                      of a page as PAGE:NUMBER,NUMBER
  add and change also take: --color RRGGBB --fill RRGGBB|none --width PT
  --cover PERCENT (0 is not seen, 100 is solid) --size PT (of the letters);
  add and answer also take: --author NAME
";

/// Runs `hc comment ...`.
pub fn run(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let f = Flags::parse(&all)?;
    match f.rest.as_slice() {
        ["list", input] => Ok(list(&read(input)?.all().map_err(err)?)),
        ["add", input, out, page, kind, more @ ..] => {
            guard(out, &[input])?;
            let page = (page.parse()).map_err(|_| format!("`{page}` is not a page number\n"))?;
            let kind = Kind::from_name(kind).ok_or_else(usage)?;
            let mut file = read(input)?;
            for new in new(input, page, kind, more, &f)? {
                file.add(page, &new).map_err(err)?;
            }
            save(file, out)
        }
        ["answer", input, out, comment, text] => {
            guard(out, &[input])?;
            let mut file = read(input)?;
            let (page, n) = one(&file, comment)?;
            file.answer(page, n, &lines(text), f.get("--author").unwrap_or(""))
                .map_err(err)?;
            save(file, out)
        }
        ["change", input, out, comment] => {
            guard(out, &[input])?;
            let mut file = read(input)?;
            let (page, n) = one(&file, comment)?;
            let mut changes = looks(&f)?;
            if let Some(by) = f.get("--move") {
                let by = (point(by)).ok_or_else(|| format!("`{by}`: give two numbers, as 10,20\n"));
                changes.push(Change::Move(by?));
            }
            if let Some(text) = f.get("--text") {
                changes.push(Change::Text(lines(text)));
            }
            if changes.is_empty() {
                return Err(usage());
            }
            file.change(page, n, &changes).map_err(err)?;
            save(file, out)
        }
        ["delete", input, out, comments] => {
            guard(out, &[input])?;
            let mut file = read(input)?;
            let (page, list) = several(&file, comments)?;
            file.delete(page, &list).map_err(err)?;
            save(file, out)
        }
        _ => Err(usage()),
    }
}

fn usage() -> String {
    format!("wrong arguments for `hc comment`\n\n{HELP}")
}

fn read(input: &str) -> Result<Comments, String> {
    let bytes = std::fs::read(input).map_err(|e| format!("{input}: {e}\n"))?;
    Comments::open(&bytes).map_err(|e| format!("{input}: {e}\n"))
}

fn save(mut file: Comments, out: &str) -> Result<String, String> {
    let bytes = file.to_bytes().map_err(err)?;
    hc_core::files::write(Path::new(out), bytes).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

/// The comments of a page that are listed, by their numbers.
fn several(file: &Comments, text: &str) -> Result<(usize, Vec<usize>), String> {
    let (page, numbers) = which(text)?;
    let all = file.list(page).map_err(err)?;
    let list = (numbers.iter())
        .map(|n| {
            all.get(*n).map(|c| c.at).ok_or_else(|| {
                let has = crate::many(all.len(), "comment");
                format!("page {page} has {has}; see `hc comment list`\n")
            })
        })
        .collect::<Result<_, _>>()?;
    Ok((page, list))
}

fn one(file: &Comments, text: &str) -> Result<(usize, usize), String> {
    match several(file, text)? {
        (page, list) if list.len() == 1 => Ok((page, list[0])),
        _ => Err("give one comment\n".into()),
    }
}

fn point(text: &str) -> Option<[f32; 2]> {
    let (x, y) = text.split_once(',')?;
    let read = |v: &str| v.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    Some([read(x)?, read(y)?])
}

/// The changes of the look that were asked for.
fn looks(f: &Flags) -> Result<Vec<Change>, String> {
    let mut out = Vec::new();
    if let Some(v) = f.get("--color") {
        out.push(Change::Color(color(v)?));
    }
    if let Some(v) = f.get("--fill") {
        out.push(Change::Fill(match v {
            "none" => None,
            v => Some(color(v)?),
        }));
    }
    if let Some(v) = f.get("--width") {
        out.push(Change::Width(number(v)?));
    }
    if let Some(v) = f.get("--cover") {
        out.push(Change::Cover(number(v)? / 100.0));
    }
    if let Some(v) = f.get("--size") {
        out.push(Change::TextSize(number(v)?));
    }
    Ok(out)
}

/// The comments a command asks for: one, or one for each place of the words.
fn new(input: &str, page: usize, kind: Kind, more: &[&str], f: &Flags) -> Result<Vec<New>, String> {
    let mut like = New::new(kind, Vec::new());
    like.author = f.get("--author").unwrap_or("").to_string();
    for change in looks(f)? {
        let s = &mut like.style;
        match change {
            Change::Color(v) => s.color = v,
            Change::Fill(v) => s.fill = v,
            Change::Width(v) => s.width = v.max(0.0),
            Change::Cover(v) => s.cover = v.clamp(0.05, 1.0),
            Change::TextSize(v) => s.size = v.clamp(2.0, 300.0),
            _ => {}
        }
    }
    let at = |text: &str| point(text).ok_or_else(|| format!("`{text}`: give a point, as 72,100\n"));
    if kind.on_words() {
        let words = f.get("--words").ok_or_else(usage)?;
        like.text = more.join(" ");
        let doc = open(input)?;
        let (w, h) = read(input)?.page_size(page).map_err(err)?;
        let found = doc.find(page, words).map_err(err)?;
        if found.is_empty() {
            return Err(format!("`{words}` was not found on page {page}\n"));
        }
        return Ok(found
            .iter()
            .map(|place| New {
                lines: (place.areas.iter())
                    .map(|[x, y, aw, ah]| {
                        let (l, t, r, b) = (x * w, y * h, (x + aw) * w, (y + ah) * h);
                        vec![[l, t], [r, t], [r, b], [l, b]]
                    })
                    .collect(),
                ..like.clone()
            })
            .collect());
    }
    match (kind, more) {
        (Kind::Note, [place, text]) => {
            like.lines = vec![vec![at(place)?]];
            like.text = lines(text);
        }
        (Kind::Text, [place, text]) => {
            like.text = lines(text);
            let [x, y] = at(place)?;
            let (w, h) = text_box(&like.text, &like.style);
            like.lines = vec![vec![[x, y], [x + w, y + h]]];
        }
        (Kind::Stamp, [place, text @ ..]) => {
            let [x, y] = at(place)?;
            let tall = f.get("--size").map(number).transpose()?.unwrap_or(42.0);
            let wide = match (f.get("--picture"), text) {
                (Some(file), []) => {
                    let data = std::fs::read(file).map_err(|e| format!("{file}: {e}\n"))?;
                    like.picture = Some(data);
                    tall * 4.0
                }
                (None, [text]) => {
                    like.text = lines(text);
                    tall * stamp_ratio(&like.text)
                }
                _ => return Err(usage()),
            };
            like.lines = vec![vec![[x, y], [x + wide, y + tall]]];
        }
        (_, [points]) => {
            let points: Vec<[f32; 2]> = (points.split_whitespace())
                .map(at)
                .collect::<Result<_, _>>()?;
            like.lines = vec![points];
        }
        _ => return Err(usage()),
    }
    Ok(vec![like])
}

/// The list, answers under what they answer.
fn list(all: &[Comment]) -> String {
    let mut out = String::new();
    let mut number = 0;
    let mut page = 0;
    // The numbers count what the page has, answers included.
    let numbers: Vec<usize> = (all.iter())
        .map(|c| {
            if c.page != page {
                (page, number) = (c.page, 0);
            }
            number += 1;
            number
        })
        .collect();
    fn put(all: &[Comment], numbers: &[usize], i: usize, deep: usize, out: &mut String) {
        let c = &all[i];
        let [l, t, r, b] = c.bounds.map(|v| (v * 10.0).round() / 10.0);
        out.push_str(&format!(
            "{}:{}  {}",
            c.page,
            numbers[i],
            "  ".repeat(deep.min(12))
        ));
        match deep {
            0 => {
                let [red, green, blue] = c.style.color;
                out.push_str(&format!(
                    "{}  {l},{t} to {r},{b}  {red:02x}{green:02x}{blue:02x}",
                    c.kind.name()
                ));
            }
            _ => out.push_str("answer"),
        }
        for (what, there) in [("locked", c.locked), ("hidden", c.hidden && deep == 0)] {
            if there {
                out.push_str(&format!(", {what}"));
            }
        }
        if let Some(state) = &c.state {
            out.push_str(&format!(", {}", state.to_lowercase()));
        }
        if !c.author.is_empty() {
            out.push_str(&format!("  [{}]", c.author));
        }
        if !c.text.is_empty() {
            out.push_str(&format!("  {}", c.text.replace('\n', "\\n")));
        }
        out.push('\n');
        for (j, other) in all.iter().enumerate() {
            if other.page == c.page && other.answers.or(other.part_of) == Some(c.at) {
                put(all, numbers, j, deep + 1, out);
            }
        }
    }
    for (i, c) in all.iter().enumerate() {
        if c.answers.or(c.part_of).is_none() {
            put(all, &numbers, i, 0, &mut out);
        }
    }
    if out.is_empty() {
        return "no comments\n".into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(args: &[&str]) -> Result<String, String> {
        run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn comments_are_added_answered_changed_and_deleted() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-comment-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let input = p("in.pdf");
        let mut doc = hc_pdf::Document::blank(&[size]).unwrap();
        let area = hc_pdf::markup::Area {
            page: 1,
            x: 0.1,
            y: 0.1,
            w: 0.6,
            h: 0.05,
        };
        doc.add_text(area, "Take 5 mg daily, then 5 mg more", [0; 3])
            .unwrap();
        doc.save(Path::new(&input)).unwrap();
        assert_eq!(go(&["list", &input]).unwrap(), "no comments\n");

        let two = p("1.pdf");
        let picture = p("dot.png");
        image::RgbaImage::from_pixel(8, 4, image::Rgba([0, 0, 255, 255]))
            .save(&picture)
            .unwrap();
        let mut at = input.clone();
        for (i, more) in [
            &["highlight", "--words", "5 mg"][..],
            &["note", "300,300", "Why?\\nReally", "--author", "Omar"],
            &[
                "text",
                "50,400",
                "مرحبا",
                "--size",
                "20",
                "--fill",
                "ffffee",
            ],
            &["stamp", "50,500", "APPROVED", "--color", "008000"],
            &["stamp", "300,500", "--picture", &picture],
            &["arrow", "50,600 200,650", "--width", "4", "--cover", "50"],
            &["pen", "300,600 320,640 340,600"],
        ]
        .iter()
        .enumerate()
        {
            let out = p(&format!("a{i}.pdf"));
            let mut args = vec!["add", &at, &out, "1"];
            args.extend(*more);
            go(&args).unwrap();
            at = out;
        }
        let list = go(&["list", &at]).unwrap();
        // Two places of the words, and one of everything else.
        assert_eq!(list.lines().count(), 8, "{list}");
        assert!(list.contains("1:3  note  300,300 to 320,320  ffc800  [Omar]  Why?\\nReally"));
        assert!(list.contains("008000  APPROVED"), "{list}");
        go(&["answer", &at, &two, "1:3", "Because", "--author", "Sara"]).unwrap();
        let list = go(&["list", &two]).unwrap();
        assert!(
            list.contains("Really\n1:9    answer  [Sara]  Because\n"),
            "{list}"
        );
        let changed = p("2.pdf");
        let args = ["change", &two, &changed, "1:4", "--color", "0000ff"];
        go(&[&args[..], &["--move", "10,-20", "--text", "Hello"]].concat()).unwrap();
        let list = go(&["list", &changed]).unwrap();
        assert!(list.contains("1:4  text  60,380"), "{list}");
        assert!(list.contains("0000ff  Hello"), "{list}");
        let less = p("3.pdf");
        go(&["delete", &two, &less, "1:3,1"]).unwrap();
        let list = go(&["list", &less]).unwrap();
        assert_eq!(list.lines().count(), 6, "{list}");
        for wrong in [
            &[
                "add",
                &two,
                &p("x.pdf"),
                "1",
                "highlight",
                "--words",
                "zebra",
            ][..],
            &["add", &two, &p("x.pdf"), "1", "box", "10,10"],
            &["add", &two, &p("x.pdf"), "3", "note", "1,1", "x"],
            &["add", &two, &two, "1", "note", "1,1", "x"],
            &["change", &two, &p("x.pdf"), "1:1", "--move", "1,1"],
            &["change", &two, &p("x.pdf"), "1:77", "--text", "x"],
            &["change", &two, &p("x.pdf"), "1:1"],
            &["delete", &two, &p("x.pdf"), "1"],
        ] {
            assert!(go(wrong).is_err(), "{wrong:?}");
        }
        assert!(!dir.join("x.pdf").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
