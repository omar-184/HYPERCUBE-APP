//! Puts what a query gives on its sheet, in a table, and keeps the parts of
//! the workbook that tie the two together: the queries themselves, and the
//! connection of each to its table, as Excel has them.
//!
//! All of it is in the workbook the engine holds, so undo takes back a
//! refresh, and files are written with it.

use std::collections::HashMap;
use std::sync::Arc;

use gridcraft_core::date::DateSystem;
use gridcraft_core::{CellRef, RangeRef, Value as Held};
use gridcraft_engine::{EngineError, Session};
use gridcraft_model::preserved::{Preserved, PreservedPart, PreservedRel};
use gridcraft_model::{Cell as OnSheet, DefinedName, NumFmt, StyleId, TableColumn, Workbook};
use roxmltree::Document;
use serde_json::{Value, json};

use super::query_data::TO_1904;
use super::{ROWS, axes, plain};
use crate::package::escape;
use crate::query::mashup::Mashup;
use crate::query::run::{Cell, Holds, Table};

type Done<T> = Result<T, EngineError>;

pub(super) fn other(why: impl Into<String>) -> EngineError {
    EngineError::Other(why.into())
}

pub(super) const IN_THE_WAY: &str =
    "Another table beside or below is in the way. Move it to another sheet first";

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CONNECTIONS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.connections+xml";
const PROPS: &str = "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

// ---- The queries in the workbook -------------------------------------------

/// The part with the queries, and its place among the parts kept.
pub(super) fn mashup(wb: &Workbook) -> Option<(usize, Mashup)> {
    let kept = wb.preserved.as_ref()?;
    (kept.parts.iter().enumerate())
        .filter(|(_, p)| p.name.to_lowercase().starts_with("customxml/item"))
        .find_map(|(i, p)| Some((i, Mashup::read(&p.data)?)))
}

fn kept(wb: &mut Workbook) -> &mut Preserved {
    Arc::make_mut(wb.preserved.get_or_insert_with(Default::default))
}

/// Ties a part to the workbook.
fn tie(kept: &mut Preserved, kind: &str, target: &str) {
    let id = (1..)
        .map(|n| format!("rIdQuery{n}"))
        .find(|id| kept.rels.iter().all(|r| r.id != *id))
        .unwrap_or_default();
    kept.rels.push(PreservedRel {
        id,
        rel_type: format!("{RELS}/{kind}"),
        target: target.into(),
        external: false,
    });
}

/// Puts the queries back in the workbook.
pub(super) fn keep_mashup(wb: &mut Workbook, m: &Mashup) -> Done<()> {
    let at = mashup(wb).map(|(i, _)| i);
    let data: Arc<[u8]> = m.write().map_err(|e| other(e.to_string()))?.into();
    let kept = kept(wb);
    if let Some(i) = at {
        kept.parts[i].data = data;
        return Ok(());
    }
    let free = |n: &u32| {
        let name = format!("customxml/item{n}.xml");
        kept.parts.iter().all(|p| p.name.to_lowercase() != name)
    };
    let n = (1..).find(free).unwrap_or(1);
    let (item, props) = (
        format!("customXml/item{n}.xml"),
        format!("customXml/itemProps{n}.xml"),
    );
    // Any number that is its own does.
    let own = own_number();
    let about = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\r\n<ds:datastoreItem ds:itemID=\"{own}\" xmlns:ds=\"http://schemas.openxmlformats.org/officeDocument/2006/customXml\"><ds:schemaRefs><ds:schemaRef ds:uri=\"{}\"/></ds:schemaRefs></ds:datastoreItem>",
        crate::query::mashup::SPACE
    );
    kept.parts.push(PreservedPart {
        name: item.clone(),
        content_type: "application/xml".into(),
        data,
        rels: vec![PreservedRel {
            id: "rId1".into(),
            rel_type: format!("{RELS}/customXmlProps"),
            target: props.clone(),
            external: false,
        }],
        ..Default::default()
    });
    kept.parts.push(PreservedPart {
        name: props,
        content_type: PROPS.into(),
        data: about.into_bytes().into(),
        ..Default::default()
    });
    tie(kept, "customXml", &item);
    Ok(())
}

