//! Queries, as Excel's Get & Transform Data has them: a CSV or Excel file
//! brought in as a table, cleaned in steps that are kept, and read again
//! with Refresh.
//!
//! The language and the steps are in [`crate::query`]; the table on the
//! sheet is in `query_place.rs`. There is no window beside the sheet to try
//! steps in: each step shows at once in the table, and undo takes it back.
//!
//! A query names the files it reads, and the workbook may come from someone
//! else. So a file is read only when the person picked it here, or said yes
//! to its name ([`Book::allow_files`]); one on another computer never is.

use std::sync::Arc;

use gridcraft_core::CellRef;
use gridcraft_core::date::{DateSystem, serial_from_ymd};
use gridcraft_engine::Session;
use gridcraft_model::Workbook;
use serde_json::{Value, json};

use super::query_place::{self as place, other};
use super::{Book, fail, month_first, query_data, typed};
use crate::query::mashup::Mashup;
use crate::query::run::{self, Cell, Holds, Table, Ways};
use crate::query::{m, steps};
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

const FROM_FILE: &str = "query.fromFile";
const REFRESH: &str = "query.refresh";
/// The engine's own, for PivotTables; queries go first.
const REFRESH_ALL: &str = "data.refreshAll";

const NO_QUERY: &str = "Click a cell of a query's table first";
const LOCKED: &str = "The sheet is protected. Unprotect it first";
const FAR: &str = "A query here reads only files on this device";
const NOT_ALLOWED: &str = "The query reads a file you have not picked here";
const NOT_READ: &str = "The queries of this file cannot be read";

/// The largest file a query reads.
const LARGEST: u64 = 300 << 20;

const KINDS: [(&str, Holds); 9] = [
    ("text", Holds::Text),
    ("wholeNumber", Holds::Whole),
    ("decimalNumber", Holds::Number),
    ("currency", Holds::Money),
    ("percentage", Holds::Percent),
    ("date", Holds::Date),
    ("dateAndTime", Holds::DateTime),
    ("time", Holds::Time),
    ("trueOrFalse", Holds::Logical),
];

/// A query of the workbook, for people to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// Its name.
    pub name: String,
    /// The names of its steps, in order; empty when it is written in a way
    /// that has none.
    pub steps: Vec<String>,
    /// The files it reads.
    pub files: Vec<String>,
    /// Where its table is: the sheet, and the cells there. None when it is
    /// on no sheet.
    pub table: Option<(String, String)>,
}

fn error(why: &str) -> OfficeError {
    OfficeError(why.into())
}

/// The tools for the panel.
pub(super) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind, needed| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: String::new(),
        needed,
    };
    let words = |all: &[&str]| Kind::Choice(all.iter().map(|w| w.to_string()).collect());
    let column = || ask("column", "Column", Kind::Text, true);
    let tool = |id, label, tab: &str, group: &str, asks| Tool {
        id,
        label,
        tab: tab.into(),
        group: group.into(),
        asks,
    };
    let own = |id, label, group: &str, asks| tool(id, label, "Query", group, asks);
    let kinds: Vec<&str> = KINDS.iter().map(|(w, _)| *w).collect();
    vec![
        tool(
            FROM_FILE,
            "Get Data from a File",
            "Data",
            "Get & Transform Data",
            vec![
                ask("path", "CSV or Excel file", Kind::File, true),
                ask("part", "Sheet or table", Kind::Text, false),
                ask("name", "Name", Kind::Text, false),
            ],
        ),
        own(REFRESH, "Refresh Query", "Query", vec![]),
        own(
            "query.changeSource",
            "Change Source",
            "Query",
            vec![ask("path", "CSV or Excel file", Kind::File, true)],
        ),
        own(
            "query.rename",
            "Rename Query",
            "Query",
            vec![ask("name", "Name", Kind::Text, true)],
        ),
        own("query.delete", "Delete Query", "Query", vec![]),
        own(
            "query.removeStep",
            "Remove Step",
            "Query",
            vec![ask("step", "Step", Kind::Text, true)],
        ),
        own(
            "query.headers",
            "Use First Row as Headers",
            "Transform",
            vec![],
        ),
        own(
            "query.type",
            "Change Type",
            "Transform",
            vec![column(), ask("type", "Type", words(&kinds), true)],
        ),
        own(
            "query.replaceValues",
            "Replace Values",
            "Transform",
            vec![
                column(),
                ask("old", "Value to find", Kind::Text, false),
                ask("new", "Replace with", Kind::Text, false),
                ask("whole", "Match entire cell", Kind::Switch, false),
            ],
        ),
        own(
            "query.splitColumn",
            "Split Column",
            "Transform",
            vec![column(), ask("at", "Split at", Kind::Text, true)],
        ),
        own(
            "query.groupBy",
            "Group By",
            "Transform",
            vec![
                column(),
                ask("total", "Total", words(&steps::TOTALS), true),
                ask("of", "Of column", Kind::Text, false),
                ask("name", "New column name", Kind::Text, false),
            ],
        ),
        own(
            "query.removeColumns",
            "Remove Columns",
            "Columns and Rows",
            vec![column()],
        ),
        own(
            "query.renameColumn",
            "Rename Column",
            "Columns and Rows",
            vec![column(), ask("name", "New name", Kind::Text, true)],
        ),
        own(
            "query.filterRows",
            "Filter Rows",
            "Columns and Rows",
            vec![
                column(),
                ask("condition", "Condition", words(&steps::CONDITIONS), true),
                ask("value", "Value", Kind::Text, false),
            ],
        ),
        own(
            "query.sortRows",
            "Sort Rows",
            "Columns and Rows",
            vec![
                column(),
                ask("order", "Order", words(&["ascending", "descending"]), true),
            ],
        ),
        own(
            "query.removeDuplicates",
            "Remove Duplicate Rows",
            "Columns and Rows",
            vec![ask("column", "Column", Kind::Text, false)],
        ),
    ]
}

