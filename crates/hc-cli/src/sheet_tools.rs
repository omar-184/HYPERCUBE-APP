//! `hc office` for spreadsheets: Excel, OpenDocument and CSV files read,
//! edited cell by cell, and converted, with the engine of the Excel editor.

use std::path::Path;

use hc_office::book::{Area, Book, cell_name, col_name, parse_cell};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Spreadsheets, .xlsx, .xlsm, .xls, .ods, .csv or .tsv (nothing overwrites IN; OUT
can be .xlsx, .xlsm, .csv or .tsv):
  hc office info IN.xlsx                      Sheets and their sizes
  hc office cell IN.xlsx 'Sheet1!B2'          Show a cell (and its formula)
  hc office cell IN.xlsx B2 '=SUM(B1:B9)' OUT Set a cell: a value or =formula
  hc office block IN.xlsx 'Sheet1!A1:B3'      Show a block of cells (tabs between
                                              columns)
  hc office block IN.xlsx A1:B3 copy|move 'Sheet2!D1' OUT   Copy or move a block;
                                              copied formulas move their
                                              references, moved cells keep them
  hc office block IN.xlsx A1:B3 clear OUT     Empty a block
  hc office block IN.xlsx A1 paste TEXT.tsv OUT   Paste text, tabs between columns
  hc office rows IN.xlsx SHEET insert|delete ROW [COUNT] OUT
  hc office cols IN.xlsx SHEET insert|delete COL [COUNT] OUT   (COL like C)
  hc office sheet IN.xlsx add NAME OUT | remove NAME OUT | rename NAME NEW OUT
  hc office sort IN.xlsx 'Sheet1!B2' up|down OUT   Sort the block around B2 by
                                              column B (a header row stays)
  hc office filter IN.xlsx 'Sheet1!B2' VALUE [VALUE...] OUT   Show only rows
                                              whose column B shows a VALUE
  hc office filter IN.xlsx SHEET off OUT      Show all rows again
  hc office to-pdf|to-text IN.xlsx OUT        All sheets as pages or text
  hc office to-csv IN.xlsx [SHEET] OUT.csv    One sheet as CSV
  hc office chart IN.xlsx [SHEET] OUT.pdf|OUT.png
                                              Draw the charts (of one sheet, or
                                              all); several PNGs are numbered
  hc convert IN.xlsx OUT.pdf|OUT.txt|OUT.csv, hc convert IN.csv OUT.xlsx
";

/// File types handled here.
pub fn is_sheet(path: &str) -> bool {
    hc_office::kinds::is_sheet(Path::new(path))
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(path: &str) -> Result<Book, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Book::open(&name, &bytes, None).map_err(|e| format!("{path}: {e}\n"))
}

/// Shows the sheet with this name or number.
fn show(b: &mut Book, name: &str) -> Result<usize, String> {
    let names: Vec<String> = b.tabs().into_iter().map(|t| t.name).collect();
    let i = b
        .sheet_index(name)
        .or_else(|| {
            let n = name.parse::<usize>().ok()?.checked_sub(1)?;
            (n < names.len()).then_some(n)
        })
        .ok_or_else(|| {
            format!(
                "no sheet named {name}; the sheets are: {}\n",
                names.join(", ")
            )
        })?;
    b.go_to(i);
    Ok(i)
}

/// Shows the sheet of `Sheet1!B2`, `'My sheet'!B2` or `B2` (the first
/// sheet), and returns the rest.
fn on_sheet<'a>(b: &mut Book, text: &'a str) -> Result<&'a str, String> {
    match text.rsplit_once('!') {
        Some((s, at)) => {
            show(b, &s.trim_matches('\'').replace("''", "'"))?;
            Ok(at)
        }
        None => {
            b.go_to(0);
            Ok(text)
        }
    }
}

/// Goes to a cell and returns its row and column.
fn cell_ref(b: &mut Book, text: &str) -> Result<(u32, u32), String> {
    let at = on_sheet(b, text)?;
    parse_cell(at).ok_or_else(|| format!("{text}: not a cell address (like B2 or Sheet1!B2)\n"))
}

/// Goes to the sheet of `Sheet1!A1:B3`; one cell is a block too.
fn block_ref(b: &mut Book, text: &str) -> Result<Area, String> {
    let at = on_sheet(b, text)?;
    Area::parse(at).ok_or_else(|| format!("{text}: not a block of cells (like A1:B3)\n"))
}

