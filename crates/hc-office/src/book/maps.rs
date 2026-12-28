//! Map charts: the countries or states of the data, each in the colour of
//! its value.
//!
//! GridCraft has no such chart, and drops the ones of a file. Here one is a
//! treemap with [`MapOptions`] beside it (`Sheet::chart_options`), which our
//! copy of the chart crate draws as a map from outlines the app carries, so
//! nothing is fetched. In the file it is Excel's own map chart: what the
//! engine reads and writes as a treemap is turned from and into one.

use std::sync::Arc;

use gridcraft_chart::map_misses;
use gridcraft_model::{Chart, ChartKind, MapArea, MapOptions, Workbook};
use roxmltree::{Document, Node};
use serde_json::{Value, json};

use super::{Book, fail};
use crate::package::{Package, escape};
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

const ADD: &str = "insert.mapChart";
const LOOK: &str = "chart.mapOptions";

const NO_MAP: &str = "Click a map chart first";
const LOCKED: &str = "The sheet is protected. Unprotect it first";
const NO_DATA: &str = "Select two columns first: the countries or states, and a value for each";
const NOT_FOUND: &str = "None of these names is on the map";

/// Stands in the title of a chart on its way through the engine, with the
/// number of its map after it.
const MARK: char = '\u{E0F1}';

const CHART_TYPE: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
/// The version of the format that has maps: a program that does not know it
/// shows the words the engine puts in place of the chart.
const NEEDS: &str = "http://schemas.microsoft.com/office/drawing/2016/5/10/chartex";

const AREAS: [(&str, MapArea); 3] = [
    ("automatic", MapArea::Automatic),
    ("onlyData", MapArea::Data),
    ("world", MapArea::World),
];

fn error(why: &str) -> OfficeError {
    OfficeError(why.into())
}

/// The tools for the panel.
pub(super) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: String::new(),
        needed: false,
    };
    let area = || {
        let all = AREAS.iter().map(|(w, _)| w.to_string()).collect();
        ask("area", "Map area", Kind::Choice(all))
    };
    let names = || ask("names", "Names of places", Kind::Switch);
    vec![
        Tool {
            id: ADD,
            label: "Map Chart",
            tab: "Insert".into(),
            group: "Charts".into(),
            asks: vec![ask("title", "Title", Kind::Text), area(), names()],
        },
        Tool {
            id: LOOK,
            label: "Map Options",
            tab: "Chart Design".into(),
            group: "Chart Layouts".into(),
            asks: vec![
                area(),
                names(),
                ask("values", "Values", Kind::Switch),
                ask("low", "Color of the smallest value", Kind::Color),
                ask("middle", "Color in the middle", Kind::Color),
                ask("high", "Color of the largest value", Kind::Color),
            ],
        },
    ]
}

