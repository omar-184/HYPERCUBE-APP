//! Slicers and timelines of PivotTables in the file. The engine writes a
//! PivotTable with its cache, but knows neither of the two; they are put in
//! the file it made, and read from it, here.
//!
//! In the file a slicer names the items of a field of the cache, chosen or
//! not. A timeline names a period, and the PivotTable has a filter for it.
//! Neither needs its field on the report, while the engine puts every field
//! that is filtered above the report: those rows are taken off again where
//! the file has something better.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use gridcraft_core::date::datetime_from_serial;
use gridcraft_core::{CellRef, RangeRef, Value, number_to_text};
use gridcraft_model::{
    Color, PivotDateGroup, PivotFilter, PivotSlicer, PivotTimeline, Shape, ShapeFormat, ShapeKind,
    TimelineLevel, Workbook,
};
use roxmltree::{Document, Node};

use super::pivot_slicers::{Link, from_iso, iso, link, on_report, shown_filters};
use super::slicers::{
    self, HEAD, Kind, RELS, RELS_2007, X14, X15, free, free_part, led, place_of, sheet_parts,
    with_extension, workbook_part,
};
use crate::Result;
use crate::package::{Package, escape};

const RELS_2011: &str = "http://schemas.microsoft.com/office/2011/relationships";
/// Where a cache of a PivotTable tells its number to slicers.
const EXT_NUMBER: &str = "{725AE2AE-9491-48be-B2B4-4EB974FC3084}";
/// Where a sheet and the workbook list slicers and timelines.
const EXT_SHEET_SLICERS: &str = "{A8765BA9-456A-4dab-B4F3-ACF838C121DE}";
const EXT_SHEET_TIMELINES: &str = "{7E03D99C-DC04-49d9-9315-930204A7B6E9}";
const EXT_BOOK_SLICERS: &str = "{BBE1A952-AA13-448e-AADC-164F8A28A991}";
const EXT_BOOK_TIMELINES: &str = "{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}";
/// That a filter of dates counts whole days.
const EXT_WHOLE_DAYS: &str = "{0605FD5F-26C8-4aeb-8148-2DB25E43C511}";

/// The caches are numbered from here; any number will do.
const FIRST_NUMBER: u32 = 1_734_086_001;
/// The height of a button as Excel makes it.
const ROW_HEIGHT: u32 = 241_300;

/// Every slicer and timeline of a PivotTable, with the sheet it is on.
fn all(wb: &Workbook) -> impl Iterator<Item = (usize, &Shape, &PivotSlicer)> {
    (wb.sheets.iter().enumerate()).flat_map(|(si, sheet)| {
        (sheet.shapes.iter()).filter_map(move |s| Some((si, s, s.format.pivot.as_deref()?)))
    })
}

/// The labels the engine's writer gives the values of a field, by the label
/// the engine shows: a date is shown as one and written as its number.
fn written_labels(wb: &Workbook, link: &Link) -> BTreeMap<String, BTreeSet<String>> {
    let mut made: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for row in &link.source.rows {
        if let Some(value @ Value::Number(n)) = row.get(link.column)
            && seen.insert(n.to_bits())
        {
            let shown = link.label(wb, value).to_lowercase();
            made.entry(shown).or_default().insert(number_to_text(*n));
        }
    }
    made
}

// ------------------------------------------------------------------ writing

/// The workbook as the engine is to write it: without the shapes that stand
/// for slicers, and with every field they are about in the filters. Fields
/// that are not to stand above the report come last, and their rows are
/// gone. None when there is nothing of the kind.
pub(super) fn prepare(wb: &Workbook) -> Option<Workbook> {
    all(wb).next()?;
    let mut made = wb.clone();
    for (home, _, own) in all(wb) {
        let Some(link) = link(wb, home, own) else {
            continue;
        };
        let period = own.timeline.as_ref().and_then(|t| t.period);
        let in_force = period.is_some_and(|p| link.in_force(wb, p));
        // The file has a filter of its own for a period.
        let instead = own.timeline.is_some() && (in_force || link.chosen().is_none());
        let written = written_labels(wb, &link);
        let Some(sheet) = made.sheet_mut(link.sheet) else {
            continue;
        };
        let field = &own.field;
        let Some(pivot) = sheet.pivots.get_mut(link.index) else {
            continue;
        };
        let is = |f: &PivotFilter| f.source_col.eq_ignore_ascii_case(field);
        let report = on_report(pivot, field).is_some();
        let seen = shown_filters(pivot);
        if instead && report {
            pivot.filters.retain(|f| !is(f));
            continue;
        }
        if let Some(chosen) = (pivot.filters.iter_mut().find(|f| is(f)))
            .and_then(|f| f.selected.as_mut())
            .filter(|_| link.group == PivotDateGroup::None)
        {
            *chosen = (chosen.iter())
                .flat_map(|label| match written.get(&label.to_lowercase()) {
                    Some(all) => all.iter().cloned().collect(),
                    None => vec![label.clone()],
                })
                .collect();
        }
        if report {
            continue;
        }
        let row = (pivot.filters.iter())
            .filter(|f| on_report(pivot, &f.source_col).is_none())
            .position(is);
        match row {
            None => pivot.filters.push(PivotFilter {
                source_col: field.clone(),
                selected: None,
            }),
            Some(row) if instead => {
                pivot.filters.retain(|f| !is(f));
                pivot.filters.push(PivotFilter {
                    source_col: field.clone(),
                    selected: None,
                });
                if row < seen
                    && let Some(shown) = pivot.last_range
                {
                    take_row(sheet, link.index, shown, row, seen);
                }
            }
            Some(_) => {}
        }
    }
    for sheet in &mut made.sheets {
        if sheet.shapes.iter().any(|s| s.format.pivot.is_some()) {
            Arc::make_mut(sheet)
                .shapes
                .retain(|s| s.format.pivot.is_none());
        }
    }
    Some(made)
}

