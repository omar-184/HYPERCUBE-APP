//! The axes and error bars of charts: limits, steps and number formats of
//! the value axes, and bars that show how far a value may be off.
//!
//! GridCraft's charts do not hold these. They are kept beside a sheet's
//! charts (`Sheet::chart_options`), drawn by our copy of its chart crate,
//! and read from and written to the chart parts of the file here.

use std::collections::BTreeMap;
use std::sync::Arc;

use gridcraft_engine::{DocState, Session, Trust};
use gridcraft_model::{
    AxisOptions, Chart, ChartKind, ChartOptions, DefinedName, ErrorAmount, ErrorBars, ErrorSide,
    Sheet, Workbook,
};
use roxmltree::{Document, Node};
use serde_json::Value;

use super::{Book, fail};
use crate::package::{Package, escape};
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

const VALUE: &str = "chart.axisValue";
const SECONDARY: &str = "chart.axisSecondary";
const ACROSS: &str = "chart.axisAcross";
const BARS: &str = "chart.errorBars";
const PUT_ON: &str = "chart.seriesAxis";

const NO_CHART: &str = "Click a chart first";
const NO_AXIS: &str = "This chart has no such axis";
const NO_BARS: &str = "This kind of chart has no error bars";
const NO_SECOND: &str = "This kind of chart has no secondary axis";
const LOCKED: &str = "The sheet is protected. Unprotect it first";

/// Which axis a tool is for.
#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Value,
    Secondary,
    Across,
}

fn axis_of(id: &str) -> Option<Axis> {
    match id {
        VALUE => Some(Axis::Value),
        SECONDARY => Some(Axis::Secondary),
        ACROSS => Some(Axis::Across),
        _ => None,
    }
}

fn part_of(o: &ChartOptions, axis: Axis) -> &AxisOptions {
    match axis {
        Axis::Value => &o.value,
        Axis::Secondary => &o.secondary,
        Axis::Across => &o.across,
    }
}

fn part_mut(o: &mut ChartOptions, axis: Axis) -> &mut AxisOptions {
    match axis {
        Axis::Value => &mut o.value,
        Axis::Secondary => &mut o.secondary,
        Axis::Across => &mut o.across,
    }
}

/// The tools for the panel.
pub(super) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind, hint: &str, needed| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: hint.into(),
        needed,
    };
    let words = |all: &[&str]| Kind::Choice(all.iter().map(|w| w.to_string()).collect());
    let auto = "empty for automatic";
    let axis = || {
        vec![
            ask("min", "Smallest value", Kind::Text, auto, false),
            ask("max", "Largest value", Kind::Text, auto, false),
            ask("major", "Step between labels", Kind::Text, auto, false),
            ask("format", "Number format", Kind::Text, "0.0", false),
        ]
    };
    let kinds = words(&[
        "standardError",
        "percentage",
        "standardDeviation",
        "fixed",
        "custom",
        "none",
    ]);
    let bars = vec![
        ask("type", "Error amount", kinds, "", true),
        ask("amount", "Amount", Kind::Number, "", false),
        ask(
            "direction",
            "Direction",
            words(&["both", "plus", "minus"]),
            "",
            false,
        ),
        ask("cap", "Line across the ends", Kind::Switch, "", false),
        ask("series", "Series", Kind::Place, "", false),
        ask("plus", "Cells with amounts up", Kind::Text, "D2:D9", false),
        ask(
            "minus",
            "Cells with amounts down",
            Kind::Text,
            "E2:E9",
            false,
        ),
    ];
    let put_on = vec![
        ask("series", "Series", Kind::Place, "", true),
        ask("on", "On the secondary axis", Kind::Switch, "", true),
    ];
    [
        (VALUE, "Value Axis", axis()),
        (SECONDARY, "Secondary Axis", axis()),
        (ACROSS, "Horizontal Value Axis", axis()),
        (BARS, "Error Bars", bars),
        (PUT_ON, "Secondary Axis for a Series", put_on),
    ]
    .into_iter()
    .map(|(id, label, asks)| Tool {
        id,
        label,
        tab: "Chart Design".into(),
        group: "Chart Layouts".into(),
        asks,
    })
    .collect()
}

fn is_tool(id: &str) -> bool {
    id == BARS || id == PUT_ON || axis_of(id).is_some()
}

fn is_scatter(kind: ChartKind) -> bool {
    use ChartKind::{Bubble, Scatter, ScatterLines};
    matches!(kind, Scatter | ScatterLines | Bubble)
}

/// Whether a chart of this kind has a value axis we draw as told.
fn has_axes(kind: ChartKind) -> bool {
    use ChartKind::*;
    is_scatter(kind)
        || matches!(
            kind,
            ColumnClustered
                | ColumnStacked
                | ColumnStacked100
                | BarClustered
                | BarStacked
                | BarStacked100
                | Line
                | LineMarkers
                | LineStacked
                | LineStacked100
                | LineStacked100Markers
                | Area
                | AreaStacked
                | AreaStacked100
                | Combo
        )
}