fn own_number() -> String {
    use std::hash::{BuildHasher, Hasher};
    let any = || std::hash::RandomState::new().build_hasher().finish();
    let (a, b) = (any(), any());
    format!(
        "{{{:08X}-{:04X}-4{:03X}-A{:03X}-{:012X}}}",
        a >> 32,
        a >> 16 & 0xFFFF,
        a & 0xFFF,
        b >> 48 & 0xFFF,
        b & 0xFFFF_FFFF_FFFF
    )
}

/// Where the connections of a workbook are kept, and what they say.
fn connections(wb: &Workbook) -> Option<(usize, String)> {
    let kept = wb.preserved.as_ref()?;
    let i = (kept.parts.iter()).position(|p| p.content_type.eq_ignore_ascii_case(CONNECTIONS))?;
    Some((i, hc_core::text::decode(&kept.parts[i].data).into_owned()))
}

/// The query a connection is of: `…;Location=Sales;…`, in quotes when Excel
/// wants them.
fn location(told: &str) -> Option<String> {
    if !told.contains("Microsoft.Mashup") {
        return None;
    }
    let from = told.find("Location=")? + "Location=".len();
    let rest = &told[from..];
    Some(match rest.strip_prefix('"') {
        Some(quoted) => {
            let mut out = String::new();
            let mut all = quoted.chars().peekable();
            while let Some(c) = all.next() {
                match c {
                    '"' if all.peek() == Some(&'"') => {
                        all.next();
                        out.push('"');
                    }
                    '"' => break,
                    c => out.push(c),
                }
            }
            out
        }
        None => rest.split(';').next().unwrap_or_default().to_string(),
    })
}

/// The queries by the numbers of their connections.
pub(super) fn connected(wb: &Workbook) -> HashMap<u32, String> {
    let Some((_, xml)) = connections(wb) else {
        return HashMap::new();
    };
    let Ok(doc) = Document::parse(xml.trim_start_matches('\u{FEFF}')) else {
        return HashMap::new();
    };
    (doc.descendants())
        .filter(|n| n.tag_name().name() == "connection")
        .filter_map(|n| {
            let id = n.attribute("id")?.parse().ok()?;
            let db = n.children().find(|c| c.tag_name().name() == "dbPr")?;
            Some((id, location(db.attribute("connection")?)?))
        })
        .collect()
}

/// A connection to a query. `id` in the workbook.
fn connection(id: u32, query: &str) -> String {
    let plain = query.chars().all(char::is_alphanumeric);
    let place = if plain {
        query.to_string()
    } else {
        format!("\"{}\"", query.replace('"', "\"\""))
    };
    let told = format!(
        "Provider=Microsoft.Mashup.OleDb.1;Data Source=$Workbook$;Location={place};Extended Properties=\"\""
    );
    let command = format!("SELECT * FROM [{}]", query.replace(']', "]]"));
    format!(
        "<connection id=\"{id}\" keepAlive=\"1\" name=\"Query - {0}\" description=\"Connection to the '{0}' query in the workbook.\" type=\"5\" refreshedVersion=\"7\" background=\"1\" saveData=\"1\"><dbPr connection=\"{1}\" command=\"{2}\"/></connection>",
        escape(query),
        escape(&told),
        escape(&command)
    )
}