/// Takes one of the filters above a report off the sheet; those over it
/// move down, since they stand right above the report.
fn take_row(
    sheet: &mut gridcraft_model::Sheet,
    pivot: usize,
    shown: RangeRef,
    row: usize,
    seen: usize,
) {
    let Some(pivot) = sheet.pivots.get_mut(pivot) else {
        return;
    };
    let top = shown.start.row;
    // The last one goes with the empty row under it.
    let down = if seen == 1 { 2 } else { 1 };
    pivot.last_range = Some(RangeRef::new(
        CellRef::new((top + down).min(pivot.anchor.row), shown.start.col),
        shown.end,
    ));
    let right = shown.end.col.max(shown.start.col + 1);
    let area = RangeRef::new(shown.start, CellRef::new(top + row as u32, right));
    for (at, cell) in sheet.take_cells(area) {
        if at.row < top + row as u32 {
            sheet.set_cell(CellRef::new(at.row + 1, at.col), cell);
        }
    }
}

/// Changes to a part, each in place of a stretch of it.
#[derive(Default)]
struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    fn put(&mut self, at: Range<usize>, text: impl Into<String>) {
        self.0.push((at, text.into()));
    }

    /// Sets or takes off attributes of an element.
    fn attributes(&mut self, xml: &str, n: Node, set: &[(&str, Option<String>)]) {
        let start = n.range().start;
        let end = start + xml[start..].find('>').unwrap_or(0);
        let mut tag = xml[start..end].to_string();
        let closed = tag.ends_with('/');
        if closed {
            tag.pop();
        }
        for (name, value) in set {
            let from = format!(" {name}=\"");
            if let Some(at) = tag.find(&from) {
                let rest = at + from.len();
                let end = rest + tag[rest..].find('"').map_or(0, |i| i + 1);
                tag.replace_range(at..end, "");
            }
            if let Some(value) = value {
                tag += &format!("{from}{}\"", escape(value));
            }
        }
        if closed {
            tag.push('/');
        }
        self.put(start..end, tag);
    }

    fn done(mut self, xml: &str) -> String {
        self.0.sort_by_key(|e| std::cmp::Reverse(e.0.start));
        let mut made = xml.to_string();
        for (at, text) in self.0 {
            made.replace_range(at, &text);
        }
        made
    }
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn kids<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Vec<Node<'a, 'i>> {
    (n.children())
        .filter(|c| c.tag_name().name() == name)
        .collect()
}

fn all_kids<'a, 'i>(n: Option<Node<'a, 'i>>) -> Vec<Node<'a, 'i>> {
    n.map_or_else(Vec::new, |n| {
        n.children().filter(Node::is_element).collect()
    })
}

/// How the file calls a grouping of dates.
fn grouped_by(group: PivotDateGroup) -> &'static str {
    match group {
        PivotDateGroup::Years => "years",
        PivotDateGroup::Quarters => "quarters",
        PivotDateGroup::Months => "months",
        PivotDateGroup::Days => "days",
        PivotDateGroup::None => "",
    }
}

fn cache_fields<'a, 'i>(doc: &'a Document<'i>) -> Vec<Node<'a, 'i>> {
    kid(doc.root_element(), "cacheFields").map_or_else(Vec::new, |n| kids(n, "cacheField"))
}

/// The grouping of a field of the cache: its base and by what.
fn grouping<'a>(field: Node<'a, '_>) -> Option<(Option<usize>, &'a str)> {
    let group = kid(field, "fieldGroup")?;
    let by = kid(group, "rangePr")?.attribute("groupBy")?;
    Some((group.attribute("base").and_then(|b| b.parse().ok()), by))
}

/// The labels of a field's items as the engine's writer names them, in the
/// order of the cache.
fn labels_of(field: Node) -> Vec<String> {
    let items = kid(field, "fieldGroup").and_then(|g| kid(g, "groupItems"));
    all_kids(items.or_else(|| kid(field, "sharedItems")))
        .into_iter()
        .map(|n| {
            let v = n.attribute("v").unwrap_or_default();
            match n.tag_name().name() {
                "m" => "(blank)".into(),
                "b" if v == "1" => "TRUE".into(),
                "b" => "FALSE".into(),
                "n" => v.parse().map_or(v.into(), number_to_text),
                _ => v.to_string(),
            }
        })
        .collect()
}

