//! `hc office excel`, `objects` and `object`: workbooks changed with the
//! same steps as the buttons above the sheet in the app.

use hc_office::book::{ACTIONS, Book};
use hc_office::word::Copied;

use crate::edit_tools::guard;

pub const HELP: &str = "\
Workbooks as in the Excel editor (IN is .xlsx, .xlsm, .xls, .ods, .csv or
.tsv; nothing overwrites IN; OUT can be .xlsx, .ods, .csv, .tsv or .html):
  hc office excel IN OUT STEP...            Does the steps in order. Where:
      at:B2, at:A1:D5, at:'Lab 2'!C3, find:TEXT, sheet:NAME,
      object:NUMBER (one from `hc office objects`)
    typing: type:TEXT, type:=SUM(B1:B9), fill:TEXT (every selected cell)
    looks: bold, italic, underline, strike, font:NAME, size:12, bigger,
      smaller, color:FF0000, fill-color:FFFF00, borders:all, clear-looks
    place: left, center, right, top, middle, bottom, wrap, merge
    numbers: format:0.00, percent, comma, more-decimals, fewer-decimals
    rows and columns: row-add, row-del, col-add, col-del, freeze
    data: sum, sort-up, sort-down, filter, clear-filter, table, clear
    sheets: sheet-add, sheet-del, sheet-name:NAME, rtl
    more: chart:column, picture:FILE, link:ADDRESS, comment:TEXT,
      replace:OLD=>NEW, undo, redo, copy, cut, paste (within the file),
      tool:NAME (any other tool, see `hc office tools excel`)
    a locked file: password:TEXT as the first step; the result keeps it.
      lock:TEXT puts a password on it, unlock takes it off
  hc office objects IN                      Charts, pictures, shapes and the
                                            like, with their numbers
  hc office object IN [SHEET] NUMBER OUT.png    A picture of one of them
";

fn open(path: &str, password: Option<&str>) -> Result<Book, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Book::open(&name, &bytes, password).map_err(|e| format!("{path}: {e}\n"))
}

fn write(out: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(out, data).map_err(|e| format!("{out}: {e}\n"))
}

fn go_to(b: &mut Book, sheet: &str) -> Result<(), String> {
    let at = b
        .tabs()
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(sheet));
    b.go_to(at.ok_or(format!("{sheet}: there is no such sheet"))?);
    Ok(())
}

/// One step. Says what it did when that is not plain from the step.
fn step(b: &mut Book, step: &str, copied: &mut Option<Copied>) -> Result<Option<String>, String> {
    let (what, value) = step.split_once(':').unwrap_or((step, ""));
    match what {
        "at" => b.pick_named(value).map_err(|e| e.0)?,
        "sheet" => go_to(b, value)?,
        "find" => {
            if !b.find(value, false) {
                return Err(format!("{value}: not found"));
            }
            return Ok(Some(format!("found {value} in {}", b.address())));
        }
        "object" => {
            let id = value.parse().ok();
            b.choose(id);
            if b.chosen().is_none() {
                return Err(format!("{value}: there is no such object on this sheet"));
            }
        }
        "type" => b.enter(value).map_err(|e| e.0)?,
        "fill" => b.enter_all(value).map_err(|e| e.0)?,
        "fill-color" => b.act(&format!("fill:{value}")).map_err(|e| e.0)?,
        "replace" => {
            let (old, new) = value.split_once("=>").ok_or("give replace:OLD=>NEW")?;
            let n = b.replace_all(old, new).map_err(|e| e.0)?;
            return Ok(Some(format!("replaced {old} {n} times")));
        }
        "copy" | "cut" => *copied = Some(b.copy(what == "cut").map_err(|e| e.0)?),
        "paste" => {
            let from = copied.as_ref().ok_or("nothing is copied")?;
            b.paste(from).map_err(|e| e.0)?;
        }
        "lock" if !value.is_empty() => b.set_password(Some(value)),
        "unlock" => b.set_password(None),
        "tool" => {
            let (name, given) = crate::all_tools::parse(value)?;
            let answer = b.use_tool(name, &given).map_err(|e| e.0)?;
            return Ok(crate::all_tools::said(name, answer));
        }
        _ => {
            let known = ACTIONS
                .iter()
                .any(|a| a.split(':').next().unwrap_or_default() == what);
            if !known {
                return Err(format!("{step}: no such step"));
            }
            b.act(step).map_err(|e| format!("{step}: {e}"))?;
        }
    }
    Ok(None)
}