/// Writes the workbook, or the sheet in view for a text file.
fn save(b: &Book, out: &str, inputs: &[&str]) -> Result<String, String> {
    guard(out, inputs)?;
    if !["csv", "tsv", "txt", "xlsx", "xlsm"].contains(&ext(out).as_str()) {
        return Err(format!("{out}: write .xlsx or .csv\n"));
    }
    let bytes = b.to_bytes(out).map_err(|e| format!("{out}: {e}\n"))?;
    hc_core::files::write(out, bytes).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
}

fn plain(e: hc_office::OfficeError) -> String {
    format!("{e}\n")
}

fn count(text: Option<&&str>) -> Result<u32, String> {
    match text {
        None => Ok(1),
        Some(t) => t
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=10_000).contains(n))
            .ok_or_else(|| format!("{t}: a count from 1 to 10000\n")),
    }
}

/// Runs a spreadsheet `hc office ...` command; None when the file is not a
/// spreadsheet.
pub fn run(all: &[&str]) -> Option<Result<String, String>> {
    let input = *all.get(1)?;
    if !is_sheet(input) {
        return None;
    }
    Some(run_sheet(all))
}

fn info(input: &str) -> Result<String, String> {
    let mut b = open(input)?;
    let tabs = b.tabs();
    let mut out = format!("{input}: {}\n", crate::many(tabs.len(), "sheet"));
    for (i, tab) in tabs.iter().enumerate() {
        b.go_to(i);
        let (rows, cols) = b.size();
        out.push_str(&format!(
            "  {}: {}, {}, {}{}{}{}\n",
            tab.name,
            crate::many(rows as usize, "row"),
            crate::many(cols as usize, "column"),
            crate::many(b.formulas(), "formula"),
            match b.objects().iter().filter(|o| o.kind == "chart").count() {
                0 => String::new(),
                1 => ", 1 chart".to_string(),
                n => format!(", {n} charts"),
            },
            if b.view().rtl { ", right to left" } else { "" },
            if tab.hidden { ", hidden" } else { "" },
        ));
    }
    Ok(out)
}

