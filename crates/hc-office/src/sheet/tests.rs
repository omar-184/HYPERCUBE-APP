use super::*;

const LAB: &[u8] = include_bytes!("../../tests/data/lab.xlsx");
const LAB_LO: &[u8] = include_bytes!("../../tests/data/lab-libreoffice.xlsx");

fn cell(wb: &Workbook, sheet: &str, at: &str) -> String {
    let s = wb.sheet_index(sheet).unwrap();
    let (r, c) = formula::parse_cell(at).unwrap();
    wb.shown(s, r, c)
}

fn part(bytes: &[u8], name: &str) -> String {
    Package::read(bytes).unwrap().text(name).unwrap()
}

#[test]
fn excel_files_open_with_values_formats_and_looks() {
    for bytes in [LAB, LAB_LO] {
        let wb = Workbook::open(bytes, "lab.xlsx").unwrap();
        let names: Vec<&str> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Lab", "Ref", "عربي"]);
        assert_eq!(cell(&wb, "Lab", "A2"), "Haemoglobin");
        assert_eq!(cell(&wb, "Lab", "B7"), "161.9");
        assert_eq!(cell(&wb, "Lab", "B8"), "40.48");
        assert_eq!(cell(&wb, "Lab", "B9"), "145");
        assert_eq!(cell(&wb, "Lab", "E2"), "ok");
        assert_eq!(cell(&wb, "Lab", "D2"), "12/12/2026");
        assert_eq!(cell(&wb, "Lab", "C8"), "25.6%");
        assert_eq!(cell(&wb, "عربي", "B4"), "17");
        assert_eq!(wb.input(0, 6, 1), "=SUM(B2:B5)");
        assert!(wb.bold(0, 0, 0) && !wb.bold(0, 1, 0));
        assert_eq!(wb.align(0, 1, 1), Align::End);
        assert_eq!(wb.align(0, 9, 0), Align::Center);
        assert_eq!(wb.sheets[0].merges, vec![Area::parse("A10:C10").unwrap()]);
        assert_eq!(wb.sheets[0].width(0), Some(20.0));
        assert!(wb.sheets[2].rtl && !wb.sheets[0].rtl);
    }
}

#[test]
fn edits_work_formulas_out_again() {
    let mut wb = Workbook::open(LAB, "lab.xlsx").unwrap();
    wb.set(0, 2, 1, "6").unwrap();
    assert_eq!(cell(&wb, "Lab", "E3"), "high");
    assert_eq!(cell(&wb, "Lab", "B7"), "162.6");
    wb.set(0, 10, 0, "=COUNTIF(E2:E5,\"high\")&\" high\"")
        .unwrap();
    assert_eq!(cell(&wb, "Lab", "A11"), "1 high");
    wb.set(0, 10, 1, "007").unwrap();
    assert_eq!(wb.sheets[0].value(10, 1), &Value::Text("007".into()));
    wb.set(0, 10, 2, "'12").unwrap();
    assert_eq!(wb.input(0, 10, 2), "'12");
    assert!(wb.set(0, 10, 3, "=SUM(").is_err());
    // A loop keeps going without hanging.
    wb.set(0, 11, 0, "=A13+1").unwrap();
    wb.set(0, 12, 0, "=A12+1").unwrap();
    // Unknown functions keep what the file had.
    wb.set(0, 13, 0, "=CUBEVALUE(1)").unwrap();
    assert_eq!(cell(&wb, "Lab", "A14"), "");
}

