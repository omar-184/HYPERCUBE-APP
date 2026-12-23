//! `hc office` for spreadsheets: Excel (.xlsx) and CSV files read, edited
//! cell by cell, and converted.

use std::path::Path;

use hc_office::sheet::{Area, Kind, Workbook, formula};

use crate::edit_tools::guard;

pub const HELP: &str = "\
Spreadsheets, .xlsx or .csv (nothing overwrites IN; OUT can be .xlsx or .csv):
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
    matches!(ext(path).as_str(), "xlsx" | "xlsm" | "csv" | "tsv")
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(path: &str) -> Result<Workbook, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}\n"))?;
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Workbook::open(&bytes, &name).map_err(|e| format!("{path}: {e}\n"))
}

fn sheet_of(wb: &Workbook, name: &str) -> Result<usize, String> {
    wb.sheet_index(name)
        .or_else(|| {
            name.parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .filter(|n| *n < wb.sheets.len())
        })
        .ok_or_else(|| {
            let names: Vec<&str> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
            format!(
                "no sheet named {name}; the sheets are: {}\n",
                names.join(", ")
            )
        })
}

/// Reads `Sheet1!B2`, `'My sheet'!B2` or `B2` (the first sheet).
fn cell_ref(wb: &Workbook, text: &str) -> Result<(usize, u32, u32), String> {
    let (sheet, at) = match text.rsplit_once('!') {
        Some((s, at)) => {
            let s = s.trim_matches('\'').replace("''", "'");
            (sheet_of(wb, &s)?, at)
        }
        None => (0, text),
    };
    let (r, c) = formula::parse_cell(&at.replace('$', ""))
        .ok_or_else(|| format!("{text}: not a cell address (like B2 or Sheet1!B2)\n"))?;
    Ok((sheet, r, c))
}

/// Reads `Sheet1!A1:B3`; one cell is a block too.
fn block_ref(wb: &Workbook, text: &str) -> Result<(usize, Area), String> {
    let (first, last) = text.rsplit_once(':').unwrap_or((text, ""));
    let (sheet, r, c) = cell_ref(wb, first)?;
    let (r2, c2) = if last.is_empty() {
        (r, c)
    } else {
        formula::parse_cell(&last.replace('$', ""))
            .ok_or_else(|| format!("{text}: not a block of cells (like A1:B3)\n"))?
    };
    let area = Area {
        top: r.min(r2),
        left: c.min(c2),
        bottom: r.max(r2),
        right: c.max(c2),
    };
    Ok((sheet, area))
}