fn run_sheet(all: &[&str]) -> Result<String, String> {
    match all {
        ["info", input] => info(input),
        ["cell", input, at] => {
            let mut b = open(input)?;
            let (r, c) = cell_ref(&mut b, at)?;
            let (shown, typed) = (b.text(r, c), b.typed(r, c));
            Ok(if typed.starts_with('=') {
                format!("{shown}\t{typed}\n")
            } else {
                format!("{shown}\n")
            })
        }
        ["cell", input, at, value, out] => {
            let mut b = open(input)?;
            let (r, c) = cell_ref(&mut b, at)?;
            b.set(r, c, value).map_err(plain)?;
            let said = save(&b, out, &[input])?;
            Ok(format!("{} = {}\n{said}", cell_name(r, c), b.text(r, c)))
        }
        ["block", input, at] => {
            let mut b = open(input)?;
            let area = block_ref(&mut b, at)?;
            Ok(format!("{}\n", b.block_text(area)))
        }
        ["block", input, at, "clear", out] => {
            let mut b = open(input)?;
            let area = block_ref(&mut b, at)?;
            b.pick_area(area);
            b.act("clear").map_err(plain)?;
            save(&b, out, &[input])
        }
        ["block", input, at, how @ ("copy" | "move"), to, out] => {
            let mut b = open(input)?;
            let into = block_ref(&mut b, to)?;
            let sheet = b.current();
            let area = block_ref(&mut b, at)?;
            let wrote = b.send(area, *how == "move", sheet, into).map_err(plain)?;
            let said = save(&b, out, &[input])?;
            Ok(format!("wrote {}\n{said}", wrote.text()))
        }
        ["block", input, at, "paste", text, out] => {
            let mut b = open(input)?;
            let area = block_ref(&mut b, at)?;
            let typed = std::fs::read_to_string(text).map_err(|e| format!("{text}: {e}\n"))?;
            let wrote = b.paste_text(area, &typed).map_err(plain)?;
            let said = save(&b, out, &[input, text])?;
            Ok(format!("wrote {}\n{said}", wrote.text()))
        }
        [
            what @ ("rows" | "cols"),
            input,
            sheet,
            how @ ("insert" | "delete"),
            at,
            rest @ ..,
        ] => {
            let mut b = open(input)?;
            show(&mut b, sheet)?;
            let (n, out) = match rest {
                [out] => (1, *out),
                [n, out] => (count(Some(n))?, *out),
                _ => return Err(format!("wrong arguments for `hc office {what}`\n\n{HELP}")),
            };
            let rows = *what == "rows";
            let first = if rows {
                at.parse::<u32>()
                    .ok()
                    .and_then(|r| r.checked_sub(1))
                    .ok_or_else(|| format!("{at}: a row number from 1\n"))?
            } else {
                parse_cell(&format!("{at}1"))
                    .map(|(_, c)| c)
                    .ok_or_else(|| format!("{at}: a column like C\n"))?
            };
            let last = first.saturating_add(n - 1);
            if rows {
                b.pick_rows(first, last);
            } else {
                b.pick_cols(first, last);
            }
            b.act(match (rows, *how) {
                (true, "insert") => "row-add",
                (true, _) => "row-del",
                (false, "insert") => "col-add",
                _ => "col-del",
            })
            .map_err(plain)?;
            save(&b, out, &[input])
        }
        ["sheet", input, "add", name, out] => {
            let mut b = open(input)?;
            b.add_sheet(name).map_err(plain)?;
            save(&b, out, &[input])
        }
        ["sheet", input, "remove", name, out] => {
            let mut b = open(input)?;
            show(&mut b, name)?;
            b.act("sheet-del").map_err(plain)?;
            save(&b, out, &[input])
        }
        ["sheet", input, "rename", name, new, out] => {
            let mut b = open(input)?;
            show(&mut b, name)?;
            b.act(&format!("sheet-name:{new}")).map_err(plain)?;
            save(&b, out, &[input])
        }
        ["sort", input, at, how @ ("up" | "down"), out] => {
            let mut b = open(input)?;
            let (r, c) = cell_ref(&mut b, at)?;
            b.pick(r, c);
            let area = b.region(r, c);
            b.act(&format!("sort-{how}")).map_err(plain)?;
            let said = save(&b, out, &[input])?;
            Ok(format!(
                "sorted {} by column {}\n{said}",
                area.text(),
                col_name(c)
            ))
        }
        ["filter", input, sheet, "off", out] => {
            let mut b = open(input)?;
            show(&mut b, sheet)?;
            if b.filtered() {
                b.act("clear-filter").map_err(plain)?;
            }
            save(&b, out, &[input])
        }
        ["filter", input, at, rest @ ..] if rest.len() >= 2 => {
            let mut b = open(input)?;
            let (r, c) = cell_ref(&mut b, at)?;
            let (out, values) = rest.split_last().unwrap_or((&"", &[]));
            let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            b.pick(r, c);
            b.filter(&values).map_err(plain)?;
            let shown = (0..b.size().0).filter(|row| !b.row_hidden(*row)).count();
            let said = save(&b, out, &[input])?;
            Ok(format!("{shown} rows shown\n{said}"))
        }
        ["to-pdf", input, out] => {
            guard(out, &[input])?;
            let pdf = open(input)?
                .to_pdf()
                .map_err(|e| format!("{input}: {e}\n"))?;
            let doc = hc_pdf::Document::from_bytes(pdf).map_err(|e| format!("{input}: {e}\n"))?;
            doc.save(Path::new(out))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!(
                "wrote {out} ({})\n",
                crate::many(doc.page_count(), "page")
            ))
        }
        ["to-text", input, out] => {
            guard(out, &[input])?;
            hc_core::files::write(out, open(input)?.to_text())
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("wrote {out}\n"))
        }
        ["to-csv", input, out] => {
            let mut b = open(input)?;
            b.go_to(0);
            save(&b, out, &[input])
        }
        ["to-csv", input, sheet, out] => {
            let mut b = open(input)?;
            show(&mut b, sheet)?;
            save(&b, out, &[input])
        }
        ["chart", input, out] => charts(input, None, out),
        ["chart", input, sheet, out] => charts(input, Some(sheet), out),
        _ => Err(format!("wrong arguments for `hc office`\n\n{HELP}")),
    }
}