#[test]
fn rows_and_columns_move_references_everywhere() {
    let mut wb = Workbook::open(LAB, "lab.xlsx").unwrap();
    wb.insert_rows(0, 2, 1).unwrap();
    assert_eq!(wb.input(0, 7, 1), "=SUM(B2:B6)");
    assert_eq!(cell(&wb, "Lab", "B8"), "161.9");
    assert_eq!(wb.sheets[0].merges, vec![Area::parse("A11:C11").unwrap()]);
    let bytes = wb.to_xlsx().unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("sqref=\"B2:B6\""),
        "conditional format moved"
    );
    let chart = Package::read(&bytes)
        .unwrap()
        .names()
        .find(|n| n.starts_with("xl/charts/chart"))
        .map(str::to_string)
        .unwrap();
    let chart = part(&bytes, &chart);
    assert!(
        chart.contains("$B$2:$B$6") && chart.contains("'Lab'!B1<"),
        "{chart}"
    );
    let back = Workbook::open(&bytes, "lab.xlsx").unwrap();
    assert_eq!(cell(&back, "Lab", "B8"), "161.9");
    assert_eq!(back.input(0, 7, 1), "=SUM(B2:B6)");
    assert_eq!(cell(&back, "Lab", "E2"), "ok");

    wb.delete_rows(0, 1, 1).unwrap();
    assert_eq!(cell(&wb, "Lab", "B7"), "149.4");
    wb.delete_cols(0, 2, 1).unwrap();
    assert_eq!(
        wb.input(0, 2, 3),
        "=IF(B3>VLOOKUP(A3,Ref!$A$2:$B$5,2,FALSE),\"high\",\"ok\")"
    );
    wb.insert_cols(1, 0, 1).unwrap();
    assert_eq!(
        wb.input(0, 2, 3),
        "=IF(B3>VLOOKUP(A3,Ref!$B$2:$C$5,2,FALSE),\"high\",\"ok\")"
    );
    assert_eq!(cell(&wb, "Lab", "D3"), "ok");
}

#[test]
fn sheets_are_added_renamed_and_removed() {
    let mut wb = Workbook::open(LAB_LO, "lab.xlsx").unwrap();
    wb.rename_sheet(1, "Upper limits").unwrap();
    assert!(wb.input(0, 1, 4).contains("'Upper limits'!$A$2:$B$5"));
    assert_eq!(wb.names[0].formula, "'Upper limits'!$B$2:$B$5");
    assert!(wb.rename_sheet(1, "Lab").is_err());
    let n = wb.add_sheet("Notes");
    wb.set(n, 0, 0, "='Upper limits'!B2*2").unwrap();
    assert_eq!(cell(&wb, "Notes", "A1"), "35");
    let bytes = wb.to_xlsx().unwrap();
    let back = Workbook::open(&bytes, "x.xlsx").unwrap();
    let names: Vec<&str> = back.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Lab", "Upper limits", "عربي", "Notes"]);
    assert_eq!(cell(&back, "Notes", "A1"), "35");
    assert_eq!(cell(&back, "Lab", "B9"), "145");

    let mut wb = back;
    wb.remove_sheet(1).unwrap();
    assert_eq!(cell(&wb, "Lab", "E2"), "#REF!");
    assert_eq!(cell(&wb, "Notes", "A1"), "#REF!");
    let bytes = wb.to_xlsx().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    assert_eq!(
        pkg.names()
            .filter(|n| n.starts_with("xl/worksheets/sheet"))
            .count(),
        3
    );
    let back = Workbook::open(&bytes, "x.xlsx").unwrap();
    assert_eq!(back.sheets.len(), 3);
    assert!(
        wb.remove_sheet(0).is_ok() && wb.remove_sheet(0).is_ok() && wb.remove_sheet(0).is_err()
    );
}

