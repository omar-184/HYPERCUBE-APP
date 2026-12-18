//! Excel workbooks (`.xlsx`): read the sheets, cells, formulas, number
//! formats, column widths, merged cells and filters; write them back into
//! the same package so every part this does not edit stays as it was.

use std::collections::HashMap;
use std::sync::Arc;

use roxmltree::{Document, Node};

use super::formula::{self, Shift};
use super::{
    Align, Area, Cell, Change, ColSpan, Filter, Name, RowInfo, Sheet, Styles, Value, Workbook,
};
use crate::package::{Package, escape, resolve};
use crate::{OfficeError, Result};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const T_SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const T_SST: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";

/// Worksheet children in the order the file format wants them.
const SHEET_ORDER: &[&str] = &[
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// Workbook children in order.
const BOOK_ORDER: &[&str] = &[
    "fileVersion",
    "fileSharing",
    "workbookPr",
    "workbookProtection",
    "bookViews",
    "sheets",
    "functionGroups",
    "externalReferences",
    "definedNames",
    "calcPr",
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

fn bad(what: &str) -> OfficeError {
    OfficeError(format!(
        "This Excel file is damaged or not supported ({what})."
    ))
}

fn kids<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> Option<Node<'a, 'i>> {
    kids(n, name).next()
}

/// The attributes of a node as written, less some, for writing back.
fn raw_attrs(n: Node, skip: &[&str]) -> String {
    let mut out = String::new();
    for a in n.attributes() {
        if a.namespace().is_none() && skip.contains(&a.name()) {
            continue;
        }
        let name = match a.namespace().and_then(|ns| n.lookup_prefix(ns)) {
            Some(p) if !p.is_empty() => format!("{p}:{}", a.name()),
            _ => a.name().to_string(),
        };
        out.push_str(&format!(" {name}=\"{}\"", escape(a.value())));
    }
    out
}

fn text_of(n: Node) -> String {
    // Shared strings: the text runs, not phonetic guides.
    let mut s = String::new();
    for d in n.descendants() {
        if d.is_element()
            && d.tag_name().name() == "t"
            && d.parent().is_none_or(|p| p.tag_name().name() != "rPh")
        {
            s.push_str(d.text().unwrap_or_default());
        }
    }
    s
}

/// The prefix of a document's root element, like `x:` (empty when none).
fn prefix_of(xml: &str) -> String {
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        let tag = &rest[at + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            rest = tag;
            continue;
        }
        let name: String = tag
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
            .collect();
        return match name.split_once(':') {
            Some((p, _)) => format!("{p}:"),
            None => String::new(),
        };
    }
    String::new()
}

/// Finds an element by qualified name: (start, end) of its whole text.
fn find(xml: &str, qname: &str, from: usize) -> Option<(usize, usize)> {
    let open = format!("<{qname}");
    let mut i = from;
    loop {
        let at = i + xml[i..].find(&open)?;
        let after = xml[at + open.len()..].chars().next()?;
        if !(after.is_whitespace() || after == '>' || after == '/') {
            i = at + open.len();
            continue;
        }
        let close_at = at + xml[at..].find('>')?;
        if xml[..close_at].ends_with('/') {
            return Some((at, close_at + 1));
        }
        let close = format!("</{qname}>");
        let end = close_at + xml[close_at..].find(&close)? + close.len();
        return Some((at, end));
    }
}

/// Replaces an element (or removes it with ""), or puts it in its place
/// by `order` when missing.
fn put(xml: &str, p: &str, name: &str, new: &str, order: &[&str], root: &str) -> String {
    if let Some((a, b)) = find(xml, &format!("{p}{name}"), 0) {
        return format!("{}{new}{}", &xml[..a], &xml[b..]);
    }
    if new.is_empty() {
        return xml.to_string();
    }
    let pos = order.iter().position(|n| *n == name).unwrap_or(order.len());
    let at = order[pos + 1..]
        .iter()
        .filter_map(|n| find(xml, &format!("{p}{n}"), 0).map(|(a, _)| a))
        .min()
        .or_else(|| xml.rfind(&format!("</{p}{root}>")));
    match at {
        Some(at) => format!("{}{new}{}", &xml[..at], &xml[at..]),
        None => xml.to_string(),
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Changes the text of every element named `qname` with `f`.
fn map_text(xml: &str, qname: &str, f: &dyn Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut i = 0;
    while let Some((a, b)) = find(xml, qname, i) {
        let el = &xml[a..b];
        match (el.find('>'), el.rfind("</")) {
            (Some(open), Some(close)) if open < close && !el[..open].ends_with('/') => {
                let inner = unescape(&el[open + 1..close]);
                out.push_str(&xml[i..a + open + 1]);
                out.push_str(&escape(&f(&inner)));
                out.push_str(&el[close..]);
            }
            _ => out.push_str(&xml[i..b]),
        }
        i = b;
    }
    out.push_str(&xml[i..]);
    out
}

/// Shifts every ` ref="…"` and ` sqref="…"` list in a part.
fn shift_attr_lists(xml: &str, shift: Shift) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut i = 0;
    loop {
        let next = [" ref=\"", " sqref=\""]
            .iter()
            .filter_map(|k| xml[i..].find(k).map(|p| (i + p, k.len())))
            .min();
        let Some((at, len)) = next else { break };
        let start = at + len;
        let Some(end) = xml[start..].find('"').map(|e| start + e) else {
            break;
        };
        out.push_str(&xml[i..start]);
        let value = &xml[start..end];
        out.push_str(&formula::shift_list(value, shift).unwrap_or_else(|| value.to_string()));
        i = end;
    }
    out.push_str(&xml[i..]);
    out
}

/// Sets, changes or removes an attribute in a start tag.
fn set_attr(tag: &str, name: &str, value: Option<&str>) -> String {
    let key = format!(" {name}=\"");
    let mut tag = tag.to_string();
    if let Some(at) = tag.find(&key)
        && let Some(len) = tag[at + key.len()..].find('"')
    {
        tag.replace_range(at..at + key.len() + len + 1, "");
    }
    if let Some(v) = value {
        let end = if tag.ends_with("/>") {
            tag.len() - 2
        } else {
            tag.len() - 1
        };
        tag.insert_str(end, &format!(" {name}=\"{}\"", escape(v)));
    }
    tag
}

fn bool_attr(n: Node, name: &str) -> bool {
    matches!(n.attribute(name), Some("1") | Some("true"))
}

fn read_styles(pkg: &Package, part: Option<String>) -> Styles {
    let mut styles = Styles::default();
    let Some(xml) = part.and_then(|p| pkg.text(&p)) else {
        styles.formats.push("General".into());
        styles.bold.push(false);
        styles.align.push(None);
        return styles;
    };
    let Ok(doc) = Document::parse(&xml) else {
        return styles;
    };
    let root = doc.root_element();
    let custom: HashMap<u32, String> = kid(root, "numFmts")
        .map(|n| {
            kids(n, "numFmt")
                .filter_map(|f| {
                    Some((
                        f.attribute("numFmtId")?.parse().ok()?,
                        f.attribute("formatCode")?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let fonts: Vec<bool> = kid(root, "fonts")
        .map(|n| {
            kids(n, "font")
                .map(|f| {
                    kid(f, "b")
                        .is_some_and(|b| !matches!(b.attribute("val"), Some("0") | Some("false")))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(xfs) = kid(root, "cellXfs") {
        for xf in kids(xfs, "xf") {
            let id: u32 = xf
                .attribute("numFmtId")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let code = custom
                .get(&id)
                .cloned()
                .or_else(|| super::format::builtin(id).map(str::to_string))
                .unwrap_or_else(|| "General".into());
            let font: usize = xf
                .attribute("fontId")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let align = kid(xf, "alignment").and_then(|a| match a.attribute("horizontal") {
                Some("left") => Some(Align::Start),
                Some("right") => Some(Align::End),
                Some("center") | Some("centerContinuous") => Some(Align::Center),
                _ => None,
            });
            styles.formats.push(code);
            styles.bold.push(fonts.get(font).copied().unwrap_or(false));
            styles.align.push(align);
        }
    }
    if styles.formats.is_empty() {
        styles.formats.push("General".into());
        styles.bold.push(false);
        styles.align.push(None);
    }
    styles
}

fn read_strings(
    pkg: &Package,
    part: Option<String>,
    rich: &mut HashMap<String, String>,
) -> Vec<String> {
    let Some(xml) = part.and_then(|p| pkg.text(&p)) else {
        return Vec::new();
    };
    let Ok(doc) = Document::parse(&xml) else {
        return Vec::new();
    };
    kids(doc.root_element(), "si")
        .map(|si| {
            let text = text_of(si);
            if kid(si, "r").is_some() || kid(si, "rPh").is_some() {
                rich.entry(text.clone())
                    .or_insert_with(|| xml[si.range()].to_string());
            }
            text
        })
        .collect()
}

/// Reads an Excel workbook.
pub fn read(bytes: &[u8]) -> Result<Workbook> {
    let mut pkg = Package::read(bytes)?;
    make_transitional(&mut pkg);
    let book = pkg
        .rels("")
        .into_iter()
        .find(|r| r.kind.ends_with("/officeDocument"))
        .map(|r| resolve("", &r.target))
        .unwrap_or_else(|| "xl/workbook.xml".into());
    let xml = pkg.text(&book).ok_or_else(|| bad("no workbook"))?;
    let doc = Document::parse(&xml).map_err(|_| bad("workbook"))?;
    let root = doc.root_element();
    if root.tag_name().namespace() != Some(MAIN) {
        return Err(bad("workbook"));
    }
    let date1904 = kid(root, "workbookPr").is_some_and(|p| bool_attr(p, "date1904"));
    let rels = pkg.rels(&book);
    let target = |kind: &str| {
        rels.iter()
            .find(|r| r.kind.ends_with(kind))
            .map(|r| resolve(&book, &r.target))
    };
    let mut wb = Workbook {
        date1904,
        styles: read_styles(&pkg, target("/styles")),
        workbook_part: book.clone(),
        ..Workbook::default()
    };
    let mut rich = HashMap::new();
    let strings = read_strings(&pkg, target("/sharedStrings"), &mut rich);
    let sheets = kid(root, "sheets").ok_or_else(|| bad("no sheets"))?;
    for s in kids(sheets, "sheet") {
        let name = s.attribute("name").unwrap_or("Sheet").to_string();
        let rid = s.attribute((REL, "id")).unwrap_or_default();
        let rel = rels.iter().find(|r| r.id == rid);
        wb.next_id += 1;
        let mut sheet = Sheet {
            name,
            hidden: matches!(s.attribute("state"), Some("hidden") | Some("veryHidden")),
            id: wb.next_id,
            wb_attrs: match s.lookup_prefix(REL) {
                Some(p) if p != "r" && !p.is_empty() => {
                    raw_attrs(s, &["name", "state"]).replace(&format!(" {p}:id="), " r:id=")
                }
                _ => raw_attrs(s, &["name", "state"]),
            },
            ..Sheet::default()
        };
        if matches!(s.attribute("state"), Some("veryHidden")) {
            sheet.wb_attrs.push_str(" state=\"veryHidden\"");
            sheet.hidden = false;
        }
        if let Some(rel) = rel {
            let part = resolve(&book, &rel.target);
            if rel.kind.ends_with("/worksheet") {
                if let Some(text) = pkg.text(&part) {
                    read_sheet(&text, &strings, date1904, &mut sheet)?;
                }
                sheet.tables = pkg
                    .rels(&part)
                    .iter()
                    .filter(|r| r.kind.ends_with("/table"))
                    .filter_map(|r| {
                        let t = pkg.text(&resolve(&part, &r.target))?;
                        let d = Document::parse(&t).ok()?;
                        Area::parse(d.root_element().attribute("ref")?)
                    })
                    .collect();
            } else {
                sheet.kept = Some(rel.kind.rsplit('/').next().unwrap_or("sheet").to_string());
            }
            sheet.part = Some(part);
        }
        wb.sheets.push(sheet);
    }
    if wb.sheets.is_empty() {
        return Err(bad("no sheets"));
    }
    if let Some(names) = kid(root, "definedNames") {
        for n in kids(names, "definedName") {
            wb.names.push(Name {
                name: n.attribute("name").unwrap_or_default().to_string(),
                sheet: n.attribute("localSheetId").and_then(|v| v.parse().ok()),
                formula: n.text().unwrap_or_default().to_string(),
                keep: raw_attrs(n, &["name", "localSheetId"]),
            });
        }
    }
    wb.rich = rich;
    wb.package = Some(Arc::new(pkg));
    // Files written by some tools carry no worked-out values.
    let missing = wb.sheets.iter().any(|s| {
        s.cells
            .values()
            .any(|c| c.formula.is_some() && c.value == Value::Empty)
    });
    if missing {
        wb.recalc();
    }
    Ok(wb)
}

/// Strict Office Open XML files (Excel's "Strict Open XML Spreadsheet")
/// name the same things with other addresses. They are renamed to the
/// usual ones as the file is read, so the rest of the reader and the
/// writer see an ordinary workbook; saving writes the usual format.
fn make_transitional(pkg: &mut Package) {
    const STRICT: &str = "http://purl.oclc.org/ooxml/";
    let names: Vec<String> = pkg
        .names()
        .filter(|n| n.ends_with(".xml") || n.ends_with(".rels") || n.ends_with(".vml"))
        .map(str::to_string)
        .collect();
    for name in names {
        let Some(text) = pkg.text(&name) else {
            continue;
        };
        if !text.contains(STRICT) {
            continue;
        }
        let mut out = String::with_capacity(text.len() + 64);
        let mut rest = text.as_str();
        while let Some(i) = rest.find(STRICT) {
            out.push_str(&rest[..i]);
            let tail = &rest[i + STRICT.len()..];
            // ".../ooxml/spreadsheetml/main" -> ".../spreadsheetml/2006/main"
            let seg = tail.find('/').unwrap_or(0);
            out.push_str("http://schemas.openxmlformats.org/");
            if seg > 0 {
                out.push_str(&tail[..seg]);
                out.push_str("/2006");
            }
            rest = &tail[seg..];
        }
        out.push_str(rest);
        let out = out
            .replace(" conformance=\"strict\"", "")
            .replace(" conformance='strict'", "");
        pkg.set(&name, out.into_bytes());
    }
}

/// `2024-03-05`, `2024-03-05T14:30:00` or `T14:30` as Excel's day number.
pub(super) fn iso_serial(text: &str, date1904: bool) -> Option<f64> {
    let (date, time) = match text.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None if text.contains(':') => ("", Some(text)),
        None => (text, None),
    };
    let mut serial = 0.0;
    if !date.is_empty() {
        let mut p = date.splitn(3, '-');
        let y: i64 = p.next()?.parse().ok()?;
        let m: i64 = p.next()?.parse().ok()?;
        let d: i64 = p.next()?.parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        // days from 1970-01-01 (proleptic Gregorian), then to Excel's count
        let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * m2 + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        serial = (days + 25_569) as f64;
        if date1904 {
            serial -= 1462.0;
        }
    }
    if let Some(t) = time {
        let t = t.trim_end_matches('Z');
        let t = t.split(['+']).next().unwrap_or(t);
        let mut p = t.split(':');
        let h: f64 = p.next()?.parse().ok()?;
        let mi: f64 = p.next().unwrap_or("0").parse().ok()?;
        let s: f64 = p.next().unwrap_or("0").parse().ok()?;
        serial += (h * 3600.0 + mi * 60.0 + s) / 86_400.0;
    }
    Some(serial)
}

fn read_sheet(xml: &str, strings: &[String], date1904: bool, sheet: &mut Sheet) -> Result<()> {
    let doc = Document::parse(xml).map_err(|_| bad(&format!("sheet {}", sheet.name)))?;
    let root = doc.root_element();
    if let Some(v) = kid(root, "sheetViews").and_then(|v| kid(v, "sheetView")) {
        sheet.rtl = bool_attr(v, "rightToLeft");
    }
    if let Some(cols) = kid(root, "cols") {
        for c in kids(cols, "col") {
            let min: u32 = c.attribute("min").and_then(|v| v.parse().ok()).unwrap_or(1);
            let max: u32 = c
                .attribute("max")
                .and_then(|v| v.parse().ok())
                .unwrap_or(min);
            sheet.cols.push(ColSpan {
                min: min.saturating_sub(1),
                max: max.saturating_sub(1).min(formula::MAX_COL),
                width: c.attribute("width").and_then(|v| v.parse().ok()),
                hidden: bool_attr(c, "hidden"),
                keep: raw_attrs(c, &["min", "max", "hidden"]),
            });
        }
    }
    let mut shared: HashMap<String, (u32, u32, String)> = HashMap::new();
    if let Some(data) = kid(root, "sheetData") {
        let mut next_row = 0u32;
        for row in kids(data, "row") {
            let r = row
                .attribute("r")
                .and_then(|v| v.parse::<u32>().ok())
                .map_or(next_row, |v| v.saturating_sub(1));
            next_row = r + 1;
            let keep = raw_attrs(row, &["r", "spans", "hidden"]);
            let hidden = bool_attr(row, "hidden");
            if !keep.is_empty() || hidden {
                sheet.rows.insert(
                    r,
                    RowInfo {
                        height: row.attribute("ht").and_then(|v| v.parse().ok()),
                        hidden,
                        keep,
                    },
                );
            }
            let mut next_col = 0u32;
            for c in kids(row, "c") {
                let col = c
                    .attribute("r")
                    .and_then(formula::parse_cell)
                    .map_or(next_col, |(_, col)| col);
                next_col = col + 1;
                let v = kid(c, "v").and_then(|v| v.text()).unwrap_or_default();
                let value = match c.attribute("t") {
                    Some("s") => v
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| strings.get(i))
                        .map_or(Value::Empty, |s| Value::Text(s.clone())),
                    Some("str") => Value::Text(v.to_string()),
                    Some("inlineStr") => Value::Text(kid(c, "is").map(text_of).unwrap_or_default()),
                    Some("b") => Value::Bool(v.trim() == "1"),
                    Some("e") => Value::Error(v.to_string()),
                    // A date written as text (strict files): kept as the
                    // day number Excel itself works with.
                    Some("d") => iso_serial(v.trim(), date1904)
                        .map_or_else(|| Value::Text(v.to_string()), Value::Number),
                    _ if v.trim().is_empty() => Value::Empty,
                    _ => v.trim().parse().map(Value::Number).unwrap_or(Value::Empty),
                };
                let mut cell = Cell {
                    value,
                    style: c.attribute("s").and_then(|v| v.parse().ok()).unwrap_or(0),
                    keep: raw_attrs(c, &["r", "t", "s"]),
                    ..Cell::default()
                };
                if let Some(f) = kid(c, "f") {
                    let text = f.text().unwrap_or_default().to_string();
                    match f.attribute("t") {
                        Some("shared") => {
                            let si = f.attribute("si").unwrap_or_default().to_string();
                            if !text.is_empty() {
                                shared.insert(si, (r, col, text.clone()));
                                cell.formula = Some(text);
                            } else if let Some((mr, mc, mf)) = shared.get(&si) {
                                cell.formula = Some(formula::move_formula(
                                    mf,
                                    r as i64 - *mr as i64,
                                    col as i64 - *mc as i64,
                                ));
                            }
                        }
                        Some("dataTable") => {
                            // What-if tables: keep the values only.
                        }
                        _ => {
                            cell.f_attrs = raw_attrs(f, &[]);
                            cell.formula = Some(text);
                        }
                    }
                }
                sheet.cells.insert((r, col), cell);
            }
        }
    }
    if let Some(m) = kid(root, "mergeCells") {
        sheet.merges = kids(m, "mergeCell")
            .filter_map(|n| Area::parse(n.attribute("ref")?))
            .collect();
    }
    if let Some(af) = kid(root, "autoFilter")
        && let Some(area) = af.attribute("ref").and_then(Area::parse)
    {
        let columns: Vec<Node> = kids(af, "filterColumn").collect();
        if let [fc] = columns.as_slice()
            && let Some(filters) = kid(*fc, "filters")
            && kid(*fc, "customFilters").is_none()
        {
            let mut values: Vec<String> = kids(filters, "filter")
                .filter_map(|f| f.attribute("val").map(str::to_string))
                .collect();
            if bool_attr(filters, "blank") {
                values.push(String::new());
            }
            let col = area.left
                + fc.attribute("colId")
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(0);
            for r in area.top + 1..=area.bottom {
                if let Some(info) = sheet.rows.get_mut(&r) {
                    info.hidden = false;
                }
            }
            sheet.filter = Some(Filter { area, col, values });
        }
    }
    Ok(())
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

/// The parts of a new workbook package.
fn blank_package() -> Package {
    let mut p = Package::default();
    p.set(
        "[Content_Types].xml",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>".to_vec(),
    );
    p.set(
        "_rels/.rels",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".to_vec(),
    );
    p.set(
        "xl/workbook.xml",
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView/></bookViews><sheets></sheets><calcPr calcId=\"191029\"/></workbook>").into_bytes(),
    );
    p.set(
        "xl/_rels/workbook.xml.rels",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>".to_vec(),
    );
    p.set(
        "xl/styles.xml",
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"{MAIN}\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>").into_bytes(),
    );
    p
}

/// A styles part for a workbook made here (from CSV or an old .xls file):
/// one cell look per style, with its number format and bold.
fn styles_xml(styles: &Styles) -> String {
    let mut custom: Vec<&str> = Vec::new();
    let mut xfs = String::new();
    let count = styles.formats.len().max(2);
    for i in 0..count {
        let code = styles.formats.get(i).map_or("General", String::as_str);
        let id = (0..50)
            .find(|&id| super::format::builtin(id) == Some(code))
            .unwrap_or_else(|| {
                let at = custom.iter().position(|c| *c == code).unwrap_or_else(|| {
                    custom.push(code);
                    custom.len() - 1
                });
                164 + at as u32
            });
        // Style 1 stays bold, as in a new workbook, unless the file says.
        let bold = styles.bold.get(i).copied().unwrap_or(i == 1);
        let align = match styles.align.get(i).copied().flatten() {
            Some(Align::Start) => "<alignment horizontal=\"left\"/>",
            Some(Align::Center) => "<alignment horizontal=\"center\"/>",
            Some(Align::End) => "<alignment horizontal=\"right\"/>",
            None => "",
        };
        let (open, close) = if align.is_empty() {
            ("/>".to_string(), String::new())
        } else {
            (
                format!(" applyAlignment=\"1\">{align}"),
                "</xf>".to_string(),
            )
        };
        xfs.push_str(&format!(
            "<xf numFmtId=\"{id}\" fontId=\"{}\" fillId=\"0\" borderId=\"0\" xfId=\"0\"{}{}{open}{close}",
            u8::from(bold),
            if id > 0 { " applyNumberFormat=\"1\"" } else { "" },
            if bold { " applyFont=\"1\"" } else { "" },
        ));
    }
    let fmts = if custom.is_empty() {
        String::new()
    } else {
        let list: String = custom
            .iter()
            .enumerate()
            .map(|(i, c)| {
                format!(
                    "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>",
                    164 + i,
                    escape(c)
                )
            })
            .collect();
        format!("<numFmts count=\"{}\">{list}</numFmts>", custom.len())
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"{MAIN}\">{fmts}<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"{count}\">{xfs}</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
    )
}

fn blank_sheet(rtl: bool) -> String {
    let dir = if rtl { " rightToLeft=\"1\"" } else { "" };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><dimension ref=\"A1\"/><sheetViews><sheetView workbookViewId=\"0\"{dir}/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData/><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>"
    )
}

/// Shared strings collected while writing cells.
#[derive(Default)]
struct Strings {
    list: Vec<String>,
    index: HashMap<String, usize>,
}

impl Strings {
    fn id(&mut self, s: &str) -> usize {
        if let Some(i) = self.index.get(s) {
            return *i;
        }
        self.list.push(s.to_string());
        self.index.insert(s.to_string(), self.list.len() - 1);
        self.list.len() - 1
    }
}

fn t_element(p: &str, s: &str) -> String {
    let space = if s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace) {
        " xml:space=\"preserve\""
    } else {
        ""
    };
    format!("<{p}t{space}>{}</{p}t>", escape(s))
}

fn sheet_data(wb: &Workbook, sheet: &Sheet, p: &str, strings: &mut Strings) -> String {
    let mut rows: Vec<u32> = sheet.cells.keys().map(|(r, _)| *r).collect();
    rows.extend(sheet.rows.keys());
    if let Some(f) = &sheet.filter {
        rows.extend(f.area.top + 1..=f.area.bottom);
    }
    rows.sort_unstable();
    rows.dedup();
    let mut out = format!("<{p}sheetData>");
    for r in rows {
        let info = sheet.rows.get(&r);
        let hidden = sheet.row_hidden(r, wb);
        let cells: Vec<_> = sheet.cells.range((r, 0)..(r + 1, 0)).collect();
        if cells.is_empty() && info.is_none() && !hidden {
            continue;
        }
        out.push_str(&format!(
            "<{p}row r=\"{}\"{}{}>",
            r + 1,
            info.map_or("", |i| i.keep.as_str()),
            if hidden { " hidden=\"1\"" } else { "" }
        ));
        for (&(_, c), cell) in cells {
            let style = if cell.style > 0 {
                format!(" s=\"{}\"", cell.style)
            } else {
                String::new()
            };
            let (t, v) = match (&cell.value, cell.formula.is_some()) {
                (Value::Empty, _) => ("", None),
                (Value::Number(n), _) => ("", Some(number_text(*n))),
                (Value::Text(s), true) => (" t=\"str\"", Some(escape(s))),
                (Value::Text(s), false) => (" t=\"s\"", Some(strings.id(s).to_string())),
                (Value::Bool(b), _) => (" t=\"b\"", Some(if *b { "1" } else { "0" }.to_string())),
                (Value::Error(e), _) => (" t=\"e\"", Some(escape(e))),
            };
            out.push_str(&format!(
                "<{p}c r=\"{}\"{style}{t}{}",
                formula::cell_name(r, c),
                cell.keep
            ));
            if cell.formula.is_none() && v.is_none() {
                out.push_str("/>");
                continue;
            }
            out.push('>');
            if let Some(f) = &cell.formula {
                out.push_str(&format!("<{p}f{}>{}</{p}f>", cell.f_attrs, escape(f)));
            }
            if let Some(v) = v {
                out.push_str(&format!("<{p}v>{v}</{p}v>"));
            }
            out.push_str(&format!("</{p}c>"));
        }
        out.push_str(&format!("</{p}row>"));
    }
    out.push_str(&format!("</{p}sheetData>"));
    out
}

/// Applies the recorded sheet changes to the formulas and lists in one
/// part this does not otherwise understand.
fn fix_part(xml: &str, changes: &[Change], own: Option<u32>, home: &str, names: &[&str]) -> String {
    let mut xml = xml.to_string();
    for change in changes {
        let f: Box<dyn Fn(&str) -> String> = match change {
            Change::Shift { name, shift, .. } => {
                let (name, shift, home) = (name.clone(), *shift, home.to_string());
                Box::new(move |t: &str| formula::shift_formula(t, &home, &name, shift))
            }
            Change::Rename { from, to } => {
                let (from, to) = (from.clone(), to.clone());
                Box::new(move |t: &str| formula::rename_in_formula(t, &from, Some(&to)))
            }
            Change::Remove { name } => {
                let name = name.clone();
                Box::new(move |t: &str| formula::rename_in_formula(t, &name, None))
            }
        };
        for qname in names {
            xml = map_text(&xml, qname, &f);
        }
        if let Change::Shift { sheet, shift, .. } = change
            && own == Some(*sheet)
        {
            xml = shift_attr_lists(&xml, *shift);
            xml = map_text(&xml, "xm:sqref", &|t: &str| {
                formula::shift_list(t, *shift).unwrap_or_else(|| t.to_string())
            });
        }
    }
    xml
}

/// The charts a sheet's drawing places, read with the workbook's current
/// cell values (references moved by inserted or deleted rows and columns).
/// A chart sheet gives its one chart.
pub(super) fn charts(
    wb: &Workbook,
    sheet: usize,
) -> Vec<(crate::chart::Chart, crate::chart::Place)> {
    let (Some(pkg), Some(part)) = (
        wb.package.as_deref(),
        wb.sheets.get(sheet).and_then(|s| s.part.as_deref()),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in pkg
        .rels(part)
        .iter()
        .filter(|r| r.kind.ends_with("/drawing"))
    {
        let drawing = resolve(part, &d.target);
        let Some(xml) = pkg.text(&drawing) else {
            continue;
        };
        let rels = pkg.rels(&drawing);
        for (rid, place) in crate::chart::sheet_anchors(&xml) {
            let Some(rel) = rels.iter().find(|r| r.id == rid) else {
                continue;
            };
            let Some(chart_xml) = pkg.text(&resolve(&drawing, &rel.target)) else {
                continue;
            };
            let chart_xml = if wb.changes.is_empty() {
                chart_xml
            } else {
                let f = format!("{}f", prefix_of(&chart_xml));
                fix_part(&chart_xml, &wb.changes, None, "", &[&f])
            };
            let cells = |f: &str| chart_cells(wb, f, 0);
            if let Some(chart) = crate::chart::parse(&chart_xml, &cells) {
                out.push((chart, place));
            }
        }
    }
    out
}

/// The values in a chart reference like `'Lab'!$B$2:$B$5` or a defined
/// name, row by row; `None` when it is not one this reads.
fn chart_cells(wb: &Workbook, f: &str, depth: u32) -> Option<Vec<crate::chart::Point>> {
    use crate::chart::Point;
    let f = f.trim().trim_start_matches('=');
    let Some((sheet, area)) = f.rsplit_once('!') else {
        // A defined name.
        if depth > 3 {
            return None;
        }
        let name = wb.names.iter().find(|n| n.name.eq_ignore_ascii_case(f))?;
        return chart_cells(wb, &name.formula, depth + 1);
    };
    let sheet = sheet.trim();
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    let si = wb.sheet_index(&sheet)?;
    let (top, left, bottom, right) = formula::parse_area(area)?;
    if (bottom - top + 1) as u64 * (right - left + 1) as u64 > 100_000 {
        return None;
    }
    let s = &wb.sheets[si];
    let mut out = Vec::new();
    for r in top..=bottom {
        for c in left..=right {
            out.push(match s.value(r, c) {
                Value::Number(n) => Point::Num(*n),
                Value::Empty => Point::Blank,
                Value::Bool(b) => Point::Text(if *b { "TRUE" } else { "FALSE" }.to_string()),
                Value::Text(_) | Value::Error(_) => Point::Text(wb.shown(si, r, c)),
            });
        }
    }
    Some(out)
}

/// Writes a workbook as an Excel file.
pub fn write(wb: &Workbook) -> Result<Vec<u8>> {
    let mut pkg = match &wb.package {
        Some(p) => (**p).clone(),
        None => {
            let mut p = blank_package();
            p.set("xl/styles.xml", styles_xml(&wb.styles).into_bytes());
            p
        }
    };
    let book = if wb.workbook_part.is_empty() {
        "xl/workbook.xml".to_string()
    } else {
        wb.workbook_part.clone()
    };
    let rels = pkg.rels(&book);

    // Charts and tables: move their references the same way.
    if !wb.changes.is_empty() {
        let charts: Vec<String> = pkg
            .names()
            .filter(|n| n.starts_with("xl/charts/chart") && n.ends_with(".xml"))
            .map(str::to_string)
            .collect();
        for c in charts {
            if let Some(x) = pkg.text(&c) {
                let f = format!("{}f", prefix_of(&x));
                pkg.set(&c, fix_part(&x, &wb.changes, None, "", &[&f]).into_bytes());
            }
        }
        for sheet in &wb.sheets {
            let Some(part) = &sheet.part else { continue };
            for r in pkg.rels(part).iter().filter(|r| r.kind.ends_with("/table")) {
                let t = resolve(part, &r.target);
                if let Some(x) = pkg.text(&t) {
                    let mut x = x;
                    for ch in &wb.changes {
                        if let Change::Shift {
                            sheet: id, shift, ..
                        } = ch
                            && *id == sheet.id
                        {
                            x = shift_attr_lists(&x, *shift);
                        }
                    }
                    pkg.set(&t, x.into_bytes());
                }
            }
        }
    }

    // Sheets that were removed.
    let kept_parts: Vec<&str> = wb.sheets.iter().filter_map(|s| s.part.as_deref()).collect();
    for r in &rels {
        if r.kind.ends_with("/worksheet") || r.kind.ends_with("/chartsheet") {
            let part = resolve(&book, &r.target);
            if !kept_parts.contains(&part.as_str()) {
                pkg.remove(&part);
                pkg.remove(&Package::rels_name(&part));
                pkg.remove_override(&part);
                pkg.remove_rel(&book, &r.id);
            }
        }
    }
    // The calculation chain is rebuilt by Excel.
    for r in rels.iter().filter(|r| r.kind.ends_with("/calcChain")) {
        let part = resolve(&book, &r.target);
        pkg.remove(&part);
        pkg.remove_override(&part);
        pkg.remove_rel(&book, &r.id);
    }

    let mut strings = Strings::default();
    let mut sheet_entries = Vec::new();
    let mut used_parts: Vec<String> = pkg.names().map(str::to_string).collect();
    let mut next_sheet_id = wb
        .sheets
        .iter()
        .filter_map(|s| {
            let at = s.wb_attrs.find("sheetId=\"")? + 9;
            s.wb_attrs[at..].split('"').next()?.parse::<u32>().ok()
        })
        .max()
        .unwrap_or(0);
    for sheet in &wb.sheets {
        let (part, rid, fresh) = match &sheet.part {
            Some(p) => (p.clone(), None, false),
            None => {
                let part = (1..)
                    .map(|n| format!("xl/worksheets/sheet{n}.xml"))
                    .find(|n| !used_parts.contains(n))
                    .unwrap_or_default();
                used_parts.push(part.clone());
                let target = part.strip_prefix("xl/").unwrap_or(&part).to_string();
                let id = pkg.add_rel(
                    &book,
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
                    &target,
                    false,
                );
                pkg.ensure_override(&part, T_SHEET);
                (part, Some(id), true)
            }
        };
        let attrs = match rid {
            Some(id) => {
                next_sheet_id += 1;
                format!(" sheetId=\"{next_sheet_id}\" r:id=\"{id}\"")
            }
            None => sheet.wb_attrs.clone(),
        };
        sheet_entries.push((sheet.name.clone(), attrs, sheet.hidden));
        if sheet.kept.is_some() {
            continue;
        }
        let original = if fresh {
            blank_sheet(sheet.rtl)
        } else {
            pkg.text(&part).unwrap_or_else(|| blank_sheet(sheet.rtl))
        };
        let p = prefix_of(&original);
        let mut xml = fix_part(
            &original,
            &wb.changes,
            Some(sheet.id),
            &sheet.name,
            &[
                &format!("{p}formula"),
                &format!("{p}formula1"),
                &format!("{p}formula2"),
                "xm:f",
            ],
        );
        let data = sheet_data(wb, sheet, &p, &mut strings);
        xml = put(&xml, &p, "sheetData", &data, SHEET_ORDER, "worksheet");
        let (rows, cols) = sheet.size();
        let dim = if rows == 0 {
            "A1".to_string()
        } else {
            let left = sheet.cells.keys().map(|(_, c)| *c).min().unwrap_or(0);
            let top = sheet.cells.keys().next().map_or(0, |(r, _)| *r);
            Area {
                top,
                left,
                bottom: rows - 1,
                right: cols - 1,
            }
            .text()
        };
        if find(&xml, &format!("{p}dimension"), 0).is_some() {
            xml = put(
                &xml,
                &p,
                "dimension",
                &format!("<{p}dimension ref=\"{dim}\"/>"),
                SHEET_ORDER,
                "worksheet",
            );
        }
        let cols_xml = if sheet.cols.is_empty() {
            String::new()
        } else {
            let mut s = format!("<{p}cols>");
            for c in &sheet.cols {
                s.push_str(&format!(
                    "<{p}col min=\"{}\" max=\"{}\"{}{}/>",
                    c.min + 1,
                    c.max + 1,
                    if c.hidden { " hidden=\"1\"" } else { "" },
                    c.keep
                ));
            }
            s.push_str(&format!("</{p}cols>"));
            s
        };
        xml = put(&xml, &p, "cols", &cols_xml, SHEET_ORDER, "worksheet");
        let merges = if sheet.merges.is_empty() {
            String::new()
        } else {
            let mut s = format!("<{p}mergeCells count=\"{}\">", sheet.merges.len());
            for m in &sheet.merges {
                s.push_str(&format!("<{p}mergeCell ref=\"{}\"/>", m.text()));
            }
            s.push_str(&format!("</{p}mergeCells>"));
            s
        };
        xml = put(&xml, &p, "mergeCells", &merges, SHEET_ORDER, "worksheet");
        match &sheet.filter {
            Some(f) => {
                let mut s = format!(
                    "<{p}autoFilter ref=\"{}\"><{p}filterColumn colId=\"{}\"><{p}filters{}>",
                    f.area.text(),
                    f.col.saturating_sub(f.area.left),
                    if f.values.iter().any(String::is_empty) {
                        " blank=\"1\""
                    } else {
                        ""
                    }
                );
                for v in f.values.iter().filter(|v| !v.is_empty()) {
                    s.push_str(&format!("<{p}filter val=\"{}\"/>", escape(v)));
                }
                s.push_str(&format!("</{p}filters></{p}filterColumn></{p}autoFilter>"));
                xml = put(&xml, &p, "autoFilter", &s, SHEET_ORDER, "worksheet");
            }
            None => {
                // A filter that was cleared goes; plain filter buttons stay.
                if let Some((a, b)) = find(&xml, &format!("{p}autoFilter"), 0)
                    && xml[a..b].contains("filterColumn")
                {
                    xml.replace_range(a..b, "");
                }
            }
        }
        pkg.set(&part, xml.into_bytes());
    }

    // Shared strings.
    let sst_rel = pkg
        .rels(&book)
        .into_iter()
        .find(|r| r.kind.ends_with("/sharedStrings"));
    let sst_part = sst_rel
        .as_ref()
        .map(|r| resolve(&book, &r.target))
        .unwrap_or_else(|| "xl/sharedStrings.xml".into());
    let old = pkg.text(&sst_part);
    let start_tag = old
        .as_deref()
        .and_then(|x| {
            let at = x.find("sst")?;
            let open = x[..at].rfind('<')?;
            let end = at + x[at..].find('>')? + 1;
            Some(
                x[open..end]
                    .trim_end_matches("/>")
                    .trim_end_matches('>')
                    .to_string()
                    + ">",
            )
        })
        .unwrap_or_else(|| format!("<sst xmlns=\"{MAIN}\">"));
    let p = prefix_of(&start_tag);
    let mut sst = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    let count = strings.list.len().to_string();
    let tag = set_attr(
        &set_attr(&start_tag, "count", Some(&count)),
        "uniqueCount",
        Some(&count),
    );
    sst.push_str(&tag);
    for s in &strings.list {
        match wb.rich.get(s) {
            Some(raw) => sst.push_str(raw),
            None => sst.push_str(&format!("<{p}si>{}</{p}si>", t_element(&p, s))),
        }
    }
    sst.push_str(&format!("</{p}sst>"));
    pkg.set(&sst_part, sst.into_bytes());
    if sst_rel.is_none() {
        pkg.add_rel(
            &book,
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings",
            sst_part.strip_prefix("xl/").unwrap_or(&sst_part),
            false,
        );
        pkg.ensure_override(&sst_part, T_SST);
    }

    // The workbook: sheet list, names and a full calculation on opening.
    let mut xml = pkg.text(&book).ok_or_else(|| bad("no workbook"))?;
    let p = prefix_of(&xml);
    // The sheet list names its parts with r:id; make sure r is declared
    // on the root (some files declare it on each sheet instead).
    let root_end = xml
        .find(&format!("<{p}workbook"))
        .and_then(|a| xml[a..].find('>').map(|e| a + e));
    if let Some(end) = root_end
        && !xml[..end].contains(&format!("xmlns:r=\"{REL}\""))
    {
        let at = if xml[..end].ends_with('/') {
            end - 1
        } else {
            end
        };
        xml.insert_str(at, &format!(" xmlns:r=\"{REL}\""));
    }
    let mut list = format!("<{p}sheets>");
    for (name, attrs, hidden) in &sheet_entries {
        list.push_str(&format!(
            "<{p}sheet name=\"{}\"{attrs}{}/>",
            escape(name),
            if *hidden { " state=\"hidden\"" } else { "" }
        ));
    }
    list.push_str(&format!("</{p}sheets>"));
    xml = put(&xml, &p, "sheets", &list, BOOK_ORDER, "workbook");
    let names = if wb.names.is_empty() {
        String::new()
    } else {
        let mut s = format!("<{p}definedNames>");
        for n in &wb.names {
            s.push_str(&format!(
                "<{p}definedName name=\"{}\"{}{}>{}</{p}definedName>",
                escape(&n.name),
                n.sheet
                    .map(|i| format!(" localSheetId=\"{i}\""))
                    .unwrap_or_default(),
                n.keep,
                escape(&n.formula)
            ));
        }
        s.push_str(&format!("</{p}definedNames>"));
        s
    };
    xml = put(&xml, &p, "definedNames", &names, BOOK_ORDER, "workbook");
    match find(&xml, &format!("{p}calcPr"), 0) {
        Some((a, b)) => {
            let el = xml[a..b].to_string();
            let close = el.find('>').unwrap_or(el.len() - 1) + 1;
            let tag = set_attr(&el[..close], "fullCalcOnLoad", Some("1"));
            xml.replace_range(a..a + close, &tag);
        }
        None => {
            xml = put(
                &xml,
                &p,
                "calcPr",
                &format!("<{p}calcPr fullCalcOnLoad=\"1\"/>"),
                BOOK_ORDER,
                "workbook",
            );
        }
    }
    if let Some((a, b)) = find(&xml, &format!("{p}workbookView"), 0) {
        let el = xml[a..b].to_string();
        let close = el.find('>').unwrap_or(el.len() - 1) + 1;
        let active: usize = el
            .find("activeTab=\"")
            .and_then(|i| el[i + 11..].split('"').next()?.parse().ok())
            .unwrap_or(0);
        if active >= wb.sheets.len() {
            let tag = set_attr(&el[..close], "activeTab", None);
            xml.replace_range(a..a + close, &tag);
        }
    }
    pkg.set(&book, xml.into_bytes());
    pkg.write()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_are_found_and_put_in_order() {
        let xml = "<worksheet><sheetData/><pageMargins/></worksheet>";
        let x = put(
            xml,
            "",
            "mergeCells",
            "<mergeCells/>",
            SHEET_ORDER,
            "worksheet",
        );
        assert_eq!(
            x,
            "<worksheet><sheetData/><mergeCells/><pageMargins/></worksheet>"
        );
        let x = put(
            &x,
            "",
            "autoFilter",
            "<autoFilter/>",
            SHEET_ORDER,
            "worksheet",
        );
        assert_eq!(
            x,
            "<worksheet><sheetData/><autoFilter/><mergeCells/><pageMargins/></worksheet>"
        );
        assert_eq!(
            find("<a><drawingHF/><drawing r:id=\"x\"/></a>", "drawing", 0),
            Some((15, 34))
        );
        assert_eq!(prefix_of("<?xml?><x:worksheet xmlns:x=\"m\">"), "x:");
        assert_eq!(
            set_attr("<calcPr calcId=\"1\"/>", "fullCalcOnLoad", Some("1")),
            "<calcPr calcId=\"1\" fullCalcOnLoad=\"1\"/>"
        );
        assert_eq!(
            map_text("<c:f>Sheet1!$A$1&amp;B</c:f>", "c:f", &|t: &str| t
                .to_lowercase()),
            "<c:f>sheet1!$a$1&amp;b</c:f>"
        );
        assert_eq!(
            shift_attr_lists(
                "<x sqref=\"A3 B5\"/><y ref=\"A1:A4\"/>",
                Shift::InsertRows { at: 2, count: 1 }
            ),
            "<x sqref=\"A4 B6\"/><y ref=\"A1:A5\"/>"
        );
    }
}