/// Connects a query to the workbook; returns the connection's number.
fn connect(wb: &mut Workbook, query: &str) -> u32 {
    let made = connections(wb);
    let head = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<connections xmlns=\"{MAIN}\">"
    );
    if let Some((i, xml)) = made
        && let Some(end) = xml.rfind("</connections>")
        && let Ok(doc) = Document::parse(xml.trim_start_matches('\u{FEFF}'))
    {
        let ids = doc
            .descendants()
            .filter_map(|n| n.attribute("id")?.parse::<u32>().ok());
        let id = ids.max().unwrap_or(0) + 1;
        let new = format!("{}{}{}", &xml[..end], connection(id, query), &xml[end..]);
        kept(wb).parts[i].data = new.into_bytes().into();
        return id;
    }
    let kept = kept(wb);
    kept.parts.push(PreservedPart {
        name: "xl/connections.xml".into(),
        content_type: CONNECTIONS.into(),
        data: format!("{head}{}</connections>", connection(1, query))
            .into_bytes()
            .into(),
        ..Default::default()
    });
    tie(kept, "connections", "xl/connections.xml");
    1
}

/// Puts another connection in place of a query's, or takes it out.
pub(super) fn reconnect(wb: &mut Workbook, query: &str, name: Option<&str>) {
    let ids: Vec<u32> = (connected(wb).into_iter())
        .filter_map(|(id, q)| (q == query).then_some(id))
        .collect();
    let Some((i, xml)) = connections(wb) else {
        return;
    };
    let body = xml.trim_start_matches('\u{FEFF}');
    let Ok(doc) = Document::parse(body) else {
        return;
    };
    let all: Vec<_> = (doc.descendants())
        .filter(|n| n.tag_name().name() == "connection")
        .filter_map(|n| Some((n.attribute("id")?.parse::<u32>().ok()?, n.range())))
        .collect();
    let left = all.iter().filter(|(id, _)| !ids.contains(id)).count();
    let mut out = body.to_string();
    for (id, r) in all.into_iter().rev().filter(|(id, _)| ids.contains(id)) {
        let new = name.map_or(String::new(), |n| connection(id, n));
        out.replace_range(r, &new);
    }
    let kept = kept(wb);
    if left == 0 && name.is_none() {
        let gone = kept.parts.remove(i).name;
        kept.rels.retain(|r| r.target != gone);
    } else {
        kept.parts[i].data = out.into_bytes().into();
    }
}

// ---- The table of a query --------------------------------------------------

/// The columns of a table that come from its query: the name each has there.
/// None for those the person added.
pub(super) fn fields(t: &gridcraft_model::Table) -> Vec<Option<String>> {
    let mut names: HashMap<u32, String> = HashMap::new();
    let xml = t.query_table.as_deref().unwrap_or_default();
    if let Ok(doc) = Document::parse(xml.trim_start_matches('\u{FEFF}')) {
        for f in doc
            .descendants()
            .filter(|n| n.tag_name().name() == "queryTableField")
        {
            if let (Some(id), Some(name)) = (f.attribute("id"), f.attribute("name"))
                && !matches!(f.attribute("dataBound"), Some("0" | "false"))
                && let Ok(id) = id.parse()
            {
                names.insert(id, name.to_string());
            }
        }
    }
    (t.columns.iter())
        .map(|c| names.get(&c.query_field_id?).cloned())
        .collect()
}

/// The number of the connection a query's table has.
pub(super) fn connection_of(t: &gridcraft_model::Table) -> Option<u32> {
    let xml = t.query_table.as_deref()?;
    let doc = Document::parse(xml.trim_start_matches('\u{FEFF}')).ok()?;
    doc.root_element().attribute("connectionId")?.parse().ok()
}

fn external_name(t: &gridcraft_model::Table) -> Option<String> {
    let doc = Document::parse(t.query_table.as_deref()?.trim_start_matches('\u{FEFF}')).ok()?;
    doc.root_element().attribute("name").map(str::to_string)
}