/// Whether a path leads to another computer.
fn far(path: &str) -> bool {
    path.starts_with("\\\\") || path.starts_with("//") || path.contains("://")
}

/// Reads a file for a query.
fn read(path: &str) -> std::result::Result<Vec<u8>, String> {
    if far(path) {
        return Err(FAR.into());
    }
    let about = std::fs::metadata(path).map_err(|_| {
        format!("the file {path} is not there. Use Change Source to say where it is")
    })?;
    if !about.is_file() {
        return Err(format!("{path} is not a file"));
    }
    if about.len() > LARGEST {
        return Err(format!("the file {path} is too large"));
    }
    std::fs::read(path).map_err(|e| format!("the file {path} cannot be read: {e}"))
}

/// A query in its workbook.
struct Found {
    name: String,
    /// The query as it is written.
    body: String,
    /// Its sheet, and its table there.
    at: (usize, usize),
}

/// The tables of queries: the sheet, the table, and the query.
fn tables(wb: &Workbook) -> Vec<(usize, usize, String)> {
    let mut names = None;
    let mut out = Vec::new();
    for (si, sheet) in wb.sheets.iter().enumerate() {
        for (ti, t) in sheet.tables.iter().enumerate() {
            if t.query_table.is_none() {
                continue;
            }
            let names = names.get_or_insert_with(|| place::connected(wb));
            if let Some(q) = place::connection_of(t).and_then(|id| names.get(&id)) {
                out.push((si, ti, q.clone()));
            }
        }
    }
    out
}

fn bodies(mashup: &Mashup) -> Vec<(String, String)> {
    let text = mashup.section();
    let all = m::section(&text).unwrap_or_default();
    (all.into_iter())
        .map(|n| (n.name, text[n.body].to_string()))
        .collect()
}

/// Puts another text in place of a query's.
fn rewrite(mashup: &mut Mashup, name: &str, body: &str) {
    let mut text = mashup.section();
    let all = m::section(&text).unwrap_or_default();
    if let Some(q) = all.into_iter().find(|n| n.name == name) {
        text.replace_range(q.body, body);
        mashup.set_section(&text);
    }
}

/// How the texts of the queries' files are written.
fn ways(mashup: &Mashup) -> Ways {
    match Ways::of(&mashup.language()) {
        Ways::Unknown if month_first() => Ways::American,
        Ways::Unknown => Ways::British,
        ways => ways,
    }
}

fn language() -> &'static str {
    if month_first() { "en-US" } else { "en-GB" }
}

/// What was read, in a line for people.
fn told(query: &str, data: &Table) -> String {
    let wrong = (data.rows.iter().flatten())
        .filter(|c| **c == Cell::Error)
        .count();
    let rows = data.rows.len();
    if wrong == 0 && rows == 1 {
        format!("{query}: 1 row")
    } else if wrong == 0 {
        format!("{query}: {rows} rows")
    } else {
        format!("{query}: {rows} rows. {wrong} values could not be read and are empty")
    }
}

/// Says in the workbook what the query gave.
fn tell(mashup: &mut Mashup, wb: &Workbook, query: &str, at: (usize, usize), data: &Table) {
    let body = bodies(mashup).into_iter().find(|(n, _)| n == query);
    let steps = body.map_or_else(Vec::new, |(_, b)| steps::names(&b));
    let names: Vec<Value> = data.names.iter().map(|n| json!(n)).collect();
    let table = (wb.sheet(at.0))
        .and_then(|s| s.tables.get(at.1))
        .map(|t| t.name.clone());
    let wrong = (data.rows.iter().flatten())
        .filter(|c| **c == Cell::Error)
        .count();
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6f0Z");
    let set = |v: String| Some(v);
    mashup.tell(
        query,
        &steps,
        &[
            ("IsPrivate", set("l0".into())),
            ("FillEnabled", set("l1".into())),
            ("FillObjectType", set("sTable".into())),
            ("FillToDataModelEnabled", set("l0".into())),
            ("BufferNextRefresh", set("l1".into())),
            ("ResultType", set("sTable".into())),
            ("NameUpdatedAfterFill", set("l0".into())),
            ("NavigationStepName", set("sNavigation".into())),
            ("FillTarget", set(format!("s{}", table.unwrap_or_default()))),
            ("FilledCompleteResultToWorksheet", set("l1".into())),
            ("AddedToDataModel", set("l0".into())),
            ("FillCount", set(format!("l{}", data.rows.len()))),
            ("FillErrorCode", set("sUnknown".into())),
            ("FillErrorCount", set(format!("l{wrong}"))),
            ("FillLastUpdated", set(format!("d{now}"))),
            ("FillColumnNames", set(format!("s{}", Value::Array(names)))),
            ("FillStatus", set("sComplete".into())),
            // Excel works these out itself.
            ("FillColumnTypes", None),
            ("RelationshipInfoContainer", None),
        ],
    );
}

