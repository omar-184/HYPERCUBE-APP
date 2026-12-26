//! Slicers and timelines of PivotTables. The engine has slicers of tables
//! only, so these are ours: a shape holds the place of each on the sheet
//! and carries what it is about (`ShapeFormat::pivot`), and what it lets
//! through is the filter of the PivotTable itself.
//!
//! A filter of the engine is a list of labels. A period of a timeline is
//! put there as the labels of the days in it.

use std::collections::BTreeSet;

use gridcraft_core::date::{datetime_from_serial, serial_from_ymd};
use gridcraft_core::{CellRef, RangeRef, Value as Cell};
use gridcraft_engine::Session;
use gridcraft_engine::pivot::{self, Source};
use gridcraft_model::{
    Anchor, AnchorMode, Color, PivotDateGroup, PivotSlicer, PivotTable, PivotTimeline, Shape,
    ShapeFormat, ShapeKind, TimelineLevel, Workbook,
};
use serde_json::{Value, json};

use super::{Book, fail};
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

const ADD: &str = "pivot.insertSlicer";
const ADD_TIMELINE: &str = "pivot.insertTimeline";
const PERIOD: &str = "timeline.period";
const LEVEL: &str = "timeline.level";

const NO_PIVOT: &str = "Click a cell of a PivotTable first";
const NO_TIMELINE: &str = "Click a timeline first";
const NO_DATES: &str = "A timeline needs a field that holds only dates";
const NO_FIELD: &str = "The PivotTable has no such field";
const GONE: &str = "Its PivotTable is no longer there";
const LOCKED: &str = "The sheet is protected. Unprotect it first";
const TOGETHER: &str = "The report puts dates of several years or months together, so this period \
                        cannot be told apart. Group the dates by year too, or not at all";
const NO_DATE: &str = "Give the dates as in 2026-03-31";

/// The most buttons a slicer shows.
const MOST: usize = 10_000;
/// The most steps a timeline has.
const MOST_STEPS: usize = 40_000;

/// The width of a step of a timeline on the sheet.
const STEP: f32 = 48.0;
/// The room of the arrows at its ends.
const ARROW: f32 = 22.0;
/// Where its steps begin and end, from its top.
const TRACK: (f32, f32) = (78.0, 24.0);

fn error(why: &str) -> OfficeError {
    OfficeError(why.into())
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
    let levels = || {
        let all = ["years", "quarters", "months", "days"];
        Kind::Choice(all.iter().map(|w| w.to_string()).collect())
    };
    let tool = |id, label, tab: &str, group: &str, asks| Tool {
        id,
        label,
        tab: tab.into(),
        group: group.into(),
        asks,
    };
    let field = || ask("field", "Field", Kind::Text, "", true);
    let day = "2026-03-31";
    vec![
        tool(
            ADD,
            "Slicer for the PivotTable",
            "PivotTable Analyze",
            "Filter",
            vec![field(), ask("columns", "Columns", Kind::Number, "", false)],
        ),
        tool(
            ADD_TIMELINE,
            "Timeline",
            "PivotTable Analyze",
            "Filter",
            vec![field(), ask("level", "Steps", levels(), "", false)],
        ),
        tool(
            PERIOD,
            "Period of the Timeline",
            "Slicer",
            "Timeline",
            vec![
                ask("from", "First day", Kind::Text, day, false),
                ask("to", "Last day", Kind::Text, day, false),
            ],
        ),
        tool(
            LEVEL,
            "Steps of the Timeline",
            "Slicer",
            "Timeline",
            vec![ask("level", "Steps", levels(), "", true)],
        ),
    ]
}

/// Whether an empty answer to this tool means something: the whole time.
pub(super) fn clears(id: &str) -> bool {
    id == PERIOD
}

fn is_tool(id: &str) -> bool {
    matches!(id, ADD | ADD_TIMELINE | PERIOD | LEVEL)
}

/// A PivotTable and the field of it that a slicer is about.
pub(super) struct Link<'a> {
    /// The sheet of the PivotTable, and its place there.
    pub sheet: usize,
    pub index: usize,
    pub pivot: &'a PivotTable,
    pub source: Source,
    pub column: usize,
    /// How the report groups the field.
    pub group: PivotDateGroup,
}