fn has_axis(chart: &Chart, axis: Axis) -> bool {
    has_axes(chart.kind)
        && match axis {
            Axis::Value => true,
            Axis::Across => is_scatter(chart.kind),
            Axis::Secondary => {
                let second = chart.series.iter().filter(|s| s.secondary).count();
                !is_scatter(chart.kind) && second > 0 && second < chart.series.len()
            }
        }
}

/// Whether a chart of this kind can have a second value axis.
fn can_split(kind: ChartKind) -> bool {
    has_axes(kind) && !is_scatter(kind)
}

impl Book {
    fn chart(&self, id: Option<u64>) -> Option<&Chart> {
        let id = id.or(self.chosen.map(u64::from));
        let charts = &self.sheet().charts;
        match id {
            Some(id) => charts.iter().find(|c| u64::from(c.id) == id),
            // The one there is needs no choosing.
            None => charts.first().filter(|_| charts.len() == 1),
        }
    }

    /// Whether an empty answer to this tool means something: that an axis is
    /// automatic again, or that a timeline lets everything through.
    pub fn clears(id: &str) -> bool {
        axis_of(id).is_some() || super::pivot_slicers::clears(id)
    }

    /// Why one of the tools here cannot be used now; None for other tools.
    pub(super) fn axes_off(&self, id: &str) -> Option<Option<String>> {
        if !is_tool(id) {
            return None;
        }
        let why = match self.chart(None) {
            None => Some(NO_CHART),
            Some(_) if self.sheet().protection.is_some() => Some(LOCKED),
            Some(c) => match axis_of(id) {
                Some(axis) if !has_axis(c, axis) => Some(NO_AXIS),
                None if id == BARS && !has_axes(c.kind) => Some(NO_BARS),
                None if id == PUT_ON && !can_split(c.kind) => Some(NO_SECOND),
                _ => None,
            },
        };
        Some(why.map(str::to_string))
    }

    /// What an axis of the chosen chart is set to, for the form to start
    /// from.
    pub(super) fn axis_now(&self, id: &str, key: &str) -> Option<String> {
        let axis = axis_of(id)?;
        let all = &self.sheet().chart_options;
        let o = part_of(all.get(&self.chart(None)?.id)?, axis);
        let number = |v: Option<f64>| v.map(|v| v.to_string());
        match key {
            "min" => number(o.min),
            "max" => number(o.max),
            "major" => number(o.major),
            "format" => o.format.clone(),
            _ => None,
        }
    }

    /// Does what the tools here name. None for any other tool.
    pub(super) fn use_axes(
        &mut self,
        id: &str,
        given: &[(String, String)],
        told: &Value,
    ) -> Option<Result<String>> {
        is_tool(id).then(|| self.set_options(id, given, told))
    }