fn color(text: &str) -> Option<[u8; 3]> {
    let n = u32::from_str_radix(text.trim().trim_start_matches('#'), 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes();
    (text.trim().trim_start_matches('#').len() == 6).then_some([r, g, b])
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

/// Sets what is told of a map.
fn set(o: &mut MapOptions, told: &Value) {
    if let Some(area) = told["area"].as_str() {
        let found = AREAS.iter().find(|(w, _)| *w == area);
        o.area = found.map_or(o.area, |(_, a)| *a);
    }
    if let Some(on) = told["names"].as_bool() {
        o.names = on;
    }
    for (key, to) in [
        ("low", &mut o.low),
        ("middle", &mut o.middle),
        ("high", &mut o.high),
    ] {
        if let Some(c) = told[key].as_str().and_then(color) {
            *to = Some(c);
        }
    }
}

impl Book {
    fn map(&self) -> Option<(&Chart, &MapOptions)> {
        let sheet = self.sheet();
        let map = |c: &Chart| sheet.chart_options.get(&c.id)?.map.as_ref();
        let mut all = sheet.charts.iter().filter_map(|c| Some((c, map(c)?)));
        match self.chosen {
            Some(id) => all.find(|(c, _)| c.id == id),
            None => all.next().filter(|_| all.next().is_none()),
        }
    }

    /// Why one of the tools here cannot be used now; None for other tools.
    pub(super) fn map_off(&self, id: &str) -> Option<Option<String>> {
        let locked = self.sheet().protection.is_some().then_some(LOCKED);
        let why = match id {
            ADD => locked,
            LOOK if self.map().is_none() => Some(NO_MAP),
            LOOK => locked,
            _ => return None,
        };
        Some(why.map(str::to_string))
    }

    /// How the chosen map is, for the form to start from.
    pub(super) fn map_now(&self, id: &str, key: &str) -> Option<String> {
        if id != LOOK {
            return None;
        }
        let (chart, o) = self.map()?;
        let yes = |on: bool| Some(if on { "yes" } else { "no" }.to_string());
        match key {
            "area" => AREAS
                .iter()
                .find(|(_, a)| *a == o.area)
                .map(|(w, _)| w.to_string()),
            "names" => yes(o.names),
            "values" => yes(chart.data_labels),
            "low" => o.low.map(hex),
            "middle" => o.middle.map(hex),
            "high" => o.high.map(hex),
            _ => None,
        }
    }

    /// Does what the tools here name. None for any other tool.
    pub(super) fn use_map(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        match id {
            ADD => Some(self.add_map(told)),
            LOOK => Some(self.change_map(told)),
            _ => None,
        }
    }

    /// A chart that was given a kind is that, and no map any more.
    pub(super) fn no_map(&mut self) {
        let Some((chart, _)) = self.map() else {
            return;
        };
        let (si, id) = (self.at(), chart.id);
        let wb = self.s.active_mut().map(|d| Arc::make_mut(&mut d.wb));
        if let Some(sheet) = wb.and_then(|wb| wb.sheet_mut(si))
            && let Some(o) = sheet.chart_options.get_mut(&id)
        {
            o.map = None;
        }
    }

    fn change_map(&mut self, told: &Value) -> Result<String> {
        if let Some(Some(why)) = self.map_off(LOOK) {
            return Err(OfficeError(why));
        }
        let (chart, now) = self.map().ok_or_else(|| error(NO_MAP))?;
        let (id, labels) = (chart.id, chart.data_labels);
        let mut o = now.clone();
        set(&mut o, told);
        let values = told["values"].as_bool().unwrap_or(labels);
        if o == *now && values == labels {
            return Ok(String::new());
        }
        let si = self.at();
        let done = self.s.grouped("Map Options", |s| {
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            if let Some(sheet) = wb.sheet_mut(si) {
                sheet.chart_options.entry(id).or_default().map = Some(o);
                for c in sheet.charts.iter_mut().filter(|c| c.id == id) {
                    c.data_labels = values;
                }
            }
            Ok(())
        });
        done.map(|()| String::new()).map_err(fail)
    }

    fn add_map(&mut self, told: &Value) -> Result<String> {
        if let Some(Some(why)) = self.map_off(ADD) {
            return Err(OfficeError(why));
        }
        let mut params = json!({ "type": "treemap" });
        for key in ["title", "range", "at", "width", "height"] {
            if let Some(v) = told.get(key).filter(|v| !v.is_null()) {
                params[key] = v.clone();
            }
        }
        let mut options = MapOptions::default();
        set(&mut options, told);
        let si = self.at();
        let mut refused = None;
        let done = self.s.grouped("Map Chart", |s| {
            let made = s.execute_headless("insert.chart", params)?;
            let id = made["chart"].as_u64().unwrap_or_default() as u32;
            let wb = Arc::make_mut(&mut s.doc_mut()?.wb);
            match settle(wb, si, id, options) {
                Ok(missing) => Ok((id, missing)),
                Err(why) => {
                    refused = Some(why);
                    // Takes the chart away again.
                    Err(gridcraft_engine::EngineError::NoDocument)
                }
            }
        });
        if let Some(why) = refused {
            return Err(error(why));
        }
        let (id, missing) = done.map_err(fail)?;
        self.choose(Some(id));
        Ok(if missing.is_empty() {
            String::new()
        } else {
            // Not a list without end in one line.
            let more = if missing.len() > 8 { ", …" } else { "" };
            let some = missing.iter().take(8).map(String::as_str);
            let some: Vec<&str> = some.collect();
            format!("Not on the map: {}{more}", some.join(", "))
        })
    }
}

/// Makes a map of a treemap that was just put in: the columns of words are
/// the places, the first one after them has the values. Returns the names
/// that are not on the map.
fn settle(
    wb: &mut Workbook,
    si: usize,
    id: u32,
    mut options: MapOptions,
) -> std::result::Result<Vec<String>, &'static str> {
    let at = (wb.sheet(si))
        .and_then(|s| s.charts.iter().position(|c| c.id == id))
        .ok_or(NO_DATA)?;
    let chart = wb.sheet(si).map(|s| s.charts[at].clone()).ok_or(NO_DATA)?;
    let data = gridcraft_chart::resolve(wb, si, &chart);
    let numbers = |i: usize| data.series[i].values.iter().any(Option::is_some);
    let first = (0..data.series.len()).find(|i| numbers(*i));
    options.words = first.is_none();
    let value = first.unwrap_or(0);
    let Some(mut series) = chart.series.get(value).cloned() else {
        return Err(NO_DATA);
    };
    let Some(mut places) = series.categories.clone() else {
        return Err(NO_DATA);
    };
    // Countries, then their states: both columns say where.
    if let Some(last) = value.checked_sub(1).and_then(|i| chart.series.get(i))
        && let (Some((from, _)), Some((_, to))) =
            (places.split_once(':'), last.values.rsplit_once(':'))
    {
        places = format!("{from}:{to}");
    }
    series.categories = Some(places);
    let sheet = wb.sheet_mut(si).ok_or(NO_DATA)?;
    sheet.charts[at].series = vec![series];
    let more = sheet.chart_options.entry(id).or_default();
    more.map = Some(options);
    let chart = sheet.charts[at].clone();
    let data = gridcraft_chart::resolve(wb, si, &chart);
    let missing = map_misses(&data);
    let mut names: Vec<&str> = data.categories.iter().map(|c| c.trim()).collect();
    names.retain(|n| !n.is_empty());
    names.sort_unstable();
    names.dedup();
    if missing.len() >= names.len() {
        return Err(NOT_FOUND);
    }
    Ok(missing)
}

// ---- In the file ---------------------------------------------------------

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn inside<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.descendants().filter(move |c| c.tag_name().name() == name)
}