/// Says again which columns of the table come from the query.
fn tell_fields(t: &mut gridcraft_model::Table, bound: &[Option<String>]) {
    let mut next = 1
        + (t.columns.iter())
            .filter_map(|c| c.query_field_id)
            .max()
            .unwrap_or(0);
    let mut list = String::new();
    for (i, (c, name)) in t.columns.iter_mut().zip(bound).enumerate() {
        let id = *c.query_field_id.get_or_insert_with(|| {
            next += 1;
            next - 1
        });
        c.unique_name = Some(id.to_string());
        let what = match name {
            Some(n) => format!("name=\"{}\"", escape(n)),
            None => "dataBound=\"0\"".into(),
        };
        list.push_str(&format!(
            "<queryTableField id=\"{id}\" {what} tableColumnId=\"{}\"/>",
            i + 1
        ));
    }
    let list = format!(
        "<queryTableFields count=\"{}\">{list}</queryTableFields>",
        bound.len()
    );
    let Some(xml) = &mut t.query_table else {
        return;
    };
    let from = xml.find("<queryTableFields");
    let to = xml
        .find("</queryTableFields>")
        .map(|i| i + "</queryTableFields>".len());
    if let (Some(from), Some(to)) = (from, to) {
        xml.replace_range(from..to, &list);
    }
    if let Some(at) = xml.find("nextId=\"").map(|i| i + 8)
        && let Some(end) = xml[at..].find('"')
    {
        xml.replace_range(at..at + end, &next.to_string());
    }
}

/// Names of columns as a table can have them: no two the same but for
/// capitals, and none that `taken` holds.
fn headers(names: &[String], taken: &[String]) -> Vec<String> {
    let mut used: std::collections::HashSet<String> =
        taken.iter().map(|n| n.to_lowercase()).collect();
    (names.iter())
        .map(|n| {
            let base: String = if n.trim().is_empty() {
                "Column".into()
            } else {
                n.chars().take(255).collect()
            };
            let mut name = base.clone();
            let mut i = 1;
            while !used.insert(name.to_lowercase()) {
                i += 1;
                let end = i.to_string();
                name = base.chars().take(255 - end.len()).collect::<String>() + &end;
            }
            name
        })
        .collect()
}

/// How a kind is shown. None for one that needs no format of its own.
fn code(holds: Holds) -> Option<&'static str> {
    Some(match holds {
        Holds::Date => "d mmm yyyy",
        Holds::DateTime => "d mmm yyyy hh:mm",
        Holds::Time => "hh:mm:ss",
        Holds::Money => "#,##0.00",
        Holds::Percent => "0.00%",
        _ => return None,
    })
}

/// The format of a column: that of its kind, or of what is in it.
fn format_of(data: &Table, i: usize) -> Option<&'static str> {
    if data.holds[i] != Holds::Any {
        return code(data.holds[i]);
    }
    let mut kinds = data.rows.iter().filter_map(|r| match &r[i] {
        Cell::Date(_) => Some(Holds::Date),
        Cell::DateTime(_) => Some(Holds::DateTime),
        Cell::Time(_) => Some(Holds::Time),
        Cell::Null | Cell::Error => None,
        _ => Some(Holds::Any),
    });
    kinds.next().and_then(code)
}

fn own_format(now: &str) -> bool {
    now == "General"
        || [
            Holds::Date,
            Holds::DateTime,
            Holds::Time,
            Holds::Money,
            Holds::Percent,
        ]
        .iter()
        .any(|h| code(*h) == Some(now))
}

fn held(c: &Cell, less: f64) -> Held {
    match c {
        Cell::Null | Cell::Error => Held::Empty,
        Cell::Bool(b) => Held::Bool(*b),
        Cell::Number(n) | Cell::Time(n) => Held::Number(*n),
        Cell::Date(n) | Cell::DateTime(n) => Held::Number(n - less),
        Cell::Text(t) if t.is_empty() => Held::Empty,
        // The most a cell holds.
        Cell::Text(t) if t.len() > 32_767 => {
            Held::Text(t.chars().take(32_767).collect::<String>().into())
        }
        Cell::Text(t) => Held::Text(t.clone()),
    }
}

fn wb(s: &mut Session) -> Done<&mut Workbook> {
    Ok(Arc::make_mut(&mut s.doc_mut()?.wb))
}

