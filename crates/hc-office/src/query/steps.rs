//! Writes steps into the text of a query, and takes them out. The rest of
//! the text stays letter by letter as it was, comments and all.

use super::m::{self, Tok, written_name, written_text};
use super::run::{Cell, Holds};

type Told<T> = Result<T, String>;

const OTHERWISE: &str = "this query is written in a way that steps cannot be added to here";

/// A new step: its name for people, and what it does to the one before it,
/// which stands as `{}`.
pub(crate) type New = (&'static str, String);

/// The names of the steps, in order. The last is the result.
pub(crate) fn names(src: &str) -> Vec<String> {
    match m::steps(src) {
        Ok(Some(s)) => s.steps.into_iter().map(|s| s.name).collect(),
        _ => Vec::new(),
    }
}

/// The query with a step after its result.
pub(crate) fn add(src: &str, (name, does): &New) -> Told<String> {
    let s = m::steps(src)?.ok_or(OTHERWISE)?;
    let (result, at) = &s.result;
    let last = s.steps.last().ok_or(OTHERWISE)?;
    let mut free = name.to_string();
    let mut n = 0;
    while s.steps.iter().any(|s| s.name == free) {
        n += 1;
        free = format!("{name}{n}");
    }
    let new = written_name(&free);
    let does = does.replacen("{}", &written_name(result), 1);
    Ok(format!(
        "{},\r\n    {new} = {does}{}{new}{}",
        &src[..last.all.end],
        &src[last.all.end..at.start],
        &src[at.end..]
    ))
}

/// The query without a step: those that went on from it go on from the one
/// before it. The first step, which reads the file, stays.
pub(crate) fn remove(src: &str, name: &str) -> Told<String> {
    let s = m::steps(src)?.ok_or(OTHERWISE)?;
    let i = (s.steps.iter().rposition(|s| s.name == name))
        .ok_or_else(|| format!("there is no step \"{name}\""))?;
    let step = &s.steps[i];
    // What it goes on from: the first other step it names.
    let before = (m::tokens(&src[step.body.clone()])?.into_iter())
        .find_map(|t| match t.tok {
            Tok::Word(w) | Tok::Quoted(w) => s.steps[..i].iter().any(|s| s.name == w).then_some(w),
            _ => None,
        })
        .ok_or("the step that reads the file cannot be taken out")?;
    let gone = if i + 1 < s.steps.len() {
        step.all.start..s.steps[i + 1].all.start
    } else {
        s.steps[i - 1].all.end..step.all.end
    };
    let mut out = src.to_string();
    let mut edits = vec![(gone.clone(), String::new())];
    let all = m::tokens(src)?;
    for (n, t) in all.iter().enumerate() {
        let named = matches!(&t.tok, Tok::Word(w) | Tok::Quoted(w) if w == name);
        // `[Name]` is a column of that name, and not the step.
        let column = n > 0
            && all[n - 1].tok == Tok::Sign("[")
            && matches!(all.get(n + 1).map(|t| &t.tok), Some(Tok::Sign("]" | "=")));
        if named && !column && !(gone.start..gone.end).contains(&t.at.start) {
            edits.push((t.at.clone(), written_name(&before)));
        }
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, text) in edits {
        out.replace_range(r, &text);
    }
    Ok(out)
}

/// The query with another file in place of `from`.
pub(crate) fn other_file(src: &str, from: &str, to: &str) -> Told<String> {
    let mut out = src.to_string();
    let all = m::tokens(src)?;
    for t in all.windows(3).rev() {
        if t[0].tok == Tok::Word("File.Contents".into()) && t[2].tok == Tok::Text(from.into()) {
            out.replace_range(t[2].at.clone(), &written_text(to));
        }
    }
    Ok(out)
}

/// A query of its steps.
pub(crate) fn whole(steps: &[(String, String)]) -> String {
    let lines: Vec<String> = (steps.iter())
        .map(|(n, does)| format!("    {} = {does}", written_name(n)))
        .collect();
    let last = steps.last().map(|(n, _)| written_name(n));
    format!(
        "let\r\n{}\r\nin\r\n    {}",
        lines.join(",\r\n"),
        last.unwrap_or_default()
    )
}

/// A list of names: `{"A", "B"}`.
pub(crate) fn listed(names: &[String]) -> String {
    let all: Vec<String> = names.iter().map(|n| written_text(n)).collect();
    format!("{{{}}}", all.join(", "))
}

/// `[Amount]`, or `[#"Amount, net"]` where it is no plain name.
fn column(name: &str) -> String {
    format!("[{}]", written_name(name))
}

pub(crate) fn type_name(holds: Holds) -> &'static str {
    match holds {
        Holds::Any => "type any",
        Holds::Text => "type text",
        Holds::Number => "type number",
        Holds::Whole => "Int64.Type",
        Holds::Money => "Currency.Type",
        Holds::Percent => "Percentage.Type",
        Holds::Date => "type date",
        Holds::DateTime => "type datetime",
        Holds::Time => "type time",
        Holds::Logical => "type logical",
    }
}

