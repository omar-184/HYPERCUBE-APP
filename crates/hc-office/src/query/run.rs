//! Does the steps of a query.
//!
//! What is known: reading CSV and Excel files, first row as headers, types,
//! removing, choosing and renaming columns, filtering, sorting, removing
//! duplicates, replacing values, splitting a column, and grouping with
//! totals. Results are those of Excel: text is compared letter by letter,
//! capitals apart, and empty values come first when sorted.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gridcraft_core::DateSystem;
use gridcraft_core::date::{datetime_from_serial, serial_from_ymd};

use super::m::{self, Expr};

type Told<T> = Result<T, String>;

/// A value of a table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cell {
    Null,
    Bool(bool),
    Number(f64),
    Text(Arc<str>),
    /// A day, as Excel counts them; a day with its time; a time alone.
    Date(f64),
    DateTime(f64),
    Time(f64),
    /// What was there could not be made what it should be.
    Error,
}

/// What a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holds {
    Any,
    Text,
    Number,
    Whole,
    Money,
    Percent,
    Date,
    DateTime,
    Time,
    Logical,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Table {
    pub names: Vec<String>,
    pub holds: Vec<Holds>,
    pub rows: Vec<Vec<Cell>>,
}

/// A sheet or a table of an Excel file.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub name: String,
    /// `Sheet` or `Table`.
    pub kind: &'static str,
    pub data: Arc<Table>,
}

/// How numbers and dates are written where the query was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ways {
    American,
    British,
    /// Another English one with the day first.
    DayFirst,
    Unknown,
}

impl Ways {
    pub fn of(language: &str) -> Self {
        match language.to_lowercase().as_str() {
            "en-us" => Ways::American,
            "en-gb" => Ways::British,
            "en-au" | "en-ie" | "en-nz" | "en-in" => Ways::DayFirst,
            _ => Ways::Unknown,
        }
    }
}

/// Where a query stopped, and why.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stop {
    pub step: Option<String>,
    pub why: String,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.step {
            Some(step) => write!(f, "The step \"{step}\" cannot be done here: {}", self.why),
            None => write!(f, "The query cannot be done here: {}", self.why),
        }
    }
}

/// Reads a file for a query: its bytes.
pub(crate) type Read<'a> = &'a dyn Fn(&str) -> Told<Vec<u8>>;

/// The most steps done: Excel's own queries have a few dozen at most.
const MOST_STEPS: usize = 300;

/// The files a query reads, as it names them.
pub(crate) fn files(src: &str) -> Vec<String> {
    let Ok(all) = m::tokens(src) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for t in all.windows(3) {
        if let [
            m::Token {
                tok: m::Tok::Word(w),
                ..
            },
            _,
            m::Token {
                tok: m::Tok::Text(path),
                ..
            },
        ] = t
            && w == "File.Contents"
            && !out.contains(path)
        {
            out.push(path.clone());
        }
    }
    out
}

/// Does a query, or only what leads to the step `upto`.
pub(crate) fn run(src: &str, upto: Option<&str>, ways: Ways, read: Read) -> Result<Table, Stop> {
    let stop = |why: String| Stop { step: None, why };
    let steps = m::steps(src).map_err(stop)?;
    let (names, result) = match &steps {
        Some(s) => (
            (s.steps.iter())
                .map(|n| (n.name.clone(), m::expression(&src[n.body.clone()])))
                .collect(),
            s.result.0.clone(),
        ),
        None => (
            vec![("Source".to_string(), m::expression(src))],
            "Source".to_string(),
        ),
    };
    if names.len() > MOST_STEPS {
        return Err(stop("it has too many steps".into()));
    }
    let run = Run {
        done: RefCell::new(vec![Done::Not; names.len()]),
        stopped: RefCell::new(None),
        steps: names,
        ways,
        read,
    };
    let wanted = upto.unwrap_or(&result);
    let done = run.name(wanted).and_then(|v| match v {
        V::Table(t) => Ok(Arc::unwrap_or_clone(t)),
        _ => Err("its result is not a table".into()),
    });
    done.map_err(|why| {
        let first = run.stopped.borrow_mut().take();
        first.unwrap_or(Stop { step: None, why })
    })
}

#[derive(Clone)]
enum Done {
    Not,
    Now,
    Yes(V),
}

struct Run<'a> {
    steps: Vec<(String, Told<Expr>)>,
    done: RefCell<Vec<Done>>,
    /// The first step that could not be done.
    stopped: RefCell<Option<Stop>>,
    ways: Ways,
    read: Read<'a>,
}

#[derive(Debug, Clone)]
enum V {
    Cell(Cell),
    List(Vec<V>),
    Record(Vec<(String, V)>),
    Table(Arc<Table>),
    /// The bytes of a file.
    File(Arc<[u8]>, String),
    Parts(Arc<Vec<Part>>),
    Holds(Holds),
    Each(Expr),
    /// A word of the language that stands for itself: `Order.Ascending`.
    Word(String),
    /// How a text is split: at these, from the end, minding quotes.
    Split(Vec<String>, How, bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Everywhere,
    First,
    Last,
}

/// What `each` is done for.
enum It<'a> {
    Row(&'a Table, &'a [Cell]),
    Group(&'a Arc<Table>),
}

fn text(t: &str) -> Cell {
    Cell::Text(t.into())
}

fn missing(name: &str) -> String {
    format!("there is no column \"{name}\"")
}

fn mixed() -> String {
    "values of different kinds are compared".into()
}

impl Table {
    pub fn at(&self, name: &str) -> Told<usize> {
        (self.names.iter().position(|n| n == name)).ok_or_else(|| missing(name))
    }
}

impl V {
    fn table(self) -> Told<Arc<Table>> {
        match self {
            V::Table(t) => Ok(t),
            _ => Err("a table is needed".into()),
        }
    }

    fn text(&self) -> Told<String> {
        match self {
            V::Cell(Cell::Text(t)) => Ok(t.to_string()),
            _ => Err("a text is needed".into()),
        }
    }

    fn word(&self) -> Option<&str> {
        match self {
            V::Word(w) => Some(w),
            _ => None,
        }
    }