/// Whether the field is on the rows or columns of the report.
pub(super) fn on_report(pivot: &PivotTable, field: &str) -> Option<PivotDateGroup> {
    (pivot.rows.iter().chain(&pivot.columns))
        .find(|f| f.source_col.eq_ignore_ascii_case(field))
        .map(|f| f.date_group)
}

/// How many filters stand above the report on the sheet.
pub(super) fn shown_filters(pivot: &PivotTable) -> usize {
    let above = (pivot.last_range).map_or(0, |r| pivot.anchor.row.saturating_sub(r.start.row));
    above.saturating_sub(1) as usize
}

/// How many filters the engine wants to show there.
fn wanted_filters(pivot: &PivotTable) -> usize {
    (pivot.filters.iter())
        .filter(|f| on_report(pivot, &f.source_col).is_none())
        .count()
}

/// The PivotTable a slicer on the sheet `home` is about.
pub(super) fn link<'a>(wb: &'a Workbook, home: usize, s: &PivotSlicer) -> Option<Link<'a>> {
    let others = (0..wb.sheets.len()).filter(|i| *i != home);
    let (sheet, index, pivot) = std::iter::once(home).chain(others).find_map(|i| {
        let all = &wb.sheet(i)?.pivots;
        let at = all.iter().position(|p| p.id == s.pivot)?;
        Some((i, at, all.get(at)?))
    })?;
    let source = pivot::read_source(wb, &pivot.source, sheet).ok()?;
    let column = source.col(&s.field)?;
    Some(Link {
        sheet,
        index,
        pivot,
        column,
        group: on_report(pivot, &s.field).unwrap_or_default(),
        source,
    })
}

impl Link<'_> {
    /// The field, as the source calls it.
    pub fn name(&self) -> &str {
        &self.source.headers[self.column]
    }

    /// The labels the filter lets through; None for all.
    pub fn chosen(&self) -> Option<&Vec<String>> {
        (self.pivot.filters.iter())
            .find(|f| f.source_col.eq_ignore_ascii_case(self.name()))?
            .selected
            .as_ref()
    }

    /// The label of each record.
    pub fn label(&self, wb: &Workbook, value: &Cell) -> String {
        let format = self.source.formats.get(self.column);
        let format = format.map_or("General", String::as_str);
        pivot::item_label(wb, value, self.group, format)
    }

    /// The buttons of a slicer, and whether each is on.
    pub fn items(&self, wb: &Workbook) -> Vec<(String, bool)> {
        let on: Option<BTreeSet<String>> = self
            .chosen()
            .map(|all| all.iter().map(|l| l.to_lowercase()).collect());
        pivot::distinct_labels(wb, &self.source, self.column, self.group, MOST)
            .into_iter()
            .map(|l| {
                let is = on.as_ref().is_none_or(|on| on.contains(&l.to_lowercase()));
                (l, is)
            })
            .collect()
    }

    /// The day of each record that has one, with its label.
    pub fn days(&self, wb: &Workbook) -> Vec<(i64, String)> {
        let mut seen = std::collections::BTreeMap::new();
        for row in &self.source.rows {
            let Some(value) = row.get(self.column) else {
                continue;
            };
            if let Cell::Number(n) = value {
                seen.entry((n.floor() as i64, n.to_bits()))
                    .or_insert_with(|| self.label(wb, value));
            }
        }
        seen.into_iter().map(|((day, _), l)| (day, l)).collect()
    }

    /// Whether the field holds dates and nothing else.
    pub fn is_dates(&self) -> bool {
        self.source.dates.get(self.column) == Some(&true)
    }

    /// The labels of a period, or why it has none of its own.
    pub fn labels(&self, wb: &Workbook, (from, to): (i64, i64)) -> Result<Vec<String>> {
        let mut inside = BTreeSet::new();
        let mut outside = BTreeSet::new();
        for (day, label) in self.days(wb) {
            if (from..=to).contains(&day) {
                inside.insert(label);
            } else {
                outside.insert(label);
            }
        }
        if !inside.is_disjoint(&outside) {
            return Err(error(TOGETHER));
        }
        if inside.is_empty() {
            // A filter must let something through: this is no label, so
            // that the report is empty.
            inside.insert(format!("{} – {}", iso(wb, from), iso(wb, to)));
        }
        Ok(inside.into_iter().collect())
    }

    /// Whether the PivotTable is filtered by this period: its filter may
    /// have been changed since.
    pub fn in_force(&self, wb: &Workbook, (from, to): (i64, i64)) -> bool {
        let Some(chosen) = self.chosen() else {
            return false;
        };
        let on: BTreeSet<&str> = chosen.iter().map(String::as_str).collect();
        (self.days(wb).iter())
            .all(|(day, label)| (from..=to).contains(day) || !on.contains(label.as_str()))
    }
}