/// A moment as a file writes it.
fn moment(wb: &Workbook, serial: f64) -> Option<String> {
    let d = datetime_from_serial(wb.date_system, serial)?;
    let day = iso(wb, serial.floor() as i64);
    Some(format!(
        "{day}T{:02}:{:02}:{:02}",
        d.hour, d.minute, d.second
    ))
}

/// The items of a field of dates, written as dates: a timeline takes no
/// numbers. None when some of them are something else.
fn dates_of(wb: &Workbook, field: Node) -> Option<String> {
    let shared = kid(field, "sharedItems")?;
    let (mut items, mut days, mut blank) = (String::new(), Vec::new(), false);
    for n in all_kids(Some(shared)) {
        match n.tag_name().name() {
            "n" => {
                let serial: f64 = n.attribute("v")?.parse().ok()?;
                items += &format!("<d v=\"{}\"/>", moment(wb, serial)?);
                days.push(serial.floor() as i64);
            }
            "m" => {
                items += "<m/>";
                blank = true;
            }
            _ => return None,
        }
    }
    let (first, last) = (days.iter().min()?, days.iter().max()?);
    let count = days.len() + usize::from(blank);
    let mixed = if blank {
        " containsBlank=\"1\""
    } else {
        " containsSemiMixedTypes=\"0\""
    };
    Some(format!(
        "<sharedItems{mixed} containsNonDate=\"0\" containsDate=\"1\" containsString=\"0\" \
         minDate=\"{}T00:00:00\" maxDate=\"{}T00:00:00\" count=\"{count}\">{items}</sharedItems>",
        iso(wb, *first),
        iso(wb, last + 1),
    ))
}

/// A PivotTable in the file, with what its slicers need to know.
struct Written {
    /// The number of its sheet, and its name.
    tab: String,
    name: String,
    /// The number of its cache.
    number: u32,
    /// Its fields: what the file calls each, and its items.
    fields: BTreeMap<String, (String, String)>,
}

/// Puts the slicers and timelines of `wb` in the file the engine made of
/// `ready`, which [`prepare`] gave.
pub(super) fn write(wb: &Workbook, ready: &Workbook, file: Vec<u8>) -> Result<Vec<u8>> {
    if !file.starts_with(b"PK") {
        return Ok(file);
    }
    let mut package = Package::read(&file)?;
    let Some(book) = workbook_part(&package) else {
        return Ok(file);
    };
    let xml = package.text(&book).unwrap_or_default();
    let tabs = tab_numbers(&xml);
    let parts = sheet_parts(&package, &book);
    let mut names: Vec<String> = wb.names.iter().map(|n| n.name.to_lowercase()).collect();
    if let Ok(doc) = Document::parse(&xml) {
        names.extend(
            (doc.descendants())
                .filter(|n| n.tag_name().name() == "definedName")
                .filter_map(|n| Some(n.attribute("name")?.to_lowercase())),
        );
    }
    let mut told = taken_names(&package);
    let mut pivots: BTreeMap<(usize, usize), Written> = BTreeMap::new();
    let mut caches: BTreeMap<(usize, usize, String, bool), (String, String)> = BTreeMap::new();
    for (home, sheet) in wb.sheets.iter().enumerate() {
        let Some(part) = parts.get(&sheet.name) else {
            continue;
        };
        for timelines in [false, true] {
            let (mut list, mut drawn) = (String::new(), Vec::new());
            let own = (sheet.shapes.iter())
                .filter_map(|s| Some((s, s.format.pivot.as_deref()?)))
                .filter(|(_, own)| own.timeline.is_some() == timelines);
            for (shape, own) in own {
                let Some(link) = link(wb, home, own) else {
                    continue;
                };
                let at = (link.sheet, link.index);
                if !pivots.contains_key(&at) {
                    let number = FIRST_NUMBER + pivots.len() as u32;
                    let found = wb.sheet(link.sheet).and_then(|s| {
                        let tab = tabs.get(&s.name)?.clone();
                        pivot_part(
                            &mut package,
                            wb,
                            ready,
                            at,
                            parts.get(&s.name)?,
                            tab,
                            number,
                        )
                    });
                    let Some(found) = found else { continue };
                    pivots.insert(at, found);
                }
                let pivot = &pivots[&at];
                let field = own.field.to_lowercase();
                let Some((title, items)) = pivot.fields.get(&field) else {
                    continue;
                };
                let key = (at.0, at.1, field, timelines);
                let cache = match caches.get(&key) {
                    Some((name, _)) => name.clone(),
                    None => {
                        let xml_of = |name: &str| match &own.timeline {
                            None => slicer_cache(pivot, name, title, items),
                            Some(t) => timeline_cache(wb, &link, pivot, name, title, t),
                        };
                        let made = add_cache(&mut package, timelines, title, &mut names, xml_of);
                        caches.insert(key, made.clone());
                        made.0
                    }
                };
                let name = free(title, " ", &mut told);
                let start = format!(
                    "name=\"{}\" cache=\"{}\" caption=\"{}\"",
                    escape(&name),
                    escape(&cache),
                    escape(&own.caption),
                );
                list += &match &own.timeline {
                    None => {
                        let columns = match own.columns.clamp(1, 20) {
                            1 => String::new(),
                            n => format!(" columnCount=\"{n}\""),
                        };
                        format!("<slicer {start}{columns} rowHeight=\"{ROW_HEIGHT}\"/>")
                    }
                    Some(t) => {
                        let level = level_number(t.level);
                        let first = t.scroll.or_else(|| link.days(wb).first().map(|d| d.0));
                        let scroll = first.map_or(String::new(), |d| {
                            format!(" scrollPosition=\"{}T00:00:00\"", iso(wb, d))
                        });
                        format!(
                            "<timeline {start} level=\"{level}\" selectionLevel=\"{level}\"{scroll}/>"
                        )
                    }
                };
                drawn.push((name, shape.anchor));
            }
            if !drawn.is_empty() {
                add_list(&mut package, part, timelines, &list);
                let kind = if timelines {
                    Kind::Timeline
                } else {
                    Kind::OfPivot
                };
                slicers::draw(&mut package, sheet, part, kind, &drawn);
            }
        }
    }
    for timelines in [true, false] {
        let of = caches.iter().filter(|(k, _)| k.3 == timelines);
        list_caches(&mut package, &book, timelines, of.map(|(_, c)| c));
    }
    package.write()
}