/// `hc office chart`: each chart drawn at its own size, as the pages of a
/// PDF or as PNG pictures at twice their size.
fn charts(input: &str, sheet: Option<&str>, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let pdf = match ext(out).as_str() {
        "pdf" => true,
        "png" => false,
        _ => return Err(format!("{out}: give a .pdf or .png file\n")),
    };
    let mut b = open(input)?;
    let sheets = match sheet {
        Some(s) => {
            let i = show(&mut b, s)?;
            i..i + 1
        }
        None => 0..b.tabs().len(),
    };
    let mut drawn = Vec::new();
    for i in sheets {
        b.go_to(i);
        for o in b.objects().iter().filter(|o| o.kind == "chart") {
            // Paper shows more than a screen.
            if let Some(p) = b.draw_object(o.id, if pdf { 4.0 } else { 2.0 }) {
                drawn.push((o.rect, p));
            }
        }
    }
    if drawn.is_empty() {
        return Err(format!("{input}: no charts found\n"));
    }
    if pdf {
        let pages: Vec<hc_pdf::typeset::Canvas> = drawn
            .iter()
            .map(|([_, _, w, h], p)| {
                let (width, height) = (w * 0.75, h * 0.75);
                hc_pdf::typeset::Canvas {
                    width,
                    height,
                    background: None,
                    items: vec![hc_pdf::typeset::Item::Picture {
                        rect: [0.0, 0.0, width, height],
                        data: p.to_png(),
                    }],
                }
            })
            .collect();
        hc_pdf::Document::draw_canvases(&pages)
            .and_then(|doc| doc.save(Path::new(out)))
            .map_err(|e| format!("{out}: {e}\n"))?;
        return Ok(format!("wrote {out} ({} charts)\n", drawn.len()));
    }
    let mut said = String::new();
    for (n, (_, p)) in drawn.iter().enumerate() {
        let path = if drawn.len() == 1 {
            out.to_string()
        } else {
            let whole = Path::new(out);
            let stem = whole.file_stem().unwrap_or_default().to_string_lossy();
            whole
                .with_file_name(format!("{stem} ({}).png", n + 1))
                .to_string_lossy()
                .into_owned()
        };
        guard(&path, &[input])?;
        hc_core::files::write(&path, p.to_png()).map_err(|e| format!("{path}: {e}\n"))?;
        said.push_str(&format!("wrote {path} ({} x {} px)\n", p.width, p.height));
    }
    Ok(said)
}

