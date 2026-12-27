//! `hc office excel`, `objects` and `object`: workbooks changed with the
//! same steps as the buttons above the sheet in the app.

use hc_office::book::Book;
use hc_office::steps::{self, go_to};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Workbooks as in the Excel editor (IN is .xlsx, .xlsm, .xls, .ods, .csv or
.tsv; OUT can be .xlsx, .ods, .csv, .tsv or .html, or IN itself: IN as it was is
then kept beside it, as \"NAME (Hypercube backup)\"):
  hc office excel IN OUT STEP...            Does the steps in order. Where:
      at:B2, at:A1:D5, at:'Lab 2'!C3, find:TEXT, sheet:NAME,
      object:NUMBER (one from `hc office objects`)
    typing: type:TEXT, type:=SUM(B1:B9), fill:TEXT (every selected cell),
      today, now (the date or the time, which stay as they are)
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
    hc_core::files::write(out, data).map_err(|e| format!("{out}: {e}\n"))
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
    let password = steps.first().and_then(|s| s.strip_prefix("password:"));
    let steps = &steps[usize::from(password.is_some())..];
    let mut b = open(input, password)?;
    let mut said = String::new();
    let mut copied = None;
    for s in steps {
        if let Some(line) = steps::book(&mut b, s, &mut copied).map_err(|e| format!("{e}\n"))? {
            said.push_str(&line);
            said.push('\n');
        }
    }
    let bytes = b.to_bytes(out).map_err(|e| format!("{out}: {e}\n"))?;
    let kept = crate::recover_tools::keep_old(input, out)?;
    write(out, &bytes)?;
    Ok(format!("{said}{kept}wrote {out}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filterxml_works_in_a_typed_formula() {
        let dir = std::env::temp_dir().join(format!("hc-xml-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.csv"), "<t><s>Hb</s><s>12</s></t>\n").unwrap();
        let formula = "type:=FILTERXML(A1,\"//s[2]\")*2";
        let (a, b) = (p("a.csv"), p("b.csv"));
        run(&["excel", &a, &b, "at:B1", formula]).unwrap().unwrap();
        let said = std::fs::read_to_string(&b).unwrap();
        assert!(said.trim_end().ends_with(",24"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn slicers_and_timelines_filter_a_pivot_table() {
        let dir = std::env::temp_dir().join(format!("hc-pivot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let rows =
            "Date,Region,Sales\n2026-01-05,East,1\n2026-02-05,West,20\n2026-03-05,East,300\n";
        std::fs::write(p("a.csv"), rows).unwrap();
        let (a, b, c) = (p("a.csv"), p("b.xlsx"), p("c.csv"));
        run(&[
            "excel",
            &a,
            &b,
            "at:A1",
            "tool:insert.pivotTable rows=Region values=Sales",
            "at:A3",
            "tool:pivot.insertSlicer field=Region",
            "tool:slicer.toggle value=East",
            "tool:pivot.insertTimeline field=Date",
            "tool:timeline.period from=2026-02-01 to=2026-12-31",
        ])
        .unwrap()
        .unwrap();
        let said = run(&["objects", &b]).unwrap().unwrap();
        assert!(said.contains("Slicer, Region") && said.contains("Timeline, Date"));
        run(&["excel", &b, &c, "at:A1"]).unwrap().unwrap();
        let said = std::fs::read_to_string(&c).unwrap();
        assert!(said.contains("Grand Total,300"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
        // Its axis and error bars.
        let (d, e) = (p("d.xlsx"), p("e.xlsx"));
        let steps = [
            &format!("object:{id}"),
            "tool:chart.axisValue min=10 max=150",
            "tool:chart.errorBars type=percentage amount=10",
        ];
        run(&["excel", &c, &d, steps[0], steps[1], steps[2]])
            .unwrap()
            .unwrap();
        let again = "tool:chart.axisValue max=5";
        let wrong = run(&["excel", &d, &e, steps[0], again]).unwrap();
        assert!(wrong.unwrap_err().contains("more than the smallest"));
        // A map of the same file, and names it does not know.
        let map = [
            "at:F1",
            "type:Egypt",
            "at:G1",
            "type:5",
            "at:F2",
            "type:Mars",
            "at:G2",
            "type:7",
        ];
        let mut args = vec!["excel", c.as_str(), e.as_str()];
        args.extend(map);
        args.extend(["at:F1:G2", "tool:insert.mapChart names=yes"]);
        let said = run(&args).unwrap().unwrap();
        assert!(said.contains("Not on the map: Mars"), "{said}");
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
