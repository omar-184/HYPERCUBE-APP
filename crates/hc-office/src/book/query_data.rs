//! What queries read: the sheets and tables of an Excel file, and what the
//! columns of a file hold.

use std::sync::Arc;

use gridcraft_core::date::DateSystem;
use gridcraft_core::{CellRef, RangeRef, Value as Held};
use gridcraft_engine::display;
use gridcraft_model::{Sheet, Workbook};

use super::Book;
use super::typed::{self, Field, Order};
use crate::query::run::{Cell, Holds, Part, Table};

/// Days between the two ways Excel counts them from.
pub(super) const TO_1904: f64 = 1462.0;

/// The most cells read of one sheet.
const MOST: u64 = 20_000_000;

/// The sheets and tables of a workbook, as `Excel.Workbook` gives them.
pub(crate) fn parts_of(path: &str, bytes: &[u8]) -> Result<Vec<Part>, String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let book = Book::open(name, bytes, None).map_err(|e| e.to_string())?;
    let wb = book.wb();
    let mut out = Vec::new();
    for sheet in &wb.sheets {
        let used = sheet.used_range();
        let rows = used.map_or(Ok(Vec::new()), |r| read(wb, sheet, r))?;
        let width = used.map_or(0, |r| r.width() as usize);
        out.push(Part {
            name: sheet.name.clone(),
            kind: "Sheet",
            data: Arc::new(Table {
                names: (1..=width).map(|i| format!("Column{i}")).collect(),
                holds: vec![Holds::Any; width],
                rows,
            }),
        });
    }
    for sheet in &wb.sheets {
        for t in &sheet.tables {
            let rows = (t.data_range()).map_or(Ok(Vec::new()), |r| read(wb, sheet, r))?;
            out.push(Part {
                name: t.name.clone(),
                kind: "Table",
                data: Arc::new(Table {
                    names: t.columns.iter().map(|c| c.name.clone()).collect(),
                    holds: vec![Holds::Any; t.columns.len()],
                    rows,
                }),
            });
        }
    }
    Ok(out)
}

fn read(wb: &Workbook, sheet: &Sheet, r: RangeRef) -> Result<Vec<Vec<Cell>>, String> {
    if u64::from(r.width()) * u64::from(r.height()) > MOST {
        return Err(format!("\"{}\" is too large to read", sheet.name));
    }
    let mut kinds = std::collections::HashMap::new();
    let mut cell = |c: CellRef| match sheet.value(c) {
        Held::Empty => Cell::Null,
        Held::Bool(b) => Cell::Bool(b),
        Held::Text(t) => Cell::Text(t),
        Held::Number(n) => {
            let dated = *kinds.entry(sheet.style_id(c)).or_insert_with_key(|s| {
                display::number_format(wb.styles.get(*s).num_fmt.as_str()).is_date()
            });
            let more = if wb.date_system == DateSystem::D1904 {
                TO_1904
            } else {
                0.0
            };
            // Excel gives every date with its time.
            if dated {
                Cell::DateTime(n + more)
            } else {
                Cell::Number(n)
            }
        }
        _ => Cell::Error,
    };
    let row = |row| {
        (r.start.col..=r.end.col)
            .map(|col| cell(CellRef::new(row, col)))
            .collect()
    };
    Ok((r.start.row..=r.end.row).map(row).collect())
}

/// A date with its time after it: `3/4/2026 10:30`.
fn with_time(t: &str) -> Option<&str> {
    let (day, time) = t.split_once([' ', 'T'])?;
    let mut parts = time.split(':');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| matches!(p.len(), 1 | 2) && p.bytes().all(|b| b.is_ascii_digit()))
    };
    (ok(parts.next()) && ok(parts.next()) && parts.next().is_none_or(|s| ok(Some(s))))
        .then_some(day)
}