/// The number of each sheet, by its name.
fn tab_numbers(xml: &str) -> BTreeMap<String, String> {
    let Ok(doc) = Document::parse(xml) else {
        return BTreeMap::new();
    };
    (doc.descendants())
        .filter(|n| n.tag_name().name() == "sheet")
        .filter_map(|n| Some((n.attribute("name")?.into(), n.attribute("sheetId")?.into())))
        .collect()
}

/// The names slicers of tables have in the file already.
fn taken_names(package: &Package) -> Vec<String> {
    let parts: Vec<&str> = (package.names())
        .filter(|n| n.contains("/slicers/"))
        .collect();
    let mut all = Vec::new();
    for xml in parts.into_iter().filter_map(|p| package.text(p)) {
        if let Ok(doc) = Document::parse(&xml) {
            let slicers = kids(doc.root_element(), "slicer");
            let names = slicers.iter().filter_map(|n| n.attribute("name"));
            all.extend(names.map(str::to_lowercase));
        }
    }
    all
}

/// Fits a PivotTable and its cache in the file for its slicers.
fn pivot_part(
    package: &mut Package,
    wb: &Workbook,
    ready: &Workbook,
    (sheet, index): (usize, usize),
    part: &str,
    tab: String,
    number: u32,
) -> Option<Written> {
    let pivot = ready.sheet(sheet)?.pivots.get(index)?;
    let (own_part, xml) = (led(package, part, "pivotTable").into_iter())
        .filter_map(|p| Some((p.clone(), package.text(&p)?)))
        .find(|(_, xml)| {
            let doc = Document::parse(xml);
            doc.is_ok_and(|d| d.root_element().attribute("name") == Some(&pivot.name))
        })?;
    let cache_part = led(package, &own_part, "pivotCacheDefinition").pop()?;
    let cache_xml = package.text(&cache_part)?;
    let (doc, cache) = (
        Document::parse(&xml).ok()?,
        Document::parse(&cache_xml).ok()?,
    );
    let (root, cached) = (doc.root_element(), cache_fields(&cache));
    let fields = kid(root, "pivotFields").map_or_else(Vec::new, |n| kids(n, "pivotField"));
    let pages = kid(root, "pageFields").map_or_else(Vec::new, |n| kids(n, "pageField"));
    let (mut edits, mut cache_edits) = (Edits::default(), Edits::default());
    let mut made = BTreeMap::new();
    let mut filters = String::new();
    let mut count = 0;

    // Fields that wait for no row above the report are the last ones.
    let seen = shown_filters(pivot).min(pages.len());
    for page in &pages[seen..] {
        let Some(at) = page.attribute("fld").and_then(|f| f.parse::<usize>().ok()) else {
            continue;
        };
        edits.put(page.range(), "");
        let Some(field) = fields.get(at) else {
            continue;
        };
        let set = [("axis", None), ("multipleItemSelectionAllowed", None)];
        edits.attributes(&xml, *field, &set);
        // One that is chosen alone was told with the row.
        if let Some(only) = page.attribute("item") {
            for item in kid(*field, "items").map_or_else(Vec::new, |n| kids(n, "item")) {
                if item.attribute("x").is_some_and(|x| x != only) {
                    edits.attributes(&xml, item, &[("h", Some("1".into()))]);
                }
            }
        }
    }
    if seen < pages.len() {
        let rows = (seen > 0).then(|| seen.to_string());
        let columns = rows.as_ref().map(|_| "1".to_string());
        let set = [("rowPageCount", rows.clone()), ("colPageCount", columns)];
        edits.attributes(&xml, kid(root, "location")?, &set);
        let list = kid(root, "pageFields")?;
        if seen == 0 {
            edits.0.retain(|e| !list.range().contains(&e.0.start));
            edits.put(list.range(), "");
        } else {
            edits.attributes(&xml, list, &[("count", rows)]);
        }
    }

    for (home, _, own) in all(wb) {
        let Some(link) = link(wb, home, own) else {
            continue;
        };
        if (link.sheet, link.index) != (sheet, index) {
            continue;
        }
        // The columns of the source are the first fields, in their order.
        let at = (cached.iter())
            .position(|f| {
                link.group != PivotDateGroup::None
                    && grouping(*f) == Some((Some(link.column), grouped_by(link.group)))
            })
            .unwrap_or(link.column);
        let field = *cached.get(at)?;
        let key = own.field.to_lowercase();
        let title = field.attribute("name")?;
        made.entry(key)
            .or_insert_with(|| (title.to_string(), items_of(wb, &link, pivot, field)));
        let Some(t) = &own.timeline else { continue };
        // Dates that are grouped are written as dates already.
        let base = *cached.get(link.column)?;
        if kid(base, "fieldGroup").is_none()
            && let Some(dates) = dates_of(wb, base)
        {
            let shared = kid(base, "sharedItems")?;
            let twice = cache_edits.0.iter().any(|e| e.0 == shared.range());
            if !twice {
                cache_edits.put(shared.range(), dates);
                let set = [("numFmtId", Some("14".to_string()))];
                cache_edits.attributes(&cache_xml, base, &set);
            }
        }
        if let Some((from, to)) = t.period.filter(|p| link.in_force(wb, *p)) {
            // Two timelines of one field share the period.
            let start = format!("<filter fld=\"{}\"", link.column);
            if !filters.contains(&start) {
                count += 1;
                filters += &format!(
                    "{start} type=\"dateBetween\" evalOrder=\"-1\" id=\"{count}\" name=\"{}\">\
                     <autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters and=\"1\">\
                     <customFilter operator=\"greaterThanOrEqual\" val=\"{from}\"/>\
                     <customFilter operator=\"lessThanOrEqual\" val=\"{to}\"/></customFilters>\
                     </filterColumn></autoFilter><extLst><ext uri=\"{EXT_WHOLE_DAYS}\" \
                     xmlns:x15=\"{X15}\"><x15:pivotFilter useWholeDay=\"1\"/></ext></extLst></filter>",
                    escape(&own.field),
                );
            }
        }
    }
    if count > 0 {
        let after = kid(root, "pivotTableStyleInfo")?.range().end;
        let all = format!("<filters count=\"{count}\">{filters}</filters>");
        edits.put(after..after, all);
    }
    let cache_made = cache_edits.done(&cache_xml);
    let ext = format!(
        "<ext uri=\"{EXT_NUMBER}\" xmlns:x14=\"{X14}\">\
         <x14:pivotCacheDefinition pivotCacheId=\"{number}\"/></ext>"
    );
    let cache_made = with_extension(&cache_made, &ext, false);
    let table_made = edits.done(&xml);
    let written = Written {
        tab,
        name: pivot.name.clone(),
        number,
        fields: made,
    };
    package.set(&own_part, table_made.into_bytes());
    package.set(&cache_part, cache_made.into_bytes());
    Some(written)
}

