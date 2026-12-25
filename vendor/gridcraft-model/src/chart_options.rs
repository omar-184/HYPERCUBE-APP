//! What a chart is told beyond GridCraft's own [`crate::Chart`]: the limits, steps and
//! number format of its axes, and the error bars of its series. Kept beside the sheet's charts
//! (`Sheet::chart_options`), so that a copy of the sheet and every undo step carry it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The options of one chart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartOptions {
    /// The value axis, and the vertical one of a scatter chart.
    pub value: AxisOptions,
    /// The secondary value axis.
    pub secondary: AxisOptions,
    /// The horizontal axis of a scatter or bubble chart.
    pub across: AxisOptions,
    /// Error bars, by the place of their series in the chart.
    pub error_bars: BTreeMap<usize, ErrorBars>,
}

impl ChartOptions {
    /// Whether everything is automatic.
    pub fn is_empty(&self) -> bool {
        *self == ChartOptions::default()
    }
}

/// What is set of an axis; the rest is worked out from the values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisOptions {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The distance between labels.
    pub major: Option<f64>,
    /// Number format code of the labels; none follows the cells.
    pub format: Option<String>,
}

/// Which way error bars reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorSide {
    #[default]
    Both,
    Plus,
    Minus,
}

/// How far error bars reach.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ErrorAmount {
    /// The same everywhere.
    Fixed(f64),
    /// This many hundredths of each value.
    Percent(f64),
    /// This many standard deviations, around the mean of the series, as Excel draws them.
    Deviation(f64),
    /// The standard error of the series.
    StandardError,
    /// One amount per point, from cells: above and below.
    Cells { plus: String, minus: String },
}

/// The error bars of a series.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErrorBars {
    pub side: ErrorSide,
    pub amount: ErrorAmount,
    /// A short line across each end.
    pub cap: bool,
}