    fn is_null(&self) -> bool {
        matches!(self, V::Cell(Cell::Null))
    }

    /// Names of columns: one, or a list of them.
    fn names(&self) -> Told<Vec<String>> {
        match self {
            V::List(all) => all.iter().map(V::text).collect(),
            one => Ok(vec![one.text()?]),
        }
    }

    /// Pairs such as `{{"A", type text}, …}`, or one of them alone.
    fn pairs(self) -> Told<Vec<(String, V)>> {
        let V::List(all) = self else {
            return Err("a list is needed".into());
        };
        if let [V::Cell(Cell::Text(name)), what] = &all[..] {
            return Ok(vec![(name.to_string(), what.clone())]);
        }
        all.into_iter()
            .map(|p| match p {
                V::List(p) => match &p[..] {
                    [name, what] => Ok((name.text()?, what.clone())),
                    _ => Err("a list of pairs is needed".into()),
                },
                _ => Err("a list of pairs is needed".into()),
            })
            .collect()
    }
}

fn field(record: &[(String, V)], name: &str) -> Option<V> {
    (record.iter()).find_map(|(n, v)| (n == name).then(|| v.clone()))
}

impl Run<'_> {
    fn name(&self, name: &str) -> Told<V> {
        // The last one of a name counts where a step is named twice.
        let Some(i) = self.steps.iter().rposition(|(n, _)| n == name) else {
            // A word with a dot in it is the language's own.
            return if name.contains('.') || name == "_" {
                Ok(V::Word(name.into()))
            } else {
                Err(format!("\"{name}\" is not known here"))
            };
        };
        match &self.done.borrow()[i] {
            Done::Yes(v) => return Ok(v.clone()),
            Done::Now => return Err("the steps go round in a circle".into()),
            Done::Not => {}
        }
        self.done.borrow_mut()[i] = Done::Now;
        let done = match &self.steps[i].1 {
            Ok(e) => self.value(e, None),
            Err(why) => Err(why.clone()),
        };
        match done {
            Ok(v) => {
                self.done.borrow_mut()[i] = Done::Yes(v.clone());
                Ok(v)
            }
            Err(why) => {
                let mut first = self.stopped.borrow_mut();
                first.get_or_insert_with(|| Stop {
                    step: Some(name.into()),
                    why: why.clone(),
                });
                Err(why)
            }
        }
    }

    fn value(&self, e: &Expr, it: Option<&It>) -> Told<V> {
        Ok(match e {
            Expr::Null => V::Cell(Cell::Null),
            Expr::Bool(b) => V::Cell(Cell::Bool(*b)),
            Expr::Number(n) => V::Cell(Cell::Number(*n)),
            Expr::Text(t) => V::Cell(text(t)),
            Expr::Type(kind) => V::Holds(match kind.as_str() {
                "any" => Holds::Any,
                "text" => Holds::Text,
                "number" => Holds::Number,
                "date" => Holds::Date,
                "datetime" => Holds::DateTime,
                "time" => Holds::Time,
                "logical" => Holds::Logical,
                kind => return Err(format!("\"type {kind}\" is not known here")),
            }),
            Expr::Name(n) => match (n.as_str(), it) {
                ("_", Some(It::Group(t))) => V::Table((*t).clone()),
                ("Int64.Type", _) => V::Holds(Holds::Whole),
                ("Currency.Type", _) => V::Holds(Holds::Money),
                ("Percentage.Type", _) => V::Holds(Holds::Percent),
                _ => self.name(n)?,
            },
            Expr::List(all) => V::List(
                (all.iter())
                    .map(|e| self.value(e, it))
                    .collect::<Told<_>>()?,
            ),
            Expr::Record(all) => V::Record(
                (all.iter())
                    .map(|(n, e)| Ok((n.clone(), self.value(e, it)?)))
                    .collect::<Told<_>>()?,
            ),
            Expr::Each(e) => V::Each((**e).clone()),
            Expr::Field(None, name) => match it {
                Some(It::Row(t, row)) => V::Cell(row[t.at(name)?].clone()),
                Some(It::Group(t)) => {
                    let i = t.at(name)?;
                    V::List(t.rows.iter().map(|r| V::Cell(r[i].clone())).collect())
                }
                None => return Err(format!("[{name}] is of no row")),
            },
            Expr::Field(Some(of), name) => self.field(of, name, it)?,
            Expr::Item(..) => return Err("a part of a list is not known here".into()),
            Expr::Not(e) => match self.truth(e, it)? {
                Some(yes) => V::Cell(Cell::Bool(!yes)),
                None => V::Cell(Cell::Null),
            },
            Expr::Minus(e) => match self.value(e, it)? {
                V::Cell(Cell::Number(n)) => V::Cell(Cell::Number(-n)),
                V::Cell(Cell::Null) => V::Cell(Cell::Null),
                _ => return Err("a number is needed after \"-\"".into()),
            },
            Expr::If(when, yes, no) => match self.truth(when, it)? {
                Some(true) => self.value(yes, it)?,
                Some(false) => self.value(no, it)?,
                None => return Err("\"if\" has neither yes nor no".into()),
            },
            Expr::Two(sign, a, b) => self.two(sign, a, b, it)?,
            Expr::Call(what, told) => {
                let Expr::Name(what) = &**what else {
                    return Err("a function made in the query is not known here".into());
                };
                self.call(what, told, it)?
            }
        })
    }

    /// `Source{[Item="Sheet1",Kind="Sheet"]}[Data]` of an Excel file.
    fn field(&self, of: &Expr, name: &str, it: Option<&It>) -> Told<V> {
        let Expr::Item(book, which) = of else {
            return Err(format!("[{name}] of a value is not known here"));
        };
        let V::Parts(parts) = self.value(book, it)? else {
            return Err("only the sheets of an Excel file are known here".into());
        };
        if name != "Data" {
            return Err(format!("[{name}] of a sheet is not known here"));
        }
        let found = match self.value(which, it)? {
            V::Record(r) => {
                let said = |key| field(&r, key).and_then(|v| v.text().ok());
                let (item, kind) = (said("Item").or(said("Name")), said("Kind"));
                let wanted = item.clone().unwrap_or_default();
                (parts.iter())
                    .find(|p| {
                        item.as_deref() == Some(&p.name)
                            && kind.as_deref().is_none_or(|k| k == p.kind)
                    })
                    .ok_or(format!("the file has no sheet or table \"{wanted}\""))?
            }
            V::Cell(Cell::Number(n)) => (parts.get(n as usize))
                .filter(|_| n >= 0.0)
                .ok_or("the file has fewer sheets")?,
            _ => return Err("a sheet is needed".into()),
        };
        Ok(V::Table(found.data.clone()))
    }