/// The items of a slicer as its cache lists them.
fn items_of(
    wb: &Workbook,
    link: &Link,
    pivot: &gridcraft_model::PivotTable,
    field: Node,
) -> String {
    let chosen = (pivot.filters.iter())
        .find(|f| f.source_col.eq_ignore_ascii_case(link.name()))
        .and_then(|f| f.selected.as_ref());
    let chosen: Option<BTreeSet<String>> =
        chosen.map(|all| all.iter().map(|l| l.to_lowercase()).collect());
    // A year has every month, also those the data has no day of.
    let there: Option<BTreeSet<String>> = (link.group != PivotDateGroup::None).then(|| {
        let items = link.items(wb).into_iter();
        items.map(|(l, _)| l.to_lowercase()).collect()
    });
    let mut list = String::new();
    let labels = labels_of(field);
    for (x, label) in labels.iter().enumerate() {
        let label = label.to_lowercase();
        let on = chosen.as_ref().is_none_or(|c| c.contains(&label));
        let on = if on { " s=\"1\"" } else { "" };
        let none = there.as_ref().is_some_and(|t| !t.contains(&label));
        let none = if none { " nd=\"1\"" } else { "" };
        list += &format!("<i x=\"{x}\"{on}{none}/>");
    }
    format!("<items count=\"{}\">{list}</items>", labels.len())
}