#[test]
fn sort_and_filter_keep_the_header() {
    let mut wb = Workbook::open(LAB, "lab.xlsx").unwrap();
    let area = wb.sort(0, 2, 1, true).unwrap();
    assert_eq!(area.text(), "A2:E5");
    let col: Vec<String> = (1..5).map(|r| wb.shown(0, r, 0)).collect();
    assert_eq!(col, ["Sodium", "Haemoglobin", "Glucose", "Potassium"]);
    // Formulas moved with their rows.
    assert_eq!(
        wb.input(0, 1, 4),
        "=IF(B2>VLOOKUP(A2,Ref!$A$2:$B$5,2,FALSE),\"high\",\"ok\")"
    );
    assert_eq!(cell(&wb, "Lab", "B7"), "161.9");
    wb.sort(0, 3, 0, false).unwrap();
    assert_eq!(wb.shown(0, 1, 0), "Glucose");

    wb.filter(0, 1, 2, vec!["mmol/L".into()]).unwrap();
    let shown: Vec<bool> = (0..5).map(|r| wb.sheets[0].row_hidden(r, &wb)).collect();
    assert_eq!(shown, [false, false, true, false, false]);
    let bytes = wb.to_xlsx().unwrap();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("<autoFilter ref=\"A1:E5\"><filterColumn colId=\"2\">"),
        "{sheet}"
    );
    let back = Workbook::open(&bytes, "x.xlsx").unwrap();
    assert_eq!(back.sheets[0].filter.as_ref().unwrap().values, ["mmol/L"]);
    assert!(back.sheets[0].row_hidden(2, &back));
    wb.clear_filter(0);
    let sheet = part(&wb.to_xlsx().unwrap(), "xl/worksheets/sheet1.xml");
    assert!(!sheet.contains("autoFilter") && !sheet.contains("hidden=\"1\""));
    // No header above plain numbers: filtering explains why it cannot.
    let mut plain = Workbook::new("S");
    plain.set(0, 0, 0, "1").unwrap();
    plain.set(0, 1, 0, "2").unwrap();
    assert!(plain.filter(0, 0, 0, vec!["1".into()]).is_err());
}

#[test]
fn csv_reads_and_writes_safely() {
    let text = "Name,Value,Note\r\nأحمد,12.5,\"a, b\"\r\nCode,007,=1+1\r\n";
    let wb = Workbook::open(text.as_bytes(), "data.csv").unwrap();
    assert_eq!(wb.sheets[0].name, "data");
    assert_eq!(wb.sheets[0].value(1, 1), &Value::Number(12.5));
    assert_eq!(wb.sheets[0].value(2, 1), &Value::Text("007".into()));
    assert_eq!(wb.sheets[0].value(2, 2), &Value::Text("=1+1".into()));
    assert_eq!(wb.sheets[0].cells[&(2, 2)].formula, None);
    assert_eq!(String::from_utf8(wb.to_csv(0, ',', false)).unwrap(), text);
    let semi = Workbook::open("a;b\n1;2\n".as_bytes(), "x.csv").unwrap();
    assert_eq!(
        semi.kind,
        Kind::Csv {
            delimiter: ';',
            bom: false
        }
    );
    // Windows Arabic text.
    let legacy = Workbook::open(&[0xC7, 0xE1, 0xC7, 0xD3, 0xE3, b',', b'1'], "old.csv").unwrap();
    assert_eq!(legacy.sheets[0].value(0, 0), &Value::Text("الاسم".into()));
    assert!(legacy.sheets[0].rtl);
    // A CSV saved as Excel.
    let bytes = wb.to_xlsx().unwrap();
    let back = Workbook::open(&bytes, "data.xlsx").unwrap();
    assert_eq!(back.shown(0, 1, 0), "أحمد");
    assert_eq!(back.shown(0, 1, 2), "a, b");
}