/// Works all formulas out again, after cells were changed in the model.
pub(super) fn work_out(s: &mut Session) -> Done<()> {
    let d = s.doc_mut()?;
    let mut wb = (*d.wb).clone();
    d.calc.recalc_all(&mut wb);
    d.wb = Arc::new(wb);
    Ok(())
}

/// Moves cells with the engine, and what it does not know about charts.
fn shift(s: &mut Session, id: &str, si: usize, r: RangeRef, to: &str) -> Done<()> {
    let params: Value = json!({ "range": r.a1(), "shift": to, "sheet": si });
    let before = axes::before(s.doc()?, id, &params);
    s.execute_headless(id, params).map_err(|e| {
        let text = e.to_string();
        if text.contains("cells in a table") {
            other(IN_THE_WAY)
        } else {
            e
        }
    })?;
    if let Some(before) = before {
        axes::follow(s.doc_mut()?, &before);
    }
    Ok(())
}

fn too_long(data: &Table, from: u32) -> bool {
    data.rows.len() as u64 + u64::from(from) + 1 > u64::from(ROWS)
}

const TOO_LONG: &str = "The query gives more rows than a sheet holds. Add a filter to it first";
const NO_COLUMNS: &str = "The query gives no columns";

/// Puts a new query's table on a sheet of its own; returns the sheet.
pub(super) fn new_table(s: &mut Session, query: &str, data: &Table) -> Done<usize> {
    if data.names.is_empty() {
        return Err(other(NO_COLUMNS));
    }
    if too_long(data, 0) || data.names.len() > super::COLS as usize {
        return Err(other(TOO_LONG));
    }
    let book = &s.doc()?.wb;
    let si = book.sheets.len();
    let sheet = plain::free_name(book, query);
    let table = table_name(book, query);
    let external = (1..)
        .map(|n| format!("ExternalData_{n}"))
        .find(|n| book.names.iter().all(|x| !x.name.eq_ignore_ascii_case(n)))
        .unwrap_or_default();
    s.execute_headless("home.insertSheet", json!({ "name": sheet, "before": si }))?;
    let shown = headers(&data.names, &[]);
    let end = CellRef::new(data.rows.len().max(1) as u32, data.names.len() as u32 - 1);
    let range = RangeRef::new(CellRef::new(0, 0), end);
    {
        let sheet = wb(s)?.sheet_mut(si).ok_or_else(|| other(NO_COLUMNS))?;
        for (c, name) in shown.iter().enumerate() {
            sheet.set_value(CellRef::new(0, c as u32), Held::Text(name.as_str().into()));
        }
        let words = data
            .names
            .iter()
            .find(|n| n.chars().any(char::is_alphabetic));
        sheet.right_to_left = words.is_some_and(|n| plain::arabic(n));
    }
    // Excel's own look for what a query gives.
    s.execute_headless(
        "insert.table",
        json!({ "range": range.a1(), "header": true, "name": table, "sheet": si, "style": "TableStyleMedium7" }),
    )?;
    let book = wb(s)?;
    let id = connect(book, query);
    let formula = external_formula(book, si, range);
    book.names_mut().push(DefinedName {
        name: external.clone(),
        scope: Some(si),
        formula,
        comment: String::new(),
        hidden: true,
    });
    let bound: Vec<Option<String>> = data.names.iter().cloned().map(Some).collect();
    if let Some(t) = book.sheet_mut(si).and_then(|s| s.tables.first_mut()) {
        t.table_type = Some("queryTable".into());
        t.query_table = Some(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<queryTable xmlns=\"{MAIN}\" name=\"{external}\" connectionId=\"{id}\" autoFormatId=\"16\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"0\"><queryTableRefresh nextId=\"1\"><queryTableFields count=\"0\"></queryTableFields></queryTableRefresh></queryTable>"
        ));
        tell_fields(t, &bound);
    }
    write(book, si, 0, data, &bound, &[]);
    if let Some(sheet) = book.sheet(si).cloned() {
        let mut sheet = sheet;
        plain::fit_columns(&mut sheet, book);
        // Room for the button beside each name.
        for c in 0..data.names.len() as u32 {
            let now = sheet.col_width(c);
            sheet.cols.entry(c).or_default().set_size(Some(now + 18.0));
        }
        book.sheets[si] = Arc::new(sheet);
    }
    work_out(s)?;
    Ok(si)
}

