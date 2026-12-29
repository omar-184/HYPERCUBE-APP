//! `hc edit`: changes the text, pictures and shapes a PDF already has, as the
//! app's editor does.

use std::path::Path;

use hc_pdf::Document;
use hc_pdf::editor::{
    Align, Change, Content, Line, Look, Outcome, Restyle, Thing, ThingKind, add_picture, around,
    families, line_up, middle, moved, sized, space_out, turned,
};

use crate::edit_tools::{Flags, err, guard, open, pages};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Edit the text of a PDF (BLOCK is PAGE:NUMBER from `hc edit blocks`; \\n in TEXT
starts a new line; nothing overwrites IN):
  hc edit blocks IN [--pages PAGES]   List paragraphs, headings and table cells
  hc edit set IN OUT BLOCK TEXT       Give a block new text, in its own font
  hc edit replace IN OUT OLD NEW [--pages PAGES] [--parts] [--case]
                                      Replace words everywhere (--parts: also inside
                                      longer words and numbers; --case: capitals matter)
  hc edit style IN OUT BLOCK [--words WORDS] [--font NAME] [--size PT] [--color RRGGBB]
                [--bold yes|no] [--italic yes|no] [--underline yes|no] [--strike yes|no]
                [--align left|center|right|justify] [--leading PT] [--width PT]
                                      Change a block's look, or only that of WORDS in it
  hc edit move IN OUT BLOCK RIGHT DOWN
                                      Move a block, in points (negative: left, up)
  hc edit delete IN OUT BLOCK
  hc edit add IN OUT PAGE X,Y TEXT [look as for style]
                                      Write new text; X,Y are parts of the page (0 to 1)
                                      from its top left corner
  hc edit fonts                       List the fonts that can be used
Edit the pictures and drawn shapes of a PDF (THINGS is PAGE:NUMBER or
PAGE:NUMBER,NUMBER from `hc edit things`; points count from the top left corner):
  hc edit things IN [--pages PAGES]   List pictures, shapes and groups
  hc edit picture add IN OUT PAGE FILE [--place X,Y,WIDTH,HEIGHT]
  hc edit picture replace IN OUT THING FILE
  hc edit picture save IN THING FILE  Save a picture as the file has it
  hc edit thing move IN OUT THINGS RIGHT DOWN
  hc edit thing copy IN OUT THINGS RIGHT DOWN
  hc edit thing size IN OUT THINGS WIDTH% [HEIGHT%]
  hc edit thing turn IN OUT THINGS DEGREES      (clockwise)
  hc edit thing flip IN OUT THINGS across|down
  hc edit thing crop IN OUT THINGS LEFT,TOP,RIGHT,BOTTOM
                                      Hide parts, in percent (`uncrop` shows them again;
                                      what is hidden stays in the file)
  hc edit thing cover IN OUT THINGS PERCENT     (0 is not seen, 100 is solid)
  hc edit thing fill|line IN OUT THINGS RRGGBB|none
  hc edit thing width IN OUT THINGS PT          Thickness of the line
  hc edit thing align IN OUT THINGS left|center|right|top|middle|bottom
  hc edit thing space IN OUT THINGS across|down Make the room between them the same
  hc edit thing front|back|forward|backward|uncrop|apart|delete IN OUT THINGS
";

