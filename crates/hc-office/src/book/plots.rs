//! Charts the engine draws only flat: a pie of pie, a bar of pie, and pies,
//! columns and bars as solids.
//!
//! To the engine each is the plain chart of its kind. What makes it more
//! stands beside it (`Sheet::chart_options`), is drawn by our copy of the
//! chart crate, and is read from and written to the chart's part here.

use std::sync::Arc;

use gridcraft_chart::can_have_depth;
use gridcraft_model::{Chart, ChartKind, ChartOptions, Depth, OfPie, PieSplit};
use roxmltree::{Document, Node};
use serde_json::{Value, json};

use super::axes::{Xml, kid, prefix, val};
use super::maps::edited;
use super::{Book, fail};
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

const ADD: &str = "insert.solidChart";
const CHANGE: &str = "chart.solidType";
const TURN: &str = "chart.rotation3D";
const SECOND: &str = "chart.secondPlot";

const NO_CHART: &str = "Click a chart first";
const NO_DEPTH: &str = "Click a 3-D chart first";
const NO_SECOND: &str = "Click a pie of pie or a bar of pie first";
const LOCKED: &str = "The sheet is protected. Unprotect it first";

const FLAT: &str = "flat";

/// The kinds, with what the engine calls the plain chart they are made of.
const KINDS: [(&str, &str, &str); 9] = [
    ("column3D", "column", ""),
    ("columnStacked3D", "column", "stacked"),
    ("columnStacked100In3D", "column", "stacked100"),
    ("bar3D", "bar", ""),
    ("barStacked3D", "bar", "stacked"),
    ("barStacked100In3D", "bar", "stacked100"),
    ("pie3D", "pie", ""),
    ("pieOfPie", "pie", ""),
    ("barOfPie", "pie", ""),
];

const SPLITS: [&str; 4] = ["automatic", "last", "lessThan", "lessThanPercent"];

fn error(why: &str) -> OfficeError {
    OfficeError(why.into())
}

/// The tools for the panel.
pub(super) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind, hint: &str| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: hint.into(),
        needed: false,
    };
    let kind = |flat: bool| {
        let all = KINDS.iter().map(|(k, ..)| *k);
        let all = all.chain(flat.then_some(FLAT)).map(str::to_string);
        Ask {
            needed: true,
            ..ask("kind", "Kind of chart", Kind::Choice(all.collect()), "")
        }
    };
    let words = |all: &[&str]| Kind::Choice(all.iter().map(|w| w.to_string()).collect());
    let tool = |id, label: &'static str, tab: &str, group: &str, asks| Tool {
        id,
        label,
        tab: tab.into(),
        group: group.into(),
        asks,
    };
    let design = "Chart Design";
    vec![
        tool(
            ADD,
            "3-D Chart or Pie of Pie",
            "Insert",
            "Charts",
            vec![
                kind(false),
                ask("title", "Title", Kind::Text, ""),
                ask("at", "Place", Kind::Text, "E2"),
            ],
        ),
        tool(
            CHANGE,
            "Change to 3-D or Pie of Pie",
            design,
            "Type",
            vec![kind(true)],
        ),
        tool(
            TURN,
            "3-D Rotation",
            design,
            "Chart Layouts",
            vec![
                ask("turn", "Turned, in degrees", Kind::Number, "0 to 359"),
                ask(
                    "tilt",
                    "Seen from above, in degrees",
                    Kind::Number,
                    "0 to 90",
                ),
                ask("depth", "Depth in percent", Kind::Number, "20 to 2000"),
            ],
        ),
        tool(
            SECOND,
            "Second Plot of the Pie",
            design,
            "Chart Layouts",
            vec![
                ask("plot", "Second plot", words(&["pie", "bar"]), ""),
                ask("split", "Slices that go there", words(&SPLITS), ""),
                ask("amount", "How many, or less than", Kind::Number, ""),
                ask(
                    "size",
                    "Size of the second plot in percent",
                    Kind::Number,
                    "5 to 200",
                ),
                ask(
                    "gap",
                    "Room between them in percent",
                    Kind::Number,
                    "0 to 500",
                ),
            ],
        ),
    ]
}