fn external_formula(wb: &Workbook, si: usize, r: RangeRef) -> String {
    let sheet = wb.sheet(si).map_or("", |s| &s.name).replace('\'', "''");
    let cell = |c: CellRef| format!("${}${}", gridcraft_core::col_to_letters(c.col), c.row + 1);
    format!("'{sheet}'!{}:{}", cell(r.start), cell(r.end))
}

/// A name for the table of a query.
fn table_name(wb: &Workbook, query: &str) -> String {
    let mut base: String = (query.chars().take(200))
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let looks_like_cell = |n: &str| {
        CellRef::parse(n).is_some() || matches!(n.to_lowercase().as_str(), "r" | "c" | "rc") || {
            let n = n.to_lowercase();
            n.starts_with('r') && n[1..].chars().all(|c| c.is_ascii_digit() || c == 'c')
        }
    };
    if !base.starts_with(|c: char| c.is_alphabetic()) || looks_like_cell(&base) {
        base.insert(0, '_');
    }
    let free = |n: &String| {
        wb.table(n).is_none() && wb.names.iter().all(|x| !x.name.eq_ignore_ascii_case(n))
    };
    if free(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base}_{i}"))
        .find(free)
        .unwrap_or(base)
}

/// Writes the cells of the query's columns. `keep` are those that were there
/// before, whose looks stay.
fn write(
    wb: &mut Workbook,
    si: usize,
    ti: usize,
    data: &Table,
    bound: &[Option<String>],
    keep: &[usize],
) {
    let less = if wb.date_system == DateSystem::D1904 {
        TO_1904
    } else {
        0.0
    };
    let Some(sheet) = wb.sheet(si).cloned() else {
        return;
    };
    let mut sheet = sheet;
    let start = sheet.tables[ti].range.start;
    for (c, name) in bound.iter().enumerate() {
        let Some(i) = name
            .as_ref()
            .and_then(|n| data.names.iter().position(|x| x == n))
        else {
            continue;
        };
        let col = start.col + c as u32;
        let format = format_of(data, i);
        let first = if keep.contains(&c) {
            sheet.style_id(CellRef::new(start.row + 1, col))
        } else {
            StyleId::DEFAULT
        };
        let mut looks: HashMap<StyleId, StyleId> = HashMap::new();
        for (r, row) in data.rows.iter().enumerate() {
            let at = CellRef::new(start.row + 1 + r as u32, col);
            let mut now = sheet.style_id(at);
            if now == StyleId::DEFAULT || !keep.contains(&c) {
                now = first;
            }
            let look = *looks.entry(now).or_insert_with(|| {
                let has = wb.styles.get(now).num_fmt.as_str().to_string();
                let wants = format.unwrap_or("General");
                // A format the person chose stays.
                if has == wants || !own_format(&has) {
                    now
                } else {
                    wb.styles.derive(now, |s| s.num_fmt = NumFmt::new(wants))
                }
            });
            sheet.set_cell(at, OnSheet::styled(held(&row[i], less), look));
        }
        if data.rows.is_empty() {
            let at = CellRef::new(start.row + 1, col);
            sheet.set_cell(at, OnSheet::styled(Held::Empty, first));
        }
    }
    wb.sheets[si] = Arc::new(sheet);
}

