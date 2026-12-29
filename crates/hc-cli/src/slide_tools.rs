//! `hc office` for PowerPoint files (.pptx, and old .ppt): slides listed,
//! drawn, changed with the same steps as the buttons in the app, and added,
//! copied, moved, hidden or deleted.

use std::path::Path;

use hc_office::deck::{Deck, Film, Go, HEIGHTS, Went};
use hc_office::steps::{deck as deck_step, rect, slide, stem, thing};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Presentations, .pptx or old .ppt (nothing overwrites IN, but `deck` may be
given IN as OUT: IN as it was is then kept beside it; slides count from 1; OUT is
a .pptx file):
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
  hc office video IN OUT.mp4 [HEIGHT] [SECONDS]
                                             The show as a film with its
                                             animations, voices and films: 2160,
                                             1080 (as it is), 720 or 480 pixels
                                             high, and so many seconds (5) for a
                                             slide that has no time of its own
  hc office presenter IN [SLIDE]              What a presenter goes by: for each
                                              slide of the show its steps, the
                                              slide after it, its time and notes
  hc office show IN SLIDE CLICKS SECONDS OUT.png
                                              A picture of the slide show: from
                                              SLIDE, after so many clicks, and so
                                              long after the last one. 2,on:ID,1
                                              clicks twice, then on thing ID (from
                                              info), then once more
  hc office clips IN [FOLDER]                 The sounds and films on the slides;
                                              copies of them into FOLDER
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
    a locked file: password:TEXT as the first step; the result keeps it.
      lock:TEXT puts a password on it, unlock takes it off
";

/// File types handled here.
pub fn is_slides(path: &str) -> bool {
    hc_office::kinds::is_slides(Path::new(path))
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// The show as its presenter has it: all of it, or one slide.
fn presenter(d: &Deck, only: Option<usize>) -> Result<String, String> {
    let order = d.show_order();
    if let Some(n) = only.filter(|n| !order.contains(n)) {
        return Err(format!("slide {} is not in the show\n", n + 1));
    }
    let title = |i: usize| d.title(i).lines().next().unwrap_or_default().to_string();
    let mut out = format!("{} in the show\n", crate::many(order.len(), "slide"));
    for (at, i) in order.iter().enumerate() {
        if only.is_some_and(|n| n != *i) {
            continue;
        }
        out.push_str(&format!("  {}: {}\n", i + 1, title(*i)));
        match d.steps(*i) {
            0 => {}
            n => out.push_str(&format!("     {}\n", crate::many(n, "step"))),
        }
        if let Some(seconds) = d.timing(*i) {
            out.push_str(&format!("     goes on after {seconds} s\n"));
        }
        match order.get(at + 1) {
            Some(next) => out.push_str(&format!("     next: {} {}\n", next + 1, title(*next))),
            None => out.push_str("     next: the end\n"),
        }
        for line in d.notes(*i).lines() {
            out.push_str(&format!("     | {line}\n"));
        }
    }
    Ok(out)
}

fn open(path: &str) -> Result<Deck, String> {
    open_with(path, None)
}

fn open_with(path: &str, password: Option<&str>) -> Result<Deck, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    Deck::open_with(path, &bytes, password).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8]) -> Result<(), String> {
    hc_core::files::write(out, data).map_err(|e| format!("{out}: {e}\n"))
}

fn save(d: &Deck, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    if ext(out) != "pptx" {
        return Err(format!("{out}: write a .pptx file\n"));
    }
    write(out, &d.to_pptx().map_err(|e| format!("{out}: {e}\n"))?)?;
    Ok(format!(
        "wrote {out} ({})\n",
        crate::many(d.count(), "slide")
    ))
}

