//! `hc office` for PowerPoint files (.pptx, and old .ppt): slides listed,
//! drawn, changed with the same steps as the buttons in the app, and added,
//! copied, moved, hidden or deleted.

use std::path::Path;

use hc_office::deck::{Deck, Held};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Presentations, .pptx or old .ppt (nothing overwrites IN; slides count from 1;
OUT is a .pptx file):
  hc office info IN                           Slides and what stands on them
  hc office page IN SLIDE OUT.png             A picture of a slide
  hc office text IN SLIDE ID 'TEXT' OUT       Set the text of a box (ID is from
                                              info); one line per paragraph
  hc office slide IN add AFTER OUT            New slide after slide AFTER
  hc office slide IN copy|delete|hide|show N OUT
  hc office slide IN move FROM TO OUT         Move slide FROM to place TO
  hc office picture IN N PICTURE OUT          A picture (PNG, JPEG, GIF) in the
                                              middle of slide N
  hc office picture-move IN N ID X Y W H OUT  Move and size anything on slide N;
                                              points from its top-left corner
  hc office notes IN N                        A slide's speaker notes
  hc office to-pdf|to-text IN OUT             All slides as pages or text
  hc convert IN OUT.pdf|OUT.txt|OUT.pptx
  hc office deck IN OUT STEP...               Does the steps in order, as the
                                              buttons above a slide would:
    where: slide:2, pick:ID, pick:title, pick:text, pick:none, select-all
    text (of what is picked): type:TEXT, edit (caret at its end), enter, tab,
      bold, italic, underline, strike, subscript, superscript, font:NAME,
      size:24, larger, smaller, color:FF0000, color:accent1, highlight:FFFF00,
      highlight:none, clear-format, left, center, right, justify, rtl, ltr,
      bullets, numbers, indent, outdent, spacing:1.5, top, middle, bottom,
      link:ADDRESS
    things: shape:rect, shape:ellipse, shape:line, ..., text-box, table:3x4,
      picture:FILE, place:X,Y,W,H, fill:00B050, fill:none, line:FF0000,
      line:none, line-width:2, front, forward, backward, back, group, ungroup,
      line-up:left (center, right, top, middle, bottom), spread:across,
      spread:down, turn-left, turn-right, flip-across, flip-down, duplicate,
      delete
    tables: row-above, row-below, column-left, column-right, delete-row,
      delete-column
    slides: add, add:\"Two Content\", layout:\"Title Only\", copy-slide,
      delete-slide, hide, show, reset, notes:TEXT, theme:NAME,
      background:1F3864, background:none
    more: replace:OLD=>NEW (everywhere), undo, tool:NAME (any other
      tool, see `hc office tools powerpoint`)
";

/// File types handled here.
pub fn is_slides(path: &str) -> bool {
    matches!(ext(path).as_str(), "pptx" | "ppt")
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(path: &str) -> Result<Deck, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    Deck::open(path, &bytes).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(out, data).map_err(|e| format!("{out}: {e}\n"))
}

fn save(d: &Deck, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    if ext(out) != "pptx" {
        return Err(format!("{out}: write a .pptx file\n"));
    }
    write(out, &d.to_pptx().map_err(|e| format!("{out}: {e}\n"))?)?;
    Ok(format!("wrote {out} ({} slides)\n", d.count()))
}

/// A slide number from 1 to the count, as an index.
fn slide(d: &Deck, text: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|n| (1..=d.count()).contains(n))
        .map(|n| n - 1)
        .ok_or_else(|| format!("{text}: a slide number from 1 to {}\n", d.count()))
}

/// The number of something on slide `i`, as given by `hc office info`.
fn thing(d: &Deck, i: usize, text: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .ok()
        .filter(|id| d.things(i).iter().any(|t| t.id == *id))
        .ok_or_else(|| format!("{text}: an id from `hc office info`\n"))
}

/// Left, top, width and height in points.
fn rect(parts: &[&str]) -> Result<[f32; 4], String> {
    let mut rect = [0.0f32; 4];
    if parts.len() != 4 {
        return Err("give X, Y, W and H in points\n".into());
    }
    for (slot, v) in rect.iter_mut().zip(parts) {
        *slot = v
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{v}: a number of points\n"))?;
    }
    Ok(rect)
}

/// Runs a presentation `hc office ...` command; None when the file is not
/// a presentation.
pub fn run(all: &[&str]) -> Option<Result<String, String>> {
    let input = *all.get(1)?;
    if !is_slides(input) {
        return None;
    }
    Some(run_slides(all))
}