/// Brings the table of a query up to what the query gives now. `renamed` are
/// columns that go on under another name.
pub(super) fn update(
    s: &mut Session,
    si: usize,
    ti: usize,
    data: &Table,
    renamed: &[(String, String)],
) -> Done<()> {
    if data.names.is_empty() {
        return Err(other(NO_COLUMNS));
    }
    let table = |s: &Session| -> Done<gridcraft_model::Table> {
        let t = s
            .doc()?
            .wb
            .sheet(si)
            .and_then(|s| s.tables.get(ti))
            .cloned();
        t.ok_or_else(|| other("The table of the query is gone"))
    };
    let mut t = table(s)?;
    if !t.header_row {
        return Err(other("Show the header row of the table first"));
    }
    if too_long(data, t.range.start.row + u32::from(t.totals_row)) {
        return Err(other(TOO_LONG));
    }
    let mut bound = fields(&t);
    // All at once: two columns may change names.
    for b in bound.iter_mut().flatten() {
        if let Some((_, new)) = renamed.iter().find(|(old, _)| old == b) {
            *b = new.clone();
        }
    }
    let mut keep: Vec<bool> = vec![true; bound.len()];
    let has =
        |bound: &[Option<String>], n: &String| bound.iter().position(|b| b.as_ref() == Some(n));
    // New columns go beside the one before them in the query.
    for (j, name) in data.names.iter().enumerate() {
        if has(&bound, name).is_some() {
            continue;
        }
        let before = data.names[..j].iter().rev().find_map(|n| has(&bound, n));
        let first = bound.iter().position(Option::is_some);
        let at = before.or(first).unwrap_or(bound.len() - 1) + 1;
        t = table(s)?;
        let col = t.range.start.col + at as u32;
        if col >= super::COLS {
            return Err(other(TOO_LONG));
        }
        let r = RangeRef::new(
            CellRef::new(t.range.start.row, col),
            CellRef::new(t.range.end.row, col),
        );
        shift(s, "home.insertCells", si, r, "right")?;
        if at == bound.len() {
            // Beside the table, which does not grow by itself.
            let sheet = wb(s)?.sheet_mut(si).ok_or_else(|| other(NO_COLUMNS))?;
            let t = &mut sheet.tables[ti];
            t.range.end.col = col;
            t.columns.push(TableColumn {
                name: String::new(),
                totals: Default::default(),
                totals_label: None,
                formula: None,
                unique_name: None,
                query_field_id: None,
                xml: None,
            });
        }
        bound.insert(at, Some(name.clone()));
        keep.insert(at, false);
    }
    for at in (0..bound.len()).rev() {
        if bound[at].as_ref().is_some_and(|b| !data.names.contains(b)) {
            t = table(s)?;
            let col = t.range.start.col + at as u32;
            let r = RangeRef::new(
                CellRef::new(t.range.start.row, col),
                CellRef::new(t.range.end.row, col),
            );
            shift(s, "home.deleteCells", si, r, "left")?;
            bound.remove(at);
            keep.remove(at);
        }
    }
    let calculated = rows(s, si, ti, data.rows.len().max(1) as u32, &bound)?;
    // The names over the columns, and what is under them.
    let book = wb(s)?;
    if let Some(sheet) = book.sheet_mut(si) {
        let own: Vec<String> = (sheet.tables[ti].columns.iter().zip(&bound))
            .filter(|(_, b)| b.is_none())
            .map(|(c, _)| c.name.clone())
            .collect();
        let shown = headers(&data.names, &own);
        let start = sheet.tables[ti].range.start;
        for (c, b) in bound.iter().enumerate() {
            let Some(i) = b
                .as_ref()
                .and_then(|b| data.names.iter().position(|n| n == b))
            else {
                continue;
            };
            let at = CellRef::new(start.row, start.col + c as u32);
            let look = sheet.style_id(at);
            sheet.set_cell(
                at,
                OnSheet::styled(Held::Text(shown[i].as_str().into()), look),
            );
            sheet.tables[ti].columns[c].name = shown[i].clone();
        }
        tell_fields(&mut sheet.tables[ti], &bound);
    }
    let kept: Vec<usize> = (0..keep.len()).filter(|c| keep[*c]).collect();
    write(book, si, ti, data, &bound, &kept);
    t = table(s)?;
    if let Some(name) = external_name(&t) {
        let book = wb(s)?;
        let formula = external_formula(book, si, t.range);
        for n in book.names_mut().iter_mut() {
            if n.scope == Some(si) && n.name == name {
                n.formula = formula.clone();
            }
        }
    }
    let data_rows = t.data_range().ok_or_else(|| other(NO_COLUMNS))?;
    for c in calculated {
        let col = t.range.start.col + c as u32;
        let cell = |row| CellRef::new(row, col);
        let from = RangeRef::new(cell(data_rows.start.row), cell(data_rows.start.row));
        let to = RangeRef::new(cell(data_rows.start.row), cell(data_rows.end.row));
        if from != to {
            s.execute_headless(
                "edit.autoFill",
                json!({ "source": from.a1(), "target": to.a1(), "sheet": si, "mode": "copy" }),
            )?;
        }
    }
    if !t.filter.is_empty() {
        let was = s.doc()?.wb.active_sheet();
        s.doc()?.wb.set_active_sheet(si);
        let done = s.execute_headless("data.reapply", json!({}));
        s.doc()?.wb.set_active_sheet(was);
        done?;
    }
    work_out(s)
}