    /// Yes, no, or neither for an empty value.
    fn truth(&self, e: &Expr, it: Option<&It>) -> Told<Option<bool>> {
        match self.value(e, it)? {
            V::Cell(Cell::Bool(b)) => Ok(Some(b)),
            V::Cell(Cell::Null) => Ok(None),
            _ => Err("yes or no is needed".into()),
        }
    }

    fn two(&self, sign: &str, a: &Expr, b: &Expr, it: Option<&It>) -> Told<V> {
        let truth = |v: Option<bool>| V::Cell(v.map_or(Cell::Null, Cell::Bool));
        if matches!(sign, "and" | "or") {
            let enough = sign == "or";
            let first = self.truth(a, it)?;
            if first == Some(enough) {
                return Ok(truth(first));
            }
            let second = self.truth(b, it)?;
            return Ok(truth(match (first, second) {
                (_, Some(s)) if s == enough => Some(enough),
                (Some(_), Some(_)) => Some(!enough),
                _ => None,
            }));
        }
        let (V::Cell(a), V::Cell(b)) = (self.value(a, it)?, self.value(b, it)?) else {
            return Err(format!("\"{sign}\" of these is not known here"));
        };
        if a == Cell::Error || b == Cell::Error {
            return Err("a value in the column is an error".into());
        }
        let order = |yes: fn(Ordering) -> bool| -> Told<V> {
            if a == Cell::Null || b == Cell::Null {
                return Ok(truth(None));
            }
            let o = same_kind(&a, &b).ok_or_else(mixed)?;
            Ok(truth(Some(yes(o))))
        };
        match sign {
            "=" => Ok(truth(Some(same(&a, &b)))),
            "<>" => Ok(truth(Some(!same(&a, &b)))),
            "<" => order(Ordering::is_lt),
            "<=" => order(Ordering::is_le),
            ">" => order(Ordering::is_gt),
            ">=" => order(Ordering::is_ge),
            _ => match (&a, &b) {
                (Cell::Null, _) | (_, Cell::Null) => Ok(V::Cell(Cell::Null)),
                (Cell::Text(a), Cell::Text(b)) if sign == "&" => {
                    Ok(V::Cell(text(&format!("{a}{b}"))))
                }
                (Cell::Number(a), Cell::Number(b)) if sign != "&" => {
                    let n = match sign {
                        "+" => a + b,
                        "-" => a - b,
                        "*" => a * b,
                        _ => a / b,
                    };
                    Ok(V::Cell(Cell::Number(n)))
                }
                _ => Err(format!("\"{sign}\" of these is not known here")),
            },
        }
    }