/// Runs the commands above; `None` for other commands.
pub fn run(args: &[&str]) -> Option<Result<String, String>> {
    Some(match args {
        ["excel", input, out, steps @ ..] if !steps.is_empty() => change(input, out, steps),
        ["objects", input] => objects(input),
        ["object", input, id, out] => picture(input, None, id, out),
        ["object", input, sheet, id, out] => picture(input, Some(sheet), id, out),
        _ => return None,
    })
}

fn objects(input: &str) -> Result<String, String> {
    let mut b = open(input, None)?;
    let mut out = String::new();
    for (i, tab) in b.tabs().iter().enumerate() {
        b.go_to(i);
        for o in b.objects() {
            let [x, y, w, h] = o.rect;
            out.push_str(&format!(
                "{} {}: {} ({w:.0} x {h:.0} at {x:.0}, {y:.0})\n",
                tab.name, o.id, o.name
            ));
        }
    }
    if out.is_empty() {
        out.push_str("nothing lies over the cells\n");
    }
    Ok(out)
}

fn picture(input: &str, sheet: Option<&str>, id: &str, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let mut b = open(input, None)?;
    if let Some(sheet) = sheet {
        go_to(&mut b, sheet).map_err(|e| format!("{e}\n"))?;
    }
    let drawn = id
        .parse()
        .ok()
        .and_then(|id| b.draw_object(id, 2.0))
        .ok_or(format!("{id}: there is no such object on this sheet\n"))?;
    write(out, &drawn.to_png())?;
    Ok(format!("wrote {out}\n"))
}

fn change(input: &str, out: &str, steps: &[&str]) -> Result<String, String> {
    guard(out, &[input])?;
    let password = steps.first().and_then(|s| s.strip_prefix("password:"));
    let steps = &steps[usize::from(password.is_some())..];
    let mut b = open(input, password)?;
    let mut said = String::new();
    let mut copied = None;
    for s in steps {
        if let Some(line) = step(&mut b, s, &mut copied).map_err(|e| format!("{e}\n"))? {
            said.push_str(&line);
            said.push('\n');
        }
    }
    if b.has_password() && !out.to_lowercase().ends_with(".xlsx") {
        said.push_str("note: only .xlsx keeps the password\n");
    }
    let bytes = b.to_bytes(out).map_err(|e| format!("{out}: {e}\n"))?;
    write(out, &bytes)?;
    Ok(format!("{said}wrote {out}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_change_a_workbook_as_the_buttons_do() {
        let dir = std::env::temp_dir().join(format!("hc-excel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.csv"), "Test,Value\nHb,12\nNa,140\n").unwrap();
        let (a, b) = (p("a.csv"), p("b.xlsx"));
        let said = run(&[
            "excel",
            &a,
            &b,
            "at:A1:B1",
            "bold",
            "fill-color:FFFF00",
            "at:B4",
            "type:=SUM(B2:B3)",
            "replace:Na=>Sodium",
            "at:A1:B3",
            "chart:column",
            "tool:home.borders preset=all",
            "tool:formulas.evaluate formula==1+1",
            "lock:s3cret",
        ])
        .unwrap()
        .unwrap();
        assert!(said.contains("replaced Na 1 times"), "{said}");
        assert!(said.contains("formulas.evaluate: "), "{said}");
        assert!(run(&["objects", &b]).unwrap().is_err(), "it is locked");
        let c = p("c.xlsx");
        run(&["excel", &b, &c, "password:s3cret", "unlock"])
            .unwrap()
            .unwrap();
        let list = run(&["objects", &c]).unwrap().unwrap();
        assert!(list.contains("Chart"), "{list}");
        let id = list.split([' ', ':']).nth(1).unwrap().to_string();
        run(&["object", &c, &id, &p("chart.png")]).unwrap().unwrap();
        let mut book = open(&c, None).unwrap();
        assert_eq!(book.shown(3, 1), "152");
        assert_eq!(book.shown(2, 0), "Sodium");
        book.pick(0, 0);
        assert!(book.looks().bold);
        for wrong in ["qqq", "sheet:none", "object:99", "at:!!", "paste"] {
            assert!(run(&["excel", &c, &b, wrong]).unwrap().is_err(), "{wrong}");
        }
        assert!(run(&["info", &a]).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