fn slicer_cache(pivot: &Written, name: &str, title: &str, items: &str) -> String {
    format!(
        "{HEAD}<slicerCacheDefinition xmlns=\"{X14}\" name=\"{}\" sourceName=\"{}\">\
         <pivotTables><pivotTable tabId=\"{}\" name=\"{}\"/></pivotTables>\
         <data><tabular pivotCacheId=\"{}\">{items}</tabular></data></slicerCacheDefinition>",
        escape(name),
        escape(title),
        pivot.tab,
        escape(&pivot.name),
        pivot.number,
    )
}

fn timeline_cache(
    wb: &Workbook,
    link: &Link,
    pivot: &Written,
    name: &str,
    title: &str,
    t: &PivotTimeline,
) -> String {
    let days = link.days(wb);
    let year = |day: i64| iso(wb, day)[..4].parse::<i64>().unwrap_or(1900);
    let first = days.first().map_or(1900, |d| year(d.0));
    let last = days.last().map_or(first, |d| year(d.0));
    let (kind, period) = match t.period.filter(|p| link.in_force(wb, *p)) {
        Some((from, to)) => (
            "dateBetween",
            format!(
                "<selection startDate=\"{}T00:00:00\" endDate=\"{}T00:00:00\"/>",
                iso(wb, from),
                iso(wb, to)
            ),
        ),
        None => ("unknown", String::new()),
    };
    format!(
        "{HEAD}<timelineCacheDefinition xmlns=\"{X15}\" name=\"{}\" sourceName=\"{}\">\
         <pivotTables><pivotTable tabId=\"{}\" name=\"{}\"/></pivotTables>\
         <state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"{}\" \
         filterType=\"{kind}\">{period}<bounds startDate=\"{first:04}-01-01T00:00:00\" \
         endDate=\"{:04}-01-01T00:00:00\"/></state></timelineCacheDefinition>",
        escape(name),
        escape(title),
        pivot.tab,
        escape(&pivot.name),
        pivot.number,
        last + 1,
    )
}

fn level_number(level: TimelineLevel) -> u32 {
    match level {
        TimelineLevel::Years => 0,
        TimelineLevel::Quarters => 1,
        TimelineLevel::Months => 2,
        TimelineLevel::Days => 3,
    }
}

/// Adds the part of a cache; gives its name and the part.
fn add_cache(
    package: &mut Package,
    timeline: bool,
    title: &str,
    names: &mut Vec<String>,
    xml: impl Fn(&str) -> String,
) -> (String, String) {
    // It has to be a name a workbook can hold.
    let word: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let (start, folder) = if timeline {
        ("NativeTimeline", "xl/timelineCaches/timelineCache")
    } else {
        ("Slicer", "xl/slicerCaches/slicerCache")
    };
    let name = free(&format!("{start}_{word}"), "", names);
    let part = free_part(package, folder);
    package.set(&part, xml(&name).into_bytes());
    let kind = if timeline {
        "application/vnd.ms-excel.timelineCache+xml"
    } else {
        "application/vnd.ms-excel.slicerCache+xml"
    };
    package.ensure_override(&part, kind);
    (name, part)
}

/// Adds the part with the slicers or timelines of a sheet.
fn add_list(package: &mut Package, sheet: &str, timelines: bool, list: &str) {
    let (part, xml, kind, rel) = if timelines {
        (
            free_part(package, "xl/timelines/timeline"),
            format!("{HEAD}<timelines xmlns=\"{X15}\">{list}</timelines>"),
            "application/vnd.ms-excel.timeline+xml",
            format!("{RELS_2011}/timeline"),
        )
    } else {
        (
            free_part(package, "xl/slicers/slicer"),
            format!("{HEAD}<slicers xmlns=\"{X14}\">{list}</slicers>"),
            "application/vnd.ms-excel.slicer+xml",
            format!("{RELS_2007}/slicer"),
        )
    };
    package.set(&part, xml.into_bytes());
    package.ensure_override(&part, kind);
    let id = package.add_rel(sheet, &rel, &format!("/{part}"), false);
    let ext = if timelines {
        format!(
            "<ext uri=\"{EXT_SHEET_TIMELINES}\" xmlns:x15=\"{X15}\"><x15:timelineRefs>\
             <x15:timelineRef xmlns:r=\"{RELS}\" r:id=\"{id}\"/></x15:timelineRefs></ext>"
        )
    } else {
        format!(
            "<ext uri=\"{EXT_SHEET_SLICERS}\" xmlns:x14=\"{X14}\"><x14:slicerList>\
             <x14:slicer xmlns:r=\"{RELS}\" r:id=\"{id}\"/></x14:slicerList></ext>"
        )
    };
    let xml = package.text(sheet).unwrap_or_default();
    package.set(sheet, with_extension(&xml, &ext, false).into_bytes());
}