/// What the texts of a column are, when all are of one kind; and whether
/// the day or the month is first in its dates.
fn texts(all: &[&str], month_first: bool) -> (Holds, Option<Order>) {
    let days = all.iter().map(|t| with_time(t).unwrap_or(t));
    let order = typed::order(days, month_first);
    let mut kind: Option<Holds> = None;
    let mut ordered = None;
    for t in all {
        let (day, timed) = with_time(t).map_or((*t, false), |d| (d, true));
        let one = match typed::field(day, order) {
            Some(Field::Number(..)) if timed => return (Holds::Text, None),
            Some(Field::Number(n, code)) if code.ends_with('%') => {
                let _ = n;
                Holds::Percent
            }
            Some(Field::Number(n, _)) if n.fract() == 0.0 && !t.contains('.') => Holds::Whole,
            Some(Field::Number(..)) => Holds::Number,
            Some(Field::Bool(_)) => Holds::Logical,
            Some(Field::Date(..)) => {
                if day.contains('/') {
                    ordered = Some(order);
                }
                if timed { Holds::DateTime } else { Holds::Date }
            }
            None => return (Holds::Text, None),
        };
        kind = Some(match (kind, one) {
            (None, k) => k,
            (Some(a), b) if a == b => a,
            (Some(Holds::Whole | Holds::Number), Holds::Whole | Holds::Number) => Holds::Number,
            (Some(Holds::Date | Holds::DateTime), Holds::Date | Holds::DateTime) => Holds::DateTime,
            _ => return (Holds::Text, None),
        });
    }
    (kind.unwrap_or(Holds::Text), ordered)
}

/// The kinds the columns of a table hold, by what is in them; and the
/// language its texts are in, when that matters.
pub(super) fn guess_columns(
    t: &Table,
    month_first: bool,
) -> (Vec<(String, Holds)>, Option<&'static str>) {
    let mut language = None;
    let mut written = false;
    let mut out = Vec::new();
    for (i, name) in t.names.iter().enumerate() {
        let mut all = Vec::new();
        let mut kinds: Vec<Holds> = Vec::new();
        let mut add = |k| {
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        };
        for row in &t.rows {
            match &row[i] {
                Cell::Null | Cell::Error => {}
                Cell::Text(t) if t.trim().is_empty() => add(Holds::Text),
                Cell::Text(t) => {
                    add(Holds::Text);
                    all.push(&**t);
                }
                Cell::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => add(Holds::Whole),
                Cell::Number(_) => add(Holds::Number),
                Cell::Bool(_) => add(Holds::Logical),
                Cell::Date(_) => add(Holds::Date),
                Cell::DateTime(n) if n.fract() == 0.0 => add(Holds::Date),
                Cell::DateTime(_) => add(Holds::DateTime),
                Cell::Time(_) => add(Holds::Time),
            }
        }
        let has = |k| kinds.contains(&k);
        let holds = match &kinds[..] {
            [] => Holds::Any,
            [Holds::Text] => {
                let (holds, order) = texts(&all, month_first);
                let own = order.map(|o| match o {
                    Order::MonthFirst => "en-US",
                    _ => "en-GB",
                });
                written |= holds != Holds::Text;
                match (own, language) {
                    // One step reads all dates one way: a column of the
                    // other way stays as it is written.
                    (Some(a), Some(b)) if a != b => Holds::Text,
                    (Some(a), _) => {
                        language = Some(a);
                        holds
                    }
                    _ => holds,
                }
            }
            [one] => *one,
            [_, _] if has(Holds::Whole) && has(Holds::Number) => Holds::Number,
            [_, _] if has(Holds::Date) && has(Holds::DateTime) => Holds::DateTime,
            _ => Holds::Any,
        };
        out.push((name.clone(), holds));
    }
    let own = if month_first { "en-US" } else { "en-GB" };
    (out, language.or(written.then_some(own)))
}

/// Whether the first row reads as the names of the columns: a different text
/// in each, none of them a number or a date.
pub(super) fn has_headers(t: &Table) -> bool {
    let Some(first) = t.rows.first().filter(|_| t.rows.len() > 1) else {
        return false;
    };
    let mut seen = std::collections::HashSet::new();
    first.iter().all(|c| match c {
        Cell::Text(t) => {
            let t = t.trim();
            !t.is_empty()
                && typed::field(t, Order::DayFirst).is_none()
                && seen.insert(t.to_lowercase())
        }
        _ => false,
    })
}