/// A number a person typed, in any of the digits.
fn number(text: &str) -> Option<f64> {
    let t = typed::latin(text)?.trim().replace(',', "");
    let (t, less) = match t.strip_suffix('%') {
        Some(t) => (t.trim(), 100.0),
        None => (t.as_str(), 1.0),
    };
    Some(t.parse::<f64>().ok().filter(|n| n.is_finite())? / less)
}

/// A typed value as one of the kind the column holds.
fn value(data: &Table, column: &str, text: &str) -> Result<Cell> {
    let i = data.at(column).map_err(OfficeError)?;
    let like =
        (data.rows.iter()).find_map(|r| (r[i] != Cell::Null && r[i] != Cell::Error).then(|| &r[i]));
    let bad = |what: &str| OfficeError(format!("{text}: not {what}, which \"{column}\" holds"));
    if text.is_empty() {
        let blank = |r: &Vec<Cell>| matches!(&r[i], Cell::Text(t) if t.is_empty());
        return Ok(if data.rows.iter().any(blank) {
            Cell::Text("".into())
        } else {
            Cell::Null
        });
    }
    let day = || {
        let read = typed::read(text, month_first()).input;
        let (day, time) = read.split_once(' ').unwrap_or((&read, ""));
        let mut p = day.split('-').map(|p| p.parse::<i64>().ok());
        let (y, m, d) = (p.next()??, p.next()??, p.next()??);
        let serial = serial_from_ymd(DateSystem::D1900, y, m, d)?;
        Some((serial, clock(time).unwrap_or(0.0)))
    };
    Ok(match like {
        Some(Cell::Number(_)) => Cell::Number(number(text).ok_or_else(|| bad("a number"))?),
        Some(Cell::Date(_)) => Cell::Date(day().ok_or_else(|| bad("a date"))?.0),
        Some(Cell::DateTime(_)) => {
            let (d, t) = day().ok_or_else(|| bad("a date"))?;
            Cell::DateTime(d + t)
        }
        Some(Cell::Time(_)) => Cell::Time(clock(text).ok_or_else(|| bad("a time"))?),
        Some(Cell::Bool(_)) => match text.trim().to_lowercase().as_str() {
            "true" | "yes" | "نعم" => Cell::Bool(true),
            "false" | "no" | "لا" => Cell::Bool(false),
            _ => return Err(bad("true or false")),
        },
        _ => Cell::Text(text.into()),
    })
}

/// `10:30` or `10:30:15` as a part of a day.
fn clock(text: &str) -> Option<f64> {
    let text = typed::latin(text)?;
    let mut parts = text.trim().split(':').map(|p| p.parse::<u32>().ok());
    let (h, m) = (parts.next()??, parts.next()??);
    let s = parts.next().map_or(Some(0), |s| s)?;
    (h < 24 && m < 60 && s < 60).then(|| f64::from(h * 3600 + m * 60 + s) / 86_400.0)
}

/// The sign a text is split at: itself, or its name.
fn sign(text: &str) -> &str {
    match text.trim().to_lowercase().as_str() {
        "space" | "مسافة" => " ",
        "tab" => "\t",
        "comma" | "فاصلة" => ",",
        _ if text.trim().is_empty() => text,
        _ => text.trim(),
    }
}

/// The names of the pieces of a split column: `Name.1`, `Name.2`.
fn pieces(data: &Table, column: &str, n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in 1..=n {
        let mut name = format!("{column}.{i}");
        while data.names.contains(&name) || out.contains(&name) {
            name.push_str(".1");
        }
        out.push(name);
    }
    out
}

/// What a tool adds to a query.
#[derive(Default)]
struct Added {
    steps: Vec<steps::New>,
    /// Columns that go on under another name.
    renamed: Vec<(String, String)>,
    /// Whether the columns' types are guessed again after it.
    guess: Vec<String>,
}

fn said<'a>(told: &'a Value, key: &str) -> &'a str {
    told[key].as_str().unwrap_or_default()
}

impl Book {
    /// The table of a query the active cell is in, without looking for the
    /// query itself.
    pub(super) fn query_table_here(&self) -> Option<usize> {
        let (row, col) = self.cell();
        let at = CellRef::new(row, col);
        (self.sheet().tables.iter()).position(|t| t.query_table.is_some() && t.range.contains(at))
    }

    /// The queries of the workbook, in their order.
    pub fn queries(&self) -> Vec<Query> {
        let wb = self.wb();
        let Some((_, mashup)) = place::mashup(wb) else {
            return Vec::new();
        };
        let tables = tables(wb);
        (bodies(&mashup).into_iter())
            .map(|(name, body)| Query {
                steps: steps::names(&body),
                files: run::files(&body),
                table: (tables.iter())
                    .find(|(.., q)| *q == name)
                    .map(|(si, ti, _)| {
                        let s = &wb.sheets[*si];
                        (s.name.clone(), s.tables[*ti].range.a1())
                    }),
                name,
            })
            .collect()
    }

    /// The query whose table the active cell is in.
    pub fn query_here(&self) -> Option<Query> {
        self.query_table_here()?;
        let name = self.found().ok()?.name;
        self.queries().into_iter().find(|q| q.name == name)
    }