/// A color of the file: one of its own, or the name of one of the theme with
/// how much of it is left when it is made lighter or darker.
#[derive(Clone, Debug)]
enum Told {
    Rgb([u8; 3]),
    Theme(u8, f64, f64),
}

impl Told {
    fn read(n: Node) -> Option<Self> {
        let c = n.children().find(Node::is_element)?;
        let val = c.attribute("val")?;
        if c.tag_name().name() == "srgbClr" {
            return color(val).map(Told::Rgb);
        }
        let place = match val {
            "bg1" | "lt1" => 0,
            "tx1" | "dk1" => 1,
            "bg2" | "lt2" => 2,
            "tx2" | "dk2" => 3,
            _ => 3 + val.strip_prefix("accent")?.parse::<u8>().ok()?,
        };
        let part = |name: &str| {
            let v = kid(c, name)?.attribute("val")?;
            Some(v.parse::<f64>().ok()? / 100_000.0)
        };
        let whole = part("lumMod").unwrap_or(1.0);
        Some(Told::Theme(place, whole, part("lumOff").unwrap_or(0.0)))
    }

    fn color(&self, wb: &Workbook) -> Option<[u8; 3]> {
        match self {
            Told::Rgb(c) => Some(*c),
            Told::Theme(place, part, more) => {
                let c = gridcraft_model::Color::Theme(*place, 0).resolve(&wb.theme)?;
                let one = |v: u8| (f64::from(v) * part + 255.0 * more).clamp(0.0, 255.0);
                Some(c.map(|v| one(v).round() as u8))
            }
        }
    }
}

/// A map of the file, on its way through the engine.
#[derive(Clone, Debug, Default)]
pub(super) struct Kept {
    options: MapOptions,
    colors: [Option<Told>; 3],
    title: Option<String>,
}

/// Text to put in place of a stretch of a part.
type Edit = (std::ops::Range<usize>, String);

pub(super) fn edited(xml: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(xml.len() + 512);
    let mut from = 0;
    for (range, text) in edits {
        if range.start < from {
            continue;
        }
        out.push_str(&xml[from..range.start]);
        out.push_str(&text);
        from = range.end;
    }
    out.push_str(&xml[from..]);
    out
}