    fn call(&self, what: &str, told: &[Expr], it: Option<&It>) -> Told<V> {
        let mut told = (told.iter())
            .map(|e| self.value(e, it))
            .collect::<Told<Vec<V>>>()?
            .into_iter();
        let mut next = || told.next().unwrap_or(V::Cell(Cell::Null));
        let table = |t: Table| Ok(V::Table(Arc::new(t)));
        match what {
            "File.Contents" => {
                let path = next().text()?;
                let bytes = (self.read)(&path)?;
                Ok(V::File(bytes.into(), path))
            }
            "Csv.Document" => {
                let V::File(bytes, _) = next() else {
                    return Err("only a file is read as CSV here".into());
                };
                table(csv(&bytes, &next())?)
            }
            "Excel.Workbook" => {
                let V::File(bytes, path) = next() else {
                    return Err("only a file is read as a workbook here".into());
                };
                let headers = match next() {
                    V::Cell(Cell::Bool(yes)) => yes,
                    V::Cell(Cell::Null) => false,
                    _ => return Err("how the workbook is read is not known here".into()),
                };
                let mut parts = crate::book::parts_of(&path, &bytes)?;
                if headers {
                    for p in parts.iter_mut().filter(|p| p.kind == "Sheet") {
                        p.data = Arc::new(promoted(&p.data, self.ways)?);
                    }
                }
                Ok(V::Parts(Arc::new(parts)))
            }
            "#date" | "#datetime" | "#time" => {
                let mut n = || match next() {
                    V::Cell(Cell::Number(n)) => Ok(n),
                    _ => Err("a date is made of numbers".to_string()),
                };
                let mut day = || -> Told<f64> {
                    let (y, m, d) = (n()?, n()?, n()?);
                    serial(y, m, d).ok_or_else(|| "there is no such date".into())
                };
                let cell = match what {
                    "#date" => Cell::Date(day()?),
                    "#time" => Cell::Time(clock(n()?, n()?, n()?)),
                    _ => {
                        let day = day()?;
                        Cell::DateTime(day + clock(n()?, n()?, n()?))
                    }
                };
                Ok(V::Cell(cell))
            }
            "Text.Contains" | "Text.StartsWith" | "Text.EndsWith" => {
                let (all, part, how) = (next(), next(), next());
                if all.is_null() {
                    return Ok(V::Cell(Cell::Null));
                }
                let (mut all, mut part) = (all.text()?, part.text()?);
                match how.word() {
                    None if how.is_null() => {}
                    Some("Comparer.Ordinal") => {}
                    Some("Comparer.OrdinalIgnoreCase") => {
                        (all, part) = (all.to_lowercase(), part.to_lowercase());
                    }
                    _ => return Err("this way of comparing is not known here".into()),
                }
                Ok(V::Cell(Cell::Bool(match what {
                    "Text.Contains" => all.contains(&part),
                    "Text.StartsWith" => all.starts_with(&part),
                    _ => all.ends_with(&part),
                })))
            }
            "List.Sum" | "List.Average" | "List.Min" | "List.Max" => match next() {
                V::List(all) => total(what, all).map(V::Cell),
                _ => Err("a column is needed".into()),
            },
            "Table.RowCount" => {
                let n = next().table()?.rows.len();
                Ok(V::Cell(Cell::Number(n as f64)))
            }
            "Table.PromoteHeaders" => {
                let t = next().table()?;
                table(promoted(&t, self.ways)?)
            }
            "Table.TransformColumnTypes" => {
                let (t, to, language) = (next().table()?, next().pairs()?, next());
                let ways = match language {
                    V::Cell(Cell::Null) => self.ways,
                    l => Ways::of(&l.text()?),
                };
                let mut t = Arc::unwrap_or_clone(t);
                for (name, holds) in to {
                    let V::Holds(holds) = holds else {
                        return Err("a type is needed".into());
                    };
                    let i = t.at(&name)?;
                    t.holds[i] = holds;
                    for row in &mut t.rows {
                        row[i] = made(&row[i], holds, ways)?;
                    }
                }
                table(t)
            }
            "Table.RemoveColumns" => {
                let (t, names, gone) = (next().table()?, next().names()?, next());
                let mut out = Vec::new();
                for name in &names {
                    match t.at(name) {
                        Ok(i) => out.push(i),
                        Err(_) if gone.word() == Some("MissingField.Ignore") => {}
                        Err(why) => return Err(why),
                    }
                }
                let keep: Vec<usize> = (0..t.names.len()).filter(|i| !out.contains(i)).collect();
                table(chosen(&t, &keep))
            }
            "Table.SelectColumns" => {
                let (t, names) = (next().table()?, next().names()?);
                let keep = names.iter().map(|n| t.at(n)).collect::<Told<Vec<_>>>()?;
                table(chosen(&t, &keep))
            }
            "Table.RenameColumns" => {
                let (t, pairs) = (next().table()?, next().pairs()?);
                let mut t = Arc::unwrap_or_clone(t);
                for (from, to) in pairs {
                    let i = t.at(&from)?;
                    t.names[i] = to.text()?;
                }
                let mut seen = HashSet::new();
                if let Some(twice) = t.names.iter().find(|n| !seen.insert(*n)) {
                    return Err(format!("two columns would be called \"{twice}\""));
                }
                table(t)
            }
            "Table.SelectRows" => {
                let (t, V::Each(when)) = (next().table()?, next()) else {
                    return Err("this way of choosing rows is not known here".into());
                };
                let mut kept = Vec::new();
                for row in &t.rows {
                    if self.truth(&when, Some(&It::Row(&t, row)))? == Some(true) {
                        kept.push(row.clone());
                    }
                }
                table(Table {
                    names: t.names.clone(),
                    holds: t.holds.clone(),
                    rows: kept,
                })
            }
            "Table.Sort" => sorted(next().table()?, next()).and_then(table),
            "Table.Distinct" => {
                let (t, by) = (next().table()?, next());
                let by = if by.is_null() {
                    (0..t.names.len()).collect()
                } else {
                    (by.names()?.iter())
                        .map(|n| t.at(n))
                        .collect::<Told<Vec<_>>>()?
                };
                let mut t = Arc::unwrap_or_clone(t);
                let mut seen = HashSet::new();
                t.rows
                    .retain(|r| seen.insert(by.iter().map(|i| key(&r[*i])).collect::<Vec<_>>()));
                table(t)
            }
            "Table.ReplaceValue" => {
                let (t, old, new, how, names) = (next().table()?, next(), next(), next(), next());
                let (V::Cell(old), V::Cell(new)) = (old, new) else {
                    return Err("a value worked out for each row is not known here".into());
                };
                let at = (names.names()?.iter())
                    .map(|n| t.at(n))
                    .collect::<Told<Vec<_>>>()?;
                let mut t = Arc::unwrap_or_clone(t);
                let cells = t.rows.iter_mut().flat_map(|r| {
                    let at = &at;
                    (r.iter_mut().enumerate()).filter_map(|(i, c)| at.contains(&i).then_some(c))
                });
                match (how.word(), &old, &new) {
                    (Some("Replacer.ReplaceValue"), ..) => {
                        for c in cells.filter(|c| same(c, &old)) {
                            *c = new.clone();
                        }
                    }
                    (Some("Replacer.ReplaceText"), Cell::Text(old), Cell::Text(new)) => {
                        for c in cells {
                            *c = match &*c {
                                Cell::Text(t) if !old.is_empty() => text(&t.replace(&**old, new)),
                                Cell::Text(_) | Cell::Null => continue,
                                _ => Cell::Error,
                            };
                        }
                    }
                    _ => return Err("this way of replacing is not known here".into()),
                }
                table(t)
            }
            "Splitter.SplitTextByDelimiter" => {
                let (at, quotes) = (next().text()?, next());
                Ok(V::Split(vec![at], How::Everywhere, minds(&quotes)))
            }
            "Splitter.SplitTextByEachDelimiter" => {
                let (at, quotes, end) = (next().names()?, next(), next());
                let last = matches!(end, V::Cell(Cell::Bool(true)));
                if at.len() != 1 {
                    return Err("several signs in a row are not known here".into());
                }
                let how = if last { How::Last } else { How::First };
                Ok(V::Split(at, how, minds(&quotes)))
            }
            "Table.SplitColumn" => {
                let (t, name, by, into) = (next().table()?, next().text()?, next(), next());
                let V::Split(at, how, quotes) = by else {
                    return Err("this way of splitting is not known here".into());
                };
                let into = match into {
                    V::Cell(Cell::Number(n)) if (1.0..=1000.0).contains(&n) => {
                        (1..=n as usize).map(|i| format!("{name}.{i}")).collect()
                    }
                    names @ V::List(_) => names.names()?,
                    _ => return Err("the names of the new columns are missing".into()),
                };
                table(split(&t, &name, &at[0], how, quotes, &into)?)
            }
            "Table.Group" => {
                let (t, by, totals, kind) = (next().table()?, next().names()?, next(), next());
                if !matches!(kind.word(), None | Some("GroupKind.Global")) {
                    return Err("this way of grouping is not known here".into());
                }
                table(self.grouped(&t, &by, totals)?)
            }
            what => Err(format!("\"{what}\" is not known here")),
        }
    }