    /// Shows the table of a query, its first cell picked.
    pub fn pick_query(&mut self, name: &str) -> Result<()> {
        let at = (tables(self.wb()).into_iter()).find(|(.., q)| q == name);
        let (si, ti, _) =
            at.ok_or_else(|| OfficeError(format!("{name}: no such query on a sheet")))?;
        self.go_to(si);
        let start = self.wb().sheets[si].tables[ti].range.start;
        self.pick(start.row, start.col);
        Ok(())
    }

    /// The query the tools are for: that of the table the active cell is
    /// in, or the only one there is.
    fn found(&self) -> Result<Found> {
        let wb = self.wb();
        let all = tables(wb);
        let here = self.query_table_here().map(|t| (self.at(), t));
        let one = match here {
            Some(here) => all.iter().find(|(s, t, _)| (*s, *t) == here),
            None => all.first().filter(|_| all.len() == 1),
        };
        let (si, ti, name) = one.ok_or_else(|| error(NO_QUERY))?;
        let (_, mashup) = place::mashup(wb).ok_or_else(|| error(NOT_READ))?;
        let body = (bodies(&mashup).into_iter())
            .find(|(n, _)| n == name)
            .ok_or_else(|| error(NOT_READ))?
            .1;
        Ok(Found {
            name: name.clone(),
            body,
            at: (*si, *ti),
        })
    }

    /// Why one of the tools here cannot be used now; None for other tools.
    pub(super) fn query_off(&self, id: &str) -> Option<Option<String>> {
        let wb = self.wb();
        let some = || {
            (wb.sheets.iter())
                .flat_map(|s| &s.tables)
                .filter(|t| t.query_table.is_some())
        };
        if id == REFRESH_ALL {
            return some().next().is_some().then_some(None);
        }
        if !id.starts_with("query.") {
            return None;
        }
        if id == FROM_FILE {
            return Some(None);
        }
        let (si, only) = match self.query_table_here() {
            Some(_) => (self.at(), true),
            None => {
                let has = |s: &Arc<gridcraft_model::Sheet>| {
                    s.tables.iter().any(|t| t.query_table.is_some())
                };
                let si = wb.sheets.iter().position(has).unwrap_or(0);
                (si, some().count() == 1)
            }
        };
        if !only {
            return Some(Some(NO_QUERY.into()));
        }
        let locked = wb.sheets[si].protection.is_some();
        Some(locked.then(|| LOCKED.into()))
    }