    fn set_options(
        &mut self,
        id: &str,
        given: &[(String, String)],
        told: &Value,
    ) -> Result<String> {
        let err = |why: &str| OfficeError(why.into());
        let chart = self.chart(told["chart"].as_u64()).ok_or(err(NO_CHART))?;
        if self.sheet().protection.is_some() {
            return Err(err(LOCKED));
        }
        let chart = chart.clone();
        if id == PUT_ON {
            return self.put_on_axis(&chart, told);
        }
        let now = self.sheet().chart_options.get(&chart.id);
        let now = now.cloned().unwrap_or_default();
        let mut o = now.clone();
        if let Some(axis) = axis_of(id) {
            if !has_axis(&chart, axis) {
                return Err(err(NO_AXIS));
            }
            set_axis(part_mut(&mut o, axis), given)?;
        } else {
            if !has_axes(chart.kind) {
                return Err(err(NO_BARS));
            }
            let bars = self.told_bars(told)?;
            let at = match told["series"].as_u64() {
                Some(i) if (i as usize) < chart.series.len() => vec![i as usize],
                Some(_) => return Err(err("The chart has no such series")),
                None => (0..chart.series.len()).collect(),
            };
            for i in at {
                match &bars {
                    Some(bars) => o.error_bars.insert(i, bars.clone()),
                    None => o.error_bars.remove(&i),
                };
            }
        }
        if o == now {
            return Ok(String::new());
        }
        let (si, id) = (self.at(), chart.id);
        let done = self.s.grouped("Chart", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            if let Some(sheet) = wb.sheet_mut(si) {
                put(sheet, id, o);
            }
            Ok(())
        });
        done.map(|()| String::new()).map_err(fail)
    }

    /// Puts one series on the secondary axis, or back on the first.
    fn put_on_axis(&mut self, chart: &Chart, told: &Value) -> Result<String> {
        if !can_split(chart.kind) {
            return Err(OfficeError(NO_SECOND.into()));
        }
        let i = told["series"].as_u64().unwrap_or(0) as usize;
        let on = told["on"].as_bool().unwrap_or(true);
        let Some(series) = chart.series.get(i) else {
            return Err(OfficeError("The chart has no such series".into()));
        };
        if series.secondary == on {
            return Ok(String::new());
        }
        let stays = |(j, s): (usize, &gridcraft_model::Series)| j != i && !s.secondary;
        if on && !chart.series.iter().enumerate().any(stays) {
            let why = "One series must stay on the first axis";
            return Err(OfficeError(why.into()));
        }
        let (si, id) = (self.at(), chart.id);
        let done = self.s.grouped("Chart", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            let charts = wb.sheet_mut(si).map(|s| &mut s.charts);
            let chart = charts.and_then(|c| c.iter_mut().find(|c| c.id == id));
            if let Some(series) = chart.and_then(|c| c.series.get_mut(i)) {
                series.secondary = on;
            }
            Ok(())
        });
        done.map(|()| String::new()).map_err(fail)
    }

    /// The error bars a form or a step tells of; None to take them off.
    fn told_bars(&self, told: &Value) -> Result<Option<ErrorBars>> {
        let kind = told["type"].as_str().unwrap_or_default();
        let given = told["amount"].as_f64();
        if given.is_some_and(|a| a < 0.0) {
            return Err(OfficeError("Give an amount of 0 or more".into()));
        }
        let amount = match kind {
            "none" => return Ok(None),
            // What Excel starts with.
            "fixed" => ErrorAmount::Fixed(given.unwrap_or(0.1)),
            "percentage" => ErrorAmount::Percent(given.unwrap_or(5.0)),
            "standardDeviation" => ErrorAmount::Deviation(given.unwrap_or(1.0)),
            "custom" => {
                let cells = |key: &str| self.amounts(told[key].as_str().unwrap_or_default());
                let (plus, minus) = (cells("plus")?, cells("minus")?);
                if plus.is_empty() && minus.is_empty() {
                    let why = "Give the cells that hold the amounts, such as D2:D9";
                    return Err(OfficeError(why.into()));
                }
                ErrorAmount::Cells { plus, minus }
            }
            _ => ErrorAmount::StandardError,
        };
        Ok(Some(ErrorBars {
            side: match told["direction"].as_str() {
                Some("plus") => ErrorSide::Plus,
                Some("minus") => ErrorSide::Minus,
                _ => ErrorSide::Both,
            },
            amount,
            cap: told["cap"].as_bool().unwrap_or(true),
        }))
    }

    /// Cells as a chart names them: `Sheet1!$D$2:$D$9`.
    fn amounts(&self, text: &str) -> Result<String> {
        let text = text.trim().trim_start_matches('=');
        if text.is_empty() {
            return Ok(String::new());
        }
        let wb = self.wb();
        let areas = wb.reference_areas(self.at(), text).unwrap_or_default();
        let [(sheet, r)] = areas.as_slice() else {
            return Err(OfficeError(format!("{text}: not a block of cells")));
        };
        let name = wb.sheet(*sheet).map_or("", |s| s.name.as_str());
        let fixed = |c: gridcraft_core::CellRef| {
            format!("${}${}", gridcraft_core::col_to_letters(c.col), c.row + 1)
        };
        let cells = if r.start == r.end {
            fixed(r.start)
        } else {
            format!("{}:{}", fixed(r.start), fixed(r.end))
        };
        Ok(format!("{}!{cells}", quoted(name)))
    }
}