/// A day as year, month and day.
fn ymd(wb: &Workbook, day: i64) -> Option<(i64, i64, i64)> {
    let d = datetime_from_serial(wb.date_system, day as f64)?;
    Some((d.year.into(), d.month.into(), d.day.into()))
}

fn day_of(wb: &Workbook, year: i64, month: i64, day: i64) -> Option<i64> {
    serial_from_ymd(wb.date_system, year, month, day).map(|n| n as i64)
}

/// A day as files and forms write it.
pub(super) fn iso(wb: &Workbook, day: i64) -> String {
    let (y, m, d) = ymd(wb, day).unwrap_or((1900, 1, 1));
    format!("{y:04}-{m:02}-{d:02}")
}

pub(super) fn from_iso(wb: &Workbook, text: &str) -> Option<i64> {
    let mut parts = text.split('T').next()?.trim().splitn(3, '-');
    let mut next = || parts.next()?.trim().parse::<i64>().ok();
    let (y, m, d) = (next()?, next()?, next()?);
    let day = day_of(wb, y, m, d)?;
    // Not the 31st of February.
    (y >= 1900 && ymd(wb, day) == Some((y, m, d))).then_some(day)
}

/// One step of a timeline: its first and last day.
type Step = (i64, i64);

/// The step a day is in.
fn step_of(wb: &Workbook, level: TimelineLevel, day: i64) -> Option<Step> {
    let (y, m, _) = ymd(wb, day)?;
    let months = match level {
        TimelineLevel::Days => return Some((day, day)),
        TimelineLevel::Months => (m, m + 1),
        TimelineLevel::Quarters => {
            let first = (m - 1) / 3 * 3 + 1;
            (first, first + 3)
        }
        TimelineLevel::Years => (1, 13),
    };
    let from = day_of(wb, y, months.0, 1)?;
    // The last days there are have no next month.
    let next = day_of(wb, y, months.1, 1).unwrap_or(from + 31);
    Some((from, next - 1))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A timeline as it is drawn and pressed.
pub(super) struct Timeline {
    /// What stands over the steps: the period, or all there is.
    pub period: String,
    /// The steps in view: where each is across, its words, the words over
    /// it where a year or month begins, and whether it is let through.
    pub steps: Vec<(f32, String, String, bool)>,
    /// Whether there is more before and after.
    pub more: (bool, bool),
    days: Vec<Step>,
    /// The first step in view, and how many there are in all.
    first: usize,
    all: Vec<Step>,
    now: Option<Step>,
}

impl Timeline {
    fn of(wb: &Workbook, link: &Link, t: &PivotTimeline, width: f32) -> Option<Self> {
        let days = link.days(wb);
        let (start, end) = (days.first()?.0, days.last()?.0);
        let mut all = Vec::new();
        let mut at = start;
        while at <= end && all.len() < MOST_STEPS {
            let step = step_of(wb, t.level, at)?;
            at = step.1 + 1;
            all.push(step);
        }
        let fit = (((width - 2.0 * ARROW) / STEP).floor() as usize).max(1);
        let last = all.len().saturating_sub(fit);
        let first = t
            .scroll
            .map_or(0, |day| all.iter().position(|s| day <= s.1).unwrap_or(last));
        let first = first.min(last);
        let now = t.period.filter(|p| link.in_force(wb, *p));
        let days: Vec<Step> = all.iter().copied().skip(first).take(fit).collect();
        let steps = (days.iter().enumerate())
            .map(|(i, (from, to))| {
                let (y, m, d) = ymd(wb, *from).unwrap_or_default();
                let month = MONTHS[(m.clamp(1, 12) - 1) as usize];
                let (own, over, begins) = match t.level {
                    TimelineLevel::Years => (y.to_string(), String::new(), false),
                    TimelineLevel::Quarters => {
                        (format!("Q{}", (m - 1) / 3 + 1), y.to_string(), m == 1)
                    }
                    TimelineLevel::Months => (month.into(), y.to_string(), m == 1),
                    TimelineLevel::Days => (d.to_string(), format!("{month} {y}"), d == 1),
                };
                let over = if i == 0 || begins {
                    over
                } else {
                    String::new()
                };
                let on = now.is_none_or(|n| n.0 <= *to && *from <= n.1);
                (ARROW + i as f32 * STEP, own, over, on)
            })
            .collect();
        let whole = now.unwrap_or((all.first()?.0, all.last()?.1));
        Some(Self {
            period: format!("{} – {}", iso(wb, whole.0), iso(wb, whole.1)),
            steps,
            more: (first > 0, first < last),
            days,
            first,
            all,
            now,
        })
    }
}

/// Where the steps of a timeline are: from its top, and how high.
pub(super) fn track(height: f32) -> (f32, f32) {
    (
        TRACK.0.min((height - TRACK.1 - 6.0).max(30.0)),
        TRACK.1.min(height),
    )
}

pub(super) const STEP_WIDTH: f32 = STEP;

/// What a slicer of a PivotTable shows.
pub(super) enum Shown {
    Buttons(Vec<(String, bool)>),
    Timeline(Timeline),
}

/// Rows that must be put above a report before a filter more finds room:
/// where, and how many.
fn room(wb: &Workbook, sheet: usize, pivot: &PivotTable, filters: usize) -> Option<(u32, u32)> {
    let shown = pivot.last_range?;
    let owned = pivot.anchor.row.saturating_sub(shown.start.row);
    let more = (filters as u32 + 1).checked_sub(owned).filter(|n| *n > 0)?;
    let top = shown.start.row;
    let free = top >= more && {
        let right = shown.end.col.max(shown.start.col + 1);
        let area = RangeRef::new(
            CellRef::new(top - more, shown.start.col),
            CellRef::new(top - 1, right),
        );
        let sheet = wb.sheet(sheet)?;
        let mut cells = sheet.cells.iter_range(area);
        !cells.any(|(_, c)| c.has_content())
            && !sheet.tables.iter().any(|t| t.range.intersects(&area))
    };
    (!free).then_some((top, more))
}

fn make_room(
    s: &mut Session,
    sheet: usize,
    at: Option<(u32, u32)>,
) -> gridcraft_engine::Result<()> {
    if let Some((top, more)) = at {
        let rows = format!("{}:{}", top + 1, top + more);
        s.execute_headless("home.insertRows", json!({ "sheet": sheet, "rows": rows }))?;
    }
    Ok(())
}

impl Book {
    /// What a shape stands for, when it is a slicer or timeline of a
    /// PivotTable.
    pub(super) fn pivot_slicer(&self, id: u32) -> Option<&PivotSlicer> {
        let shape = self.sheet().shapes.iter().find(|s| s.id == id)?;
        shape.format.pivot.as_deref()
    }

    /// What it shows; None when its PivotTable is gone.
    pub(super) fn shown_by(&self, s: &PivotSlicer, width: f32) -> Option<Shown> {
        let wb = self.wb();
        let link = link(wb, self.at(), s)?;
        Some(match &s.timeline {
            None => Shown::Buttons(link.items(wb)),
            Some(t) => Shown::Timeline(Timeline::of(wb, &link, t, width)?),
        })
    }

    /// The PivotTable the selected cell is in, or the only one of the sheet.
    fn pivot_here(&self) -> Option<&PivotTable> {
        let (row, col) = self.cell();
        let at = CellRef::new(row, col);
        let all = &self.sheet().pivots;
        (all.iter())
            .find(|p| p.last_range.is_some_and(|r| r.contains(at)))
            .or_else(|| all.first().filter(|_| all.len() == 1))
    }

    /// The timeline that is chosen, or the only one of the sheet.
    fn timeline_here(&self) -> Option<(u32, &PivotSlicer)> {
        let mut all = (self.sheet().shapes.iter())
            .filter_map(|s| Some((s.id, s.format.pivot.as_deref()?)))
            .filter(|(_, s)| s.timeline.is_some());
        match self.chosen {
            Some(id) => all.find(|(i, _)| *i == id),
            None => {
                let one = all.next()?;
                all.next().is_none().then_some(one)
            }
        }
    }

    /// Why one of the tools here cannot be used now; None for other tools.
    pub(super) fn pivot_slicer_off(&self, id: &str) -> Option<Option<String>> {
        if !is_tool(id) {
            return None;
        }
        let why = match id {
            _ if self.sheet().protection.is_some() => Some(LOCKED),
            ADD | ADD_TIMELINE if self.pivot_here().is_none() => Some(NO_PIVOT),
            PERIOD | LEVEL if self.timeline_here().is_none() => Some(NO_TIMELINE),
            _ => None,
        };
        Some(why.map(str::to_string))
    }

    /// The fields a slicer or timeline can be about.
    pub(super) fn pivot_fields(&self, id: &str) -> Option<Vec<String>> {
        if !matches!(id, ADD | ADD_TIMELINE) {
            return None;
        }
        let source = self
            .pivot_here()
            .and_then(|p| pivot::read_source(self.wb(), &p.source, self.at()).ok());
        Some(source.map_or_else(Vec::new, |s| {
            (s.headers.iter().zip(&s.dates))
                .filter(|(_, dates)| id == ADD || **dates)
                .map(|(h, _)| h.clone())
                .collect()
        }))
    }

    /// What the chosen timeline is set to, for a form to start from.
    pub(super) fn timeline_now(&self, id: &str, key: &str) -> Option<String> {
        if id != PERIOD && id != LEVEL {
            return None;
        }
        let (_, s) = self.timeline_here()?;
        let t = s.timeline.as_ref()?;
        if key == "level" {
            return Some(level_name(t.level).into());
        }
        let wb = self.wb();
        let now = t
            .period
            .filter(|p| link(wb, self.at(), s).is_some_and(|l| l.in_force(wb, *p)))?;
        match key {
            "from" => Some(iso(wb, now.0)),
            "to" => Some(iso(wb, now.1)),
            _ => None,
        }
    }

    /// Does what the tools here name, and what the engine's tools for
    /// slicers name when a slicer of a PivotTable is meant. None for any
    /// other tool.
    pub(super) fn use_pivot_slicer(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        let text = |key: &str| told[key].as_str().unwrap_or_default().trim().to_string();
        let done = match id {
            ADD => self.add_slicer(&text("field"), told["columns"].as_f64(), None),
            ADD_TIMELINE => {
                let level = level_of(&text("level")).unwrap_or_default();
                self.add_slicer(&text("field"), None, Some(level))
            }
            PERIOD => self.set_period(&text("from"), &text("to")),
            LEVEL => self.set_level(&text("level")),
            "slicer.toggle" | "slicer.selectAll" | "slicer.clear" | "slicer.delete" => {
                let slicer = told["slicer"].as_u64().and_then(|n| u32::try_from(n).ok());
                let slicer = slicer.or(self.chosen)?;
                let own = self.pivot_slicer(slicer)?.clone();
                match id {
                    "slicer.delete" => self.remove(slicer),
                    "slicer.toggle" if own.timeline.is_none() => {
                        self.toggle(&own, &text("value"), told["multi"].as_bool() == Some(true))
                    }
                    "slicer.toggle" => Err(error("A timeline takes a period instead")),
                    _ => self.let_through(slicer, &own, None),
                }
            }
            _ => return None,
        };
        Some(done.map(|()| String::new()))
    }

    fn add_slicer(
        &mut self,
        field: &str,
        columns: Option<f64>,
        level: Option<TimelineLevel>,
    ) -> Result<()> {
        if self.sheet().protection.is_some() {
            return Err(error(LOCKED));
        }
        let pivot = self.pivot_here().ok_or_else(|| error(NO_PIVOT))?;
        let mut own = PivotSlicer {
            pivot: pivot.id,
            field: field.into(),
            caption: String::new(),
            columns: columns.unwrap_or(1.0).clamp(1.0, 20.0) as u32,
            timeline: level.map(|level| PivotTimeline {
                level,
                ..PivotTimeline::default()
            }),
        };
        let si = self.at();
        let link = link(self.wb(), si, &own).ok_or_else(|| error(NO_FIELD))?;
        if level.is_some() && !link.is_dates() {
            return Err(error(NO_DATES));
        }
        own.field = link.name().to_string();
        own.caption = own.field.trim().to_string();
        let (width, height) = match level {
            Some(_) => (2.0 * ARROW + 6.0 * STEP, 116.0),
            None => (168.0, 200.0),
        };
        // Beside the report, under what is there already.
        let sheet = self.sheet();
        let shown = pivot
            .last_range
            .unwrap_or(RangeRef::new(pivot.anchor, pivot.anchor));
        let x = sheet.col_left(shown.end.col + 1) as f32 + 24.0;
        let mut y = sheet.row_top(shown.start.row) as f32 + 4.0;
        let mut others: Vec<[f32; 4]> = self.objects().into_iter().map(|o| o.rect).collect();
        others.sort_by(|a, b| a[1].total_cmp(&b[1]));
        for [l, t, w, h] in others {
            if l < x + width && x < l + w && t < y + height && y < t + h {
                y = t + h + 8.0;
            }
        }
        let cell = CellRef::new(sheet.row_at(y.into()), sheet.col_at(x.into()));
        let anchor = Anchor {
            cell,
            dx: x - sheet.col_left(cell.col) as f32,
            dy: y - sheet.row_top(cell.row) as f32,
            width,
            height,
            mode: AnchorMode::MoveOnly,
        };
        let id = self.wb().next_object_id();
        self.change_sheet("Slicer", move |wb| {
            let Some(sheet) = wb.sheet_mut(si) else {
                return;
            };
            sheet.shapes.push(Shape {
                id,
                kind: ShapeKind::Rectangle,
                anchor,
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
        })?;
        self.chosen = Some(id);
        Ok(())
    }

    fn change_sheet(&mut self, label: &str, f: impl FnOnce(&mut Workbook)) -> Result<()> {
        let done = self.s.grouped(label, |s| {
            f(std::sync::Arc::make_mut(&mut s.doc_mut()?.wb));
            Ok(())
        });
        done.map_err(fail)
    }

    /// Turns a button of a slicer on alone, off again when it is on alone,
    /// or with `more` beside those that are on.
    fn toggle(&mut self, own: &PivotSlicer, value: &str, more: bool) -> Result<()> {
        let wb = self.wb();
        let link = link(wb, self.at(), own).ok_or_else(|| error(GONE))?;
        let items = link.items(wb);
        let is = |l: &str| l.trim().to_lowercase() == value.trim().to_lowercase();
        let Some((value, _)) = items.iter().find(|(l, _)| is(l)).cloned() else {
            return Err(OfficeError(format!(
                "{value}: the slicer has no such button"
            )));
        };
        let on = items.iter().filter(|i| i.1).count();
        let chosen: Vec<String> = if more {
            (items.iter())
                .filter(|(l, on)| *on != (*l == value))
                .map(|(l, _)| l.clone())
                .collect()
        } else if on == 1 && items.len() > 1 && items.iter().any(|(l, on)| *on && *l == value) {
            Vec::new()
        } else {
            vec![value]
        };
        let all = chosen.is_empty() || chosen.len() == items.len();
        self.filter_pivot(own, (!all).then_some(chosen), None)
    }

    /// Gives the PivotTable another filter; `set` changes the slicer with
    /// it, in the same step for undo.
    fn filter_pivot(
        &mut self,
        own: &PivotSlicer,
        chosen: Option<Vec<String>>,
        set: Option<(u32, PivotTimeline)>,
    ) -> Result<()> {
        let (home, wb) = (self.at(), self.wb());
        let link = link(wb, home, own).ok_or_else(|| error(GONE))?;
        if wb.sheet(link.sheet).is_some_and(|s| s.protection.is_some()) {
            return Err(error(LOCKED));
        }
        let known =
            |f: &gridcraft_model::PivotFilter| f.source_col.eq_ignore_ascii_case(&own.field);
        let new = on_report(link.pivot, &own.field).is_none()
            && chosen.is_some()
            && !link.pivot.filters.iter().any(known);
        let filters = wanted_filters(link.pivot) + usize::from(new);
        // Without a filter above the report no rows are needed.
        let room = if filters > 0 {
            room(wb, link.sheet, link.pivot, filters)
        } else {
            None
        };
        let same = link.chosen() == chosen.as_ref();
        let sheet = link.sheet;
        let told = json!({ "pivot": own.pivot, "field": link.name(), "selected": chosen });
        let done = self.s.grouped("Slicer", |s| {
            if !same {
                make_room(s, sheet, room)?;
                s.execute_headless("pivot.filter", told)?;
            }
            if let Some((id, t)) = set {
                let wb = std::sync::Arc::make_mut(&mut s.doc_mut()?.wb);
                let shapes = wb.sheet_mut(home).map(|s| &mut s.shapes);
                let shape = shapes.and_then(|all| all.iter_mut().find(|s| s.id == id));
                if let Some(own) = shape.and_then(|s| s.format.pivot.as_mut()) {
                    own.timeline = Some(t);
                }
            }
            Ok(())
        });
        self.s.take_ui_requests();
        done.map_err(fail).map_err(crate::tools::plainly)
    }

    /// Lets a period through, or everything.
    fn let_through(&mut self, id: u32, own: &PivotSlicer, period: Option<Step>) -> Result<()> {
        let Some(t) = &own.timeline else {
            return self.filter_pivot(own, None, None);
        };
        let wb = self.wb();
        let link = link(wb, self.at(), own).ok_or_else(|| error(GONE))?;
        let labels = period.map(|p| link.labels(wb, p)).transpose()?;
        let t = PivotTimeline {
            period,
            ..t.clone()
        };
        self.filter_pivot(own, labels, Some((id, t)))
    }

    fn set_period(&mut self, from: &str, to: &str) -> Result<()> {
        let (id, own) = self.timeline_here().ok_or_else(|| error(NO_TIMELINE))?;
        let own = own.clone();
        let wb = self.wb();
        let link = link(wb, self.at(), &own).ok_or_else(|| error(GONE))?;
        let days = link.days(wb);
        // An end that is not given is the end of the dates there are.
        let day = |text: &str, other: Option<i64>| {
            if text.is_empty() {
                return other.ok_or_else(|| error(NO_DATES));
            }
            let plain = hc_core::digits::western(text).replace('/', "-");
            from_iso(wb, &plain).ok_or_else(|| error(NO_DATE))
        };
        let period = if from.is_empty() && to.is_empty() {
            None
        } else {
            let from = day(from, days.first().map(|d| d.0))?;
            let to = day(to, days.last().map(|d| d.0))?;
            if from > to {
                return Err(error("The last day must not be before the first"));
            }
            Some((from, to))
        };
        self.let_through(id, &own, period)
    }

    fn set_level(&mut self, level: &str) -> Result<()> {
        let (id, own) = self.timeline_here().ok_or_else(|| error(NO_TIMELINE))?;
        let level = level_of(level).ok_or_else(|| OfficeError(format!("{level}: not a step")))?;
        let mut t = own.timeline.clone().unwrap_or_default();
        (t.level, t.scroll) = (level, t.period.map(|p| p.0));
        self.set_timeline(id, t)
    }

    fn set_timeline(&mut self, id: u32, t: PivotTimeline) -> Result<()> {
        let si = self.at();
        self.change_sheet("Timeline", move |wb| {
            let shapes = wb.sheet_mut(si).map(|s| &mut s.shapes);
            let shape = shapes.and_then(|all| all.iter_mut().find(|s| s.id == id));
            if let Some(own) = shape.and_then(|s| s.format.pivot.as_mut()) {
                own.timeline = Some(t);
            }
        })
    }

    /// Presses on a timeline: on an arrow to see more, on a step to let it
    /// through alone, on a second one for all between the two, and on the
    /// only one for everything again.
    pub(super) fn press_timeline(&mut self, id: u32, x: f32, y: f32) -> Result<bool> {
        let Some(shape) = self.sheet().shapes.iter().find(|s| s.id == id) else {
            return Ok(false);
        };
        let (width, height) = (shape.anchor.width, shape.anchor.height);
        let Some(own) = shape.format.pivot.as_deref().cloned() else {
            return Ok(false);
        };
        let Some(Shown::Timeline(line)) = self.shown_by(&own, width) else {
            return Ok(false);
        };
        let (top, high) = track(height);
        if !(top - 6.0..top + high + 6.0).contains(&y) {
            return Ok(false);
        }
        let t = own.timeline.clone().unwrap_or_default();
        let fit = line.days.len();
        let scroll = |to: usize| line.all.get(to).map(|s| s.0);
        let end = ARROW + fit as f32 * STEP;
        let to = if x < ARROW {
            line.more.0.then(|| line.first.saturating_sub(fit))
        } else if x >= end {
            line.more.1.then(|| line.first + fit)
        } else {
            let Some(step) = line.days.get(((x - ARROW) / STEP) as usize).copied() else {
                return Ok(false);
            };
            let period = match line.now {
                Some(now) if now == step => None,
                // One step is chosen: the second gives the other end.
                Some(now) if step_of(self.wb(), t.level, now.0) == Some(now) => {
                    Some((now.0.min(step.0), now.1.max(step.1)))
                }
                _ => Some(step),
            };
            return self.let_through(id, &own, period).map(|()| true);
        };
        let Some(to) = to else { return Ok(false) };
        let t = PivotTimeline {
            scroll: scroll(to),
            ..t
        };
        self.set_timeline(id, t).map(|()| true)
    }

    /// Presses on a button of a slicer of a PivotTable.
    pub(super) fn press_pivot(&mut self, id: u32, value: &str) -> Result<bool> {
        let Some(own) = self.pivot_slicer(id).cloned() else {
            return Ok(false);
        };
        self.toggle(&own, value, false).map(|()| true)
    }

    /// Before the engine works a report out again: makes room for filters
    /// that came with a file and are not on the sheet yet. The engine would
    /// write over the report's own place.
    pub(super) fn before_pivots(&mut self, id: &str) {
        if !works_out(id) {
            return;
        }
        let wb = self.wb();
        let mut rooms = Vec::new();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for p in &sheet.pivots {
                let wanted = wanted_filters(p);
                if wanted > shown_filters(p)
                    && let Some(at) = room(wb, si, p, wanted)
                {
                    rooms.push((si, at));
                }
            }
        }
        // From the bottom, so that the places above stay true.
        rooms.sort_by_key(|r| std::cmp::Reverse(r.1.0));
        for (si, at) in rooms {
            make_room(&mut self.s, si, Some(at)).ok();
        }
    }

    /// After the engine worked reports out again: days that came into the
    /// source and are in the period of a timeline are let through too.
    pub(super) fn after_pivots(&mut self, id: &str) {
        if !matches!(id, "pivot.refresh" | "data.refreshAll") {
            return;
        }
        let wb = self.wb();
        let mut again = Vec::new();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for own in sheet
                .shapes
                .iter()
                .filter_map(|s| s.format.pivot.as_deref())
            {
                let Some(period) = own.timeline.as_ref().and_then(|t| t.period) else {
                    continue;
                };
                let Some(link) = link(wb, si, own) else {
                    continue;
                };
                if !link.in_force(wb, period) {
                    continue;
                }
                let labels = link.labels(wb, period).ok();
                if labels.is_some() && link.chosen() != labels.as_ref() {
                    again.push(json!({
                        "pivot": own.pivot, "field": link.name(), "selected": labels,
                    }));
                }
            }
        }
        for told in again {
            self.s.execute_headless("pivot.filter", told).ok();
        }
    }
}

fn works_out(id: &str) -> bool {
    id == "data.refreshAll"
        || id.starts_with("pivot.") && !matches!(id, "pivot.list" | "pivot.fieldList")
}

fn level_name(level: TimelineLevel) -> &'static str {
    match level {
        TimelineLevel::Years => "years",
        TimelineLevel::Quarters => "quarters",
        TimelineLevel::Months => "months",
        TimelineLevel::Days => "days",
    }
}

fn level_of(name: &str) -> Option<TimelineLevel> {
    use TimelineLevel::{Days, Months, Quarters, Years};
    [Years, Quarters, Months, Days]
        .into_iter()
        .find(|l| level_name(*l) == name.to_lowercase())
}