fn save(wb: &Workbook, out: &str, inputs: &[&str], sheet: usize) -> Result<String, String> {
    guard(out, inputs)?;
    let bytes = match ext(out).as_str() {
        "csv" | "tsv" | "txt" => {
            let (delim, bom) = match wb.kind {
                Kind::Csv { delimiter, bom } => (delimiter, bom),
                Kind::Xlsx => (if ext(out) == "tsv" { '\t' } else { ',' }, true),
            };
            wb.to_csv(sheet, delim, bom)
        }
        "xlsx" | "xlsm" => wb.to_xlsx().map_err(|e| format!("{out}: {e}\n"))?,
        _ => return Err(format!("{out}: write .xlsx or .csv\n")),
    };
    hc_core::files::write(out, bytes).map_err(|e| format!("{out}: {e}\n"))?;
    Ok(format!("wrote {out}\n"))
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

fn run_sheet(all: &[&str]) -> Result<String, String> {
    match all {
        ["info", input] => {
            let wb = open(input)?;
            let mut out = format!("{input}: {} sheets\n", wb.sheets.len());
            for (i, s) in wb.sheets.iter().enumerate() {
                let (rows, cols) = s.size();
                let formulas = s.cells.values().filter(|c| c.formula.is_some()).count();
                out.push_str(&format!(
                    "  {}: {rows} rows, {cols} columns, {formulas} formulas{}{}{}{}\n",
                    s.name,
                    match wb.charts(i).len() {
                        0 => String::new(),
                        1 => ", 1 chart".to_string(),
                        n => format!(", {n} charts"),
                    },
                    if s.rtl { ", right to left" } else { "" },
                    if s.hidden { ", hidden" } else { "" },
                    s.kept
                        .as_deref()
                        .map(|k| format!(", {k} kept as it is"))
                        .unwrap_or_default()
                ));
            }
            Ok(out)
        }
        ["cell", input, at] => {
            let wb = open(input)?;
            let (s, r, c) = cell_ref(&wb, at)?;
            let shown = wb.shown(s, r, c);
            let typed = wb.input(s, r, c);
            Ok(if typed.starts_with('=') {
                format!("{shown}\t{typed}\n")
            } else {
                format!("{shown}\n")
            })
        }
        ["cell", input, at, value, out] => {
            let mut wb = open(input)?;
            let (s, r, c) = cell_ref(&wb, at)?;
            wb.set(s, r, c, value).map_err(|e| format!("{e}\n"))?;
            let said = save(&wb, out, &[input], s)?;
            Ok(format!(
                "{} = {}\n{said}",
                formula::cell_name(r, c),
                wb.shown(s, r, c)
            ))
        }
        ["block", input, at] => {
            let wb = open(input)?;
            let (s, area) = block_ref(&wb, at)?;
            Ok(format!("{}\n", wb.block_text(s, area)))
        }
        ["block", input, at, "clear", out] => {
            let mut wb = open(input)?;
            let (s, area) = block_ref(&wb, at)?;
            wb.clear_block(s, area).map_err(|e| format!("{e}\n"))?;
            save(&wb, out, &[input], s)
        }
        ["block", input, at, how @ ("copy" | "move"), to, out] => {
            let mut wb = open(input)?;
            let (s, area) = block_ref(&wb, at)?;
            let (dest, into) = block_ref(&wb, to)?;
            let wrote = if *how == "move" {
                wb.move_block(s, area, dest, into.top, into.left)
            } else {
                wb.copy_block(s, area)
                    .and_then(|b| wb.paste_block(dest, into, &b))
            }
            .map_err(|e| format!("{e}\n"))?;
            let said = save(&wb, out, &[input], dest)?;
            Ok(format!("wrote {}\n{said}", wrote.text()))
        }
        ["block", input, at, "paste", text, out] => {
            let mut wb = open(input)?;
            let (s, area) = block_ref(&wb, at)?;
            let typed = std::fs::read_to_string(text).map_err(|e| format!("{text}: {e}\n"))?;
            let wrote = wb
                .paste_text(s, area, &typed)
                .map_err(|e| format!("{e}\n"))?;
            let said = save(&wb, out, &[input, text], s)?;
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
            let mut wb = open(input)?;
            let s = sheet_of(&wb, sheet)?;
            let (n, out) = match rest {
                [out] => (1, *out),
                [n, out] => (count(Some(n))?, *out),
                _ => return Err(format!("wrong arguments for `hc office {what}`\n\n{HELP}")),
            };
            let index = if *what == "rows" {
                at.parse::<u32>()
                    .ok()
                    .and_then(|r| r.checked_sub(1))
                    .ok_or_else(|| format!("{at}: a row number from 1\n"))?
            } else {
                formula::parse_cell(&format!("{}1", at.to_uppercase()))
                    .map(|(_, c)| c)
                    .ok_or_else(|| format!("{at}: a column like C\n"))?
            };
            let done = match (*what, *how) {
                ("rows", "insert") => wb.insert_rows(s, index, n),
                ("rows", _) => wb.delete_rows(s, index, n),
                (_, "insert") => wb.insert_cols(s, index, n),
                _ => wb.delete_cols(s, index, n),
            };
            done.map_err(|e| format!("{e}\n"))?;
            save(&wb, out, &[input], s)
        }
        ["sheet", input, "add", name, out] => {
            let mut wb = open(input)?;
            let s = wb.add_sheet(name);
            save(&wb, out, &[input], s)
        }
        ["sheet", input, "remove", name, out] => {
            let mut wb = open(input)?;
            let s = sheet_of(&wb, name)?;
            wb.remove_sheet(s).map_err(|e| format!("{e}\n"))?;
            save(&wb, out, &[input], 0)
        }
        ["sheet", input, "rename", name, new, out] => {
            let mut wb = open(input)?;
            let s = sheet_of(&wb, name)?;
            wb.rename_sheet(s, new).map_err(|e| format!("{e}\n"))?;
            save(&wb, out, &[input], s)
        }
        ["sort", input, at, how @ ("up" | "down"), out] => {
            let mut wb = open(input)?;
            let (s, r, c) = cell_ref(&wb, at)?;
            let area = wb
                .sort(s, r, c, *how == "down")
                .map_err(|e| format!("{e}\n"))?;
            let said = save(&wb, out, &[input], s)?;
            Ok(format!(
                "sorted {} by column {}\n{said}",
                area.text(),
                formula::col_name(c)
            ))
        }
        ["filter", input, sheet, "off", out] => {
            let mut wb = open(input)?;
            let s = sheet_of(&wb, sheet)?;
            wb.clear_filter(s);
            save(&wb, out, &[input], s)
        }
        ["filter", input, at, rest @ ..] if rest.len() >= 2 => {
            let mut wb = open(input)?;
            let (s, r, c) = cell_ref(&wb, at)?;
            let (out, values) = rest.split_last().unwrap_or((&"", &[]));
            let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            wb.filter(s, r, c, values).map_err(|e| format!("{e}\n"))?;
            let shown = (0..wb.sheets[s].size().0)
                .filter(|row| !wb.sheets[s].row_hidden(*row, &wb))
                .count();
            let said = save(&wb, out, &[input], s)?;
            Ok(format!("{shown} rows shown\n{said}"))
        }
        ["to-pdf", input, out] => {
            guard(out, &[input])?;
            let wb = open(input)?;
            let doc =
                hc_office::convert::workbook_to_pdf(&wb).map_err(|e| format!("{input}: {e}\n"))?;
            doc.save(Path::new(out))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!(
                "wrote {out} ({} pages)\n{}",
                doc.page_count(),
                crate::missing_note(&doc)
            ))
        }
        ["to-text", input, out] => {
            guard(out, &[input])?;
            let wb = open(input)?;
            hc_core::files::write(out, hc_office::convert::workbook_text(&wb))
                .map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("wrote {out}\n"))
        }
        ["to-csv", input, out] => {
            let wb = open(input)?;
            save(&wb, out, &[input], 0)
        }
        ["chart", input, out] => charts(input, None, out),
        ["chart", input, sheet, out] => charts(input, Some(sheet), out),
        ["to-csv", input, sheet, out] => {
            let wb = open(input)?;
            let s = sheet_of(&wb, sheet)?;
            save(&wb, out, &[input], s)
        }
        _ => Err(format!("wrong arguments for `hc office`\n\n{HELP}")),
    }
}