/// A file with its maps as treemaps the engine reads, their numbers in place
/// of their titles, and the maps. None for a file without any.
pub(super) fn open(file: &[u8]) -> Option<(Vec<u8>, Vec<Kept>)> {
    // The names of the parts stand plainly in a zip file, so that a file
    // without such charts is not unpacked a second time.
    let holds = |part: &[u8]| file.windows(part.len()).any(|w| w == part);
    if !file.starts_with(b"PK") || !holds(b"/chartEx") {
        return None;
    }
    let mut package = Package::read(file).ok()?;
    let names: Vec<String> = (package.names())
        .filter(|n| n.contains("/chartEx") && n.ends_with(".xml"))
        .map(str::to_string)
        .collect();
    let mut kept = Vec::new();
    for name in names {
        let Some(xml) = package.text(&name) else {
            continue;
        };
        if let Some((xml, map)) = as_treemap(&xml, kept.len()) {
            package.set(&name, xml.into_bytes());
            kept.push(map);
        }
    }
    if kept.is_empty() {
        return None;
    }
    Some((package.write().ok()?, kept))
}

fn as_treemap(xml: &str, number: usize) -> Option<(String, Kept)> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let series = inside(root, "series").find(|s| s.attribute("layoutId") == Some("regionMap"))?;
    let chart = kid(root, "chart")?;
    let mut map = Kept::default();
    let mut edits: Vec<Edit> = Vec::new();
    let attribute = |n: Node, name: &str, to: &str, edits: &mut Vec<Edit>| {
        let a = n.attributes().find(|a| a.name() == name);
        edits.extend(a.map(|a| (a.range_value(), to.to_string())));
    };
    for s in inside(root, "series").filter(|s| s.attribute("layoutId") == Some("regionMap")) {
        attribute(s, "layoutId", "treemap", &mut edits);
    }
    let prefix = &xml[chart.range()][1..chart.range().len().min(40)];
    let prefix = prefix
        .split([' ', '>', '/'])
        .next()?
        .strip_suffix("chart")?;
    for dim in inside(root, "numDim") {
        if dim.attribute("type") == Some("colorVal") {
            attribute(dim, "type", "size", &mut edits);
        }
    }
    for dim in inside(root, "strDim").filter(|d| d.attribute("type") == Some("colorStr")) {
        // The words of a map that colours by words, where values stand.
        map.options.words = true;
        let formula = kid(dim, "f").and_then(|f| f.text()).unwrap_or_default();
        let as_size = format!(
            "<{prefix}numDim type=\"size\"><{prefix}f>{}</{prefix}f></{prefix}numDim>",
            escape(formula)
        );
        edits.push((dim.range(), as_size));
    }
    if let Some(colors) = kid(series, "valueColors") {
        let names = ["minColor", "midColor", "maxColor"];
        map.colors = names.map(|n| kid(colors, n).and_then(Told::read));
    }
    if let Some(layout) = kid(series, "layoutPr") {
        let labels = kid(layout, "regionLabelLayout").and_then(|l| l.attribute("val"));
        map.options.names = labels.is_some_and(|l| l != "none");
        if let Some(g) = kid(layout, "geography") {
            map.options.area = match g.attribute("viewedRegionType") {
                Some("dataOnly") => MapArea::Data,
                Some("world") => MapArea::World,
                _ => MapArea::Automatic,
            };
            map.options.kept = Some(xml[g.range()].to_string());
        }
    }
    let title = kid(chart, "title");
    map.title = title.and_then(|t| {
        let data = inside(t, "txData").next().and_then(|d| kid(d, "v")?.text());
        let runs = || inside(t, "t").filter_map(|n| n.text()).collect::<String>();
        let text = data.map_or_else(runs, str::to_string);
        // A title without words is the series' name, as with every chart.
        (!text.is_empty()).then_some(text)
    });
    let marked = format!(
        "<{prefix}title><{prefix}tx><{prefix}txData><{prefix}v>{MARK}{number}</{prefix}v></{prefix}txData></{prefix}tx></{prefix}title>"
    );
    match title {
        Some(t) => edits.push((t.range(), marked)),
        None => {
            let area = kid(chart, "plotArea")?.range().start;
            edits.push((area..area, marked));
            // Excel writes an empty title out where there is none to show.
            map.title = Some(String::new());
        }
    }
    Some((edited(xml, edits), map))
}