    /// The columns of the query's table, as the query names them: those that
    /// are selected first.
    fn query_columns(&self) -> Vec<String> {
        let Ok(found) = self.found() else {
            return Vec::new();
        };
        let t = &self.wb().sheets[found.at.0].tables[found.at.1];
        let all = place::fields(t);
        let picked: Vec<String> = if self.at() == found.at.0 {
            let block = self.doc().selection.current();
            let inside = |i: usize| {
                let col = t.range.start.col + i as u32;
                (block.start.col..=block.end.col).contains(&col)
            };
            (all.iter().enumerate())
                .filter(|(i, _)| inside(*i))
                .filter_map(|(_, n)| n.clone())
                .collect()
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        if picked.len() > 1 {
            out.push(picked.join(", "));
        }
        out.extend(picked);
        for n in all.into_iter().flatten() {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    /// The columns a form names: one, or several between commas.
    fn named(&self, text: &str) -> Result<Vec<String>> {
        let found = self.found()?;
        let t = &self.wb().sheets[found.at.0].tables[found.at.1];
        let all: Vec<String> = place::fields(t).into_iter().flatten().collect();
        let mut out = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            // The longest name that fits: one may have a comma in it.
            let fits = |n: &&String| {
                (rest.strip_prefix(n.as_str()))
                    .is_some_and(|r| r.is_empty() || r.trim_start().starts_with([',', '،']))
            };
            let one = (all.iter().filter(fits).max_by_key(|n| n.len()))
                .ok_or_else(|| OfficeError(format!("{rest}: the query has no such column")))?;
            if !out.contains(one) {
                out.push(one.clone());
            }
            rest = rest[one.len()..]
                .trim_start()
                .trim_start_matches([',', '،'])
                .trim_start();
        }
        Ok(out)
    }

    fn one_column(&self, text: &str) -> Result<String> {
        let mut all = self.named(text)?;
        if all.len() > 1 {
            return Err(error("Give one column"));
        }
        all.pop().ok_or_else(|| error("Give one column"))
    }

    /// What can be given for an ask of the tools here.
    pub(super) fn query_choices(&self, id: &str, key: &str) -> Option<Vec<String>> {
        if !id.starts_with("query.") {
            return None;
        }
        Some(match key {
            "column" | "of" => {
                let mut all = self.query_columns();
                let several = matches!(
                    (id, key),
                    (
                        "query.removeColumns"
                            | "query.removeDuplicates"
                            | "query.groupBy"
                            | "query.replaceValues"
                            | "query.type",
                        "column"
                    )
                );
                if !several
                    && all
                        .first()
                        .is_some_and(|n| self.named(n).is_ok_and(|n| n.len() > 1))
                {
                    all.remove(0);
                }
                all
            }
            "step" => {
                let mut all = self
                    .found()
                    .map_or_else(|_| Vec::new(), |f| steps::names(&f.body));
                // The first one reads the file.
                all.reverse();
                all.pop();
                all
            }
            _ => Vec::new(),
        })
    }

    /// What a form starts from.
    pub(super) fn query_now(&self, id: &str, key: &str) -> Option<String> {
        match (id, key) {
            ("query.rename", "name") => self.found().ok().map(|f| f.name),
            _ => None,
        }
    }

    /// The files a tool would have a query read that the person has not said
    /// yes to: the app asks, then calls [`Book::allow_files`].
    pub fn files_to_ask(&self, id: &str) -> Vec<String> {
        let none = Vec::new();
        let bodies: Vec<String> = match id {
            REFRESH_ALL => {
                let on: Vec<String> = tables(self.wb()).into_iter().map(|t| t.2).collect();
                (self.queries_as_written().into_iter())
                    .filter(|(n, _)| on.contains(n))
                    .map(|(_, b)| b)
                    .collect()
            }
            FROM_FILE | "query.rename" | "query.delete" | "query.changeSource" => return none,
            id if id.starts_with("query.") => {
                self.found().map_or_else(|_| Vec::new(), |f| vec![f.body])
            }
            _ => return none,
        };
        let mut out: Vec<String> = Vec::new();
        for path in bodies.iter().flat_map(|b| run::files(b)) {
            // One on another computer is refused, not asked about.
            if !self.allowed.contains(&path) && !out.contains(&path) && !far(&path) {
                out.push(path);
            }
        }
        out
    }

    /// Lets queries read these files while the workbook is open.
    pub fn allow_files(&mut self, files: &[String]) {
        self.allowed.extend(files.iter().cloned());
    }

    fn queries_as_written(&self) -> Vec<(String, String)> {
        place::mashup(self.wb()).map_or_else(Vec::new, |(_, m)| bodies(&m))
    }

    /// Does a query, or what leads to one of its steps.
    pub(super) fn do_query(&self, body: &str, upto: Option<&str>, ways: Ways) -> Result<Table> {
        let read = |path: &str| {
            if far(path) {
                Err(FAR.to_string())
            } else if self.allowed.contains(path) {
                read(path)
            } else {
                Err(format!("{NOT_ALLOWED}: {path}"))
            }
        };
        run::run(body, upto, ways, &read).map_err(|stop| OfficeError(stop.to_string()))
    }

    /// Does what the tools here name. None for any other tool.
    pub(super) fn use_query(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        if id == REFRESH_ALL {
            return self.refresh_queries();
        }
        if !id.starts_with("query.") {
            return None;
        }
        if let Some(Some(why)) = self.query_off(id) {
            return Some(Err(OfficeError(why)));
        }
        Some(match id {
            FROM_FILE => self.add_query(told),
            REFRESH => self.found().and_then(|f| {
                let body = f.body.clone();
                self.put(f, &body, &[], "Refresh Query")
            }),
            "query.changeSource" => self.change_source(said(told, "path")),
            "query.rename" => self.rename_query(said(told, "name")),
            "query.delete" => self.delete_query(),
            "query.removeStep" => self.found().and_then(|f| {
                let body = steps::remove(&f.body, said(told, "step")).map_err(OfficeError)?;
                self.put(f, &body, &[], "Remove Step")
            }),
            id => self.add_steps(id, told),
        })
    }

    /// All queries that are on a sheet, before the PivotTables. None when
    /// there is no query, and the engine does it alone.
    fn refresh_queries(&mut self) -> Option<Result<String>> {
        let all = tables(self.wb());
        if all.is_empty() {
            return None;
        }
        let written = self.queries_as_written();
        let (mut done, mut failed) = (Vec::new(), Vec::new());
        for (si, ti, name) in all {
            let one = match written.iter().find(|(n, _)| *n == name) {
                _ if self.wb().sheets[si].protection.is_some() => Err(error(LOCKED)),
                Some((_, body)) => {
                    let found = Found {
                        name: name.clone(),
                        body: body.clone(),
                        at: (si, ti),
                    };
                    self.put(found, body, &[], "Refresh All")
                }
                None => Err(error(NOT_READ)),
            };
            match one {
                Ok(told) => done.push(told),
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        if self.wb().sheets.iter().any(|s| !s.pivots.is_empty())
            && let Err(e) = self.run(REFRESH_ALL, json!({}))
        {
            failed.push(e.to_string());
        }
        if failed.is_empty() {
            return Some(Ok(done.join("\n")));
        }
        failed.extend(done);
        Some(Err(OfficeError(failed.join("\n"))))
    }

    /// Writes a query anew, does it, and brings its table up to date. On an
    /// error nothing has changed.
    fn put(
        &mut self,
        found: Found,
        body: &str,
        renamed: &[(String, String)],
        label: &str,
    ) -> Result<String> {
        let (_, mut mashup) = place::mashup(self.wb()).ok_or_else(|| error(NOT_READ))?;
        let data = self.do_query(body, None, ways(&mashup))?;
        rewrite(&mut mashup, &found.name, body);
        let (si, ti) = found.at;
        self.grouped(label, |s| {
            place::update(s, si, ti, &data, renamed)?;
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            tell(&mut mashup, wb, &found.name, found.at, &data);
            place::keep_mashup(wb, &mashup)
        })?;
        Ok(told(&found.name, &data))
    }

    fn grouped<T>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Session) -> std::result::Result<T, gridcraft_engine::EngineError>,
    ) -> Result<T> {
        let done = self.s.grouped(label, f);
        self.s.take_ui_requests();
        done.map_err(fail).map_err(crate::tools::plainly)
    }

    fn add_query(&mut self, told_of: &Value) -> Result<String> {
        let path = full(said(told_of, "path"));
        if far(&path) {
            return Err(error(FAR));
        }
        let bytes = read(&path).map_err(OfficeError)?;
        let file = std::path::Path::new(&path);
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        let mut mashup = match place::mashup(self.wb()) {
            Some((_, m)) => m,
            None => Mashup::new(language()),
        };
        // The file was picked by the person just now.
        self.allow_files(std::slice::from_ref(&path));
        let read_as = m::written_text(&path);
        let plain = super::plain::is_plain(&path) && !bytes.starts_with(b"PK\x03\x04");
        let mut all: Vec<(String, String)> = Vec::new();
        let mut wanted = stem.to_string();
        if plain {
            all.push(("Source".into(), csv_source(&bytes, &read_as)?));
        } else {
            let parts = query_data::parts_of(&path, &bytes).map_err(OfficeError)?;
            let part = said(told_of, "part").trim();
            let filled = |p: &&run::Part| !p.data.rows.is_empty();
            let one = if part.is_empty() {
                // A table says where the data is; else the first sheet that
                // holds something.
                (parts.iter().find(|p| p.kind == "Table"))
                    .or_else(|| parts.iter().find(filled))
                    .ok_or_else(|| error("The file has nothing in it"))?
            } else {
                (parts
                    .iter()
                    .find(|p| p.name.to_lowercase() == part.to_lowercase()))
                .ok_or_else(|| {
                    let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
                    OfficeError(format!(
                        "{part}: not in the file. It has: {}",
                        names.join(", ")
                    ))
                })?
            };
            wanted.clone_from(&one.name);
            let source = format!("Excel.Workbook(File.Contents({read_as}), null, true)");
            all.push(("Source".into(), source));
            let name = m::written_text(&one.name);
            all.push((
                format!("{}_{}", one.name, one.kind),
                format!("Source{{[Item={name},Kind=\"{}\"]}}[Data]", one.kind),
            ));
        }
        let name = said(told_of, "name").trim();
        let name = if name.is_empty() { &wanted } else { name };
        let query = free_query(&mashup, name);
        let ways = ways(&mashup);
        let first = self.do_query(&steps::whole(&all), None, ways)?;
        let mut body = steps::whole(&all);
        let sheet = all.len() == 1 || all[1].1.contains("Kind=\"Sheet\"");
        if sheet && query_data::has_headers(&first) {
            let step = ("Promoted Headers", promote());
            body = steps::add(&body, &step).map_err(OfficeError)?;
        }
        body = self.guessed(&body, ways, None)?;
        let data = self.do_query(&body, None, ways)?;
        let mut text = mashup.section();
        if !text.ends_with('\n') {
            text.push_str("\r\n");
        }
        text.push_str(&format!("\r\nshared {} = {body};", m::written_name(&query)));
        mashup.set_section(&text);
        let si = self.grouped("Get Data from a File", |s| {
            let si = place::new_table(s, &query, &data)?;
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            tell(&mut mashup, wb, &query, (si, 0), &data);
            place::keep_mashup(wb, &mashup)?;
            Ok(si)
        })?;
        self.go_to(si);
        self.pick(0, 0);
        Ok(told(&query, &data))
    }

    /// The query with a step that gives its columns (or only `of` them) the
    /// types their values have, if any is more than text.
    fn guessed(&self, body: &str, ways: Ways, of: Option<&[String]>) -> Result<String> {
        let data = self.do_query(body, None, ways)?;
        let first = match ways {
            Ways::American => true,
            Ways::Unknown => month_first(),
            _ => false,
        };
        let (mut kinds, language) = query_data::guess_columns(&data, first);
        kinds.retain(|(n, _)| of.is_none_or(|of| of.contains(n)));
        if kinds.iter().all(|(_, k)| *k == Holds::Any) {
            return Ok(body.into());
        }
        steps::add(body, &steps::types(&kinds, language)).map_err(OfficeError)
    }

    /// A tool that adds a step to the query.
    fn add_steps(&mut self, id: &str, told: &Value) -> Result<String> {
        let found = self.found()?;
        let (_, mashup) = place::mashup(self.wb()).ok_or_else(|| error(NOT_READ))?;
        let ways = ways(&mashup);
        let now = self.do_query(&found.body, None, ways)?;
        let added = self.steps_of(id, told, &now)?;
        let mut body = found.body.clone();
        for step in &added.steps {
            body = steps::add(&body, step).map_err(OfficeError)?;
        }
        if id == "query.headers" {
            body = self.guessed(&body, ways, None)?;
        } else if !added.guess.is_empty() {
            body = self.guessed(&body, ways, Some(&added.guess))?;
        }
        let mut renamed = added.renamed;
        if id == "query.headers" {
            let after = self.do_query(&body, None, ways)?;
            renamed = now.names.iter().cloned().zip(after.names).collect();
        }
        let tool = tools().into_iter().find(|t| t.id == id);
        self.put(found, &body, &renamed, tool.map_or("Query", |t| t.label))
    }

    fn steps_of(&self, id: &str, told: &Value, now: &Table) -> Result<Added> {
        let column = said(told, "column");
        let one = |step| Added {
            steps: vec![step],
            ..Added::default()
        };
        Ok(match id {
            "query.headers" => {
                if now.rows.is_empty() {
                    return Err(error("The query gives no rows"));
                }
                one(("Promoted Headers", promote()))
            }
            "query.type" => {
                let to = KINDS.iter().find(|(w, _)| *w == said(told, "type"));
                let to = to.ok_or_else(|| error("Give a type"))?.1;
                let all: Vec<_> = self.named(column)?.into_iter().map(|n| (n, to)).collect();
                one(steps::types(&all, Some(language())))
            }
            "query.removeColumns" => {
                let all = self.named(column)?;
                if all.len() >= now.names.len() {
                    return Err(error("One column must stay"));
                }
                one((
                    "Removed Columns",
                    format!("Table.RemoveColumns({{}},{})", steps::listed(&all)),
                ))
            }
            "query.renameColumn" => {
                let (old, new) = (self.one_column(column)?, said(told, "name").trim());
                if now.names.iter().any(|n| n == new) {
                    return Err(OfficeError(format!(
                        "{new}: there is already a column with this name"
                    )));
                }
                let does = format!(
                    "Table.RenameColumns({{}},{{{{{}, {}}}}})",
                    m::written_text(&old),
                    m::written_text(new)
                );
                Added {
                    renamed: vec![(old, new.into())],
                    ..one(("Renamed Columns", does))
                }
            }
            "query.filterRows" => {
                let (column, how) = (self.one_column(column)?, said(told, "condition"));
                let given = said(told, "value");
                let text = matches!(
                    how,
                    "contains" | "doesNotContain" | "beginsWith" | "endsWith"
                );
                let i = now.at(&column).map_err(OfficeError)?;
                let words = |r: &Vec<Cell>| matches!(r[i], Cell::Text(_) | Cell::Null);
                let with = if text {
                    if !now.rows.iter().all(words) {
                        return Err(OfficeError(format!(
                            "\"{column}\" does not hold text. Change its type to text first"
                        )));
                    }
                    Cell::Text(given.into())
                } else {
                    value(now, &column, given)?
                };
                one(steps::filter(&column, how, &with))
            }
            "query.sortRows" => {
                let column = self.one_column(column)?;
                one(steps::sort(&column, said(told, "order") == "descending"))
            }
            "query.removeDuplicates" => {
                let of = match &self.named(column)?[..] {
                    [] => String::new(),
                    some => format!(", {}", steps::listed(some)),
                };
                one(("Removed Duplicates", format!("Table.Distinct({{}}{of})")))
            }
            "query.replaceValues" => {
                let all = self.named(column)?;
                let (old, new) = (said(told, "old"), said(told, "new"));
                let first = all.first().ok_or_else(|| error("Give one column"))?;
                let old = value(now, first, old)?;
                let text = matches!(&old, Cell::Text(t) if !t.is_empty());
                let whole = told["whole"].as_bool().unwrap_or(false) || !text;
                let new = match new {
                    "" if !whole => Cell::Text("".into()),
                    "" => Cell::Null,
                    new if text => Cell::Text(new.into()),
                    new => value(now, first, new)?,
                };
                one(steps::replace(&all, &old, &new, whole))
            }
            "query.splitColumn" => {
                let column = self.one_column(column)?;
                let at = sign(said(told, "at"));
                let n = run::most_pieces(now, &column, at).map_err(OfficeError)?;
                if n < 2 {
                    return Err(OfficeError(format!(
                        "\"{at}\" is in no text of this column"
                    )));
                }
                let into = pieces(now, &column, n);
                Added {
                    guess: into.clone(),
                    ..one(steps::split(&column, at, &into))
                }
            }
            "query.groupBy" => {
                let by = self.named(column)?;
                let (total, of) = (said(told, "total"), said(told, "of"));
                let of = if total == "count" {
                    None
                } else if of.is_empty() {
                    return Err(error("Say which column the total is of"));
                } else {
                    let of = self.one_column(of)?;
                    let i = now.at(&of).map_err(OfficeError)?;
                    Some((of, now.holds[i]))
                };
                let name = match (said(told, "name").trim(), &of) {
                    ("", None) => "Count".to_string(),
                    ("", Some((of, _))) => {
                        let mut t = total.to_string();
                        t[..1].make_ascii_uppercase();
                        format!("{t} of {of}")
                    }
                    (name, _) => name.into(),
                };
                if by.contains(&name) {
                    return Err(OfficeError(format!(
                        "{name}: there is already a column with this name"
                    )));
                }
                let of = of.as_ref().map(|(n, h)| (n.as_str(), *h));
                one(steps::group(&by, &name, total, of))
            }
            _ => return Err(error("There is no such tool")),
        })
    }

    fn change_source(&mut self, path: &str) -> Result<String> {
        let found = self.found()?;
        let path = full(path);
        if far(&path) {
            return Err(error(FAR));
        }
        let files = run::files(&found.body);
        let [from] = &files[..] else {
            return Err(error("The query does not read one file"));
        };
        let body = steps::other_file(&found.body, from, &path).map_err(OfficeError)?;
        self.allow_files(std::slice::from_ref(&path));
        self.put(found, &body, &[], "Change Source")
    }

    fn rename_query(&mut self, name: &str) -> Result<String> {
        let found = self.found()?;
        let (_, mut mashup) = place::mashup(self.wb()).ok_or_else(|| error(NOT_READ))?;
        let name = name.trim();
        if name.is_empty() || name == found.name {
            return Ok(String::new());
        }
        if clean(name) != name || name.chars().count() > 80 {
            return Err(OfficeError(format!(
                "{name}: a query cannot have this name"
            )));
        }
        if bodies(&mashup)
            .iter()
            .any(|(n, _)| n.to_lowercase() == name.to_lowercase() && *n != found.name)
        {
            return Err(OfficeError(format!(
                "{name}: there is already a query with this name"
            )));
        }
        let text = renamed(&mashup.section(), &found.name, name).map_err(OfficeError)?;
        mashup.set_section(&text);
        mashup.rename(&found.name, name);
        self.grouped("Rename Query", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            place::reconnect(wb, &found.name, Some(name));
            place::keep_mashup(wb, &mashup)
        })?;
        Ok(String::new())
    }

    /// Takes a query away; what it gave stays, as a table like any other.
    fn delete_query(&mut self) -> Result<String> {
        let found = self.found()?;
        let (_, mut mashup) = place::mashup(self.wb()).ok_or_else(|| error(NOT_READ))?;
        let mut text = mashup.section();
        let all = m::section(&text).map_err(OfficeError)?;
        if let Some(q) = all.into_iter().find(|n| n.name == found.name) {
            let end = text[q.all.end..]
                .find(';')
                .map_or(text.len(), |i| q.all.end + i + 1);
            let start = text[..q.all.start].trim_end().len();
            text.replace_range(start..end, "");
        }
        mashup.set_section(&text);
        mashup.forget(&found.name);
        let (si, ti) = found.at;
        self.grouped("Delete Query", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            place::reconnect(wb, &found.name, None);
            place::untie(wb, si, ti).ok_or_else(|| other(NO_QUERY))?;
            place::keep_mashup(wb, &mashup)
        })?;
        Ok("The query is gone. Its table stays, and does not refresh any more".into())
    }
}