#[test]
fn functions_work_like_excel() {
    let mut wb = Workbook::new("S");
    for (r, v) in ["3", "1", "4", "1", "5", "apple", "", "TRUE"]
        .iter()
        .enumerate()
    {
        wb.set(0, r as u32, 0, v).unwrap();
    }
    let cases = [
        ("=SUM(A1:A8)", "14"),
        ("=COUNT(A1:A8)", "5"),
        ("=COUNTA(A1:A8)", "7"),
        ("=AVERAGE(A1:A5)", "2.8"),
        ("=MEDIAN(A1:A5)", "3"),
        ("=MAX(A:A)", "5"),
        ("=SUMIF(A1:A5,\">2\")", "12"),
        ("=COUNTIF(A1:A8,\"ap*\")", "1"),
        ("=SUMPRODUCT(A1:A3,A2:A4)", "11"),
        ("=MATCH(4,A1:A5,0)", "3"),
        ("=INDEX(A1:A5,3)", "4"),
        ("=VLOOKUP(\"x\",A1:A5,1,FALSE)", "#N/A"),
        ("=IFERROR(1/0,\"none\")", "none"),
        ("=1/0", "#DIV/0!"),
        ("=-2^2", "4"),
        ("=2*3%", "0.06"),
        ("=ROUND(2.675,2)", "2.68"),
        ("=ROUNDDOWN(-2.5,0)", "-2"),
        ("=MOD(-3,2)", "1"),
        ("=TEXT(1234.5,\"#,##0.0\")", "1,234.5"),
        ("=LEFT(\"مرحبا\",2)&LEN(\"مرحبا\")", "مر5"),
        ("=UPPER(TRIM(\"  a  b \"))", "A B"),
        ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)", "a-b+c"),
        ("=TEXTJOIN(\", \",TRUE,\"a\",\"\",\"b\")", "a, b"),
        ("=YEAR(DATE(2026,14,1))", "2027"),
        ("=AND(TRUE,1>0,NOT(FALSE))", "TRUE"),
        ("=IF(A7=\"\",\"empty\",\"no\")", "empty"),
        ("=XLOOKUP(5,A1:A5,A1:A5,\"none\")", "5"),
        ("=CHOOSE(2,\"a\",\"b\")", "b"),
        ("=\"x\"&1.5&TRUE", "x1.5TRUE"),
        ("=SUM({1,2;3,4})", "10"),
        ("=MINIFS(A1:A5,A1:A5,\">1\")", "3"),
    ];
    for (i, (f, want)) in cases.iter().enumerate() {
        wb.set(0, i as u32, 2, f).unwrap();
        assert_eq!(wb.shown(0, i as u32, 2), *want, "{f}");
    }
}

#[test]
#[ignore]
fn dump() {
    let out = std::path::Path::new("/tmp/xl/out");
    std::fs::create_dir_all(out).unwrap();
    for (name, bytes) in [("openpyxl", LAB), ("lo", LAB_LO)] {
        let mut wb = Workbook::open(bytes, "lab.xlsx").unwrap();
        wb.insert_rows(0, 2, 1).unwrap();
        wb.set(0, 2, 0, "Inserted").unwrap();
        wb.sort(0, 1, 1, true).unwrap();
        wb.filter(0, 1, 2, vec!["mmol/L".into()]).unwrap();
        wb.rename_sheet(1, "Limits").unwrap();
        let n = wb.add_sheet("Notes");
        wb.set(n, 0, 0, "=Limits!B2*2").unwrap();
        wb.set(n, 1, 0, "ملاحظة").unwrap();
        std::fs::write(out.join(format!("{name}-edit.xlsx")), wb.to_xlsx().unwrap()).unwrap();
        wb.remove_sheet(2).unwrap();
        wb.insert_cols(0, 1, 1).unwrap();
        std::fs::write(
            out.join(format!("{name}-edit2.xlsx")),
            wb.to_xlsx().unwrap(),
        )
        .unwrap();
    }
    let csv = Workbook::open("الاسم,القيمة\nأ,1\nب,=2".as_bytes(), "a.csv").unwrap();
    std::fs::write(out.join("csv.xlsx"), csv.to_xlsx().unwrap()).unwrap();
}

/// The lab workbook rewritten the way Excel saves "Strict Open XML".
fn strict(bytes: &[u8]) -> Vec<u8> {
    let mut pkg = Package::read(bytes).unwrap();
    let names: Vec<String> = pkg.names().map(str::to_string).collect();
    for name in names {
        if !(name.ends_with(".xml") || name.ends_with(".rels")) {
            continue;
        }
        let mut text = pkg.text(&name).unwrap();
        for kind in [
            "spreadsheetml",
            "officeDocument",
            "drawingml",
            "wordprocessingml",
        ] {
            text = text.replace(
                &format!("http://schemas.openxmlformats.org/{kind}/2006/"),
                &format!("http://purl.oclc.org/ooxml/{kind}/"),
            );
        }
        if name == "xl/workbook.xml" {
            text = text.replacen("<workbook ", "<workbook conformance=\"strict\" ", 1);
        }
        if name == "xl/worksheets/sheet1.xml" {
            // dates are written as text in strict files
            let start = text.find("<c r=\"D2\"").unwrap();
            let end = start + text[start..].find("</c>").unwrap() + 4;
            let cell = &text[start..end];
            let style = cell
                .split("s=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let new = format!("<c r=\"D2\" s=\"{style}\" t=\"d\"><v>2026-12-12T00:00:00</v></c>");
            text.replace_range(start..end, &new);
        }
        pkg.set(&name, text.into_bytes());
    }
    pkg.write().unwrap()
}

