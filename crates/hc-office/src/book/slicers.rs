//! Slicers of tables in the file. The engine draws and works them, but
//! neither reads them from an Excel file nor writes them to one: its reader
//! takes their stand-in, a box that says this Excel is too old for them,
//! and its writer leaves them out. Both are done here.
//!
//! A slicer is in four places of a file: on the drawing of its sheet, in a
//! part with its caption, in a cache that names the column of the table, and
//! in lists of the sheet and the workbook that lead to those two. Which of
//! its values are chosen is the filter of the table.

use std::collections::BTreeMap;
use std::sync::Arc;

use gridcraft_core::CellRef;
use gridcraft_model::{Anchor, AnchorMode, FilterCriterion, Sheet, Slicer, Workbook};
use roxmltree::{Document, Node};

use crate::Result;
use crate::package::{Package, escape, resolve};

pub(super) const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub(super) const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const RELS_2007: &str = "http://schemas.microsoft.com/office/2007/relationships";
pub(super) const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
pub(super) const X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
const ON_DRAWING: &str = "http://schemas.microsoft.com/office/drawing/2010/slicer";
const FOR_TABLES: &str = "http://schemas.microsoft.com/office/drawing/2012/slicer";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const COMPATIBLE: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// Where the cache tells its table and column.
const EXT_CACHE: &str = "{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}";
/// Where a sheet lists its slicers of tables.
const EXT_SHEET: &str = "{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}";
/// Where the workbook lists its caches of tables.
const EXT_BOOK: &str = "{46BE6895-7355-4a93-B00E-2C351335B9C9}";

const DRAWING_2010: &str = "http://schemas.microsoft.com/office/drawing/2010/main";
const TIMELINE: &str = "http://schemas.microsoft.com/office/drawing/2012/timeslicer";

/// What a drawing holds.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    OfTable,
    OfPivot,
    Timeline,
}

/// Excel's measure of length for a dot of the screen.
const PER_DOT: f64 = 9525.0;
/// The height of a button as Excel makes it.
const ROW_HEIGHT: u32 = 241_300;
/// The most button columns a slicer has.
const MAX_COLUMNS: u32 = 20;

pub(super) const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

type Xml<'a, 'i> = Node<'a, 'i>;

fn kid<'a, 'i>(n: Xml<'a, 'i>, name: &str) -> Option<Xml<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

/// The parts a part leads to, of one kind.
pub(super) fn led(package: &Package, part: &str, kind: &str) -> Vec<String> {
    (package.rels(part).into_iter())
        .filter(|r| !r.external && r.kind.rsplit('/').next() == Some(kind))
        .map(|r| resolve(part, &r.target))
        .collect()
}

/// The workbook's own part.
pub(super) fn workbook_part(package: &Package) -> Option<String> {
    let rels = package.rels("");
    let main = (rels.iter()).find(|r| r.kind.ends_with("/officeDocument"))?;
    Some(resolve("", &main.target))
}

/// The part of each sheet, by the sheet's name.
pub(super) fn sheet_parts(package: &Package, workbook: &str) -> BTreeMap<String, String> {
    let xml = package.text(workbook).unwrap_or_default();
    let Ok(doc) = Document::parse(&xml) else {
        return BTreeMap::new();
    };
    let rels = package.rels(workbook);
    (doc.descendants())
        .filter(|n| n.tag_name().name() == "sheet")
        .filter_map(|n| {
            let id = n.attributes().find(|a| a.name() == "id")?.value();
            let rel = rels.iter().find(|r| r.id == id)?;
            Some((
                n.attribute("name")?.to_string(),
                resolve(workbook, &rel.target),
            ))
        })
        .collect()
}

/// A table as its part tells it.
struct TablePart {
    id: String,
    name: String,
    range: String,
    /// The number and name of each column, in order.
    columns: Vec<(String, String)>,
}