/// The caches in the workbook's lists: one of names, one of parts.
fn list_caches<'a>(
    package: &mut Package,
    book: &str,
    timelines: bool,
    caches: impl Iterator<Item = &'a (String, String)>,
) {
    let (rel, tag) = if timelines {
        (format!("{RELS_2011}/timelineCache"), "x15:timelineCacheRef")
    } else {
        (format!("{RELS_2007}/slicerCache"), "x14:slicerCache")
    };
    let (mut list, mut names) = (String::new(), String::new());
    for (name, part) in caches {
        let id = package.add_rel(book, &rel, &format!("/{part}"), false);
        list += &format!("<{tag} xmlns:r=\"{RELS}\" r:id=\"{id}\"/>");
        let name = escape(name);
        names += &format!("<definedName name=\"{name}\">#N/A</definedName>");
    }
    if list.is_empty() {
        return;
    }
    let xml = package.text(book).unwrap_or_default();
    let xml = slicers::with_names(&xml, &names);
    let xml = if timelines {
        let ext = format!(
            "<ext uri=\"{EXT_BOOK_TIMELINES}\" xmlns:x15=\"{X15}\">\
             <x15:timelineCacheRefs>{list}</x15:timelineCacheRefs></ext>"
        );
        with_extension(&xml, &ext, false)
    } else {
        let ext = format!(
            "<ext uri=\"{EXT_BOOK_SLICERS}\" xmlns:x14=\"{X14}\">\
             <x14:slicerCaches>{list}</x14:slicerCaches></ext>"
        );
        with_extension(&xml, &ext, true)
    };
    package.set(book, xml.into_bytes());
}

// ------------------------------------------------------------------ reading

/// A cache of a slicer or timeline as its part tells it.
struct Cache {
    /// The field of the PivotTable's cache.
    source: String,
    /// The number of the sheet the PivotTable is on, and its name.
    tab: String,
    pivot: String,
    /// The items of a slicer by their place in the cache, and whether each
    /// is chosen.
    items: Vec<(usize, bool)>,
    /// The period of a timeline.
    period: Option<(String, String)>,
}

fn read_cache(xml: &str) -> Option<(String, Cache)> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let pivot = kid(kid(root, "pivotTables")?, "pivotTable")?;
    let find = |name: &str| root.descendants().find(|n| n.tag_name().name() == name);
    let items = find("tabular").and_then(|t| kid(t, "items"));
    let yes = |n: &Node, name: &str| matches!(n.attribute(name), Some("1" | "true"));
    Some((
        root.attribute("name")?.into(),
        Cache {
            source: root.attribute("sourceName")?.into(),
            tab: pivot.attribute("tabId")?.into(),
            pivot: pivot.attribute("name")?.into(),
            items: (all_kids(items).iter())
                .filter(|n| !yes(n, "nd"))
                .filter_map(|n| Some((n.attribute("x")?.parse().ok()?, yes(n, "s"))))
                .collect(),
            period: find("selection").and_then(|n| {
                let end = |name: &str| n.attribute(name).map(str::to_string);
                Some((end("startDate")?, end("endDate")?))
            }),
        },
    ))
}

/// The source's column a field of the cache is about, how it is grouped,
/// and the labels of its items.
fn field_of(xml: &str, name: &str) -> Option<(String, String, Vec<String>)> {
    let doc = Document::parse(xml).ok()?;
    let all = cache_fields(&doc);
    let field = all.iter().find(|f| f.attribute("name") == Some(name))?;
    let (base, by) = grouping(*field).unwrap_or_default();
    let made = field.attribute("databaseField") == Some("0");
    let source = base.filter(|_| made).and_then(|b| all.get(b));
    let source = source.unwrap_or(field).attribute("name")?;
    Some((source.into(), by.into(), labels_of(*field)))
}

/// Takes the slicers and timelines of PivotTables from the file `wb` was
/// read from.
pub(super) fn read(wb: &mut Workbook, file: &[u8]) {
    let holds = |part: &[u8]| file.windows(part.len()).any(|w| w == part);
    if !file.starts_with(b"PK") || !(holds(b"/slicerCache") || holds(b"/timelineCache")) {
        return;
    }
    if wb.sheets.iter().all(|s| s.pivots.is_empty()) {
        return;
    }
    let Ok(package) = Package::read(file) else {
        return;
    };
    let Some(book) = workbook_part(&package) else {
        return;
    };
    let mut caches = BTreeMap::new();
    for kind in ["slicerCache", "timelineCache"] {
        for part in led(&package, &book, kind) {
            caches.extend(package.text(&part).and_then(|xml| read_cache(&xml)));
        }
    }
    let tabs = tab_numbers(&package.text(&book).unwrap_or_default());
    let parts = sheet_parts(&package, &book);
    for home in 0..wb.sheets.len() {
        let Some(part) = parts.get(&wb.sheets[home].name) else {
            continue;
        };
        for (kind, tag) in [(Kind::OfPivot, "slicer"), (Kind::Timeline, "timeline")] {
            for own in led(&package, part, tag) {
                let xml = package.text(&own).unwrap_or_default();
                let Ok(doc) = Document::parse(&xml) else {
                    continue;
                };
                for n in kids(doc.root_element(), tag) {
                    let cache = n.attribute("cache").and_then(|c| caches.get(c));
                    if let Some(cache) = cache {
                        read_one(wb, &package, (home, part), kind, n, cache, (&tabs, &parts));
                    }
                }
            }
        }
    }
    wb.names_mut()
        .retain(|n| !(caches.contains_key(&n.name) && n.formula.contains("#N/A")));
}