#[test]
fn strict_excel_files_open_and_save_as_usual_ones() {
    let bytes = strict(LAB);
    assert!(part(&bytes, "xl/workbook.xml").contains("purl.oclc.org"));
    let mut wb = Workbook::open(&bytes, "lab.xlsx").unwrap();
    let names: Vec<&str> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Lab", "Ref", "عربي"]);
    assert_eq!(cell(&wb, "Lab", "A2"), "Haemoglobin");
    assert_eq!(cell(&wb, "Lab", "D2"), "12/12/2026");
    assert_eq!(cell(&wb, "Lab", "B7"), "161.9");
    assert!(wb.sheets[2].rtl);
    wb.set(0, 2, 1, "6").unwrap();
    let saved = xlsx::write(&wb).unwrap();
    let book = part(&saved, "xl/workbook.xml");
    assert!(!book.contains("purl.oclc.org") && !book.contains("strict"));
    let again = Workbook::open(&saved, "lab.xlsx").unwrap();
    assert_eq!(cell(&again, "Lab", "B7"), "162.6");
    assert_eq!(cell(&again, "Lab", "D2"), "12/12/2026");
}

#[test]
fn iso_dates_become_day_numbers() {
    assert_eq!(xlsx::iso_serial("2026-12-12", false), Some(46368.0));
    assert_eq!(
        xlsx::iso_serial("1970-01-01T12:00:00Z", false),
        Some(25569.5)
    );
    assert_eq!(xlsx::iso_serial("1970-01-01", true), Some(24107.0));
    assert_eq!(xlsx::iso_serial("T06:00", false), Some(0.25));
    assert_eq!(xlsx::iso_serial("2026-13-01", false), None);
}

fn area(text: &str) -> Area {
    Area::parse(text).unwrap()
}

/// A1:A3 hold 1, 2, 3; B1 doubles A1; C1 adds A1:A3.
fn small() -> Workbook {
    let mut wb = Workbook::new("Lab");
    for (r, v) in ["1", "2", "3"].iter().enumerate() {
        wb.set(0, r as u32, 0, v).unwrap();
    }
    wb.set(0, 0, 1, "=A1*2").unwrap();
    wb.set(0, 0, 2, "=SUM(A1:A3)").unwrap();
    wb
}

#[test]
fn copied_formulas_move_and_fill_the_selection() {
    let mut wb = small();
    let b = wb.copy_block(0, area("B1")).unwrap();
    let done = wb.paste_block(0, area("B2:B3"), &b).unwrap();
    assert_eq!(done, area("B2:B3"));
    assert_eq!(wb.input(0, 2, 1), "=A3*2");
    assert_eq!(cell(&wb, "Lab", "B3"), "6");
    // A block pasted on one cell goes there whole; empty cells empty.
    let b = wb.copy_block(0, area("A1:B4")).unwrap();
    wb.set(0, 5, 6, "old").unwrap();
    wb.paste_block(0, area("F5"), &b).unwrap();
    assert_eq!(wb.input(0, 5, 6), "=F6*2");
    assert_eq!(cell(&wb, "Lab", "G6"), "4");
}