fn tables(package: &Package, sheet: &str) -> Vec<TablePart> {
    (led(package, sheet, "table").iter())
        .filter_map(|part| {
            let xml = package.text(part)?;
            let doc = Document::parse(&xml).ok()?;
            let root = doc.root_element();
            Some(TablePart {
                id: root.attribute("id")?.into(),
                name: (root.attribute("displayName"))
                    .or(root.attribute("name"))?
                    .into(),
                range: root.attribute("ref")?.into(),
                columns: (root.descendants())
                    .filter(|n| n.tag_name().name() == "tableColumn")
                    .filter_map(|n| {
                        Some((n.attribute("id")?.into(), n.attribute("name")?.to_string()))
                    })
                    .collect(),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ reading

/// Takes the slicers of tables from the file `wb` was read from.
pub(super) fn read(wb: &mut Workbook, file: &[u8]) {
    // The names of the parts stand plainly in a zip file, so that a file
    // without slicers is not unpacked a second time.
    let holds = |part: &[u8]| file.windows(part.len()).any(|w| w == part);
    if !file.starts_with(b"PK") || !holds(b"/slicerCache") {
        return;
    }
    let Ok(package) = Package::read(file) else {
        return;
    };
    let Some(book) = workbook_part(&package) else {
        return;
    };
    let caches: BTreeMap<String, Cache> = (led(&package, &book, "slicerCache").iter())
        .filter_map(|part| read_cache(&package.text(part)?))
        .collect();
    let mut id = wb.next_object_id();
    for (name, part) in sheet_parts(&package, &book) {
        let Some(sheet) = wb.sheets.iter_mut().find(|s| s.name == name) else {
            continue;
        };
        let tables = tables(&package, &part);
        let found: Vec<Slicer> = (led(&package, &part, "slicer").iter())
            .filter_map(|p| package.text(p))
            .flat_map(|xml| read_slicers(&xml))
            .filter_map(|s| {
                let place = (led(&package, &part, "drawing").iter())
                    .filter_map(|p| package.text(p))
                    .find_map(|xml| place_of(&xml, Kind::OfTable, &s.name, sheet))?;
                let cache = caches.get(&s.cache)?;
                let table = tables.iter().find(|t| t.id == cache.table)?;
                let (_, column) = table.columns.iter().find(|(id, _)| *id == cache.column)?;
                id += 1;
                Some(Slicer {
                    id: id - 1,
                    table: table.name.clone(),
                    column: column.clone(),
                    caption: s.caption,
                    anchor: place,
                    selected: chosen(sheet, &table.name, column),
                    columns: s.columns,
                })
            })
            .collect();
        if found.is_empty() {
            continue;
        }
        let sheet = Arc::make_mut(sheet);
        // The stand-ins are where the slicers are.
        let at = |a: &Anchor| (a.cell, a.dx.round() as i64, a.dy.round() as i64);
        (sheet.shapes)
            .retain(|s| s.text.is_empty() || !found.iter().any(|f| at(&f.anchor) == at(&s.anchor)));
        sheet.slicers.extend(found);
    }
    // Excel gives each cache a name that holds nothing; saving makes them
    // again for those still there.
    wb.names_mut()
        .retain(|n| !(caches.contains_key(&n.name) && n.formula.contains("#N/A")));
}

struct Cache {
    table: String,
    column: String,
}

fn read_cache(xml: &str) -> Option<(String, Cache)> {
    let doc = Document::parse(xml).ok()?;
    let of = (doc.descendants()).find(|n| n.tag_name().name() == "tableSlicerCache")?;
    Some((
        doc.root_element().attribute("name")?.into(),
        Cache {
            table: of.attribute("tableId")?.into(),
            column: of.attribute("column")?.into(),
        },
    ))
}

struct Told {
    name: String,
    cache: String,
    caption: String,
    columns: u32,
}

fn read_slicers(xml: &str) -> Vec<Told> {
    let Ok(doc) = Document::parse(xml) else {
        return Vec::new();
    };
    (doc.descendants())
        .filter(|n| n.tag_name().name() == "slicer")
        .filter_map(|n| {
            let name = n.attribute("name")?.to_string();
            let columns = n.attribute("columnCount").and_then(|c| c.parse().ok());
            Some(Told {
                cache: n.attribute("cache")?.into(),
                caption: n.attribute("caption").unwrap_or(&name).into(),
                columns: columns.unwrap_or(1).clamp(1, MAX_COLUMNS),
                name,
            })
        })
        .collect()
}

/// Where the drawing puts the slicer or timeline of this name.
pub(super) fn place_of(xml: &str, kind: Kind, name: &str, sheet: &Sheet) -> Option<Anchor> {
    let doc = Document::parse(xml).ok()?;
    let of = match kind {
        Kind::Timeline => ("timeslicer", TIMELINE),
        _ => ("slicer", ON_DRAWING),
    };
    let mark = (doc.descendants()).find(|n| {
        n.tag_name().name() == of.0
            && n.tag_name().namespace() == Some(of.1)
            && n.attribute("name") == Some(name)
    })?;
    let at = (mark.ancestors()).find(|n| n.tag_name().name().ends_with("Anchor"))?;
    let dots = |t: Option<&str>| {
        let n: f64 = t.and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
        (n / PER_DOT).clamp(0.0, 1e6)
    };
    let corner = |n: Xml| {
        let told = |name: &str| kid(n, name).and_then(|k| k.text());
        let whole = |name: &str| told(name)?.trim().parse::<u32>().ok();
        let col = whole("col")?.min(gridcraft_core::MAX_COLS - 1);
        let row = whole("row")?.min(gridcraft_core::MAX_ROWS - 1);
        Some((
            CellRef::new(row, col),
            dots(told("colOff")),
            dots(told("rowOff")),
        ))
    };
    let ext = |name: &str| dots(kid(at, "ext").and_then(|e| e.attribute(name)));
    let Some((cell, dx, dy)) = kid(at, "from").and_then(corner) else {
        // At a place of its own, whatever the cells do.
        let pos = kid(at, "pos")?;
        let (x, y) = (dots(pos.attribute("x")), dots(pos.attribute("y")));
        let cell = CellRef::new(sheet.row_at(y), sheet.col_at(x));
        return Some(Anchor {
            cell,
            dx: (x - sheet.col_left(cell.col)) as f32,
            dy: (y - sheet.row_top(cell.row)) as f32,
            width: ext("cx") as f32,
            height: ext("cy") as f32,
            mode: AnchorMode::Absolute,
        });
    };
    let (width, height) = match kid(at, "to").and_then(corner) {
        Some((to, tx, ty)) => (
            sheet.col_left(to.col) + tx - sheet.col_left(cell.col) - dx,
            sheet.row_top(to.row) + ty - sheet.row_top(cell.row) - dy,
        ),
        None => (ext("cx"), ext("cy")),
    };
    Some(Anchor {
        cell,
        dx: dx as f32,
        dy: dy as f32,
        width: width.max(0.0) as f32,
        height: height.max(0.0) as f32,
        mode: match at.attribute("editAs") {
            Some("absolute") => AnchorMode::Absolute,
            Some("twoCell") => AnchorMode::MoveAndSize,
            None if kid(at, "to").is_some() => AnchorMode::MoveAndSize,
            _ => AnchorMode::MoveOnly,
        },
    })
}

/// The values the table's filter lets through in this column; None for all.
fn chosen(sheet: &Sheet, table: &str, column: &str) -> Option<Vec<String>> {
    let t = (sheet.tables.iter()).find(|t| t.name.eq_ignore_ascii_case(table))?;
    let at = t.column_index(column)? as u32;
    let own = t.filter.iter().find(|(i, _)| *i == at).map(|(_, c)| c);
    let shared = || {
        let f = (sheet.autofilter.as_ref()).filter(|f| t.range.contains_range(&f.range))?;
        let col = t.range.start.col + at;
        let mut all = f.criteria.iter();
        all.find(|(i, _)| f.range.start.col + i == col)
            .map(|(_, c)| c)
    };
    match own.or_else(shared)? {
        FilterCriterion::Values { values, .. } => Some(values.clone()),
        _ => None,
    }
}

// ------------------------------------------------------------------ writing

/// Puts the slicers of `wb` in the file the engine made of it.
pub(super) fn write(wb: &Workbook, file: Vec<u8>) -> Result<Vec<u8>> {
    if !file.starts_with(b"PK") || wb.sheets.iter().all(|s| s.slicers.is_empty()) {
        return Ok(file);
    }
    let mut package = Package::read(&file)?;
    // An OpenDocument file is a zip file too, and has no place for them.
    let Some(book) = workbook_part(&package) else {
        return Ok(file);
    };
    let mut made = Made {
        names: wb.names.iter().map(|n| n.name.to_lowercase()).collect(),
        ..Made::default()
    };
    let parts = sheet_parts(&package, &book);
    for sheet in &wb.sheets {
        if let Some(part) = parts.get(&sheet.name) {
            made.sheet(&mut package, sheet, part);
        }
    }
    if made.caches.is_empty() {
        return Ok(file);
    }
    made.book(&mut package, &book);
    package.write()
}

/// What has been put in the file so far.
#[derive(Default)]
struct Made {
    /// Names that are taken in the workbook, in small letters.
    names: Vec<String>,
    /// The names of the slicers.
    slicers: Vec<String>,
    /// The cache of each table and column: its name and its part.
    caches: Vec<((String, String), String, String)>,
}

/// `name`, or the first of `name 1`, `name 2` that is free.
pub(super) fn free(name: &str, between: &str, taken: &mut Vec<String>) -> String {
    let mut own = name.to_string();
    for n in 1.. {
        if !taken.contains(&own.to_lowercase()) {
            break;
        }
        own = format!("{name}{between}{n}");
    }
    taken.push(own.to_lowercase());
    own
}

/// A part name that is not in the package.
pub(super) fn free_part(package: &Package, start: &str) -> String {
    (1..)
        .map(|n| format!("{start}{n}.xml"))
        .find(|p| package.get(p).is_none())
        .unwrap_or_default()
}

/// `text` put before the first of these tags after `from`, or at the end of
/// the outermost element.
pub(super) fn before(xml: &str, from: usize, tags: &[&str], text: &str) -> String {
    let at = (tags.iter())
        .filter_map(|t| xml[from..].find(t).map(|i| i + from))
        .min()
        .or_else(|| xml.rfind("</"))
        .unwrap_or(xml.len());
    format!("{}{text}{}", &xml[..at], &xml[at..])
}

/// An extension put in the list a sheet or workbook ends with.
pub(super) fn with_extension(xml: &str, ext: &str, first: bool) -> String {
    let close = xml.rfind("</extLst>").filter(|at| {
        // Others end inside something, like a rule of the sheet.
        xml[at + "</extLst>".len()..].trim_start().starts_with("</")
    });
    let Some(close) = close else {
        return before(xml, xml.len(), &[], &format!("<extLst>{ext}</extLst>"));
    };
    let at = if first {
        xml[..close]
            .rfind("<extLst>")
            .map_or(close, |i| i + "<extLst>".len())
    } else {
        close
    };
    format!("{}{ext}{}", &xml[..at], &xml[at..])
}

impl Made {
    fn sheet(&mut self, package: &mut Package, sheet: &Sheet, part: &str) {
        let tables = tables(package, part);
        let mut told = String::new();
        let mut drawn = Vec::new();
        for s in &sheet.slicers {
            let Some(t) = (sheet.tables.iter()).find(|t| t.name.eq_ignore_ascii_case(&s.table))
            else {
                continue;
            };
            let range = t.range.to_string();
            let written = tables.iter().find(|p| p.range.replace('$', "") == range);
            let at = t.column_index(&s.column);
            let Some((table, (column, title))) =
                written.and_then(|p| Some((&p.id, p.columns.get(at?)?)))
            else {
                continue;
            };
            let name = free(title, " ", &mut self.slicers);
            let cache = self.cache(package, table, column, title);
            let columns = match s.columns.clamp(1, MAX_COLUMNS) {
                1 => String::new(),
                n => format!(" columnCount=\"{n}\""),
            };
            told += &format!(
                "<slicer name=\"{}\" cache=\"{}\" caption=\"{}\"{columns} rowHeight=\"{ROW_HEIGHT}\"/>",
                escape(&name),
                escape(&cache),
                escape(&s.caption),
            );
            drawn.push((name, s.anchor));
        }
        if drawn.is_empty() {
            return;
        }
        let own = free_part(package, "xl/slicers/slicer");
        let xml = format!("{HEAD}<slicers xmlns=\"{X14}\">{told}</slicers>");
        package.set(&own, xml.into_bytes());
        package.ensure_override(&own, "application/vnd.ms-excel.slicer+xml");
        let rel = package.add_rel(
            part,
            &format!("{RELS_2007}/slicer"),
            &format!("/{own}"),
            false,
        );
        draw(package, sheet, part, Kind::OfTable, &drawn);
        let xml = package.text(part).unwrap_or_default();
        let ext = format!(
            "<ext uri=\"{EXT_SHEET}\" xmlns:x15=\"{X15}\"><x14:slicerList xmlns:x14=\"{X14}\">\
             <x14:slicer xmlns:r=\"{RELS}\" r:id=\"{rel}\"/></x14:slicerList></ext>"
        );
        package.set(part, with_extension(&xml, &ext, false).into_bytes());
    }

    /// The name of the cache for a column of a table, which its slicers
    /// share.
    fn cache(&mut self, package: &mut Package, table: &str, column: &str, title: &str) -> String {
        let of = (table.to_string(), column.to_string());
        if let Some((_, name, _)) = self.caches.iter().find(|(o, ..)| *o == of) {
            return name.clone();
        }
        // It has to be a name a workbook can hold.
        let word: String = title
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let name = free(&format!("Slicer_{word}"), "", &mut self.names);
        let part = free_part(package, "xl/slicerCaches/slicerCache");
        let xml = format!(
            "{HEAD}<slicerCacheDefinition xmlns=\"{X14}\" name=\"{}\" sourceName=\"{}\"><extLst>\
             <x:ext xmlns:x=\"{MAIN}\" uri=\"{EXT_CACHE}\" xmlns:x15=\"{X15}\">\
             <x15:tableSlicerCache tableId=\"{table}\" column=\"{column}\"/></x:ext>\
             </extLst></slicerCacheDefinition>",
            escape(&name),
            escape(title),
        );
        package.set(&part, xml.into_bytes());
        package.ensure_override(&part, "application/vnd.ms-excel.slicerCache+xml");
        self.caches.push((of, name.clone(), part));
        name
    }

    /// The caches in the workbook's lists: one of names, one of parts.
    fn book(&self, package: &mut Package, book: &str) {
        let mut list = String::new();
        let mut names = String::new();
        for (_, name, part) in &self.caches {
            let kind = format!("{RELS_2007}/slicerCache");
            let id = package.add_rel(book, &kind, &format!("/{part}"), false);
            list += &format!("<x14:slicerCache xmlns:r=\"{RELS}\" r:id=\"{id}\"/>");
            let name = escape(name);
            names += &format!("<definedName name=\"{name}\">#N/A</definedName>");
        }
        let xml = package.text(book).unwrap_or_default();
        let xml = with_names(&xml, &names);
        let ext = format!(
            "<ext uri=\"{EXT_BOOK}\" xmlns:x15=\"{X15}\"><x15:slicerCaches xmlns:x14=\"{X14}\">\
             {list}</x15:slicerCaches></ext>"
        );
        package.set(book, with_extension(&xml, &ext, true).into_bytes());
    }
}

/// Names put in the workbook's list of them, which it gets if it has none.
pub(super) fn with_names(xml: &str, names: &str) -> String {
    if xml.contains("</definedNames>") {
        return before(xml, 0, &["</definedNames>"], names);
    }
    let from = (["</externalReferences>", "</functionGroups>", "</sheets>"].iter())
        .find_map(|t| xml.find(t).map(|i| i + t.len()))
        .unwrap_or(0);
    let names = format!("<definedNames>{names}</definedNames>");
    format!("{}{names}{}", &xml[..from], &xml[from..])
}

/// Puts slicers on the drawing of a sheet, which it gets if it has none.
pub(super) fn draw(
    package: &mut Package,
    sheet: &Sheet,
    part: &str,
    kind: Kind,
    slicers: &[(String, Anchor)],
) {
    let own = led(package, part, "drawing").into_iter().next();
    let own = own.unwrap_or_else(|| {
        let own = free_part(package, "xl/drawings/drawing");
        let xml = format!("{HEAD}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{DRAWING}\"></xdr:wsDr>");
        package.set(&own, xml.into_bytes());
        let kind = "application/vnd.openxmlformats-officedocument.drawing+xml";
        package.ensure_override(&own, kind);
        let rel = package.add_rel(part, &format!("{RELS}/drawing"), &format!("/{own}"), false);
        let xml = package.text(part).unwrap_or_default();
        let from = xml.find("</sheetData>").unwrap_or(0);
        // What stands after a drawing in a sheet.
        let after = [
            "<legacyDrawing",
            "<picture",
            "<oleObjects",
            "<controls",
            "<mc:AlternateContent",
            "<webPublishItems",
            "<tableParts",
        ];
        let mark = format!("<drawing xmlns:r=\"{RELS}\" r:id=\"{rel}\"/>");
        let ends = (xml.trim_end().strip_suffix("</worksheet>"))
            .filter(|x| x.trim_end().ends_with("</extLst>"))
            .and_then(|x| x.rfind("<extLst>"));
        let xml = match ends {
            Some(at) if !after.iter().any(|t| xml[from..].contains(t)) => {
                format!("{}{mark}{}", &xml[..at], &xml[at..])
            }
            _ => before(&xml, from, &after, &mark),
        };
        package.set(part, xml.into_bytes());
        own
    });
    let xml = package.text(&own).unwrap_or_default();
    let mut id = Document::parse(&xml).map_or(1, |doc| {
        (doc.descendants())
            .filter(|n| n.tag_name().name() == "cNvPr")
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(1)
    });
    let mut all = String::new();
    for (name, a) in slicers {
        id += 1;
        all += &anchored(sheet, a, kind, &escape(name), id);
    }
    package.set(&own, before(&xml, xml.len(), &[], &all).into_bytes());
}

fn anchored(sheet: &Sheet, a: &Anchor, kind: Kind, name: &str, id: u32) -> String {
    let emu = |v: f64| (v.max(0.0) * PER_DOT).round() as i64;
    let x = sheet.col_left(a.cell.col) + f64::from(a.dx);
    let y = sheet.row_top(a.cell.row) + f64::from(a.dy);
    let (w, h) = (f64::from(a.width), f64::from(a.height));
    let (col, row) = (sheet.col_at(x + w), sheet.row_at(y + h));
    let corner = |tag: &str, col: u32, dx: f64, row: u32, dy: f64| {
        format!(
            "<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>{}</xdr:colOff>\
             <xdr:row>{row}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
            emu(dx),
            emu(dy)
        )
    };
    let (dx, dy) = (f64::from(a.dx), f64::from(a.dy));
    let from = corner("from", a.cell.col, dx, a.cell.row, dy);
    let (tx, ty) = (x + w - sheet.col_left(col), y + h - sheet.row_top(row));
    let to = corner("to", col, tx, row, ty);
    let edit = match a.mode {
        AnchorMode::MoveAndSize => "twoCell",
        AnchorMode::MoveOnly => "oneCell",
        AnchorMode::Absolute => "absolute",
    };
    let (needs, uri, mark, stand_in) = match kind {
        Kind::OfTable => (
            format!("xmlns:sle15=\"{FOR_TABLES}\" Requires=\"sle15\""),
            ON_DRAWING,
            format!("<sle:slicer xmlns:sle=\"{ON_DRAWING}\" name=\"{name}\"/>"),
            "a table slicer. Table slicers are supported in Excel 2013 or later.",
        ),
        Kind::OfPivot => (
            format!("xmlns:a14=\"{DRAWING_2010}\" Requires=\"a14\""),
            ON_DRAWING,
            format!("<sle:slicer xmlns:sle=\"{ON_DRAWING}\" name=\"{name}\"/>"),
            "a slicer. Slicers are supported in Excel 2010 or later.",
        ),
        Kind::Timeline => (
            format!("xmlns:tsle=\"{TIMELINE}\" Requires=\"tsle\""),
            TIMELINE,
            format!("<tsle:timeslicer xmlns:tsle=\"{TIMELINE}\" name=\"{name}\"/>"),
            "a timeline. Timelines are supported in Excel 2013 or later.",
        ),
    };
    let (x, y, w, h) = (emu(x), emu(y), emu(w), emu(h));
    format!(
        "<xdr:twoCellAnchor xmlns:xdr=\"{XDR}\" xmlns:a=\"{DRAWING}\" editAs=\"{edit}\">{from}{to}\
         <mc:AlternateContent xmlns:mc=\"{COMPATIBLE}\">\
         <mc:Choice {needs}>\
         <xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr>\
         <xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvGraphicFramePr/>\
         </xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm>\
         <a:graphic><a:graphicData uri=\"{uri}\">{mark}\
         </a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice>\
         <mc:Fallback><xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>\
         <xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvSpPr><a:spLocks noTextEdit=\"1\"/></xdr:cNvSpPr>\
         </xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm>\
         <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
         <a:solidFill><a:prstClr val=\"white\"/></a:solidFill>\
         <a:ln w=\"1\"><a:solidFill><a:prstClr val=\"green\"/></a:solidFill></a:ln></xdr:spPr>\
         <xdr:txBody><a:bodyPr vertOverflow=\"clip\" horzOverflow=\"clip\"/><a:lstStyle/>\
         <a:p><a:r><a:rPr lang=\"en-US\" sz=\"1100\"/><a:t>This shape represents {stand_in}</a:t></a:r></a:p></xdr:txBody></xdr:sp>\
         </mc:Fallback></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>"
    )
}