/// The show as an MP4 file.
fn video(d: &Deck, out: &str, given: &[&str]) -> Result<String, String> {
    if ext(out) != "mp4" {
        return Err(format!("{out}: write a .mp4 file\n"));
    }
    let mut how = Film::default();
    if let Some(h) = given.first() {
        let high = h.parse().ok().filter(|h| HEIGHTS.contains(h));
        how.height = high.ok_or(format!("{h}: give 2160, 1080, 720 or 480\n"))?;
    }
    if let Some(s) = given.get(1) {
        let seconds = s.parse().ok().filter(|s| (0.1..=3600.0).contains(s));
        how.seconds = seconds.ok_or(format!("{s}: give a number of seconds\n"))?;
    }
    d.film_to(how, Path::new(out), &mut |_| true)
        .map_err(|e| format!("{out}: {e}\n"))?;
    let slides = crate::many(d.show_order().len(), "slide");
    Ok(format!("wrote {out} ({slides})\n"))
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

/// The clicks of a show that `2,on:ID,1` tells of: on a thing, or anywhere.
fn clicks_of(told: &str) -> Result<Vec<Option<u32>>, String> {
    let mut all = Vec::new();
    for part in told.split(',') {
        let wrong = || format!("{part}: give a number of clicks, or on:ID\n");
        match part.strip_prefix("on:") {
            Some(id) => all.push(Some(id.parse().map_err(|_| wrong())?)),
            None => {
                let n: usize = part.parse().map_err(|_| wrong())?;
                all.resize(all.len() + n.min(100_000), None);
            }
        }
    }
    Ok(all)
}

/// A click in the show, on a thing or anywhere.
fn click(d: &mut Deck, on: Option<u32>) -> Result<Went, String> {
    let Some(id) = on else {
        return Ok(d.show_go(Go::Next));
    };
    let at = d.show_at().unwrap_or(0);
    let things = d.things(at);
    let Some(it) = things.iter().find(|t| t.id == id) else {
        return Err(format!("{id}: not on slide {}\n", at + 1));
    };
    let [x, y, w, h] = it.rect;
    Ok(d.show_click((x + w / 2.0, y + h / 2.0)))
}

fn info(input: &str) -> Result<String, String> {
    let d = open(input)?;
    let (w, h) = d.size();
    let mm = |pt: f32| pt / 72.0 * 25.4;
    let mut out = format!(
        "{input}: {}, {:.0} x {:.0} mm\n",
        crate::many(d.count(), "slide"),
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
            let password = steps.first().and_then(|s| s.strip_prefix("password:"));
            let steps = &steps[usize::from(password.is_some())..];
            let mut d = open_with(input, password)?;
            let mut said = String::new();
            for s in steps {
                if let Some(line) = deck_step(&mut d, s).map_err(|e| format!("{s}: {e}\n"))? {
                    said.push_str(&line);
                    said.push('\n');
                }
            }
            // Like Save in the app: the file itself may be changed.
            let made = d.to_pptx().map_err(|e| format!("{out}: {e}\n"))?;
            if ext(out) != "pptx" {
                return Err(format!("{out}: write a .pptx file\n"));
            }
            let kept = crate::recover_tools::keep_old(input, out)?;
            write(out, &made)?;
            Ok(format!(
                "{said}{kept}wrote {out} ({})\n",
                crate::many(d.count(), "slide")
            ))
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
        ["presenter", input] => presenter(&open(input)?, None),
        ["presenter", input, n] => {
            let d = open(input)?;
            presenter(&d, Some(slide(&d, n)?))
        }
        ["video", input, out, rest @ ..] => {
            guard(out, &[input])?;
            video(&open(input)?, out, rest)
        }
        ["show", input, n, clicks, seconds, out] => {
            guard(out, &[input])?;
            let mut d = open(input)?;
            let clicks = clicks_of(clicks)?;
            let seconds = seconds
                .parse()
                .ok()
                .filter(|s| (0.0..=86_400.0).contains(s))
                .ok_or(format!("{seconds}: give a number of seconds\n"))?;
            let from = slide(&d, n)?;
            d.show_start(from);
            let ended = || format!("{input}: the show is over by then\n");
            for on in clicks {
                // Each click finds the last one played out. A thing is
                // clicked before the slide goes on by itself.
                if on.is_none() {
                    d.show_skip(600.0);
                }
                for _ in 0..2_400 {
                    if on.is_none() || !d.show_tick().moving {
                        break;
                    }
                    d.show_skip(0.25);
                }
                if d.show_tick().over || click(&mut d, on)? == Went::Over {
                    return Err(ended());
                }
            }
            d.show_skip(seconds);
            if d.show_tick().over {
                return Err(ended());
            }
            let at = d.show_at().map_or(1, |i| i + 1);
            let drawn = d
                .show_picture(150.0 / 72.0)
                .ok_or(format!("{input}: slide {at} could not be drawn\n"))?;
            write(out, &drawn.to_png())?;
            Ok(format!("wrote {out} (slide {at})\n"))
        }
        ["clips", input, folder @ ..] if folder.len() < 2 => {
            let d = open(input)?;
            let mut said = String::new();
            for i in 0..d.count() {
                for c in d.clips(i) {
                    said.push_str(&format!(
                        "slide {}: {} {} ({}), {:.1} s\n",
                        i + 1,
                        if c.film { "film" } else { "sound" },
                        c.id,
                        c.name,
                        c.length
                    ));
                    if let Some(folder) = folder.first() {
                        // The name comes from the file: only its last part.
                        let name = c.name.rsplit(['/', '\\']).next().unwrap_or_default();
                        let to = Path::new(folder).join(format!("{}-{}-{name}", i + 1, c.id));
                        let to = to.to_string_lossy();
                        guard(&to, &[input])?;
                        write(&to, &d.clip_file(i, c.id).unwrap_or_default())?;
                        said.push_str(&format!("  wrote {to}\n"));
                    }
                }
            }
            if said.is_empty() {
                said.push_str("no sounds or films\n");
            }
            Ok(said)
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
            Ok(format!("wrote {out} ({})\n", crate::many(pages, "page")))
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
        // Slide 1 is hidden, so the show does not have it.
        let said = r(&["presenter", &p("f.pptx")]).unwrap();
        assert!(said.starts_with("3 slides in the show\n  2: "), "{said}");
        assert!(
            said.contains("  3: Results\n     next: 4 ")
                && said.contains("     | Speaker note here\n"),
            "{said}"
        );
        assert!(said.contains("     next: the end\n"), "{said}");
        let one = r(&["presenter", &p("f.pptx"), "3"]).unwrap();
        assert!(
            one.contains("3: Results") && !one.contains("  2: "),
            "{one}"
        );
        assert!(r(&["presenter", &p("f.pptx"), "1"]).is_err());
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
    fn a_show_is_written_as_a_film() {
        let dir = std::env::temp_dir().join(format!("hc-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let deck = hc_office::deck::Deck::blank(false).unwrap();
        std::fs::write(p("a.pptx"), deck.to_pptx().unwrap()).unwrap();
        let r = |rest: &[&str]| {
            let (a, out) = (p("a.pptx"), p(rest[0]));
            let all = [&["video", &a, &out], &rest[1..]].concat();
            run(&all).unwrap()
        };
        assert!(r(&["b.mp4", "480", "0.2"]).unwrap().contains("(1 slide)"));
        assert_eq!(&std::fs::read(p("b.mp4")).unwrap()[4..8], b"ftyp");
        assert!(r(&["b.avi"]).is_err());
        assert!(r(&["c.mp4", "481"]).is_err());
        assert!(r(&["c.mp4", "480", "0"]).is_err());
        assert!(!dir.join("c.mp4").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sound_file_becomes_a_narration() {
        let dir = std::env::temp_dir().join(format!("hc-narration-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let voice = hc_office::deck::Voice {
            rate: 16_000,
            samples: (0..16_000).map(|i| (i % 100 * 90) as i16).collect(),
        };
        std::fs::write(p("me.wav"), voice.to_wav()).unwrap();
        let deck = hc_office::deck::Deck::blank(false).unwrap();
        std::fs::write(p("a.pptx"), deck.to_pptx().unwrap()).unwrap();
        let step = format!("tool:show.narrationFromFile path={}", p("me.wav"));
        run(&["deck", &p("a.pptx"), &p("b.pptx"), &step])
            .unwrap()
            .unwrap();
        let said = run(&["info", &p("b.pptx")]).unwrap().unwrap();
        assert!(said.contains("(Audio "), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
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

    #[test]
    fn a_model_is_added_and_turned() {
        let dir = std::env::temp_dir().join(format!("hc-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |name: &str| dir.join(name).to_string_lossy().into_owned();
        std::fs::write(p("a.pptx"), Deck::blank(false).unwrap().to_pptx().unwrap()).unwrap();
        let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 1 4 3\n";
        std::fs::write(p("tip.obj"), obj).unwrap();
        let r = |a: &[&str]| run(a).unwrap();
        let add = format!(
            "tool:insert.model3d path=\"{}\" view=\"Above Left\"",
            p("tip.obj")
        );
        r(&[
            "deck",
            &p("a.pptx"),
            &p("b.pptx"),
            &add,
            "tool:model3d.left",
        ])
        .unwrap();
        // It is still a model in the file: it can be turned there.
        let turn = "tool:model3d.rotate x=0 y=30 z=0";
        r(&["deck", &p("b.pptx"), &p("c.pptx"), turn]).unwrap();
        assert!(r(&["deck", &p("a.pptx"), &p("d.pptx"), turn]).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_equation_is_written_and_changed() {
        let dir = std::env::temp_dir().join(format!("hc-equation-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let r = |a: &[&str]| run(a).unwrap();
        std::fs::write(p("a.pptx"), Deck::blank(false).unwrap().to_pptx().unwrap()).unwrap();
        let step = r#"tool:insert.equation latex="\frac{a}{b} = \nu""#;
        r(&["deck", &p("a.pptx"), &p("b.pptx"), step]).unwrap();
        let text = open(&p("b.pptx")).unwrap().text();
        assert!(text.contains("a/b=ν"), "{text}");
        let said = r(&["deck", &p("a.pptx"), &p("c.pptx"), "tool:insert.equation"]);
        assert!(said.unwrap_err().contains("Write the equation first"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_svg_picture_is_added() {
        let dir = std::env::temp_dir().join(format!("hc-svg-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let r = |a: &[&str]| run(a).unwrap();
        std::fs::write(p("a.pptx"), Deck::blank(false).unwrap().to_pptx().unwrap()).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><path d="M0 0h80v40z"/></svg>"#;
        std::fs::write(p("flag.svg"), svg).unwrap();
        for step in ["picture:", "tool:insert.picture path="] {
            let step = format!("{step}{}", p("flag.svg"));
            r(&["deck", &p("a.pptx"), &p("b.pptx"), &step]).unwrap();
            let made = open(&p("b.pptx")).unwrap();
            let picture = made.things(0).pop().unwrap();
            assert_eq!((picture.kind, &*picture.name), ("picture", "Picture 3"));
            assert_eq!(picture.rect[2..], [60.0, 30.0]);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_show_and_its_clips() {
        let dir = std::env::temp_dir().join(format!("hc-show-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let r = |a: &[&str]| run(a).unwrap();
        std::fs::write(p("a.pptx"), Deck::blank(false).unwrap().to_pptx().unwrap()).unwrap();
        assert_eq!(r(&["clips", &p("a.pptx")]).unwrap(), "no sounds or films\n");
        let film = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hc-office/tests/data/film.mp4"
        );
        r(&[
            "deck",
            &p("a.pptx"),
            &p("b.pptx"),
            &format!("tool:insert.video path=\"{film}\""),
            "tool:animation.add effect=fade",
            "add",
        ])
        .unwrap();
        let said = r(&["clips", &p("b.pptx"), &p("")]).unwrap();
        assert!(
            said.starts_with("slide 1: film ") && said.contains("2.0 s"),
            "{said}"
        );
        let copy = said
            .lines()
            .find_map(|l| l.strip_prefix("  wrote "))
            .unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(film).unwrap());
        let show =
            |clicks: &str, out: &str| r(&["show", &p("b.pptx"), "1", clicks, "0.1", &p(out)]);
        assert!(show("0", "0.png").unwrap().contains("(slide 1)"));
        assert!(show("1", "1.png").unwrap().contains("(slide 1)"));
        assert!(show("2", "2.png").unwrap().contains("(slide 2)"));
        assert!(show("3", "3.png").unwrap_err().contains("over"));
        let png = |n: &str| std::fs::read(p(n)).unwrap();
        assert!(png("0.png") != png("1.png"), "the film came with no fade");
        // A click on a zoom moves into its slide, and a click after it back.
        let added = "add add slide:1 tool:insert.zoom_slides=3";
        let steps: Vec<String> = added.split(' ').map(|s| s.replace('_', " ")).collect();
        let mut line = vec!["deck".to_string(), p("a.pptx"), p("z.pptx")];
        line.extend(steps);
        r(&line.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        let info = r(&["info", &p("z.pptx")]).unwrap();
        let id = info.split("picture ").nth(1).unwrap();
        let id = id.split(' ').next().unwrap();
        let zoom = |clicks: &str, out: &str| {
            r(&[
                "deck",
                &p("z.pptx"),
                &p("y.pptx"),
                &format!("pick:{id}"),
                "tool:zoom.options return=yes",
            ])
            .unwrap();
            r(&["show", &p("y.pptx"), "1", clicks, "2", &p(out)])
        };
        let on = format!("on:{id}");
        assert!(zoom(&on, "4.png").unwrap().contains("(slide 3)"));
        assert!(
            zoom(&format!("{on},1"), "5.png")
                .unwrap()
                .contains("(slide 1)")
        );
        assert!(
            zoom("on:9999", "6.png")
                .unwrap_err()
                .contains("not on slide 1")
        );
        assert!(zoom("on:x", "6.png").unwrap_err().contains("clicks"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