fn info(input: &str) -> Result<String, String> {
    let d = open(input)?;
    let (w, h) = d.size();
    let mm = |pt: f32| pt / 72.0 * 25.4;
    let mut out = format!(
        "{input}: {} slides, {:.0} x {:.0} mm\n",
        d.count(),
        mm(w),
        mm(h)
    );
    for i in 0..d.count() {
        out.push_str(&format!(
            "  {}: {}{}\n",
            i + 1,
            d.title(i),
            if d.hidden(i) { " (hidden)" } else { "" }
        ));
        for t in d.things(i) {
            let [x, y, w, h] = t.rect;
            let first = t.text.lines().next().unwrap_or_default();
            out.push_str(&format!(
                "     {} {} ({}): {x:.0},{y:.0} {w:.0} x {h:.0} pt{}{first}\n",
                t.kind,
                t.id,
                t.name,
                if first.is_empty() { "" } else { "  " },
            ));
        }
    }
    Ok(out)
}

/// One step. Says what it did when that is not plain from the step.
fn step(d: &mut Deck, step: &str) -> Result<Option<String>, String> {
    let i = d.current();
    let said = |e: String| e.trim_end().to_string();
    match step.split_once(':') {
        Some(("slide", n)) => {
            let n = slide(d, n).map_err(said)?;
            d.go_to(n);
        }
        Some(("pick", "none")) => d.pick_nothing(),
        Some(("pick", what)) => {
            let id = match what {
                "title" | "text" => d
                    .things(i)
                    .iter()
                    .find(|t| t.kind == what)
                    .map(|t| t.id)
                    .ok_or(format!("slide {} has no {what}", i + 1))?,
                _ => thing(d, i, what).map_err(said)?,
            };
            if !d.pick(id) {
                return Err(format!("{what}: could not be picked"));
            }
        }
        Some(("place", at)) => {
            let to = rect(&at.split(',').collect::<Vec<_>>()).map_err(said)?;
            let picked = d.picked();
            let [id] = picked[..] else {
                return Err("pick one thing first".into());
            };
            d.place(id, to).map_err(|e| e.0)?;
        }
        Some(("picture", file)) => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let id = d.add_picture(&data, &stem(file)).map_err(|e| e.0)?;
            return Ok(Some(format!("added picture {id}")));
        }
        Some(("tool", tool)) => {
            let (name, given) = crate::all_tools::parse(tool)?;
            let answer = d.use_tool(name, &given).map_err(|e| e.0)?;
            return Ok(crate::all_tools::said(name, answer));
        }
        Some(("notes", text)) => d.set_notes(i, text).map_err(|e| e.0)?,
        Some(("replace", both)) => {
            let (old, new) = both.split_once("=>").ok_or("give replace:OLD=>NEW")?;
            let n = d.replace_all(old, new).map_err(|e| e.0)?;
            return Ok(Some(format!("replaced {old} {n} times")));
        }
        _ => match step {
            "undo" => {
                if !d.undo() {
                    return Err("there is nothing to undo".into());
                }
            }
            "edit" | "enter" | "tab" => {
                let key = if step == "tab" { "Tab" } else { "Enter" };
                if !d.key(key, Held::default()) {
                    return Err("pick a box first".into());
                }
                if step == "edit" {
                    let ctrl = Held {
                        ctrl: true,
                        ..Held::default()
                    };
                    d.key("End", ctrl);
                }
            }
            _ => d.act(step).map_err(|e| e.0)?,
        },
    }
    Ok(None)
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn run_slides(all: &[&str]) -> Result<String, String> {
    let plain = |e: hc_office::OfficeError| format!("{e}\n");
    match all {
        ["info", input] => info(input),
        ["page", input, n, out] => {
            guard(out, &[input])?;
            let d = open(input)?;
            // 150 dots to the inch.
            let drawn = d
                .draw(slide(&d, n)?, 150.0 / 72.0)
                .ok_or(format!("{input}: slide {n} could not be drawn\n"))?;
            write(out, &drawn.to_png())?;
            Ok(format!(
                "wrote {out} ({} x {})\n",
                drawn.width, drawn.height
            ))
        }
        ["deck", input, out, steps @ ..] if !steps.is_empty() => {
            guard(out, &[input])?;
            let mut d = open(input)?;
            let mut said = String::new();
            for s in steps {
                if let Some(line) = step(&mut d, s).map_err(|e| format!("{s}: {e}\n"))? {
                    said.push_str(&line);
                    said.push('\n');
                }
            }
            save(&d, out, &[input]).map(|s| said + &s)
        }
        ["text", input, n, id, text, out] => {
            let mut d = open(input)?;
            let i = slide(&d, n)?;
            d.go_to(i);
            let id = thing(&d, i, id)?;
            d.set_text(id, &text.replace("\\n", "\n")).map_err(plain)?;
            save(&d, out, &[input])
        }
        ["picture", input, n, picture, out] => {
            let mut d = open(input)?;
            d.go_to(slide(&d, n)?);
            let data = std::fs::read(picture).map_err(|e| format!("{picture}: {e}\n"))?;
            let id = d
                .add_picture(&data, &stem(picture))
                .map_err(|e| format!("{picture}: {e}\n"))?;
            save(&d, out, &[input, picture]).map(|s| format!("added picture {id}; {s}"))
        }
        ["picture-move", input, n, id, x, y, w, h, out] => {
            let mut d = open(input)?;
            let i = slide(&d, n)?;
            d.go_to(i);
            let id = thing(&d, i, id)?;
            d.place(id, rect(&[x, y, w, h])?).map_err(plain)?;
            save(&d, out, &[input])
        }
        ["slide", input, "add", after, out] => {
            let mut d = open(input)?;
            d.go_to(slide(&d, after)?);
            d.act("add").map_err(plain)?;
            save(&d, out, &[input]).map(|s| format!("added slide {}; {s}", d.current() + 1))
        }
        [
            "slide",
            input,
            what @ ("copy" | "delete" | "hide" | "show"),
            n,
            out,
        ] => {
            let mut d = open(input)?;
            d.go_to(slide(&d, n)?);
            d.act(match *what {
                "copy" => "copy-slide",
                "delete" => "delete-slide",
                other => other,
            })
            .map_err(plain)?;
            save(&d, out, &[input])
        }
        ["slide", input, "move", from, to, out] => {
            let mut d = open(input)?;
            let (f, t) = (slide(&d, from)?, slide(&d, to)?);
            d.move_slide(f, t).map_err(plain)?;
            save(&d, out, &[input])
        }
        ["notes", input, n] => {
            let d = open(input)?;
            Ok(format!("{}\n", d.notes(slide(&d, n)?)))
        }
        ["to-text", input, out] => {
            guard(out, &[input])?;
            write(out, open(input)?.text().as_bytes())?;
            Ok(format!("wrote {out}\n"))
        }
        ["to-pdf", input, out] => {
            guard(out, &[input])?;
            let d = open(input)?;
            let pdf = d.to_pdf().map_err(|e| format!("{input}: {e}\n"))?;
            write(out, &pdf)?;
            let pages = (0..d.count()).filter(|i| !d.hidden(*i)).count();
            Ok(format!("wrote {out} ({pages} pages)\n"))
        }
        ["to-pptx", input, out] => save(&open(input)?, out, &[input]),
        _ => Err(format!("wrong arguments for `hc office`\n\n{HELP}")),
    }
}