/// Gives the table as many rows. Returns the person's own columns that hold
/// a formula in every row, to be filled down.
fn rows(
    s: &mut Session,
    si: usize,
    ti: usize,
    want: u32,
    bound: &[Option<String>],
) -> Done<Vec<usize>> {
    let sheet = s
        .doc()?
        .wb
        .sheet(si)
        .cloned()
        .ok_or_else(|| other(NO_COLUMNS))?;
    let t = &sheet.tables[ti];
    let Some(now) = t.data_range() else {
        return Err(other("The table has no rows"));
    };
    let (left, right) = (now.start.col, now.end.col);
    let block =
        |from: u32, to: u32| RangeRef::new(CellRef::new(from, left), CellRef::new(to, right));
    let own: Vec<usize> = (0..bound.len()).filter(|c| bound[*c].is_none()).collect();
    let formula = |c: &usize| {
        (now.start.row..=now.end.row).all(|r| {
            let cell = sheet.cell(CellRef::new(r, left + *c as u32));
            cell.is_some_and(|x| x.formula.is_some())
        })
    };
    let calculated: Vec<usize> = own.iter().copied().filter(formula).collect();
    let have = now.height();
    if want < have {
        let r = block(now.start.row + want, now.end.row);
        shift(s, "home.deleteCells", si, r, "up")?;
    } else if want > have {
        let more = want - have;
        // Above the last row, so that charts and sums of these cells grow
        // with them.
        let inside = have > 1;
        let at = if inside { now.end.row } else { now.end.row + 1 };
        shift(s, "home.insertCells", si, block(at, at + more - 1), "down")?;
        let to = wb(s)?.sheet_mut(si).ok_or_else(|| other(NO_COLUMNS))?;
        let end = now.start.row + want - 1 + u32::from(to.tables[ti].totals_row);
        to.tables[ti].range.end.row = end;
        // What the person wrote beside the last row stays beside it.
        for c in own.into_iter().filter(|_| inside) {
            let col = left + c as u32;
            to.remove_cell(CellRef::new(at + more, col));
            if let Some(cell) = sheet.cell(CellRef::new(at, col)) {
                to.set_cell(CellRef::new(at, col), cell.clone());
            }
        }
    }
    Ok(calculated)
}

/// Makes the table of a query one like any other.
pub(super) fn untie(wb: &mut Workbook, si: usize, ti: usize) -> Option<()> {
    let t = wb.sheet_mut(si)?.tables.get_mut(ti)?;
    let name = external_name(t);
    t.table_type = None;
    t.query_table = None;
    for c in &mut t.columns {
        c.query_field_id = None;
        c.unique_name = None;
    }
    if let Some(name) = name {
        wb.names_mut()
            .retain(|n| n.scope != Some(si) || n.name != name);
    }
    Some(())
}