/// Runs `hc edit ...`.
pub fn run(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let f = Flags::parse(&all)?;
    match f.rest.as_slice() {
        ["fonts"] => Ok(families().iter().map(|n| format!("{n}\n")).collect()),
        ["blocks", input] => blocks(&open(input)?, &f),
        ["set", input, out, block, text] => change(input, out, block, |c| {
            c.set_text(&lines(text));
            Ok(())
        }),
        ["delete", input, out, block] => change(input, out, block, |c| {
            c.set_text("");
            Ok(())
        }),
        ["move", input, out, block, right, down] => {
            let by = |v: &str| -> Result<f32, String> {
                v.parse().map_err(|_| format!("`{v}` is not a number\n"))
            };
            let moved = (by(right)?, by(down)?);
            change(input, out, block, |c| {
                c.moved = moved;
                Ok(())
            })
        }
        ["style", input, out, block] => {
            let look = restyle(&f)?;
            change(input, out, block, |c| {
                let places = match f.get("--words") {
                    None => vec![(0, c.len())],
                    Some(words) => c.find_all(words, false, false),
                };
                if places.is_empty() {
                    return Err("those words are not in the block\n".into());
                }
                for (from, to) in places {
                    c.restyle(from, to, &look);
                }
                set(c, &f)
            })
        }
        ["replace", input, out, old, new] => {
            guard(out, &[input])?;
            let mut doc = open(input)?;
            let list = pages(&doc, &f)?;
            let (n, replaced) = doc
                .replace_everywhere(&list, old, new, f.has("--case"), !f.has("--parts"))
                .map_err(err)?;
            if n == 0 {
                return Err(format!("`{old}` was not found in the page text\n"));
            }
            let notes = fonts_note(&replaced);
            save(&doc, out).map(|s| format!("{s}{} replaced\n{notes}", crate::many(n, "place")))
        }
        ["add", input, out, page, place, text] => {
            guard(out, &[input])?;
            let page = (page.parse()).map_err(|_| format!("`{page}` is not a page number\n"))?;
            let at = (place.split_once(','))
                .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
                .filter(|(x, y)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y))
                .ok_or_else(|| format!("`{place}`: give two parts of the page, as 0.1,0.25\n"))?;
            let mut doc = open(input)?;
            let mut content = Content::new(Look::plain(12.0), 300.0);
            content.restyle(0, 0, &restyle(&f)?);
            content.set_text(&lines(text));
            content.rtl = content.reads_rtl();
            if content.rtl {
                content.align = Align::Right;
            }
            set(&mut content, &f)?;
            let outcome = doc.write_new(page, at, &content).map_err(err)?;
            save(&doc, out).map(|s| s + &notes(&outcome))
        }
        ["things", input] => things(&open(input)?, &f),
        ["picture", "add", input, out, page, file] => {
            guard(out, &[input, file])?;
            let page = (page.parse()).map_err(|_| format!("`{page}` is not a page number\n"))?;
            let place = f.get("--place").map(four).transpose()?;
            let picture = std::fs::read(file).map_err(|e| format!("{file}: {e}\n"))?;
            let bytes = open(input)?.to_bytes().map_err(err)?;
            let (bytes, _) = add_picture(&bytes, page, &picture, place).map_err(err)?;
            save(&Document::from_bytes(bytes).map_err(err)?, out)
        }
        ["picture", "replace", input, out, thing, file] => {
            let picture = std::fs::read(file).map_err(|e| format!("{file}: {e}\n"))?;
            alter(input, out, thing, |_, list| {
                Ok(vec![Change::Replace(picture.clone()); list.len()])
            })
        }
        ["picture", "save", input, thing, file] => {
            guard(file, &[input])?;
            let (page, list) = which(thing)?;
            let [thing] = list[..] else {
                return Err("give one picture to save\n".into());
            };
            let (data, ending) = open(input)?.picture_file(page, thing).map_err(err)?;
            // The name says one kind, the picture may be the other.
            let path = Path::new(file).with_extension(ending);
            guard(&path.to_string_lossy(), &[input])?;
            hc_core::files::write(&path, data).map_err(|e| format!("{e}\n"))?;
            Ok(format!("wrote {}\n", path.display()))
        }
        ["thing", what, input, out, thing, more @ ..] => alter(input, out, thing, |size, list| {
            changes(what, more, size, list)
        }),
        _ => Err(format!("wrong arguments for `hc edit`\n\n{HELP}")),
    }
}

/// `PAGE:NUMBER,NUMBER`, counted from 1.
pub(crate) fn which(text: &str) -> Result<(usize, Vec<usize>), String> {
    (text.split_once(':'))
        .and_then(|(p, list)| {
            let list: Option<Vec<usize>> = (list.split(','))
                .map(|n| n.trim().parse::<usize>().ok()?.checked_sub(1))
                .collect();
            Some((p.trim().parse().ok()?, list?))
        })
        .ok_or_else(|| format!("`{text}`: give PAGE:NUMBER, as the list shows\n"))
}

pub(crate) fn number(v: &str) -> Result<f32, String> {
    (v.trim_end_matches('%').trim().parse())
        .ok()
        .filter(|n: &f32| n.is_finite())
        .ok_or_else(|| format!("`{v}` is not a number\n"))
}