type ByName = BTreeMap<String, String>;

fn read_one(
    wb: &mut Workbook,
    package: &Package,
    (home, part): (usize, &str),
    kind: Kind,
    n: Node,
    cache: &Cache,
    (tabs, parts): (&ByName, &ByName),
) -> Option<()> {
    let name = n.attribute("name")?;
    let of = (wb.sheets.iter()).find(|s| tabs.get(&s.name) == Some(&cache.tab))?;
    let pivot = of.pivots.iter().find(|p| p.name == cache.pivot)?.id;
    // The cache of the PivotTable tells what the field is.
    let pivot_part = (led(package, parts.get(&of.name)?, "pivotTable").into_iter()).find(|p| {
        let xml = package.text(p).unwrap_or_default();
        Document::parse(&xml)
            .is_ok_and(|d| d.root_element().attribute("name") == Some(cache.pivot.as_str()))
    })?;
    let cached = package.text(&led(package, &pivot_part, "pivotCacheDefinition").pop()?)?;
    let (field, by, labels) = field_of(&cached, &cache.source)?;
    let number = |name: &str| n.attribute(name).and_then(|v| v.parse::<u32>().ok());
    let mut own = PivotSlicer {
        pivot,
        field,
        caption: n.attribute("caption").unwrap_or(name).into(),
        columns: number("columnCount").unwrap_or(1).clamp(1, 20),
        timeline: (kind == Kind::Timeline).then(|| PivotTimeline {
            level: match number("level") {
                Some(0) => TimelineLevel::Years,
                Some(1) => TimelineLevel::Quarters,
                Some(3) => TimelineLevel::Days,
                _ => TimelineLevel::Months,
            },
            period: None,
            scroll: (n.attribute("scrollPosition")).and_then(|t| from_iso(wb, t)),
        }),
    };
    let place = (led(package, part, "drawing").iter())
        .filter_map(|p| package.text(p))
        .find_map(|xml| place_of(&xml, kind, name, &wb.sheets[home]))?;
    let link = link(wb, home, &own)?;
    let mut chosen = None;
    match &mut own.timeline {
        Some(t) => {
            if !link.is_dates() {
                return None;
            }
            if let Some((from, to)) = &cache.period {
                let period = (from_iso(wb, from)?, from_iso(wb, to)?);
                if let Ok(labels) = link.labels(wb, period) {
                    t.period = Some(period);
                    chosen = Some(labels);
                }
            }
        }
        None => {
            // A slicer about another way the dates are grouped.
            if by != grouped_by(link.group) {
                return None;
            }
            // Labels as the engine shows them, by those of the file.
            let shown: BTreeMap<String, String> = (written_labels(wb, &link).into_iter())
                .filter(|_| link.group == PivotDateGroup::None)
                .flat_map(|(_, all)| all)
                .filter_map(|raw| {
                    let value = Value::Number(raw.parse().ok()?);
                    Some((raw, link.label(wb, &value)))
                })
                .collect();
            let shown = |l: &String| shown.get(l).unwrap_or(l).clone();
            if let Some(all) = link.chosen() {
                chosen = Some(all.iter().map(shown).collect());
            } else if cache.items.iter().any(|i| !i.1) {
                let on = cache.items.iter().filter(|i| i.1);
                chosen = Some(on.filter_map(|i| labels.get(i.0)).map(shown).collect());
            }
        }
    }
    let (sheet, index) = (link.sheet, link.index);
    let field = own.field.clone();
    if let Some(chosen) = chosen.filter(|c| !c.is_empty())
        && let Some(pivot) = wb.sheet_mut(sheet).and_then(|s| s.pivots.get_mut(index))
    {
        let is = |f: &&mut PivotFilter| f.source_col.eq_ignore_ascii_case(&field);
        match pivot.filters.iter_mut().find(is) {
            Some(f) => f.selected = Some(chosen),
            None => pivot.filters.push(PivotFilter {
                source_col: field,
                selected: Some(chosen),
            }),
        }
    }
    let id = wb.next_object_id();
    let home = wb.sheet_mut(home)?;
    // The stand-in is where the slicer is.
    let at = |a: &gridcraft_model::Anchor| (a.cell, a.dx.round() as i64, a.dy.round() as i64);
    home.shapes
        .retain(|s| s.format.pivot.is_some() || s.text.is_empty() || at(&s.anchor) != at(&place));
    home.shapes.push(Shape {
        id,
        kind: ShapeKind::Rectangle,
        anchor: place,
        fill: Color::Auto,
        line: Color::Auto,
        text: String::new(),
        format: ShapeFormat {
            pivot: Some(Box::new(own)),
            ..ShapeFormat::default()
        },
        rotation: 0.0,
        math: Default::default(),
    });
    Some(())
}