/// `hc convert` between spreadsheets, PDF and text.
pub fn convert(input: &str, out: &str) -> Option<Result<String, String>> {
    if !is_sheet(input) {
        return None;
    }
    let cmd = match ext(out).as_str() {
        "pdf" => "to-pdf",
        "txt" => "to-text",
        "csv" | "tsv" => "to-csv",
        "xlsx" => {
            return Some(open(input).and_then(|b| save(&b, out, &[input])));
        }
        _ => return None,
    };
    Some(run_sheet(&[cmd, input, out]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charts_are_drawn_to_pdf_and_png() {
        let dir = std::env::temp_dir().join(format!("hc-chart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let input = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hc-office/tests/data/charts.xlsx"
        );
        let said = run(&["info", input]).unwrap().unwrap();
        assert!(said.contains("7 charts"), "{said}");
        let said = run(&["chart", input, "Lab", &p("c.pdf")]).unwrap().unwrap();
        assert!(said.contains("7 charts"), "{said}");
        let said = run(&["chart", input, &p("c.png")]).unwrap().unwrap();
        assert!(said.contains("c (7).png"), "{said}");
        assert!(std::fs::metadata(p("c (1).png")).unwrap().len() > 5_000);
        let lab = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hc-office/tests/data/lab.xlsx"
        );
        run(&["chart", lab, &p("one.png")]).unwrap().unwrap();
        assert!(std::path::Path::new(&p("one.png")).exists());
        let none = run(&["chart", &p("../nothing.csv"), &p("x.png")]).unwrap();
        assert!(none.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocks_are_copied_moved_pasted_and_cleared() {
        let dir = std::env::temp_dir().join(format!("hc-block-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.csv"), "2,3\n4,5\n").unwrap();
        convert(&p("a.csv"), &p("a.xlsx")).unwrap().unwrap();
        let r = |a: &[&str]| run(a).unwrap();
        r(&["cell", &p("a.xlsx"), "C1", "=A1*B1", &p("b.xlsx")]).unwrap();
        assert_eq!(
            r(&["block", &p("b.xlsx"), "A1:C2"]).unwrap(),
            "2\t3\t6\n4\t5\t\n"
        );
        // A copy points at its own row; a moved cell at what it did before.
        let said = r(&["block", &p("b.xlsx"), "C1", "copy", "C2", &p("c.xlsx")]).unwrap();
        assert!(said.starts_with("wrote C2"), "{said}");
        assert_eq!(r(&["cell", &p("c.xlsx"), "C2"]).unwrap(), "20\t=A2*B2\n");
        r(&["block", &p("b.xlsx"), "A1:B1", "move", "A5", &p("d.xlsx")]).unwrap();
        assert_eq!(r(&["cell", &p("d.xlsx"), "C1"]).unwrap(), "6\t=A5*B5\n");
        std::fs::write(p("t.tsv"), "7\t8\n").unwrap();
        r(&[
            "block",
            &p("b.xlsx"),
            "A1",
            "paste",
            &p("t.tsv"),
            &p("e.xlsx"),
        ])
        .unwrap();
        assert_eq!(r(&["cell", &p("e.xlsx"), "C1"]).unwrap(), "56\t=A1*B1\n");
        r(&["block", &p("b.xlsx"), "A1:B2", "clear", &p("f.xlsx")]).unwrap();
        assert_eq!(r(&["cell", &p("f.xlsx"), "A2"]).unwrap(), "\n");
        assert!(r(&["block", &p("b.xlsx"), "A1:x"]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn spreadsheet_commands_edit_copies() {
        let dir = std::env::temp_dir().join(format!("hc-sheet-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a.csv"), "Test,Result\nGlucose,5.3\nSodium,140\nUrea,6\n").unwrap();
        let r = |a: &[&str]| run(a).unwrap();
        r(&["cell", &p("a.csv"), "C1", "Flag", &p("b.csv")]).unwrap();
        convert(&p("b.csv"), &p("b.xlsx")).unwrap().unwrap();
        let said = r(&[
            "cell",
            &p("b.xlsx"),
            "b!C2",
            "=IF(B2>6,\"high\",\"ok\")",
            &p("c.xlsx"),
        ])
        .unwrap();
        assert!(said.starts_with("C2 = ok"), "{said}");
        assert_eq!(
            r(&["cell", &p("c.xlsx"), "C2"]).unwrap(),
            "ok\t=IF(B2>6,\"high\",\"ok\")\n"
        );
        r(&["rows", &p("c.xlsx"), "b", "insert", "2", &p("d.xlsx")]).unwrap();
        assert_eq!(
            r(&["cell", &p("d.xlsx"), "C3"]).unwrap(),
            "ok\t=IF(B3>6,\"high\",\"ok\")\n"
        );
        let said = r(&["sort", &p("c.xlsx"), "B2", "down", &p("e.xlsx")]).unwrap();
        assert!(said.starts_with("sorted A1:C4 by column B"), "{said}");
        assert_eq!(r(&["cell", &p("e.xlsx"), "A2"]).unwrap(), "Sodium\n");
        let said = r(&[
            "filter",
            &p("e.xlsx"),
            "A2",
            "Urea",
            "Glucose",
            &p("f.xlsx"),
        ])
        .unwrap();
        assert!(said.starts_with("3 rows shown"), "{said}");
        r(&["sheet", &p("f.xlsx"), "rename", "b", "Labs", &p("g.xlsx")]).unwrap();
        let info = r(&["info", &p("g.xlsx")]).unwrap();
        assert!(
            info.contains("Labs: 4 rows, 3 columns, 1 formula"),
            "{info}"
        );
        let said = convert(&p("g.xlsx"), &p("g.pdf")).unwrap().unwrap();
        assert!(said.contains("1 page"), "{said}");
        convert(&p("g.xlsx"), &p("g.csv")).unwrap().unwrap();
        let csv = std::fs::read_to_string(p("g.csv")).unwrap();
        assert_eq!(
            csv,
            "Test,Result,Flag\r\nSodium,140,\r\nUrea,6,\r\nGlucose,5.3,ok\r\n"
        );
        assert!(r(&["cell", &p("g.xlsx"), "B2", "1", &p("g.xlsx")]).is_err());
        assert!(r(&["cell", &p("g.xlsx"), "Nope!B2"]).is_err());
        assert!(run(&["info", &p("a.md")]).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