/// Gives a chart's options one of the kinds here.
fn give(o: &mut ChartOptions, kind: &str, chart: &Chart) {
    (o.of_pie, o.depth) = (None, None);
    match kind {
        "pieOfPie" | "barOfPie" => {
            let bar = kind == "barOfPie";
            o.of_pie = Some(OfPie {
                bar,
                ..OfPie::default()
            });
        }
        FLAT => {}
        _ => {
            let pie = chart.kind == ChartKind::Pie;
            let mut depth = Depth::new(pie);
            if pie {
                depth.turn = chart.first_slice_angle % 360;
            }
            o.depth = Some(depth);
            // Excel has none of these on solids.
            o.error_bars.clear();
        }
    }
}

/// Takes away what a chart of this kind cannot have.
pub(super) fn settle(o: &mut ChartOptions, chart: &Chart) {
    if chart.kind != ChartKind::Pie {
        o.of_pie = None;
    }
    if !can_have_depth(chart) {
        o.depth = None;
    }
}

/// A number that was told, held within these ends.
fn within(told: &Value, key: &str, (lo, hi): (f64, f64)) -> Result<Option<u16>> {
    match told[key].as_f64() {
        None => Ok(None),
        Some(v) if v >= lo && v <= hi => Ok(Some(v.round() as u16)),
        Some(_) => Err(OfficeError(format!("Give a number from {lo} to {hi}"))),
    }
}

impl Book {
    fn plot(&self, id: Option<u64>) -> Option<(&Chart, Option<&ChartOptions>)> {
        let sheet = self.sheet();
        let id = id.or(self.chosen.map(u64::from));
        let chart = match id {
            Some(id) => sheet.charts.iter().find(|c| u64::from(c.id) == id),
            // The one there is needs no choosing.
            None => sheet.charts.first().filter(|_| sheet.charts.len() == 1),
        }?;
        Some((chart, sheet.chart_options.get(&chart.id)))
    }

    /// Why one of the tools here cannot be used now; None for other tools.
    pub(super) fn plot_off(&self, id: &str) -> Option<Option<String>> {
        let here = self.plot(None);
        let options = here.and_then(|(_, o)| o);
        let missing = match id {
            ADD => None,
            CHANGE => here.is_none().then_some(NO_CHART),
            TURN => (options.is_none_or(|o| o.depth.is_none())).then_some(NO_DEPTH),
            SECOND => (options.is_none_or(|o| o.of_pie.is_none())).then_some(NO_SECOND),
            _ => return None,
        };
        let locked = self.sheet().protection.is_some().then_some(LOCKED);
        Some(missing.or(locked).map(str::to_string))
    }