fn four(text: &str) -> Result<[f32; 4], String> {
    let list: Vec<f32> = text.split(',').map(number).collect::<Result<_, _>>()?;
    <[f32; 4]>::try_from(list).map_err(|_| format!("`{text}`: give four numbers, as 10,20,30,40\n"))
}

/// What a command does to each of the things.
fn changes(
    what: &str,
    more: &[&str],
    page: (f32, f32),
    list: &[Thing],
) -> Result<Vec<Change>, String> {
    let boxes: Vec<[f32; 4]> = list.iter().map(|t| t.bounds).collect();
    let around = around(&boxes);
    let all = |c: Change| Ok(vec![c; list.len()]);
    let by = |v: Vec<(f32, f32)>| {
        Ok((v.into_iter())
            .map(|(x, y)| Change::Place(moved(x, y)))
            .collect())
    };
    let ink = |v: &str| match v {
        "none" => Ok(None),
        v => color(v).map(Some),
    };
    match (what, more) {
        ("move", [x, y]) => all(Change::Place(moved(number(x)?, number(y)?))),
        ("copy", [x, y]) => all(Change::Copy(moved(number(x)?, number(y)?))),
        ("size", [w, rest @ ..]) => {
            let h = rest.first().unwrap_or(w);
            let part = |v: &str| Ok::<f64, String>(f64::from(number(v)?) / 100.0);
            let (w, h) = (part(w)?, part(h)?);
            if !(w > 0.0 && h > 0.0) {
                return Err("give percents above 0\n".into());
            }
            all(Change::Place(sized((around[0], around[1]), w, h)))
        }
        ("turn", [d]) => all(Change::Place(turned(middle(around), number(d)?.into()))),
        ("flip", ["across"]) => all(Change::Place(sized(middle(around), -1.0, 1.0))),
        ("flip", ["down"]) => all(Change::Place(sized(middle(around), 1.0, -1.0))),
        ("crop", [v]) => all(Change::Crop(four(v)?.map(|v| v / 100.0))),
        ("cover", [v]) => all(Change::Cover(number(v)? / 100.0)),
        ("fill", [v]) => all(Change::Fill(ink(v)?)),
        ("line", [v]) => all(Change::Stroke(ink(v)?)),
        ("width", [v]) => all(Change::Width(number(v)?)),
        ("align", [side]) => {
            let line = match *side {
                "left" => Line::Left,
                "center" | "centre" => Line::Center,
                "right" => Line::Right,
                "top" => Line::Top,
                "middle" => Line::Middle,
                "bottom" => Line::Bottom,
                _ => {
                    return Err(format!(
                        "align {side}: left, center, right, top, middle or bottom\n"
                    ));
                }
            };
            by(line_up(&boxes, line, page))
        }
        ("space", [way @ ("across" | "down")]) => by(space_out(&boxes, *way == "down")),
        ("front", []) => all(Change::Front),
        ("back", []) => all(Change::Back),
        ("forward", []) => all(Change::Forward),
        ("backward", []) => all(Change::Backward),
        ("uncrop", []) => all(Change::Whole),
        ("apart", []) => all(Change::Apart),
        ("delete", []) => all(Change::Delete),
        _ => Err(format!("wrong arguments for `hc edit thing`\n\n{HELP}")),
    }
}

/// Changes things of a page and saves the result.
fn alter(
    input: &str,
    out: &str,
    thing: &str,
    make: impl Fn((f32, f32), &[Thing]) -> Result<Vec<Change>, String>,
) -> Result<String, String> {
    guard(out, &[input])?;
    let (page, numbers) = which(thing)?;
    let mut doc = open(input)?;
    let things = doc.things(page).map_err(err)?;
    let chosen: Vec<Thing> = (numbers.iter())
        .map(|n| {
            things.list.get(*n).cloned().ok_or_else(|| {
                let has = crate::many(things.list.len(), "picture or shape");
                format!("page {page} has {has}; see `hc edit things`\n")
            })
        })
        .collect::<Result<_, _>>()?;
    let changes = make(things.size, &chosen)?;
    let list: Vec<(usize, Change)> = numbers.into_iter().zip(changes).collect();
    doc.change_things(page, &list).map_err(err)?;
    save(&doc, out)
}