/// Gives columns their types. `language` says how dates and numbers are
/// written in the texts, so that Excel reads them the same way everywhere.
pub(crate) fn types(to: &[(String, Holds)], language: Option<&str>) -> New {
    let all: Vec<String> = (to.iter())
        .map(|(n, h)| format!("{{{}, {}}}", written_text(n), type_name(*h)))
        .collect();
    let language = language.map_or(String::new(), |l| format!(", {}", written_text(l)));
    (
        "Changed Type",
        format!(
            "Table.TransformColumnTypes({{}},{{{}}}{language})",
            all.join(", ")
        ),
    )
}

/// A value as it is written.
fn value(c: &Cell) -> String {
    use gridcraft_core::{DateSystem, date::datetime_from_serial};
    let parts = |n: f64| datetime_from_serial(DateSystem::D1900, n).unwrap_or_default();
    match c {
        Cell::Null | Cell::Error => "null".into(),
        Cell::Bool(b) => b.to_string(),
        Cell::Number(n) => n.to_string(),
        Cell::Text(t) => written_text(t),
        Cell::Date(n) => {
            let d = parts(*n);
            format!("#date({}, {}, {})", d.year, d.month, d.day)
        }
        Cell::DateTime(n) => {
            let d = parts(*n);
            let (h, m, s) = (d.hour, d.minute, d.second);
            format!(
                "#datetime({}, {}, {}, {h}, {m}, {s})",
                d.year, d.month, d.day
            )
        }
        Cell::Time(n) => {
            let d = parts(*n);
            format!("#time({}, {}, {})", d.hour, d.minute, d.second)
        }
    }
}

/// The ways rows are chosen, as the form names them.
pub(crate) const CONDITIONS: [&str; 12] = [
    "equals",
    "doesNotEqual",
    "contains",
    "doesNotContain",
    "beginsWith",
    "endsWith",
    "greaterThan",
    "atLeast",
    "lessThan",
    "atMost",
    "isEmpty",
    "isNotEmpty",
];

/// Keeps the rows whose value in a column is so. `with` is of the kind the
/// column holds.
pub(crate) fn filter(name: &str, how: &str, with: &Cell) -> New {
    let (c, v) = (column(name), value(with));
    let when = match how {
        "equals" => format!("{c} = {v}"),
        "doesNotEqual" => format!("{c} <> {v}"),
        "contains" => format!("Text.Contains({c}, {v})"),
        "doesNotContain" => format!("not Text.Contains({c}, {v})"),
        "beginsWith" => format!("Text.StartsWith({c}, {v})"),
        "endsWith" => format!("Text.EndsWith({c}, {v})"),
        "greaterThan" => format!("{c} > {v}"),
        "atLeast" => format!("{c} >= {v}"),
        "lessThan" => format!("{c} < {v}"),
        "atMost" => format!("{c} <= {v}"),
        "isEmpty" => format!("{c} = null or {c} = \"\""),
        _ => format!("{c} <> null and {c} <> \"\""),
    };
    (
        "Filtered Rows",
        format!("Table.SelectRows({{}}, each ({when}))"),
    )
}

pub(crate) fn sort(name: &str, down: bool) -> New {
    let order = if down { "Descending" } else { "Ascending" };
    (
        "Sorted Rows",
        format!(
            "Table.Sort({{}},{{{{{}, Order.{order}}}}})",
            written_text(name)
        ),
    )
}

/// Puts one value for another: a whole one, or a part of a text.
pub(crate) fn replace(names: &[String], old: &Cell, new: &Cell, whole: bool) -> New {
    let how = if whole { "Value" } else { "Text" };
    (
        "Replaced Value",
        format!(
            "Table.ReplaceValue({{}},{},{},Replacer.Replace{how},{})",
            value(old),
            value(new),
            listed(names)
        ),
    )
}

pub(crate) fn split(name: &str, at: &str, into: &[String]) -> New {
    (
        "Split Column by Delimiter",
        format!(
            "Table.SplitColumn({{}}, {}, Splitter.SplitTextByDelimiter({}, QuoteStyle.Csv), {})",
            written_text(name),
            written_text(at),
            listed(into)
        ),
    )
}

/// The totals a group can have, as the form names them.
pub(crate) const TOTALS: [&str; 5] = ["count", "sum", "average", "min", "max"];

pub(crate) fn group(by: &[String], new: &str, total: &str, of: Option<(&str, Holds)>) -> New {
    let (does, holds) = match (total, of) {
        ("count", _) | (_, None) => ("Table.RowCount(_)".into(), "Int64.Type".to_string()),
        (_, Some((of, holds))) => {
            let work = match total {
                "sum" => "Sum",
                "average" => "Average",
                "min" => "Min",
                _ => "Max",
            };
            let holds = match (total, holds) {
                ("average", _) | ("sum", Holds::Any) => Holds::Number,
                (_, h) => h,
            };
            let kind = type_name(holds).replace("type ", "type nullable ");
            (format!("List.{work}({})", column(of)), kind)
        }
    };
    (
        "Grouped Rows",
        format!(
            "Table.Group({{}}, {}, {{{{{}, each {does}, {holds}}}}})",
            listed(by),
            written_text(new)
        ),
    )
}