/// A sheet's name as formulas write it.
fn quoted(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        // `Q1` would be a cell.
        && gridcraft_core::CellRef::parse(name).is_none();
    if plain {
        name.into()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn put(sheet: &mut Sheet, id: u32, o: ChartOptions) {
    if o.is_empty() {
        sheet.chart_options.remove(&id);
    } else {
        sheet.chart_options.insert(id, o);
    }
}

/// Sets what is given of an axis: a number, or nothing (or `auto`) for one
/// worked out from the values. What is not given stays.
fn set_axis(o: &mut AxisOptions, given: &[(String, String)]) -> Result<()> {
    for (key, text) in given {
        let text = text.trim();
        let auto = text.is_empty() || matches!(text.to_lowercase().as_str(), "auto" | "تلقائي");
        if key == "format" {
            o.format = (!auto).then(|| text.to_string());
            continue;
        }
        let number = if auto {
            None
        } else {
            let read = hc_core::digits::number::<f64>(text);
            let read = read.filter(|n| n.is_finite() && n.abs() < 1e15);
            Some(read.ok_or_else(|| OfficeError(format!("{text}: not a number")))?)
        };
        match key.as_str() {
            "min" => o.min = number,
            "max" => o.max = number,
            "major" if number.is_some_and(|n| n <= 0.0) => {
                return Err(OfficeError("The step must be more than 0".into()));
            }
            "major" => o.major = number,
            _ => {}
        }
    }
    match (o.min, o.max) {
        (Some(a), Some(b)) if a >= b => Err(OfficeError(
            "The largest value must be more than the smallest".into(),
        )),
        _ => Ok(()),
    }
}

// ---- Following the charts ------------------------------------------------

/// Commands that move cells, or change what they are called.
const MOVES: &[&str] = &[
    "home.insertRows",
    "home.deleteRows",
    "home.insertColumns",
    "home.deleteColumns",
    "home.insertCells",
    "home.deleteCells",
    "sheet.moveColumns",
    "sheet.rename",
    "home.deleteSheet",
    "range.move",
    "table.removeDuplicates",
    "data.removeDuplicates",
];

/// The cells of series with error bars, and those the bars take their amounts
/// from, before and after a command.
type Moved = BTreeMap<String, String>;

/// The workbook before a command, where its charts have options.
pub(super) struct Before {
    wb: Arc<Workbook>,
    moved: Moved,
}

/// What must be known before `id` runs for the options to follow their
/// charts; None when there is nothing to follow.
pub(super) fn before(doc: &DocState, id: &str, params: &Value) -> Option<Before> {
    if matches!(id, "edit.undo" | "edit.redo") {
        return None;
    }
    let wb = &doc.wb;
    if wb.sheets.iter().all(|s| s.chart_options.is_empty()) {
        return None;
    }
    let moved = if MOVES.contains(&id) {
        moved(doc, id, params)
    } else {
        Moved::new()
    };
    let wb = wb.clone();
    Some(Before { wb, moved })
}

/// Where `id` takes the cells of the error bars. The engine moves the cells
/// that names stand for, so a copy of the workbook with a name for each
/// tells.
fn moved(doc: &DocState, id: &str, params: &Value) -> Moved {
    let bars = doc.wb.sheets.iter().flat_map(|s| s.chart_options.values());
    let mut cells: Vec<String> = bars
        .flat_map(|o| o.error_bars.values())
        .filter_map(|b| match &b.amount {
            ErrorAmount::Cells { plus, minus } => Some([plus, minus]),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect();
    // The cells of the series tell which is which afterwards.
    for sheet in &doc.wb.sheets {
        for (id, o) in &sheet.chart_options {
            let own = sheet.charts.iter().filter(|c| c.id == *id);
            let own = own.filter(|_| !o.error_bars.is_empty());
            cells.extend(own.flat_map(|c| &c.series).map(|s| s.values.clone()));
        }
    }
    cells.retain(|c| !c.is_empty() && !c.starts_with('{'));
    cells.sort();
    cells.dedup();
    if cells.is_empty() {
        return Moved::new();
    }
    let name = |i: usize| format!("hc.amounts.{i}");
    let mut wb = (*doc.wb).clone();
    for (i, formula) in cells.iter().enumerate() {
        wb.names_mut().push(DefinedName {
            name: name(i),
            scope: None,
            formula: formula.clone(),
            comment: String::new(),
            hidden: true,
        });
    }
    let mut s = Session::new();
    s.add_document(DocState::from_saved(wb, None, String::new(), Trust::Local));
    if let Some(d) = s.active_mut() {
        d.selection = doc.selection.clone();
    }
    if s.execute_headless(id, params.clone()).is_err() {
        return Moved::new();
    }
    let Some(d) = s.active() else {
        return Moved::new();
    };
    let after = |i: usize| d.wb.names.iter().find(|n| n.name == name(i));
    (cells.into_iter().enumerate())
        .filter_map(|(i, was)| Some((was, after(i)?.formula.clone())))
        .collect()
}

/// Keeps the options with their charts after a command: a chart that moved
/// to another sheet or was copied takes them along, a series that changed
/// its place keeps its error bars, and those of charts that are gone go.
pub(super) fn follow(doc: &mut DocState, was: &Before) {
    if Arc::ptr_eq(&doc.wb, &was.wb) {
        return;
    }
    let old: BTreeMap<u32, (&Sheet, &Chart)> = (was.wb.sheets.iter())
        .flat_map(|s| s.charts.iter().map(move |c| (c.id, (s.as_ref(), c))))
        .collect();
    let mut changes = Vec::new();
    for (si, sheet) in doc.wb.sheets.iter().enumerate() {
        // A copied sheet comes with the options under the numbers of the
        // charts it was copied from.
        let source = sheet.chart_options.keys().find_map(|id| {
            let here = sheet.charts.iter().any(|c| c.id == *id);
            old.get(id)
                .filter(|_| !here)
                .map(|(s, _)| *s)
                .filter(|s| s.charts.len() == sheet.charts.len())
                .filter(|_| sheet.charts.iter().all(|c| !old.contains_key(&c.id)))
        });
        let mut all = BTreeMap::new();
        for (i, chart) in sheet.charts.iter().enumerate() {
            let copied = source.and_then(|s| Some((s, s.charts.get(i)?)));
            let from = old.get(&chart.id).copied().or(copied);
            let from = from.or_else(|| {
                let same = |c: &Chart| {
                    let mut c = c.clone();
                    (c.id, c.anchor) = (chart.id, chart.anchor);
                    c == *chart
                };
                old.values().copied().find(|(_, c)| same(c))
            });
            let Some((home, from)) = from else { continue };
            let Some(o) = home.chart_options.get(&from.id) else {
                continue;
            };
            let mut o = with_series(o, from, chart, &was.moved);
            for bars in o.error_bars.values_mut() {
                let ErrorAmount::Cells { plus, minus } = &mut bars.amount else {
                    continue;
                };
                for cells in [plus, minus] {
                    if let Some(now) = was.moved.get(cells) {
                        *cells = now.clone();
                    }
                    let own = format!("{}!", quoted(&home.name));
                    if let (Some(_), Some(rest)) = (copied, cells.strip_prefix(&own)) {
                        *cells = format!("{}!{rest}", quoted(&sheet.name));
                    }
                }
            }
            if !o.is_empty() {
                all.insert(chart.id, o);
            }
        }
        if all != sheet.chart_options {
            changes.push((si, all));
        }
    }
    if changes.is_empty() {
        return;
    }
    let wb = Arc::make_mut(&mut doc.wb);
    for (si, all) in changes {
        if let Some(sheet) = wb.sheet_mut(si) {
            sheet.chart_options = all;
        }
    }
}

/// The options of `old` for what it became: error bars stay with their
/// series.
fn with_series(o: &ChartOptions, old: &Chart, new: &Chart, moved: &Moved) -> ChartOptions {
    let mut made = o.clone();
    made.error_bars.clear();
    if !super::maps::stays(new) {
        made.map = None;
    }
    super::plots::settle(&mut made, new);
    let count = new.series.len();
    for (i, bars) in &o.error_bars {
        let own = old.series.get(*i).map(|s| &s.values);
        let own = own.map(|v| moved.get(v).unwrap_or(v).as_str());
        let is = |j: usize| new.series.get(j).map(|s| s.values.as_str()) == own;
        let at = if is(*i) {
            Some(*i)
        } else {
            let found = (0..count).find(|j| is(*j));
            // It was given other cells.
            found.or(Some(*i).filter(|i| *i < count && count == old.series.len()))
        };
        if let Some(at) = at {
            made.error_bars.insert(at, bars.clone());
        }
    }
    made
}

// ---- In the file ---------------------------------------------------------

pub(super) type Xml<'a, 'i> = Node<'a, 'i>;

pub(super) fn kid<'a, 'i>(n: Xml<'a, 'i>, name: &str) -> Option<Xml<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

pub(super) fn val<'a>(n: Xml<'a, '_>, name: &str) -> Option<&'a str> {
    kid(n, name)?.attribute("val")
}

fn number(n: Xml, name: &str) -> Option<f64> {
    val(n, name)?
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

/// The parts of a chart part that hold its options.
struct Parts<'a, 'i> {
    value: Option<Xml<'a, 'i>>,
    secondary: Option<Xml<'a, 'i>>,
    across: Option<Xml<'a, 'i>>,
    /// The series, in the engine's order.
    series: Vec<Xml<'a, 'i>>,
}

fn parts<'a, 'i>(doc: &'a Document<'i>) -> Option<Parts<'a, 'i>> {
    let plot = kid(kid(doc.root_element(), "chart")?, "plotArea")?;
    let elements = || plot.children().filter(Node::is_element);
    let is = |n: &Xml, name: &str| n.tag_name().name() == name;
    let groups: Vec<Xml> = elements()
        .filter(|g| g.tag_name().name().ends_with("Chart"))
        .collect();
    let ids = |g: Xml<'a, 'i>| -> Vec<&'a str> {
        g.children()
            .filter(|c| is(c, "axId"))
            .filter_map(|c| c.attribute("val"))
            .collect()
    };
    let axes: Vec<Xml> = elements().filter(|a| is(a, "valAx")).collect();
    let find = |ids: &[&str], sides: [&str; 2]| {
        axes.iter().copied().find(|a| {
            val(*a, "axId").is_some_and(|id| ids.contains(&id))
                && val(*a, "axPos").is_some_and(|p| sides.contains(&p))
        })
    };
    // As the engine tells them apart: the first pair whose value axis is on
    // the left or at the bottom, of the groups that hold series.
    let drawn = groups.iter().copied().filter(|g| kid(*g, "ser").is_some());
    let pairs: Vec<Vec<&str>> = drawn.map(ids).filter(|p| !p.is_empty()).collect();
    let on_side = |p: &&Vec<&str>| p.get(1).is_some_and(|v| find(&[*v], ["l", "b"]).is_some());
    let first = pairs.iter().find(on_side).or(pairs.first())?.clone();
    let second = pairs.iter().find(|p| **p != first).cloned();
    let scatter = (groups.iter().copied())
        .find(|g| ids(*g) == first)
        .is_some_and(|g| is(&g, "scatterChart") || is(&g, "bubbleChart"));
    let any = |ids: &[&str]| {
        (axes.iter().copied()).find(|a| val(*a, "axId").is_some_and(|id| ids.contains(&id)))
    };
    let mut series: Vec<Xml> = groups
        .iter()
        .flat_map(|g| g.children().filter(|s| is(s, "ser")))
        .collect();
    let order = |s: &Xml| val(*s, "order").and_then(|o| o.parse::<u32>().ok());
    if series.iter().all(|s| order(s).is_some()) {
        series.sort_by_key(order);
    }
    Some(Parts {
        value: if scatter {
            find(&first, ["l", "r"])
        } else {
            any(&first)
        },
        secondary: second.filter(|_| !scatter).and_then(|ids| any(&ids)),
        across: scatter.then(|| find(&first, ["b", "t"])).flatten(),
        series,
    })
}

fn read_axis(axis: Xml) -> AxisOptions {
    let scaling = kid(axis, "scaling");
    let limit = |name| scaling.and_then(|s| number(s, name));
    let own = |f: &Xml| !matches!(f.attribute("sourceLinked"), Some("1" | "true"));
    AxisOptions {
        min: limit("min"),
        max: limit("max"),
        major: number(axis, "majorUnit").filter(|v| *v > 0.0),
        format: kid(axis, "numFmt")
            .filter(own)
            .and_then(|f| f.attribute("formatCode"))
            // An axis that says General follows nothing, and shows the same.
            .filter(|f| !f.is_empty())
            .map(str::to_string),
    }
}

/// The error bars of a series that go along the value axis.
fn bars_of<'a, 'i>(series: Xml<'a, 'i>) -> impl Iterator<Item = Xml<'a, 'i>> {
    series
        .children()
        .filter(|b| b.tag_name().name() == "errBars" && val(*b, "errDir") != Some("x"))
}

fn read_bars(series: Xml) -> Option<ErrorBars> {
    let bars = bars_of(series).next()?;
    let amount = number(bars, "val");
    let cells = |name: &str| {
        let Some(from) = kid(bars, name) else {
            return String::new();
        };
        if let Some(f) = kid(from, "numRef").and_then(|r| kid(r, "f")) {
            return f.text().unwrap_or_default().trim().to_string();
        }
        let Some(list) = kid(from, "numLit") else {
            return String::new();
        };
        let points = list.children().filter(|p| p.tag_name().name() == "pt");
        let mut all = Vec::new();
        for p in points {
            let at = p.attribute("idx").and_then(|i| i.parse::<usize>().ok());
            let at = at.unwrap_or(all.len()).min(10_000);
            let v = kid(p, "v").and_then(|v| v.text()?.trim().parse::<f64>().ok());
            all.resize(all.len().max(at + 1), 0.0);
            all[at] = v.unwrap_or(0.0);
        }
        let all: Vec<String> = all.iter().map(f64::to_string).collect();
        // One amount of 0 is how none is written.
        if all.is_empty() || all == ["0"] {
            String::new()
        } else {
            format!("{{{}}}", all.join(","))
        }
    };
    Some(ErrorBars {
        side: match val(bars, "errBarType") {
            Some("plus") => ErrorSide::Plus,
            Some("minus") => ErrorSide::Minus,
            _ => ErrorSide::Both,
        },
        amount: match val(bars, "errValType") {
            Some("cust") => ErrorAmount::Cells {
                plus: cells("plus"),
                minus: cells("minus"),
            },
            Some("percentage") => ErrorAmount::Percent(amount?),
            Some("stdDev") => ErrorAmount::Deviation(amount?),
            Some("stdErr") => ErrorAmount::StandardError,
            _ => ErrorAmount::Fixed(amount?),
        },
        // The switch alone, without a value, is on.
        cap: kid(bars, "noEndCap")
            .is_none_or(|c| matches!(c.attribute("val"), Some("0" | "false"))),
    })
}

fn read_options(xml: &str) -> ChartOptions {
    let Ok(doc) = Document::parse(xml) else {
        return ChartOptions::default();
    };
    let Some(p) = parts(&doc) else {
        return ChartOptions::default();
    };
    let axis = |a: Option<Xml>| a.map(read_axis).unwrap_or_default();
    ChartOptions {
        value: axis(p.value),
        secondary: axis(p.secondary),
        across: axis(p.across),
        error_bars: (p.series.iter().enumerate())
            .filter_map(|(i, s)| Some((i, read_bars(*s)?)))
            .collect(),
        ..ChartOptions::default()
    }
}

/// Takes the options of the charts from the parts the engine kept of the
/// file.
pub(super) fn read(wb: &mut Workbook) {
    for sheet in &mut wb.sheets {
        let Some(kept) = sheet.preserved.clone() else {
            continue;
        };
        for chart in &kept.charts {
            let part = chart.parts.iter().find(|p| p.name == chart.part);
            let Some(part) = part else { continue };
            let xml = String::from_utf8_lossy(&part.data);
            let mut o = read_options(&xml);
            (o.of_pie, o.depth) = super::plots::read(&xml);
            if !o.is_empty() {
                Arc::make_mut(sheet).chart_options.insert(chart.id, o);
            }
        }
    }
}

/// Puts the options of the charts in a file the engine made of `wb`, where
/// it does not hold them already.
pub(super) fn write(wb: &Workbook, file: Vec<u8>) -> Result<Vec<u8>> {
    let any = |s: &Arc<Sheet>| {
        // A chart kept as it was in the file may have had some that are gone.
        let kept = s.preserved.as_ref().is_some_and(|p| !p.charts.is_empty());
        !s.charts.is_empty() && (kept || !s.chart_options.is_empty())
    };
    if !file.starts_with(b"PK") || !wb.sheets.iter().any(any) {
        return Ok(file);
    }
    let mut package = Package::read(&file)?;
    let mut changed = false;
    let none = ChartOptions::default();
    let charts = (wb.sheets.iter()).flat_map(|s| s.charts.iter().map(move |c| (s, c)));
    // The engine numbers the parts by the place of their chart in the file.
    for (i, (sheet, chart)) in charts.enumerate() {
        let name = format!("xl/charts/chart{}.xml", i + 1);
        let Some(xml) = package.text(&name) else {
            continue;
        };
        let wanted = sheet.chart_options.get(&chart.id).unwrap_or(&none);
        let shaped = super::plots::with_shape(&xml, wanted);
        let now = shaped.as_deref().unwrap_or(&xml);
        if let Some(xml) = with_options(now, wanted).or(shaped) {
            package.set(&name, xml.into_bytes());
            changed = true;
        }
    }
    if changed { package.write() } else { Ok(file) }
}

/// Text to put in place of a stretch of a part.
type Edit = (std::ops::Range<usize>, String);

/// A chart part with these options; None when it has them.
fn with_options(xml: &str, wanted: &ChartOptions) -> Option<String> {
    let doc = Document::parse(xml).ok()?;
    let p = parts(&doc)?;
    let mut edits: Vec<Edit> = Vec::new();
    for (axis, o) in [
        (p.value, &wanted.value),
        (p.secondary, &wanted.secondary),
        (p.across, &wanted.across),
    ] {
        if let Some(axis) = axis {
            write_axis(xml, axis, o, &mut edits);
        }
    }
    for (i, series) in p.series.iter().enumerate() {
        write_bars(xml, *series, wanted.error_bars.get(&i), &mut edits);
    }
    if edits.is_empty() {
        return None;
    }
    Some(super::maps::edited(xml, edits))
}

/// What stands before the names of a part's elements: `c:`.
pub(super) fn prefix(xml: &str, n: Xml) -> String {
    let tag = xml[n.range().start + 1..].split(['>', ' ', '/', '\t', '\r', '\n']);
    let tag = tag.into_iter().next().unwrap_or_default();
    tag.split_once(':')
        .map(|(p, _)| format!("{p}:"))
        .unwrap_or_default()
}

/// The place in `parent` after the last of these children.
fn after(parent: Xml, names: &[&str]) -> Option<usize> {
    (parent.children())
        .filter(|c| names.contains(&c.tag_name().name()))
        .map(|c| c.range().end)
        .max()
}

/// Puts `text` for the child `name`, or after those in `before` where there
/// is none. No text takes it away.
fn swap(parent: Xml, name: &str, before: &[&str], text: String, edits: &mut Vec<Edit>) {
    if let Some(old) = kid(parent, name) {
        edits.push((old.range(), text));
    } else if !text.is_empty()
        && let Some(at) = after(parent, before)
    {
        edits.push((at..at, text));
    }
}

fn write_axis(xml: &str, axis: Xml, wanted: &AxisOptions, edits: &mut Vec<Edit>) {
    let now = read_axis(axis);
    if now == *wanted {
        return;
    }
    let c = prefix(xml, axis);
    let of = |name: &str, v: Option<f64>| {
        v.map_or_else(String::new, |v| format!("<{c}{name} val=\"{v}\"/>"))
    };
    if (now.min, now.max) != (wanted.min, wanted.max) {
        let old = kid(axis, "scaling");
        let kept = |name: &str| {
            let n = old.and_then(|s| kid(s, name));
            n.map_or("", |n| &xml[n.range()])
        };
        let text = format!(
            "<{c}scaling>{}{}{}{}{}</{c}scaling>",
            kept("logBase"),
            kept("orientation"),
            of("max", wanted.max),
            of("min", wanted.min),
            kept("extLst"),
        );
        swap(axis, "scaling", &["axId"], text, edits);
    }
    if now.format != wanted.format {
        let (code, linked) = match &wanted.format {
            Some(f) => (escape(f), 0),
            None => ("General".into(), 1),
        };
        let text = format!("<{c}numFmt formatCode=\"{code}\" sourceLinked=\"{linked}\"/>");
        let before = [
            "axId",
            "scaling",
            "delete",
            "axPos",
            "majorGridlines",
            "minorGridlines",
            "title",
        ];
        swap(axis, "numFmt", &before, text, edits);
    }
    if now.major != wanted.major {
        let before = ["crossAx", "crosses", "crossesAt", "crossBetween"];
        let text = of("majorUnit", wanted.major);
        swap(axis, "majorUnit", &before, text, edits);
    }
}

fn write_bars(xml: &str, series: Xml, wanted: Option<&ErrorBars>, edits: &mut Vec<Edit>) {
    let group = series.parent().map_or("", |g| g.tag_name().name());
    let scatter = matches!(group, "scatterChart" | "bubbleChart");
    if !scatter && !matches!(group, "barChart" | "lineChart" | "areaChart")
        || read_bars(series).as_ref() == wanted
    {
        return;
    }
    edits.extend(bars_of(series).map(|b| (b.range(), String::new())));
    let Some(bars) = wanted else { return };
    let data = ["cat", "val", "xVal", "yVal"];
    let first = series
        .children()
        .find(|n| data.contains(&n.tag_name().name()));
    let Some(at) = first.map(|n| n.range().start) else {
        return;
    };
    let c = prefix(xml, series);
    let side = match bars.side {
        ErrorSide::Both => "both",
        ErrorSide::Plus => "plus",
        ErrorSide::Minus => "minus",
    };
    let cells = |name: &str, from: &str| {
        let inside = if let Some(list) = from.strip_prefix('{').and_then(|l| l.strip_suffix('}')) {
            let points: Vec<&str> = list.split([',', ';']).collect();
            let all: String = (points.iter().enumerate())
                .map(|(i, v)| format!("<{c}pt idx=\"{i}\"><{c}v>{}</{c}v></{c}pt>", escape(v)))
                .collect();
            let count = points.len();
            format!(
                "<{c}numLit><{c}formatCode>General</{c}formatCode>\
                 <{c}ptCount val=\"{count}\"/>{all}</{c}numLit>"
            )
        } else if from.is_empty() {
            // None: Excel writes it as one amount of 0.
            format!(
                "<{c}numLit><{c}formatCode>General</{c}formatCode><{c}ptCount val=\"1\"/>\
                 <{c}pt idx=\"0\"><{c}v>0</{c}v></{c}pt></{c}numLit>"
            )
        } else {
            format!("<{c}numRef><{c}f>{}</{c}f></{c}numRef>", escape(from))
        };
        format!("<{c}{name}>{inside}</{c}{name}>")
    };
    let amount = |v: &f64| format!("<{c}val val=\"{v}\"/>");
    let (kind, amounts, last) = match &bars.amount {
        ErrorAmount::Fixed(v) => ("fixedVal", String::new(), amount(v)),
        ErrorAmount::Percent(v) => ("percentage", String::new(), amount(v)),
        ErrorAmount::Deviation(v) => ("stdDev", String::new(), amount(v)),
        ErrorAmount::StandardError => ("stdErr", String::new(), String::new()),
        ErrorAmount::Cells { plus, minus } => {
            let both = cells("plus", plus) + &cells("minus", minus);
            ("cust", both, String::new())
        }
    };
    let way = if scatter {
        format!("<{c}errDir val=\"y\"/>")
    } else {
        String::new()
    };
    let cap = u8::from(!bars.cap);
    // The line's look is told in DrawingML's own names, given here.
    let look = format!(
        "<{c}spPr><a:ln xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         w=\"9525\"><a:solidFill><a:srgbClr val=\"595959\"/></a:solidFill></a:ln></{c}spPr>"
    );
    let text = format!(
        "<{c}errBars>{way}<{c}errBarType val=\"{side}\"/><{c}errValType val=\"{kind}\"/>\
         <{c}noEndCap val=\"{cap}\"/>{amounts}{last}{look}</{c}errBars>"
    );
    edits.push((at..at, text));
}

#[cfg(test)]
mod tests;