fn things(doc: &Document, f: &Flags) -> Result<String, String> {
    let mut out = String::new();
    let round = |v: f32| (v * 10.0).round() / 10.0;
    let ink = |c: Option<[u8; 3]>| match c {
        Some([r, g, b]) => format!("{r:02x}{g:02x}{b:02x}"),
        None => "a pattern".into(),
    };
    for page in pages(doc, f)? {
        let things = doc.things(page).map_err(err)?;
        for (i, t) in things.list.iter().enumerate() {
            let [l, top, r, b] = t.bounds.map(round);
            let mut what = match t.kind {
                ThingKind::Picture => "picture".to_string(),
                ThingKind::Shape => "shape".to_string(),
                ThingKind::Group => "group".to_string(),
            };
            if let Some((w, h)) = t.pixels {
                what.push_str(&format!(", {w} x {h} pixels"));
            }
            if let Some(c) = t.fill {
                what.push_str(&format!(", filled with {}", ink(c)));
            }
            if let Some(c) = t.stroke {
                what.push_str(&format!(", line {} of {} pt", ink(c), round(t.width)));
            }
            if t.cut {
                what.push_str(", cropped");
            }
            if t.locked.is_some() {
                what.push_str(", locked");
            }
            out.push_str(&format!("{page}:{}  {l},{top} to {r},{b}  {what}\n", i + 1));
        }
    }
    if out.is_empty() {
        return Ok("no pictures or drawn shapes\n".into());
    }
    Ok(out)
}

/// `\n` as typed on a command line.
pub(crate) fn lines(text: &str) -> String {
    text.replace("\\n", "\n")
}

fn blocks(doc: &Document, f: &Flags) -> Result<String, String> {
    let mut out = String::new();
    for page in pages(doc, f)? {
        for (i, b) in (doc.text_blocks(page).map_err(err)?.iter()).enumerate() {
            let [left, top, right, bottom] = b.bounds;
            let look = b.content.look_at(0);
            let text = match &b.locked {
                Some(why) => format!("({why})"),
                None => b.content.text().replace('\n', "\\n"),
            };
            out.push_str(&format!(
                "{page}:{}  {left:.3},{top:.3} to {right:.3},{bottom:.3}  {} {}  {text}\n",
                i + 1,
                look.font,
                (look.size * 10.0).round() / 10.0,
            ));
        }
    }
    if out.is_empty() {
        return Ok("no text that can be edited; a scanned page needs `hc ocr` first\n".into());
    }
    Ok(out)
}

/// Changes one block and saves the result.
fn change(
    input: &str,
    out: &str,
    block: &str,
    edit: impl FnOnce(&mut Content) -> Result<(), String>,
) -> Result<String, String> {
    guard(out, &[input])?;
    let (page, number) = (block.split_once(':'))
        .and_then(|(p, n)| Some((p.parse::<usize>().ok()?, n.parse::<usize>().ok()?)))
        .filter(|(_, n)| *n > 0)
        .ok_or_else(|| format!("`{block}`: give PAGE:NUMBER, as `hc edit blocks` lists\n"))?;
    let mut doc = open(input)?;
    let list = doc.text_blocks(page).map_err(err)?;
    let found = (list.get(number - 1)).ok_or_else(|| {
        let has = crate::many(list.len(), "block");
        format!("page {page} has {has} of text; see `hc edit blocks`\n")
    })?;
    let mut content = found.content.clone();
    edit(&mut content)?;
    let outcome = (doc.write_block(page, number - 1, &content)).map_err(err)?;
    save(&doc, out).map(|s| s + &notes(&outcome))
}

fn save(doc: &Document, out: &str) -> Result<String, String> {
    doc.save(Path::new(out))
        .map_err(|e| format!("{out}: {e}\n"))?;
    let pages = crate::many(doc.page_count(), "page");
    Ok(format!("wrote {out} ({pages})\n"))
}

fn notes(outcome: &Outcome) -> String {
    let mut out = fonts_note(&outcome.replaced);
    if outcome.overflows {
        out.push_str("note: the text now runs over what is below it, or off the page\n");
    }
    out
}