/// Makes the marked treemaps of a workbook maps again.
pub(super) fn read(wb: &mut Workbook, kept: &[Kept]) {
    for si in 0..wb.sheets.len() {
        let found: Vec<(u32, &Kept)> = (wb.sheets[si].charts.iter())
            .filter_map(|c| {
                let number = c.title.as_deref()?.strip_prefix(MARK)?;
                Some((c.id, kept.get(number.parse::<usize>().ok()?)?))
            })
            .collect();
        for (id, map) in found {
            let mut o = map.options.clone();
            let [low, middle, high] = map.colors.clone().map(|c| c.and_then(|c| c.color(wb)));
            (o.low, o.middle, o.high) = (low, middle, high);
            let Some(sheet) = wb.sheet_mut(si) else {
                continue;
            };
            for c in sheet.charts.iter_mut().filter(|c| c.id == id) {
                c.title = map.title.clone();
            }
            sheet.chart_options.entry(id).or_default().map = Some(o);
        }
    }
}

/// Puts the maps of `wb` in a file the engine made of it, where they are
/// treemaps.
pub(super) fn write(wb: &Workbook, file: Vec<u8>) -> Result<Vec<u8>> {
    let any = |s: &gridcraft_model::Sheet| s.chart_options.values().any(|o| o.map.is_some());
    if !file.starts_with(b"PK") || !wb.sheets.iter().any(|s| any(s)) {
        return Ok(file);
    }
    let mut package = Package::read(&file)?;
    let charts =
        (wb.sheets.iter().enumerate()).flat_map(|(si, s)| s.charts.iter().map(move |c| (si, s, c)));
    // The engine numbers the parts by the place of their chart in the file.
    for (i, (si, sheet, chart)) in charts.enumerate() {
        let map = sheet
            .chart_options
            .get(&chart.id)
            .and_then(|o| o.map.as_ref());
        let Some(map) = map.filter(|_| chart.kind == ChartKind::Treemap) else {
            continue;
        };
        let name = format!("xl/charts/chartEx{}.xml", i + 1);
        let Some(xml) = package.text(&name) else {
            continue;
        };
        if let Some(xml) = as_map(&xml, wb, si, chart, map) {
            package.set(&name, xml.into_bytes());
            needs_maps(&mut package, &name);
        }
    }
    package.write()
}

fn as_map(xml: &str, wb: &Workbook, si: usize, chart: &Chart, map: &MapOptions) -> Option<String> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let mut edits: Vec<Edit> = Vec::new();
    for dim in inside(root, "numDim") {
        let body = dim.children().filter(Node::is_element);
        let body: String = body.map(|c| &xml[c.range()]).collect();
        edits.push((
            dim.range(),
            if map.words {
                format!("<cx:strDim type=\"colorStr\">{body}</cx:strDim>")
            } else {
                format!("<cx:numDim type=\"colorVal\">{body}</cx:numDim>")
            },
        ));
    }
    let data = gridcraft_chart::resolve(wb, si, chart);
    let [r, g, b, _] = data.series.first().map_or([0; 4], |s| s.color);
    let high = map.high.unwrap_or([r, g, b]);
    let light = |v: u8| (f64::from(v) + (255.0 - f64::from(v)) * 0.8).round() as u8;
    let low = map.low.unwrap_or(high.map(light));
    for s in inside(root, "series") {
        let a = s.attributes().find(|a| a.name() == "layoutId")?;
        edits.push((a.range_value(), "regionMap".into()));
        // The colours of single boxes, and how the boxes lie.
        for name in ["dataPt", "layoutPr", "dataLabels"] {
            let all = s.children().filter(|c| c.tag_name().name() == name);
            edits.extend(all.map(|c| (c.range(), String::new())));
        }
        let id = kid(s, "dataId")?;
        let mut before = String::new();
        if !map.words {
            let one = |name: &str, c: [u8; 3]| {
                format!("<cx:{name}><a:srgbClr val=\"{}\"/></cx:{name}>", hex(c))
            };
            let end = |name: &str| format!("<cx:{name}><cx:extremeValue/></cx:{name}>");
            let (mid, half) = match map.middle {
                Some(c) => (
                    one("midColor", c),
                    "<cx:mid><cx:percent val=\"50\"/></cx:mid>",
                ),
                None => (String::new(), ""),
            };
            before = format!(
                "<cx:valueColors>{}{mid}{}</cx:valueColors>\
                 <cx:valueColorPositions count=\"{}\">{}{half}{}</cx:valueColorPositions>",
                one("minColor", low),
                one("maxColor", high),
                if map.middle.is_some() { 3 } else { 2 },
                end("min"),
                end("max"),
            );
        }
        if chart.data_labels {
            before.push_str(
                "<cx:dataLabels><cx:visibility seriesName=\"0\" categoryName=\"0\" value=\"1\"/></cx:dataLabels>",
            );
        }
        edits.push((id.range().start..id.range().start, before));
        let names = if map.names { "bestFitOnly" } else { "none" };
        let after = format!(
            "<cx:layoutPr><cx:regionLabelLayout val=\"{names}\"/>{}</cx:layoutPr>",
            geography(map, &data.categories)
        );
        edits.push((id.range().end..id.range().end, after));
    }
    Some(edited(xml, edits))
}

