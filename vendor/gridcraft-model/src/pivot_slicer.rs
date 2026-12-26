//! Slicers and timelines of PivotTables, which GridCraft does not have. Each is kept with the
//! shape that holds its place on the sheet ([`crate::ShapeFormat::pivot`]). What a slicer lets
//! through is the filter of the PivotTable itself.

use serde::{Deserialize, Serialize};

/// A slicer or timeline of one field of a PivotTable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotSlicer {
    /// The number of the PivotTable ([`crate::PivotTable::id`]).
    pub pivot: u32,
    /// The column of the source it filters.
    pub field: String,
    pub caption: String,
    /// Columns of buttons.
    pub columns: u32,
    /// Set for a timeline.
    pub timeline: Option<PivotTimeline>,
}

/// What a timeline shows and lets through.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotTimeline {
    pub level: TimelineLevel,
    /// The first and last day let through, as days of the workbook's date system; `None` for all.
    pub period: Option<(i64, i64)>,
    /// The day the view starts with; `None` for the first of the data.
    pub scroll: Option<i64>,
}

/// How long one step of a timeline is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimelineLevel {
    Years,
    Quarters,
    #[default]
    Months,
    Days,
}