fn fonts_note(replaced: &[(String, String)]) -> String {
    (replaced.iter())
        .map(|(was, now)| {
            format!("note: {was} has no such letters here; some are written in {now}\n")
        })
        .collect()
}

fn restyle(f: &Flags) -> Result<Restyle, String> {
    let yes = |name: &str| match f.get(name) {
        None => Ok(None),
        Some("yes") => Ok(Some(true)),
        Some("no") => Ok(Some(false)),
        Some(v) => Err(format!("{name} {v}: write yes or no\n")),
    };
    Ok(Restyle {
        font: f.get("--font").map(str::to_string),
        size: match f.get("--size") {
            None => None,
            Some(_) => Some(f.num("--size", 12.0)?),
        },
        color: f.get("--color").map(color).transpose()?,
        bold: yes("--bold")?,
        italic: yes("--italic")?,
        underline: yes("--underline")?,
        strike: yes("--strike")?,
    })
}

pub(crate) fn color(s: &str) -> Result<[u8; 3], String> {
    let hex = s.trim_start_matches('#');
    let part = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
    };
    match (hex.len(), part(0), part(2), part(4)) {
        (6, Some(r), Some(g), Some(b)) => Ok([r, g, b]),
        _ => Err(format!(
            "--color {s}: write it as RRGGBB, as ff0000 for red\n"
        )),
    }
}