/// What Excel keeps of where the places are: as it was in the file, or
/// enough for Excel to look them up itself.
fn geography(map: &MapOptions, places: &[String]) -> String {
    let view = match map.area {
        MapArea::Automatic => None,
        MapArea::Data => Some("dataOnly"),
        MapArea::World => Some("world"),
    };
    if let Some(kept) = &map.kept {
        let bare = format!("<x xmlns:cx=\"-\" xmlns:a=\"-\" xmlns:r=\"-\">{kept}</x>");
        let was = Document::parse(&bare).ok().and_then(|d| {
            let g = d.root_element().first_element_child()?;
            let a = g.attributes().find(|a| a.name() == "viewedRegionType");
            let end = bare[g.range().start..].find([' ', '>', '/'])?;
            Some((
                a.map(|a| (a.range(), a.value().to_string())),
                g.range().start + end,
            ))
        });
        let Some((was, name_end)) = was else {
            // Written with names of its own: as it is, or not at all.
            return kept.clone();
        };
        let lead = bare.len() - kept.len() - "</x>".len();
        let put = |r: std::ops::Range<usize>, text: String| {
            edited(kept, vec![(r.start - lead..r.end - lead, text)])
        };
        // Views of one country and the like stay while nothing else is asked.
        let known = |v: &str| matches!(v, "dataOnly" | "world");
        return match (was, view) {
            (Some((_, w)), Some(v)) if w == v => kept.clone(),
            (Some((r, _)), Some(v)) => put(r, format!("viewedRegionType=\"{v}\"")),
            (Some((r, w)), None) if known(&w) => put(r, String::new()),
            (None, Some(v)) => put(name_end..name_end, format!(" viewedRegionType=\"{v}\"")),
            _ => kept.clone(),
        };
    }
    let view = view.map_or(String::new(), |v| format!("viewedRegionType=\"{v}\" "));
    let arabic = places.iter().any(|p| crate::docx::has_rtl(p));
    let (language, region) = if arabic {
        ("ar-SA", "SA")
    } else {
        ("en-US", "US")
    };
    format!(
        "<cx:geography {view}cultureLanguage=\"{language}\" cultureRegion=\"{region}\" attribution=\"Powered by Bing\"/>"
    )
}

/// Says in the drawing that the chart in `part` needs a program that knows
/// maps.
fn needs_maps(package: &mut Package, part: &str) {
    let drawings: Vec<String> = (package.names())
        .filter(|n| n.starts_with("xl/drawings/drawing") && n.ends_with(".xml"))
        .map(str::to_string)
        .collect();
    for drawing in drawings {
        let rel = (package.rels(&drawing).into_iter())
            .find(|r| r.kind == CHART_TYPE && crate::package::resolve(&drawing, &r.target) == part);
        let (Some(rel), Some(xml)) = (rel, package.text(&drawing)) else {
            continue;
        };
        let Ok(doc) = Document::parse(&xml) else {
            continue;
        };
        let of_it = |c: &Node| {
            inside(*c, "chart").any(|n| {
                n.attributes()
                    .any(|a| a.name() == "id" && a.value() == rel.id)
            })
        };
        let Some(choice) = inside(doc.root_element(), "Choice").find(of_it) else {
            continue;
        };
        let start = choice.range().start;
        let Some(end) = xml[start..].find('>') else {
            continue;
        };
        let name = xml[start + 1..]
            .split([' ', '>'])
            .next()
            .unwrap_or("mc:Choice");
        let open = format!("<{name} xmlns:cx4=\"{NEEDS}\" Requires=\"cx4\">");
        let changed = edited(&xml, vec![(start..start + end + 1, open)]);
        package.set(&drawing, changed.into_bytes());
        return;
    }
}

/// Whether a chart that changed its kind is still a map.
pub(super) fn stays(chart: &Chart) -> bool {
    chart.kind == ChartKind::Treemap && !chart.series.is_empty()
}

#[cfg(test)]
mod tests;