fn promote() -> String {
    "Table.PromoteHeaders({}, [PromoteAllScalars=true])".into()
}

/// The whole path of a file, from the root.
fn full(path: &str) -> String {
    let whole = std::path::absolute(path).map(|p| p.to_string_lossy().into_owned());
    whole.unwrap_or_else(|_| path.into())
}

/// A name without what the language or Excel cannot have in one.
fn clean(name: &str) -> String {
    let ok = |c: char| !c.is_control() && !matches!(c, '"' | '.');
    let kept: String = name.chars().map(|c| if ok(c) { c } else { ' ' }).collect();
    kept.trim().to_string()
}

/// A name for a new query.
fn free_query(mashup: &Mashup, name: &str) -> String {
    let taken: Vec<String> = bodies(mashup)
        .iter()
        .map(|(n, _)| n.to_lowercase())
        .collect();
    let base: String = clean(name).chars().take(70).collect();
    let base = if base.is_empty() {
        "Query".into()
    } else {
        base
    };
    if !taken.contains(&base.to_lowercase()) {
        return base;
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|n| !taken.contains(&n.to_lowercase()))
        .unwrap_or(base)
}

/// The queries with one of them renamed, where it is made and where others
/// name it.
fn renamed(text: &str, from: &str, to: &str) -> std::result::Result<String, String> {
    let queries = m::section(text)?;
    let mut places = Vec::new();
    for q in &queries {
        if q.name == from {
            places.push(q.name_at.clone());
            continue;
        }
        // A step of that name hides the query.
        if steps::names(&text[q.body.clone()])
            .iter()
            .any(|s| s == from)
        {
            continue;
        }
        let all = m::tokens(&text[q.body.clone()])?;
        for (i, t) in all.iter().enumerate() {
            let column = i > 0 && all[i - 1].tok == m::Tok::Sign("[");
            if matches!(&t.tok, m::Tok::Word(w) | m::Tok::Quoted(w) if w == from) && !column {
                places.push(q.body.start + t.at.start..q.body.start + t.at.end);
            }
        }
    }
    let mut out = text.to_string();
    for r in places.into_iter().rev() {
        out.replace_range(r, &m::written_name(to));
    }
    Ok(out)
}