    /// How the chosen chart is, for the form to start from.
    pub(super) fn plot_now(&self, id: &str, key: &str) -> Option<String> {
        let (chart, options) = self.plot(None)?;
        match id {
            CHANGE if key == "kind" => Some(kind_of(chart, options).unwrap_or(FLAT).into()),
            TURN => {
                let d = options?.depth.as_ref()?;
                match key {
                    "turn" => Some(d.turn.to_string()),
                    "tilt" => Some(d.tilt.to_string()),
                    "depth" => Some(d.deep.to_string()),
                    _ => None,
                }
            }
            SECOND => {
                let p = options?.of_pie.as_ref()?;
                let (split, amount) = match p.split {
                    PieSplit::Automatic => (SPLITS[0], None),
                    PieSplit::Last(n) => (SPLITS[1], Some(f64::from(n))),
                    PieSplit::Below(v) => (SPLITS[2], Some(v)),
                    PieSplit::BelowPercent(v) => (SPLITS[3], Some(v)),
                };
                match key {
                    "plot" => Some(if p.bar { "bar" } else { "pie" }.into()),
                    "split" => Some(split.into()),
                    "amount" => amount.map(|v| v.to_string()),
                    "size" => Some(p.size.to_string()),
                    "gap" => Some(p.gap.to_string()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Does what the tools here name. None for any other tool.
    pub(super) fn use_plot(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        match id {
            ADD => Some(self.add_plot(told)),
            CHANGE => Some(self.change_plot(told)),
            TURN | SECOND => Some(self.set_plot(id, told)),
            _ => None,
        }
    }

    /// A chart that was given a plain kind is that, and no more.
    pub(super) fn no_shape(&mut self) {
        let Some((chart, Some(_))) = self.plot(None) else {
            return;
        };
        let (si, id) = (self.at(), chart.id);
        let wb = self.s.active_mut().map(|d| Arc::make_mut(&mut d.wb));
        if let Some(sheet) = wb.and_then(|wb| wb.sheet_mut(si))
            && let Some(o) = sheet.chart_options.get_mut(&id)
        {
            (o.of_pie, o.depth) = (None, None);
        }
    }

    fn add_plot(&mut self, told: &Value) -> Result<String> {
        if let Some(Some(why)) = self.plot_off(ADD) {
            return Err(OfficeError(why));
        }
        let (kind, plain, sub) = named(told)?;
        let mut params = json!({ "type": plain, "subtype": sub });
        for key in ["title", "at"] {
            if let Some(v) = told.get(key).filter(|v| !v.is_null()) {
                params[key] = v.clone();
            }
        }
        let si = self.at();
        let done = self.s.grouped("Chart", |s| {
            let made = s.execute_headless("insert.chart", params)?;
            let id = made["chart"].as_u64().unwrap_or_default() as u32;
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            shape(wb, si, id, kind);
            Ok(id)
        });
        let id = done.map_err(fail)?;
        self.choose(Some(id));
        Ok(String::new())
    }

    fn change_plot(&mut self, told: &Value) -> Result<String> {
        if self.sheet().protection.is_some() {
            return Err(error(LOCKED));
        }
        let here = self.plot(told["chart"].as_u64());
        let (chart, options) = here.ok_or_else(|| error(NO_CHART))?;
        let wanted = told["kind"].as_str().unwrap_or_default();
        if kind_of(chart, options).unwrap_or(FLAT) == wanted {
            return Ok(String::new());
        }
        let id = chart.id;
        let plain = match wanted {
            FLAT => None,
            _ => {
                let (_, plain, sub) = named(told)?;
                Some(json!({ "chart": id, "type": plain, "subtype": sub }))
            }
        };
        let kind = wanted.to_string();
        let si = self.at();
        let done = self.s.grouped("Change Chart Type", |s| {
            if let Some(params) = plain {
                s.execute_headless("chart.changeType", params)?;
            }
            shape(Arc::make_mut(&mut s.doc_mut()?.wb), si, id, &kind);
            Ok(())
        });
        done.map(|()| String::new()).map_err(fail)
    }

    fn set_plot(&mut self, id: &str, told: &Value) -> Result<String> {
        if self.sheet().protection.is_some() {
            return Err(error(LOCKED));
        }
        let here = self.plot(told["chart"].as_u64());
        let missing = if id == TURN { NO_DEPTH } else { NO_SECOND };
        let Some((chart, Some(now))) = here else {
            return Err(error(missing));
        };
        let mut o = now.clone();
        if id == TURN {
            let d = o.depth.as_mut().ok_or_else(|| error(missing))?;
            d.turn = within(told, "turn", (0.0, 359.0))?.unwrap_or(d.turn);
            d.tilt = within(told, "tilt", (0.0, 90.0))?.unwrap_or(d.tilt);
            d.deep = within(told, "depth", (20.0, 2000.0))?.unwrap_or(d.deep);
        } else {
            let p = o.of_pie.as_mut().ok_or_else(|| error(missing))?;
            p.bar = told["plot"].as_str().map_or(p.bar, |w| w == "bar");
            p.size = within(told, "size", (5.0, 200.0))?.unwrap_or(p.size);
            p.gap = within(told, "gap", (0.0, 500.0))?.unwrap_or(p.gap);
            p.split = split(told, p.split)?;
        }
        if o == *now {
            return Ok(String::new());
        }
        let (si, id) = (self.at(), chart.id);
        let done = self.s.grouped("Chart", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            if let Some(sheet) = wb.sheet_mut(si) {
                sheet.chart_options.insert(id, o);
            }
            Ok(())
        });
        done.map(|()| String::new()).map_err(fail)
    }
}

/// The kind a form or a step tells of.
fn named(told: &Value) -> Result<(&'static str, &'static str, &'static str)> {
    let kind = told["kind"].as_str().unwrap_or_default();
    let found = KINDS.iter().find(|(k, ..)| *k == kind);
    found
        .copied()
        .ok_or_else(|| error("There is no such chart"))
}

/// Which slices go to the second plot, from what is told and what was.
fn split(told: &Value, now: PieSplit) -> Result<PieSplit> {
    let amount = told["amount"].as_f64();
    let word = told["split"].as_str().unwrap_or(match now {
        PieSplit::Automatic => SPLITS[0],
        PieSplit::Last(_) => SPLITS[1],
        PieSplit::Below(_) => SPLITS[2],
        PieSplit::BelowPercent(_) => SPLITS[3],
    });
    let was = match now {
        PieSplit::Automatic => None,
        PieSplit::Last(n) => Some(f64::from(n)),
        PieSplit::Below(v) | PieSplit::BelowPercent(v) => Some(v),
    };
    if word == SPLITS[0] {
        return Ok(PieSplit::Automatic);
    }
    let amount = amount.or(was).filter(|v| *v >= 0.0);
    let amount = amount.ok_or_else(|| error("Give an amount of 0 or more"))?;
    Ok(match word {
        "last" => PieSplit::Last(amount.round().min(1e6) as u32),
        "lessThan" => PieSplit::Below(amount),
        _ => PieSplit::BelowPercent(amount),
    })
}

/// What a chart is of the kinds here.
fn kind_of(chart: &Chart, options: Option<&ChartOptions>) -> Option<&'static str> {
    use ChartKind::*;
    let o = options?;
    if let Some(p) = &o.of_pie {
        return Some(if p.bar { "barOfPie" } else { "pieOfPie" });
    }
    o.depth.as_ref()?;
    Some(match chart.kind {
        Pie => "pie3D",
        ColumnClustered => "column3D",
        ColumnStacked => "columnStacked3D",
        ColumnStacked100 => "columnStacked100In3D",
        BarClustered => "bar3D",
        BarStacked => "barStacked3D",
        BarStacked100 => "barStacked100In3D",
        _ => return None,
    })
}

/// Makes a chart of the sheet one of the kinds here.
fn shape(wb: &mut gridcraft_model::Workbook, si: usize, id: u32, kind: &str) {
    let Some(sheet) = wb.sheet_mut(si) else {
        return;
    };
    let Some(chart) = sheet.charts.iter_mut().find(|c| c.id == id) else {
        return;
    };
    let mut o = sheet.chart_options.get(&id).cloned().unwrap_or_default();
    give(&mut o, kind, chart);
    if o.depth.is_some() {
        for s in &mut chart.series {
            s.trendlines.clear();
            s.secondary = false;
        }
    }
    if o.is_empty() {
        sheet.chart_options.remove(&id);
    } else {
        sheet.chart_options.insert(id, o);
    }
}

// ---- In the file ---------------------------------------------------------

/// The one group of a chart part, where it has only one.
fn group<'a, 'i>(doc: &'a Document<'i>) -> Option<(Xml<'a, 'i>, Xml<'a, 'i>)> {
    let chart = kid(doc.root_element(), "chart")?;
    let plot = kid(chart, "plotArea")?;
    let mut all = (plot.children()).filter(|g| g.tag_name().name().ends_with("Chart"));
    let one = all.next()?;
    all.next().is_none().then_some((chart, one))
}

fn told(n: Xml, name: &str) -> Option<f64> {
    let v = val(n, name)?.trim().trim_end_matches('%');
    v.parse().ok().filter(|v: &f64| v.is_finite())
}

/// What a chart part says of the second plot of a pie, and of its depth.
pub(super) fn read(xml: &str) -> (Option<OfPie>, Option<Depth>) {
    let Ok(doc) = Document::parse(xml) else {
        return (None, None);
    };
    let Some((chart, group)) = group(&doc) else {
        return (None, None);
    };
    match group.tag_name().name() {
        "ofPieChart" => (Some(read_pie(group)), None),
        "pie3DChart" => (None, Some(read_depth(chart, group, true))),
        // Rows of columns one behind the other are not drawn here.
        "bar3DChart" if val(group, "grouping") != Some("standard") => {
            (None, Some(read_depth(chart, group, false)))
        }
        _ => (None, None),
    }
}

fn read_pie(group: Xml) -> OfPie {
    let at = told(group, "splitPos");
    let usual = OfPie::default();
    let number = |name: &str, or: u16, most: f64| {
        told(group, name).map_or(or, |v| v.clamp(0.0, most).round() as u16)
    };
    OfPie {
        bar: val(group, "ofPieType") == Some("bar"),
        split: match (val(group, "splitType"), at) {
            (Some("pos"), Some(v)) => PieSplit::Last(v.clamp(0.0, 1e6).round() as u32),
            (Some("val"), Some(v)) => PieSplit::Below(v),
            (Some("percent"), Some(v)) => PieSplit::BelowPercent(v),
            _ => PieSplit::Automatic,
        },
        size: number("secondPieSize", usual.size, 200.0).max(5),
        gap: number("gapWidth", usual.gap, 500.0),
    }
}

fn read_depth(chart: Xml, group: Xml, pie: bool) -> Depth {
    let view = kid(chart, "view3D");
    let number = |name: &str| view.and_then(|v| told(v, name));
    let usual = Depth::new(pie);
    let degrees = |v: f64| v.rem_euclid(360.0).round() as u16 % 360;
    Depth {
        tilt: number("rotX").map_or(usual.tilt, |v| v.clamp(0.0, 90.0).round() as u16),
        turn: number("rotY").map_or(usual.turn, degrees),
        deep: number("depthPercent").map_or(usual.deep, |v| v.clamp(20.0, 2000.0).round() as u16),
        shape: val(group, "shape").map_or(usual.shape, str::to_string),
    }
}

/// A chart part made the kind `wanted` tells of; None when it is that.
pub(super) fn with_shape(xml: &str, wanted: &ChartOptions) -> Option<String> {
    let (pie, depth) = read(xml);
    if pie == wanted.of_pie && depth == wanted.depth {
        return None;
    }
    let doc = Document::parse(xml).ok()?;
    let (chart, group) = group(&doc)?;
    let name = group.tag_name().name();
    let is_pie = matches!(name, "pieChart" | "pie3DChart" | "ofPieChart");
    if !is_pie && !matches!(name, "barChart" | "bar3DChart") {
        return None;
    }
    let to = match (is_pie, &wanted.of_pie, &wanted.depth) {
        (true, Some(_), _) => "ofPieChart",
        (true, None, Some(_)) => "pie3DChart",
        (true, None, None) => "pieChart",
        (false, _, Some(_)) => "bar3DChart",
        (false, _, None) => "barChart",
    };
    let c = prefix(xml, group);
    let mut edits = Vec::new();

    // The group under its new name, with what it can hold.
    let mut inside = String::new();
    if let Some(p) = wanted.of_pie.as_ref().filter(|_| is_pie) {
        let kind = if p.bar { "bar" } else { "pie" };
        inside += &format!("<{c}ofPieType val=\"{kind}\"/>");
    }
    let solid = to.ends_with("3DChart");
    let keep = |names: &[&str]| -> String {
        let all = group
            .children()
            .filter(|n| names.contains(&n.tag_name().name()));
        all.map(|n| without(xml, n, solid)).collect()
    };
    inside += &keep(&["barDir", "grouping", "varyColors"]);
    inside += &keep(&["ser"]);
    inside += &keep(&["dLbls"]);
    if let Some(p) = wanted.of_pie.as_ref().filter(|_| is_pie) {
        let split = match p.split {
            // Excel says nothing then, and does not take the word for it.
            PieSplit::Automatic => None,
            PieSplit::Last(n) => Some(("pos", f64::from(n))),
            PieSplit::Below(v) => Some(("val", v)),
            PieSplit::BelowPercent(v) => Some(("percent", v)),
        };
        let split = split.map_or_else(String::new, |(kind, at)| {
            format!("<{c}splitType val=\"{kind}\"/><{c}splitPos val=\"{at}\"/>")
        });
        inside += &format!(
            "<{c}gapWidth val=\"{}\"/>{split}<{c}secondPieSize val=\"{}\"/><{c}serLines/>",
            p.gap, p.size
        );
    }
    if !is_pie {
        inside += &keep(&["gapWidth"]);
        let axes = group.children().filter(|n| n.tag_name().name() == "axId");
        let axes: String = axes.take(2).map(|n| &xml[n.range()]).collect();
        if let Some(d) = &wanted.depth {
            inside += &keep(&["gapDepth"]);
            inside += &format!("<{c}shape val=\"{}\"/>{axes}<{c}axId val=\"0\"/>", d.shape);
        } else {
            if matches!(val(group, "grouping"), Some("stacked" | "percentStacked")) {
                inside += &format!("<{c}overlap val=\"100\"/>");
            }
            inside += &axes;
        }
    }
    edits.push((group.range(), format!("<{c}{to}>{inside}</{c}{to}>")));

    // How it is looked at, before the plot.
    let around = ["view3D", "floor", "sideWall", "backWall"];
    let old = |n: &Node| around.contains(&n.tag_name().name());
    let walls = |n: &Node| wanted.depth.is_none() || n.tag_name().name() == "view3D";
    edits.extend((chart.children().filter(old).filter(walls)).map(|n| (n.range(), String::new())));
    if let Some(d) = &wanted.depth {
        let first = chart
            .children()
            .find(|n| old(n) || n.tag_name().name() == "plotArea")?;
        let at = first.range().start;
        let view = format!(
            "<{c}view3D><{c}rotX val=\"{}\"/><{c}rotY val=\"{}\"/><{c}depthPercent val=\"{}\"/>\
             <{c}rAngAx val=\"{}\"/></{c}view3D>",
            d.tilt,
            d.turn,
            d.deep,
            u8::from(!is_pie)
        );
        edits.push((at..at, view));
    }
    Some(edited(xml, edits))
}

/// The text of a part of a group, without what a chart of solids cannot
/// have when it becomes one.
fn without(xml: &str, n: Xml, solid: bool) -> String {
    let from = n.range().start;
    let text = &xml[n.range()];
    if !solid {
        return text.into();
    }
    let gone = ["errBars", "trendline", "dLblPos"];
    let gone = (n.descendants()).filter(|d| gone.contains(&d.tag_name().name()));
    // A label's place within a trendline that goes is gone with it.
    let whole = gone.filter(|d| {
        !d.ancestors()
            .skip(1)
            .any(|a| a.tag_name().name() == "trendline")
    });
    let edits = whole.map(|d| (d.range().start - from..d.range().end - from, String::new()));
    edited(text, edits.collect())
}

#[cfg(test)]
mod tests;