    fn grouped(&self, t: &Table, by: &[String], totals: V) -> Told<Table> {
        let V::List(all) = totals else {
            return Err("the totals are missing".into());
        };
        // One total alone may stand without a list around it.
        let all = if matches!(all.first(), Some(V::Cell(_))) {
            vec![V::List(all)]
        } else {
            all
        };
        let mut works = Vec::new();
        for total in all {
            let V::List(parts) = total else {
                return Err("the totals are missing".into());
            };
            let (name, V::Each(work)) = (
                parts.first().ok_or("a total has no name")?.text()?,
                parts.get(1).cloned().unwrap_or(V::Cell(Cell::Null)),
            ) else {
                return Err("this total is not known here".into());
            };
            let holds = match parts.get(2) {
                Some(V::Holds(h)) => *h,
                _ => Holds::Any,
            };
            works.push((name, work, holds));
        }
        let by = by.iter().map(|n| t.at(n)).collect::<Told<Vec<_>>>()?;
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut known: HashMap<Vec<Key>, usize> = HashMap::new();
        for (i, row) in t.rows.iter().enumerate() {
            let k = by.iter().map(|b| key(&row[*b])).collect();
            let at = *known.entry(k).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[at].push(i);
        }
        let mut out = chosen(
            &Table {
                rows: Vec::new(),
                ..t.clone()
            },
            &by,
        );
        for (name, _, holds) in &works {
            out.names.push(name.clone());
            out.holds.push(*holds);
        }
        for rows in groups {
            let first = &t.rows[rows[0]];
            let mut row: Vec<Cell> = by.iter().map(|b| first[*b].clone()).collect();
            let group = Arc::new(Table {
                names: t.names.clone(),
                holds: t.holds.clone(),
                rows: rows.iter().map(|i| t.rows[*i].clone()).collect(),
            });
            for (_, work, _) in &works {
                match self.value(work, Some(&It::Group(&group)))? {
                    V::Cell(c) => row.push(c),
                    _ => return Err("this total is not known here".into()),
                }
            }
            out.rows.push(row);
        }
        Ok(out)
    }
}

/// Whether quotes in a text keep what is between them together.
fn minds(quotes: &V) -> bool {
    quotes.word() != Some("QuoteStyle.None")
}

fn chosen(t: &Table, keep: &[usize]) -> Table {
    Table {
        names: keep.iter().map(|i| t.names[*i].clone()).collect(),
        holds: keep.iter().map(|i| t.holds[*i]).collect(),
        rows: (t.rows.iter())
            .map(|r| keep.iter().map(|i| r[*i].clone()).collect())
            .collect(),
    }
}

/// A value to compare and look up by.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Key {
    None,
    Bool(bool),
    Number(u64),
    Text(Arc<str>),
    Time(u8, u64),
    Error,
}

fn key(c: &Cell) -> Key {
    // 0 and -0 are one number.
    let bits = |n: f64| (n + 0.0).to_bits();
    match c {
        Cell::Null => Key::None,
        Cell::Bool(b) => Key::Bool(*b),
        Cell::Number(n) => Key::Number(bits(*n)),
        Cell::Text(t) => Key::Text(t.clone()),
        Cell::Date(n) => Key::Time(0, bits(*n)),
        Cell::DateTime(n) => Key::Time(1, bits(*n)),
        Cell::Time(n) => Key::Time(2, bits(*n)),
        Cell::Error => Key::Error,
    }
}

fn same(a: &Cell, b: &Cell) -> bool {
    key(a) == key(b)
}

/// The order of two values of one kind; None for two kinds.
fn same_kind(a: &Cell, b: &Cell) -> Option<Ordering> {
    match (a, b) {
        (Cell::Bool(a), Cell::Bool(b)) => Some(a.cmp(b)),
        (Cell::Text(a), Cell::Text(b)) => Some(a.cmp(b)),
        (Cell::Number(a), Cell::Number(b))
        | (Cell::Date(a), Cell::Date(b))
        | (Cell::DateTime(a), Cell::DateTime(b))
        | (Cell::Time(a), Cell::Time(b)) => a.partial_cmp(b),
        _ => None,
    }
}

fn order(a: &Cell, b: &Cell) -> Ordering {
    let rank = |c: &Cell| match c {
        Cell::Null => 0,
        Cell::Number(_) => 1,
        Cell::Time(_) => 2,
        Cell::Date(_) => 3,
        Cell::DateTime(_) => 4,
        Cell::Text(_) => 5,
        Cell::Bool(_) => 6,
        Cell::Error => 7,
    };
    same_kind(a, b).unwrap_or_else(|| rank(a).cmp(&rank(b)))
}