/// How the whole block is set.
fn set(c: &mut Content, f: &Flags) -> Result<(), String> {
    c.align = match f.get("--align") {
        None => c.align,
        Some("left") => Align::Left,
        Some("center" | "centre") => Align::Center,
        Some("right") => Align::Right,
        Some("justify") => Align::Justify,
        Some(a) => return Err(format!("--align {a}: left, center, right or justify\n")),
    };
    c.leading = f.num("--leading", c.leading)?;
    c.width = f.num("--width", c.width)?;
    if !(c.leading > 0.0 && c.width > 0.0) {
        return Err("--leading and --width must be above 0\n".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(args: &[&str]) -> Result<String, String> {
        run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn pictures_are_added_moved_and_saved() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-things-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let input = p("in.pdf");
        Document::blank(&[size])
            .unwrap()
            .save(Path::new(&input))
            .unwrap();
        assert!(go(&["things", &input]).unwrap().contains("no pictures"));
        let pic = p("pic.png");
        let bitmap = hc_pdf::Bitmap {
            width: 20,
            height: 10,
            rgba: [200, 30, 30, 255].repeat(200),
        };
        bitmap.save_png(Path::new(&pic)).unwrap();

        let place = ["--place", "50,60,100,50"];
        let one = p("1.pdf");
        let mut args = vec!["picture", "add", &input, &one, "1", &pic];
        args.extend(place);
        go(&args).unwrap();
        let list = go(&["things", &one]).unwrap();
        assert_eq!(list, "1:1  50,60 to 150,110  picture, 20 x 10 pixels\n");
        let two = p("2.pdf");
        go(&["thing", "copy", &one, &two, "1:1", "200", "30"]).unwrap();
        // Each step is made from the file with both; the first is looked at.
        for (n, args, then) in [
            ("3", &["move", "1:1", "10", "-20"][..], "60,40 to 160,90"),
            ("4", &["size", "1:1", "50%"], "50,60 to 100,85"),
            ("5", &["turn", "1:1", "90"], "75,35 to 125,135"),
            ("6", &["flip", "1:1,2", "across"], "250,60 to 350,110"),
            ("7", &["crop", "1:1", "10,0,40,0"], "60,60 to 110,110"),
            ("8", &["align", "1:1,2", "bottom"], "50,90 to 150,140"),
            ("9", &["front", "1:1"], "250,90 to 350,140"),
            ("10", &["delete", "1:1"], "250,90 to 350,140"),
        ] {
            let out = p(&format!("{n}.pdf"));
            let mut all = vec!["thing", args[0], &two, &out];
            all.extend(&args[1..]);
            go(&all).unwrap();
            let list = go(&["things", &out]).unwrap();
            assert!(
                list.starts_with(&format!("1:1  {then}  picture")),
                "{n}: {list}"
            );
        }
        let said = go(&["picture", "save", &two, "1:2", &p("out.jpg")]).unwrap();
        assert!(said.contains("out.png") && dir.join("out.png").exists());
        go(&["picture", "replace", &two, &p("11.pdf"), "1:1", &pic]).unwrap();

        let none = p("x.pdf");
        for wrong in [
            &["thing", "move", &two, &none, "1:9", "1", "1"][..],
            &["thing", "move", &two, &none, "1:0", "1", "1"],
            &["thing", "move", &two, &none, "1:1", "1"],
            &["thing", "size", &two, &none, "1:1", "0"],
            &["thing", "fill", &two, &none, "1:1", "ff0000"],
            &["thing", "forward", &two, &none, "1:1"],
            &["thing", "dance", &two, &none, "1:1"],
            &["picture", "add", &two, &none, "1", &two],
        ] {
            assert!(go(wrong).is_err(), "{wrong:?}");
        }
        assert!(!dir.join("x.pdf").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn text_is_added_changed_styled_moved_and_deleted() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let size = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let input = p("in.pdf");
        Document::blank(&[size])
            .unwrap()
            .save(Path::new(&input))
            .unwrap();
        assert!(go(&["blocks", &input]).unwrap().contains("no text"));

        let first = "Take 5 mg of it daily, not 25 mg.";
        go(&["add", &input, &p("1.pdf"), "1", "0.1,0.1", first]).unwrap();
        let more = ["--size", "20", "--color", "#ff0000", "--bold", "yes"];
        let mut args = vec!["add"];
        let (one, two) = (p("1.pdf"), p("2.pdf"));
        args.extend([one.as_str(), &two, "1", "0.1,0.4", "Second\\ntext"]);
        args.extend(more);
        go(&args).unwrap();
        let list = go(&["blocks", &two]).unwrap();
        assert!(list.starts_with("1:1  0.1"), "{list}");
        assert!(
            list.contains(first) && list.contains(" 20  Second"),
            "{list}"
        );

        // Whole words and numbers only, unless asked otherwise.
        let said = go(&["replace", &two, &p("3.pdf"), "5", "7"]).unwrap();
        assert!(said.contains("1 place replaced"), "{said}");
        let list = go(&["blocks", &p("3.pdf")]).unwrap();
        assert!(list.contains("Take 7 mg of it daily, not 25 mg."), "{list}");
        let said = go(&["replace", &two, &p("4.pdf"), "5", "7", "--parts"]).unwrap();
        assert!(said.contains("2 places replaced"), "{said}");
        assert!(go(&["replace", &two, &p("x.pdf"), "zebra", "y"]).is_err());

        go(&["set", &two, &p("5.pdf"), "1:1", "Something else"]).unwrap();
        assert!(
            go(&["blocks", &p("5.pdf")])
                .unwrap()
                .contains("Something else")
        );
        go(&["move", &two, &p("6.pdf"), "1:1", "59.5", "-42.1"]).unwrap();
        let list = go(&["blocks", &p("6.pdf")]).unwrap();
        assert!(list.starts_with("1:1  0.2"), "{list}");
        go(&[
            "style",
            &two,
            &p("7.pdf"),
            "1:1",
            "--size",
            "9",
            "--align",
            "right",
        ])
        .unwrap();
        let list = go(&["blocks", &p("7.pdf")]).unwrap();
        assert!(list.contains(" 9  Take"), "{list}");
        go(&["delete", &two, &p("8.pdf"), "1:1"]).unwrap();
        assert!(!go(&["blocks", &p("8.pdf")]).unwrap().contains("Take"));

        for wrong in [
            &["set", &two, &two, "1:1", "x"][..],
            &["set", &two, &p("x.pdf"), "1:9", "x"],
            &["set", &two, &p("x.pdf"), "one", "x"],
            &["style", &two, &p("x.pdf"), "1:1", "--color", "red"],
            &["style", &two, &p("x.pdf"), "1:1", "--words", "zebra"],
            &["add", &two, &p("x.pdf"), "1", "3,4", "x"],
            &["nothing"],
        ] {
            assert!(go(wrong).is_err(), "{wrong:?}");
        }
        assert!(!dir.join("x.pdf").exists());
        assert!(go(&["fonts"]).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }
}
