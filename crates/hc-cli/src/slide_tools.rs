//! `hc office` for PowerPoint files (.pptx): slides listed, drawn as PDF,
//! their text changed, and slides added, copied, moved, hidden or deleted.

use std::path::Path;

use hc_office::slides::{Kept, Presentation, Role};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Presentations, .pptx (nothing overwrites IN; slides count from 1):
  hc office info IN.pptx                      Slides, their titles and text boxes
  hc office text IN.pptx SLIDE BOX 'TEXT' OUT Set a text box (BOX is its id
                                              from info); one line per paragraph
  hc office slide IN.pptx add AFTER OUT       New slide with the same layout
  hc office slide IN.pptx copy|delete|hide|show N OUT
  hc office slide IN.pptx move FROM TO OUT    Move slide FROM to place TO
  hc office picture IN.pptx N PICTURE OUT     A picture (PNG, JPEG, GIF) in the
                                              middle of slide N
  hc office picture-move IN.pptx N ID X Y W H OUT
                                              Move and size picture ID (from
                                              info) on slide N; points from
                                              the slide's top-left corner
  hc office notes IN.pptx N                   A slide's speaker notes
  hc office to-pdf|to-text IN.pptx OUT        All slides as pages or text
  hc convert IN.pptx OUT.pdf|OUT.txt
";

/// File types handled here.
pub fn is_slides(path: &str) -> bool {
    ext(path) == "pptx"
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(path: &str) -> Result<Presentation, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    Presentation::open(&bytes).map_err(|e| format!("{path}: {e}\n"))
}

fn save(p: &Presentation, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    if ext(out) != "pptx" {
        return Err(format!("{out}: write a .pptx file\n"));
    }
    let bytes = p.to_pptx().map_err(|e| format!("{out}: {e}\n"))?;
    std::fs::write(out, bytes).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out} ({} slides)\n", p.count()))
}

/// A slide number from 1 to the count, as an index.
fn slide(p: &Presentation, text: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|n| (1..=p.count()).contains(n))
        .map(|n| n - 1)
        .ok_or_else(|| format!("{text}: a slide number from 1 to {}\n", p.count()))
}

fn label(k: Kept) -> String {
    k.english().to_string()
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

fn run_slides(all: &[&str]) -> Result<String, String> {
    match all {
        ["info", input] => {
            let p = open(input)?;
            let (w, h) = p.size();
            let mut out = format!(
                "{input}: {} slides, {:.0} x {:.0} mm\n",
                p.count(),
                w / 72.0 * 25.4,
                h / 72.0 * 25.4
            );
            for i in 0..p.count() {
                out.push_str(&format!(
                    "  {}: {}{}\n",
                    i + 1,
                    p.title(i),
                    if p.hidden(i) { " (hidden)" } else { "" }
                ));
                for b in p.texts(i) {
                    let role = match b.role {
                        Role::Title => "title",
                        Role::Body => "text",
                        Role::Other => "box",
                    };
                    let first = b.text.lines().next().unwrap_or_default();
                    out.push_str(&format!("     box {} ({role}): {first}\n", b.id));
                }
                for pic in p.pictures(i) {
                    let [x, y, w, h] = pic.rect;
                    out.push_str(&format!(
                        "     picture {} ({}): {x:.0},{y:.0} {w:.0} x {h:.0} pt\n",
                        pic.id, pic.name
                    ));
                }
            }
            Ok(out)
        }
        ["text", input, n, id, text, out] => {
            let mut p = open(input)?;
            let i = slide(&p, n)?;
            let id = id
                .parse::<u32>()
                .map_err(|_| format!("{id}: a box id from `hc office info`\n"))?;
            p.set_text(i, id, &text.replace("\\n", "\n"))
                .map_err(|e| format!("{e}\n"))?;
            save(&p, out, &[input])
        }
        ["picture", input, n, picture, out] => {
            let mut p = open(input)?;
            let i = slide(&p, n)?;
            let data = std::fs::read(picture).map_err(|e| format!("{picture}: {e}\n"))?;
            let name = Path::new(picture)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let id = p
                .add_picture(i, &data, &name)
                .map_err(|e| format!("{picture}: {e}\n"))?;
            save(&p, out, &[input, picture]).map(|s| format!("added picture (box {id}); {s}"))
        }
        ["picture-move", input, n, id, x, y, w, h, out] => {
            let mut p = open(input)?;
            let i = slide(&p, n)?;
            let id = id
                .parse::<u32>()
                .map_err(|_| format!("{id}: a picture id from `hc office info`\n"))?;
            let mut rect = [0.0f32; 4];
            for (slot, v) in rect.iter_mut().zip([x, y, w, h]) {
                *slot = v
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("{v}: a number of points\n"))?;
            }
            p.place_picture(i, id, rect).map_err(|e| format!("{e}\n"))?;
            save(&p, out, &[input])
        }
        ["slide", input, "add", after, out] => {
            let mut p = open(input)?;
            let i = slide(&p, after)?;
            let new = p.add_slide(i).map_err(|e| format!("{e}\n"))?;
            save(&p, out, &[input]).map(|s| format!("added slide {}; {s}", new + 1))
        }
        [
            "slide",
            input,
            what @ ("copy" | "delete" | "hide" | "show"),
            n,
            out,
        ] => {
            let mut p = open(input)?;
            let i = slide(&p, n)?;
            match *what {
                "copy" => p.duplicate(i).map(|_| ()),
                "delete" => p.delete(i),
                "hide" => p.set_hidden(i, true),
                _ => p.set_hidden(i, false),
            }
            .map_err(|e| format!("{e}\n"))?;
            save(&p, out, &[input])
        }
        ["slide", input, "move", from, to, out] => {
            let mut p = open(input)?;
            let (f, t) = (slide(&p, from)?, slide(&p, to)?);
            p.move_slide(f, t).map_err(|e| format!("{e}\n"))?;
            save(&p, out, &[input])
        }
        ["notes", input, n] => {
            let p = open(input)?;
            let i = slide(&p, n)?;
            Ok(format!("{}\n", p.notes(i)))
        }
        ["to-text", input, out] => {
            guard(out, &[input])?;
            std::fs::write(out, open(input)?.text()).map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("wrote {out}\n"))
        }
        ["to-pdf", input, out] => {
            guard(out, &[input])?;
            let doc = hc_office::convert::slides_to_pdf(&open(input)?, &label)
                .map_err(|e| format!("{input}: {e}\n"))?;
            doc.save(Path::new(out))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("wrote {out} ({} pages)\n", doc.page_count()))
        }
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
            info.contains(
                "  2: Findings\n     box 2 (title): Findings\n     box 3 (text): Haemoglobin"
            ),
            "{info}"
        );
        r(&[
            "text",
            &p("a.pptx"),
            "2",
            "2",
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
        assert!(said.contains("4 pages"), "{said}");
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
        assert!(said.starts_with("added picture (box "), "{said}");
        let id: String = said["added picture (box ".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let info = r(&["info", &p("h.pptx")]).unwrap();
        assert!(info.contains(&format!("picture {id} (logo): ")), "{info}");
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
        assert!(
            info.contains(&format!("picture {id} (logo): 36,72 120 x 60 pt")),
            "{info}"
        );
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
        std::fs::remove_dir_all(&dir).ok();
    }
}