fn sorted(t: Arc<Table>, by: V) -> Told<Table> {
    let one = |v: &V| -> Told<(String, bool)> {
        match v {
            V::List(p) => {
                let down = match p.get(1) {
                    None => false,
                    Some(V::Word(w)) if w == "Order.Ascending" => false,
                    Some(V::Word(w)) if w == "Order.Descending" => true,
                    Some(V::Cell(Cell::Number(n))) => *n == 1.0,
                    _ => return Err("this order is not known here".into()),
                };
                Ok((p.first().ok_or("a column is missing")?.text()?, down))
            }
            v => Ok((v.text()?, false)),
        }
    };
    let by = match &by {
        // {"A", Order.Descending} is one column; {"A", "B"} are two.
        V::List(all) if matches!(all.get(1), Some(V::Word(_))) => vec![one(&by)?],
        V::List(all) => all.iter().map(one).collect::<Told<_>>()?,
        one_name => vec![one(one_name)?],
    };
    let by = (by.iter())
        .map(|(n, down)| Ok((t.at(n)?, *down)))
        .collect::<Told<Vec<_>>>()?;
    let mut t = Arc::unwrap_or_clone(t);
    if (t.rows.iter()).any(|r| by.iter().any(|(i, _)| r[*i] == Cell::Error)) {
        return Err("a value in the column is an error".into());
    }
    t.rows.sort_by(|a, b| {
        by.iter()
            .map(|(i, down)| {
                let o = order(&a[*i], &b[*i]);
                if *down { o.reverse() } else { o }
            })
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    Ok(t)
}

fn total(what: &str, all: Vec<V>) -> Told<Cell> {
    let mut cells = Vec::new();
    for v in all {
        match v {
            V::Cell(Cell::Null) => {}
            V::Cell(Cell::Error) => return Err("a value in the column is an error".into()),
            V::Cell(c) => cells.push(c),
            _ => return Err("a column is needed".into()),
        }
    }
    if cells.is_empty() {
        return Ok(Cell::Null);
    }
    if matches!(what, "List.Min" | "List.Max") {
        let most = what == "List.Max";
        let mut best = cells[0].clone();
        for c in &cells[1..] {
            let o = same_kind(c, &best).ok_or_else(mixed)?;
            if if most { o.is_gt() } else { o.is_lt() } {
                best = c.clone();
            }
        }
        return Ok(best);
    }
    let mut sum = 0.0;
    for c in &cells {
        let Cell::Number(n) = c else {
            return Err("only numbers can be added up: change the type of the column first".into());
        };
        sum += n;
    }
    Ok(Cell::Number(if what == "List.Average" {
        sum / cells.len() as f64
    } else {
        sum
    }))
}

/// Splits a text at a sign, minding quotes when asked.
fn pieces(text: &str, at: &str, how: How, quotes: bool) -> Vec<String> {
    if at.is_empty() {
        return vec![text.into()];
    }
    match how {
        How::Last => match text.rsplit_once(at) {
            Some((a, b)) => vec![a.into(), b.into()],
            None => vec![text.into()],
        },
        How::First => match text.split_once(at) {
            Some((a, b)) => vec![a.into(), b.into()],
            None => vec![text.into()],
        },
        How::Everywhere if quotes && text.contains('"') => {
            let mut out = vec![String::new()];
            let mut inside = false;
            let mut rest = text;
            while let Some(c) = rest.chars().next() {
                let last = out.last_mut().expect("never empty");
                if inside && rest.starts_with("\"\"") {
                    last.push('"');
                    rest = &rest[2..];
                } else if c == '"' && (inside || last.is_empty()) {
                    inside = !inside;
                    rest = &rest[1..];
                } else if let Some(after) = rest.strip_prefix(at).filter(|_| !inside) {
                    out.push(String::new());
                    rest = after;
                } else {
                    last.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
            out
        }
        How::Everywhere => text.split(at).map(str::to_string).collect(),
    }
}

/// How many pieces the texts of a column come to at the most.
pub(crate) fn most_pieces(t: &Table, name: &str, at: &str) -> Told<usize> {
    let i = t.at(name)?;
    let count = |r: &Vec<Cell>| match &r[i] {
        Cell::Text(t) => pieces(t, at, How::Everywhere, true).len(),
        _ => 1,
    };
    Ok(t.rows.iter().map(count).max().unwrap_or(1))
}

fn split(t: &Table, name: &str, at: &str, how: How, quotes: bool, into: &[String]) -> Told<Table> {
    let i = t.at(name)?;
    let mut out = Table::default();
    out.names.extend_from_slice(&t.names[..i]);
    out.names.extend_from_slice(into);
    out.names.extend_from_slice(&t.names[i + 1..]);
    let mut seen = HashSet::new();
    if let Some(twice) = out.names.iter().find(|n| !seen.insert(*n)) {
        return Err(format!("two columns would be called \"{twice}\""));
    }
    out.holds.extend_from_slice(&t.holds[..i]);
    out.holds.extend(into.iter().map(|_| Holds::Any));
    out.holds.extend_from_slice(&t.holds[i + 1..]);
    for row in &t.rows {
        let mut new = row[..i].to_vec();
        let mut parts = match &row[i] {
            Cell::Text(t) => (pieces(t, at, how, quotes).iter())
                .map(|p| text(p))
                .collect(),
            Cell::Null => Vec::new(),
            _ => vec![Cell::Error; into.len()],
        };
        parts.resize(into.len(), Cell::Null);
        new.extend(parts);
        new.extend_from_slice(&row[i + 1..]);
        out.rows.push(new);
    }
    Ok(out)
}

/// The first row as the names of the columns.
fn promoted(t: &Table, ways: Ways) -> Told<Table> {
    let mut rows = t.rows.iter();
    let Some(first) = rows.next() else {
        return Ok(t.clone());
    };
    let mut names: Vec<String> = Vec::new();
    for (i, c) in first.iter().enumerate() {
        let said = match made(c, Holds::Text, ways)? {
            Cell::Text(t) if !t.is_empty() => t.to_string(),
            _ => format!("Column{}", i + 1),
        };
        let mut name = said.clone();
        let mut n = 0;
        while names.contains(&name) {
            n += 1;
            name = format!("{said}_{n}");
        }
        names.push(name);
    }
    Ok(Table {
        names,
        holds: t.holds.clone(),
        rows: rows.cloned().collect(),
    })
}

// ---- One kind of value made another ----------------------------------------

fn serial(y: f64, m: f64, d: f64) -> Option<f64> {
    if y.fract() != 0.0 || m.fract() != 0.0 || d.fract() != 0.0 {
        return None;
    }
    // The engine takes the 32nd for the 1st of the next month.
    let (y, m, d) = (y as i64, m as i64, d as i64);
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let n = serial_from_ymd(DateSystem::D1900, y, m, d)?;
    let back = datetime_from_serial(DateSystem::D1900, n)?;
    (back.day as i64 == d && back.month as i64 == m).then_some(n)
}

fn clock(h: f64, m: f64, s: f64) -> f64 {
    gridcraft_core::date::time_fraction(h, m, s)
}

fn foreign() -> String {
    "it reads or writes numbers or dates in the way of another language, which is not known here"
        .into()
}

/// A number as Excel's queries write it.
fn number_text(n: f64) -> String {
    if n != 0.0 && !(1e-5..1e15).contains(&n.abs()) {
        let e = format!("{n:E}");
        let (body, power) = e.split_once('E').unwrap_or((&e, "0"));
        let (sign, power) = match power.strip_prefix('-') {
            Some(p) => ('-', p),
            None => ('+', power),
        };
        return format!("{body}E{sign}{power:0>2}");
    }
    format!("{}", n + 0.0)
}

fn date_text(day: Option<f64>, time: Option<f64>, ways: Ways) -> Told<String> {
    let t = datetime_from_serial(DateSystem::D1900, day.unwrap_or(0.0) + time.unwrap_or(0.0))
        .ok_or("a date cannot be written")?;
    let american = match ways {
        Ways::American => true,
        Ways::British => false,
        _ => return Err(foreign()),
    };
    let mut out = Vec::new();
    if day.is_some() {
        out.push(if american {
            format!("{}/{}/{}", t.month, t.day, t.year)
        } else {
            format!("{:02}/{:02}/{}", t.day, t.month, t.year)
        });
    }
    if time.is_some() {
        let half = if t.hour < 12 { "AM" } else { "PM" };
        let hour = (t.hour + 11) % 12 + 1;
        out.push(match (american, day.is_some()) {
            (true, true) => format!("{hour}:{:02}:{:02} {half}", t.minute, t.second),
            (true, false) => format!("{hour}:{:02} {half}", t.minute),
            (false, true) => format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second),
            (false, false) => format!("{:02}:{:02}", t.hour, t.minute),
        });
    }
    Ok(out.join(" "))
}

/// A number written with digits, and `,` between thousands.
fn number_of(t: &str, ways: Ways) -> Told<Option<f64>> {
    let t = t.trim();
    let plain = t.strip_prefix(['-', '+']).unwrap_or(t);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if digits(plain) {
        return Ok(t.parse().ok());
    }
    if !plain.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return Ok(None);
    }
    if ways == Ways::Unknown {
        return Err(foreign());
    }
    let (body, percent) = match t.strip_suffix('%') {
        Some(b) => (b.trim_end(), true),
        None => (t, false),
    };
    let ok = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | 'e' | 'E');
    if !body.chars().all(ok) {
        return Ok(None);
    }
    let whole = body.split(['.', 'e', 'E']).next().unwrap_or("");
    if body[whole.len()..].contains(',') {
        return Ok(None);
    }
    let n: Option<f64> = body.replace(',', "").parse().ok();
    Ok(n.map(|n| if percent { n / 100.0 } else { n }))
}

/// A date and a time as they are written: `3/4/2026`, `2026-04-03 15:30`,
/// `3 Apr 2026`. The inner None is for a part that is not there.
type Moment = (Option<f64>, Option<f64>);

fn moment(t: &str, ways: Ways) -> Told<Option<Moment>> {
    let t = t.trim();
    let mut words: Vec<&str> = t.split_whitespace().collect();
    // 2026-04-03T15:30:00
    if let [one] = words[..]
        && let Some((day, time)) = one.split_once('T')
        && day.len() == 10
    {
        words = vec![day, time];
    }
    let half = match words.last().map(|w| w.to_ascii_uppercase()).as_deref() {
        Some("AM") => Some(false),
        Some("PM") => Some(true),
        _ => None,
    };
    if half.is_some() {
        words.pop();
    }
    let mut time = None;
    if let Some(last) = words.last().copied().filter(|w| w.contains(':')) {
        words.pop();
        let parts: Vec<&str> = last.split(':').collect();
        let n: Option<Vec<f64>> = parts.iter().map(|p| p.parse().ok()).collect();
        let Some(n) = n.filter(|n| (2..=3).contains(&n.len())) else {
            return Ok(None);
        };
        let (mut h, m, s) = (n[0], n[1], n.get(2).copied().unwrap_or(0.0));
        if let Some(late) = half {
            if !(1.0..=12.0).contains(&h) {
                return Ok(None);
            }
            h = h % 12.0 + if late { 12.0 } else { 0.0 };
        }
        let fits = (0.0..24.0).contains(&h) && (0.0..60.0).contains(&m) && (0.0..60.0).contains(&s);
        if !fits || h.fract() != 0.0 || m.fract() != 0.0 {
            return Ok(None);
        }
        time = Some(clock(h, m, s));
    } else if half.is_some() {
        return Ok(None);
    }
    if words.is_empty() {
        return Ok(time.map(|t| (None, Some(t))));
    }
    let day = words.join(" ");
    let parts: Vec<&str> = day
        .split(['/', '-', '.', ' ', ','])
        .filter(|p| !p.is_empty())
        .collect();
    let [a, b, c] = parts[..] else {
        return Ok(None);
    };
    let n = |s: &str| {
        s.parse::<f64>()
            .ok()
            .filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
    };
    let year = |s: &str| {
        n(s).and_then(|y| match s.len() {
            4 => Some(y),
            // As Excel: up to 49 is this century.
            2 => Some(if y < 50.0 { 2000.0 + y } else { 1900.0 + y }),
            _ => None,
        })
    };
    let month = |s: &str| {
        const NAMES: [&str; 12] = [
            "january",
            "february",
            "march",
            "april",
            "may",
            "june",
            "july",
            "august",
            "september",
            "october",
            "november",
            "december",
        ];
        let s = s.to_lowercase();
        let i = (s.len() >= 3).then(|| NAMES.iter().position(|m| *m == s || m[..3] == s))?;
        i.map(|i| i as f64 + 1.0)
    };
    let (y, m, d) = match (n(a), n(b), month(a), month(b)) {
        (Some(y), Some(m), ..) if a.len() == 4 => (Some(y), Some(m), n(c)),
        (Some(d), _, _, Some(m)) => (year(c), Some(m), Some(d)),
        (_, Some(d), Some(m), _) => (year(c), Some(m), Some(d)),
        (Some(x), Some(y), ..) => match ways {
            Ways::Unknown => return Err(foreign()),
            Ways::American => (year(c), Some(x), Some(y)),
            _ => (year(c), Some(y), Some(x)),
        },
        _ => return Ok(None),
    };
    let day = y
        .zip(m)
        .zip(d)
        .and_then(|((y, m), d)| (d <= 31.0).then(|| serial(y, m, d))?);
    Ok(day.map(|d| (Some(d), time)))
}

/// A value as another kind. What cannot be made so is an error in its cell,
/// as in Excel; only a language not known stops the step.
fn made(c: &Cell, to: Holds, ways: Ways) -> Told<Cell> {
    use Cell::*;
    if matches!(c, Null | Error) || to == Holds::Any {
        return Ok(c.clone());
    }
    let blank = matches!(c, Text(t) if t.trim().is_empty());
    if blank && to != Holds::Text {
        return Ok(Null);
    }
    Ok(match to {
        Holds::Any => c.clone(),
        Holds::Text => match c {
            Bool(b) => text(if *b { "true" } else { "false" }),
            Number(n) => text(&number_text(*n)),
            Date(n) => text(&date_text(Some(*n), None, ways)?),
            DateTime(n) => text(&date_text(Some(n.floor()), Some(n.fract()), ways)?),
            Time(n) => text(&date_text(None, Some(*n), ways)?),
            c => c.clone(),
        },
        Holds::Number | Holds::Whole | Holds::Money | Holds::Percent => {
            let n = match c {
                Text(t) => number_of(t, ways)?,
                Bool(b) => Some(f64::from(u8::from(*b))),
                Number(n) | Date(n) | DateTime(n) | Time(n) => Some(*n),
                _ => None,
            };
            match n.filter(|n| n.is_finite()) {
                Some(n) => Number(match to {
                    Holds::Whole => n.round_ties_even(),
                    Holds::Money => (n * 1e4).round_ties_even() / 1e4,
                    _ => n,
                }),
                None => Error,
            }
        }
        Holds::Logical => match c {
            Bool(b) => Bool(*b),
            Number(n) => Bool(*n != 0.0),
            Text(t) => match t.trim().to_lowercase().as_str() {
                "true" => Bool(true),
                "false" => Bool(false),
                _ => Error,
            },
            _ => Error,
        },
        Holds::Date | Holds::DateTime | Holds::Time => {
            let (day, time) = match c {
                Text(t) => match moment(t, ways)? {
                    Some(m) => m,
                    None => return Ok(Error),
                },
                Number(n) | DateTime(n)
                    if datetime_from_serial(DateSystem::D1900, *n).is_some() =>
                {
                    (Some(n.floor()), Some(n.fract()))
                }
                Date(n) => (Some(*n), None),
                Time(n) => (None, Some(*n)),
                _ => return Ok(Error),
            };
            match (to, day, time) {
                (Holds::Date, Some(d), _) => Date(d),
                (Holds::DateTime, Some(d), t) => DateTime(d + t.unwrap_or(0.0)),
                (Holds::Time, _, Some(t)) => Time(t),
                (Holds::Time, Some(_), None) => Time(0.0),
                _ => Error,
            }
        }
    })
}

// ---- CSV files -------------------------------------------------------------

/// The numbers Excel knows ways of writing letters by, that are read here.
const LETTERS: [f64; 6] = [65001.0, 1200.0, 1201.0, 1252.0, 1256.0, 20127.0];

fn csv(bytes: &[u8], how: &V) -> Told<Table> {
    let mut between = ",".to_string();
    let mut width = None;
    let mut lines_in_quotes = true;
    match how {
        V::Record(r) => {
            for (name, v) in r {
                match (name.as_str(), v) {
                    ("Delimiter", V::Cell(Cell::Text(t))) if t.chars().count() == 1 => {
                        between = t.to_string();
                    }
                    ("Columns", V::Cell(Cell::Number(n))) if (1.0..=16384.0).contains(n) => {
                        width = Some(*n as usize);
                    }
                    ("Encoding", V::Cell(Cell::Number(n))) if LETTERS.contains(n) => {}
                    ("QuoteStyle", V::Word(w)) if w == "QuoteStyle.Csv" => {}
                    ("QuoteStyle", V::Word(w)) if w == "QuoteStyle.None" => lines_in_quotes = false,
                    ("CsvStyle", V::Word(w)) if w == "CsvStyle.QuoteAlways" => {}
                    _ => return Err(format!("this \"{name}\" of a CSV file is not known here")),
                }
            }
        }
        V::Cell(Cell::Null) => {}
        _ => return Err("how the CSV file is read is not known here".into()),
    }
    let all = hc_core::text::decode(bytes);
    let between = between.chars().next().unwrap_or(',');
    let rows = fields(&all, between, lines_in_quotes);
    let width = width.unwrap_or_else(|| rows.iter().map(Vec::len).max().unwrap_or(0));
    let cells = |r: Vec<String>| {
        let mut cells: Vec<Cell> = r.iter().take(width).map(|t| text(t)).collect();
        cells.resize(width, Cell::Null);
        cells
    };
    Ok(Table {
        names: (1..=width).map(|i| format!("Column{i}")).collect(),
        holds: vec![Holds::Text; width],
        rows: rows.into_iter().map(cells).collect(),
    })
}

/// The fields of a text file, row by row.
pub(crate) fn fields(all: &str, between: char, lines_in_quotes: bool) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut one = String::new();
    let mut inside = false;
    let mut signs = all.chars().peekable();
    while let Some(c) = signs.next() {
        match c {
            '"' if inside && signs.peek() == Some(&'"') => {
                signs.next();
                one.push('"');
            }
            '"' if inside => inside = false,
            '"' if one.is_empty() => inside = true,
            c if c == between && !inside => row.push(std::mem::take(&mut one)),
            '\r' | '\n' if !inside || !lines_in_quotes => {
                if c == '\r' && signs.peek() == Some(&'\n') {
                    signs.next();
                }
                inside = false;
                row.push(std::mem::take(&mut one));
                rows.push(std::mem::take(&mut row));
            }
            c => one.push(c),
        }
    }
    if !one.is_empty() || !row.is_empty() {
        row.push(one);
        rows.push(row);
    }
    rows
}