/// `hc convert` for presentations; None for other files.
pub fn convert(input: &str, out: &str) -> Option<Result<String, String>> {
    if !is_slides(input) {
        return None;
    }
    let cmd = match ext(out).as_str() {
        "pdf" => "to-pdf",
        "txt" => "to-text",
        "pptx" => "to-pptx",
        _ => return None,
    };
    Some(run_slides(&[cmd, input, out]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentation_commands_edit_copies() {
        let dir = std::env::temp_dir().join(format!("hc-slides-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(
            p("a.pptx"),
            include_bytes!("../../hc-office/tests/data/deck.pptx"),
        )
        .unwrap();
        let r = |a: &[&str]| run(a).unwrap();
        let info = r(&["info", &p("a.pptx")]).unwrap();
        assert!(info.contains("4 slides, 254 x 190 mm"), "{info}");
        assert!(
            info.contains("  2: Findings\n     title 26 (Title 1): "),
            "{info}"
        );
        assert!(info.contains(" pt  Haemoglobin 12.5 g/dL\n"), "{info}");
        r(&[
            "text",
            &p("a.pptx"),
            "2",
            "26",
            "Results\\nDecember",
            &p("b.pptx"),
        ])
        .unwrap();
        let said = r(&["slide", &p("b.pptx"), "add", "4", &p("c.pptx")]).unwrap();
        assert!(said.starts_with("added slide 5;"), "{said}");
        r(&["slide", &p("c.pptx"), "move", "5", "1", &p("d.pptx")]).unwrap();
        r(&["slide", &p("d.pptx"), "delete", "4", &p("e.pptx")]).unwrap();
        r(&["slide", &p("e.pptx"), "hide", "1", &p("f.pptx")]).unwrap();
        let info = r(&["info", &p("f.pptx")]).unwrap();
        assert!(info.contains("4 slides"), "{info}");
        assert!(info.contains("  1:  (hidden)"), "{info}");
        assert!(info.contains("  3: Results\n"), "{info}");
        assert!(!info.contains("Picture and Arabic"), "{info}");
        assert_eq!(
            r(&["notes", &p("f.pptx"), "3"]).unwrap(),
            "Speaker note here\n"
        );
        let said = convert(&p("f.pptx"), &p("f.pdf")).unwrap().unwrap();
        assert!(said.contains("3 pages"), "{said}");
        convert(&p("f.pptx"), &p("f.txt")).unwrap().unwrap();
        let text = std::fs::read_to_string(p("f.txt")).unwrap();
        assert!(text.contains("Results\nDecember\n"), "{text}");
        assert!(r(&["slide", &p("f.pptx"), "delete", "9", &p("g.pptx")]).is_err());
        assert!(r(&["text", &p("f.pptx"), "1", "1", "x", &p("f.pptx")]).is_err());
        assert!(run(&["info", &p("a.docx")]).is_none());
        image::RgbImage::from_pixel(60, 30, image::Rgb([0, 113, 227]))
            .save(p("logo.png"))
            .unwrap();
        let said = r(&["picture", &p("f.pptx"), "2", &p("logo.png"), &p("h.pptx")]).unwrap();
        assert!(said.starts_with("added picture "), "{said}");
        let id: String = said["added picture ".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let info = r(&["info", &p("h.pptx")]).unwrap();
        assert!(info.contains(&format!("picture {id} (")), "{info}");
        r(&[
            "picture-move",
            &p("h.pptx"),
            "2",
            &id,
            "36",
            "72",
            "120",
            "60",
            &p("j.pptx"),
        ])
        .unwrap();
        let info = r(&["info", &p("j.pptx")]).unwrap();
        assert!(info.contains("36,72 120 x 60 pt"), "{info}");
        assert!(
            r(&[
                "picture-move",
                &p("h.pptx"),
                "2",
                "999",
                "0",
                "0",
                "9",
                "9",
                &p("k.pptx")
            ])
            .is_err()
        );
        assert!(r(&["picture", &p("f.pptx"), "2", &p("f.txt"), &p("i.pptx")]).is_err());
        let png = r(&["page", &p("j.pptx"), "2", &p("page.png")]).unwrap();
        assert!(png.contains("1500 x 1125"), "{png}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn steps_do_what_the_buttons_do() {
        let dir = std::env::temp_dir().join(format!("hc-deck-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let r = |a: &[&str]| run(a).unwrap();
        std::fs::write(p("a.pptx"), Deck::blank(false).unwrap().to_pptx().unwrap()).unwrap();
        let said = r(&[
            "deck",
            &p("a.pptx"),
            &p("b.pptx"),
            "pick:title",
            "type:Case report",
            "bold",
            "add:Two Content",
            "pick:text",
            "type:تقرير",
            "enter",
            "type:Haemoglobin 12.5",
            "shape:ellipse",
            "place:36,72,120,60",
            "fill:00B050",
            "notes:Say hello",
            "tool:transition.set kind=fade",
            "tool:draw.pen color=C00000 width=3 points=\"100,300 200,320 300,300\"",
            "tool:draw.pen tool=highlighter points=\"400,300 500,300\"",
            "tool:draw.eraser points=450,300",
            "tool:shape.freeform closed=yes points=\"600,400 700,400 700,500\"",
            "replace:Case=>Lab",
        ])
        .unwrap();
        assert!(said.contains("replaced Case 1 times\nwrote "), "{said}");
        let info = r(&["info", &p("b.pptx")]).unwrap();
        assert!(info.contains("  1: Lab report\n"), "{info}");
        assert!(info.contains("36,72 120 x 60 pt"), "{info}");
        assert_eq!(r(&["notes", &p("b.pptx"), "2"]).unwrap(), "Say hello\n");
        convert(&p("b.pptx"), &p("b.txt")).unwrap().unwrap();
        let text = std::fs::read_to_string(p("b.txt")).unwrap();
        assert!(text.contains("تقرير\nHaemoglobin 12.5\n"), "{text}");
        for bad in [
            "slide:9",
            "pick:999",
            "type:x",
            "place:1,2",
            "nothing",
            "tool:nothing.here",
            "undo",
        ] {
            let e = r(&["deck", &p("a.pptx"), &p("c.pptx"), bad]).unwrap_err();
            assert!(e.starts_with(bad), "{e}");
        }
        assert!(!dir.join("c.pptx").exists());
        // An old file becomes a new one.
        let old = format!(
            "{}/../hc-office/tests/data/old-deck.ppt",
            env!("CARGO_MANIFEST_DIR")
        );
        assert!(r(&["info", &old]).unwrap().contains(" slides, "));
        convert(&old, &p("d.pptx")).unwrap().unwrap();
        assert!(r(&["info", &p("d.pptx")]).unwrap().contains(" slides, "));
        assert!(r(&["slide", &old, "add", "1", &p("e.ppt")]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