#[test]
fn moved_cells_take_references_along() {
    let mut wb = small();
    let s2 = wb.add_sheet("My sheet");
    wb.set(s2, 0, 0, "=Lab!A2+1").unwrap();
    wb.move_block(0, area("A1:A3"), 0, 4, 3).unwrap();
    assert_eq!(wb.input(0, 0, 1), "=D5*2");
    assert_eq!(wb.input(0, 0, 2), "=SUM(D5:D7)");
    assert_eq!(cell(&wb, "Lab", "C1"), "6");
    assert_eq!(wb.input(s2, 0, 0), "=Lab!D6+1");
    assert_eq!(cell(&wb, "Lab", "A1"), "");
    // To another sheet: formulas keep reading the same cells.
    wb.move_block(0, area("B1"), s2, 1, 0).unwrap();
    assert_eq!(wb.input(s2, 1, 0), "=Lab!D5*2");
    assert_eq!(cell(&wb, "My sheet", "A2"), "2");
    wb.move_block(0, area("D5:D7"), s2, 4, 0).unwrap();
    assert_eq!(wb.input(0, 0, 2), "=SUM('My sheet'!A5:A7)");
    assert_eq!(cell(&wb, "Lab", "C1"), "6");
    // Overlapping its old place.
    wb.move_block(s2, area("A5:A7"), s2, 5, 0).unwrap();
    assert_eq!(cell(&wb, "My sheet", "A6"), "1");
    assert_eq!(cell(&wb, "Lab", "C1"), "6");
}

#[test]
fn text_goes_to_and_from_other_apps() {
    let mut wb = small();
    assert_eq!(wb.block_text(0, area("A1:C2")), "1\t2\t6\n2\t\t");
    let done = wb
        .paste_text(0, area("A5"), "Hb\t12.5\r\n\"two\nlines\"\t=A1+1\r\n")
        .unwrap();
    assert_eq!(done, area("A5:B6"));
    assert_eq!(wb.sheets[0].value(4, 1), &Value::Number(12.5));
    assert_eq!(cell(&wb, "Lab", "A6"), "two\nlines");
    assert_eq!(cell(&wb, "Lab", "B6"), "2");
    assert_eq!(wb.block_text(0, area("A6")), "\"two\nlines\"");
    wb.paste_text(0, area("E1:E3"), "=not a (formula").unwrap();
    assert_eq!(cell(&wb, "Lab", "E3"), "=not a (formula");
    let last = Area {
        top: formula::MAX_ROW,
        left: 0,
        bottom: formula::MAX_ROW,
        right: 0,
    };
    assert!(wb.paste_text(0, last, "a\nb").is_err());
}

#[test]
fn rows_hidden_by_a_filter_are_not_copied_or_cleared() {
    let mut wb = Workbook::new("Lab");
    for (r, v) in ["Test", "1", "2", "1"].iter().enumerate() {
        wb.set(0, r as u32, 0, v).unwrap();
    }
    wb.filter(0, 1, 0, vec!["1".into()]).unwrap();
    assert_eq!(wb.block_text(0, area("A1:A4")), "Test\n1\n1");
    let b = wb.copy_block(0, area("A1:A4")).unwrap();
    wb.clear_filter(0);
    wb.paste_block(0, area("C1"), &b).unwrap();
    assert_eq!(cell(&wb, "Lab", "C3"), "1");
    wb.filter(0, 1, 0, vec!["1".into()]).unwrap();
    wb.clear_block(0, area("A2:A4")).unwrap();
    wb.clear_filter(0);
    assert_eq!(wb.block_text(0, area("A1:A4")), "Test\n\n2");
}

#[test]
fn a_cleared_block_keeps_its_looks() {
    let mut wb = Workbook::open(LAB, "lab.xlsx").unwrap();
    wb.clear_block(0, area("A1:E9")).unwrap();
    assert_eq!(cell(&wb, "Lab", "A1"), "");
    assert!(wb.bold(0, 0, 0));
    let b = wb.copy_block(0, area("A1")).unwrap();
    wb.paste_block(0, area("H20"), &b).unwrap();
    let back = Workbook::open(&wb.to_xlsx().unwrap(), "lab.xlsx").unwrap();
    assert!(back.bold(0, 19, 7));
}