/// `hc office chart`: each chart drawn at its own size, as the pages of a
/// PDF or as PNG pictures at twice their size in points.
fn charts(input: &str, sheet: Option<&str>, out: &str) -> Result<String, String> {
    guard(out, &[input])?;
    let wb = open(input)?;
    let sheets: Vec<usize> = match sheet {
        Some(s) => vec![sheet_of(&wb, s)?],
        None => (0..wb.sheets.len()).collect(),
    };
    let mut canvases = Vec::new();
    for i in sheets {
        for (chart, place) in wb.charts(i) {
            let r = wb.chart_rect(i, &place);
            canvases.push(hc_pdf::typeset::Canvas {
                width: r[2],
                height: r[3],
                background: None,
                items: chart.draw([0.0, 0.0, r[2], r[3]]),
            });
        }
    }
    if canvases.is_empty() {
        return Err(format!("{input}: no charts found\n"));
    }
    let doc = hc_pdf::Document::draw_canvases(&canvases).map_err(|e| format!("{input}: {e}\n"))?;
    if ext(out) == "pdf" {
        doc.save(Path::new(out))
            .map_err(|e| format!("{out}: {e}\n"))?;
        return Ok(format!("wrote {out} ({} charts)\n", canvases.len()));
    }
    if ext(out) != "png" {
        return Err(format!("{out}: give a .pdf or .png file\n"));
    }
    let mut said = String::new();
    for (n, c) in canvases.iter().enumerate() {
        let path = if canvases.len() == 1 {
            out.to_string()
        } else {
            let p = Path::new(out);
            let stem = p.file_stem().unwrap_or_default().to_string_lossy();
            p.with_file_name(format!("{stem} ({}).png", n + 1))
                .to_string_lossy()
                .into_owned()
        };
        guard(&path, &[input])?;
        let bmp = doc
            .render(n + 1, (c.width * 2.0).round() as u32)
            .map_err(|e| format!("{input}: {e}\n"))?;
        bmp.save_png(Path::new(&path))
            .map_err(|e| format!("{path}: {e}\n"))?;
        said.push_str(&format!(
            "wrote {path} ({} x {} px)\n",
            bmp.width, bmp.height
        ));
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
            return Some(open(input).and_then(|wb| save(&wb, out, &[input], 0)));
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
        assert!(said.starts_with("sorted A2:C4 by column B"), "{said}");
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
            info.contains("Labs: 4 rows, 3 columns, 1 formulas"),
            "{info}"
        );
        let said = convert(&p("g.xlsx"), &p("g.pdf")).unwrap().unwrap();
        assert!(said.contains("1 pages"), "{said}");
        convert(&p("g.xlsx"), &p("g.csv")).unwrap().unwrap();
        let csv = std::fs::read_to_string(p("g.csv")).unwrap();
        assert_eq!(
            csv,
            "\u{feff}Test,Result,Flag\r\nSodium,140,\r\nUrea,6,\r\nGlucose,5.3,ok\r\n"
        );
        assert!(r(&["cell", &p("g.xlsx"), "B2", "1", &p("g.xlsx")]).is_err());
        assert!(r(&["cell", &p("g.xlsx"), "Nope!B2"]).is_err());
        assert!(run(&["info", &p("a.md")]).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