/// How a CSV file is read: its sign between the fields, its columns, and
/// the letters it is written in.
fn csv_source(bytes: &[u8], path: &str) -> Result<String> {
    let text = hc_core::text::decode(bytes);
    let mut best = (',', 1);
    for sign in [',', ';', '\t', '|'] {
        let start: String = text.chars().take(200_000).collect();
        let rows = run::fields(&start, sign, true);
        // The last one may be cut.
        let some = &rows[..rows.len().saturating_sub(1).clamp(rows.len().min(1), 200)];
        let Some(width) = some.first().map(Vec::len) else {
            continue;
        };
        let same = some.iter().filter(|r| r.len() == width).count();
        if width > best.1 && same * 10 >= some.len() * 9 {
            best = (sign, width);
        }
    }
    let rows = run::fields(&text, best.0, true);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 || rows.is_empty() {
        return Err(error("The file has nothing in it"));
    }
    if columns > super::COLS as usize {
        return Err(error("The file has more columns than a sheet holds"));
    }
    let letters = match bytes {
        [0xFF, 0xFE, ..] => 1200,
        [0xFE, 0xFF, ..] => 1201,
        _ if std::str::from_utf8(bytes).is_ok() => 65001,
        // Arabic Windows, or the western one.
        _ if text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)) => 1256,
        _ => 1252,
    };
    let sign = match best.0 {
        '\t' => "#(tab)".to_string(),
        c => c.to_string(),
    };
    Ok(format!(
        "Csv.Document(File.Contents({path}),[Delimiter=\"{sign}\", Columns={columns}, Encoding={letters}, QuoteStyle=QuoteStyle.Csv])"
    ))
}
