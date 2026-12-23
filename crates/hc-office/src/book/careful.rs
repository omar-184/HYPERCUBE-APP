//! What a step on a sheet would delete, to ask about before it is done, and
//! the values a column can be filtered by.

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_engine::cmd::data;
use serde_json::json;

use super::{Book, selection, tools};
use crate::Result;

/// A value that a step would delete: its cell (`B2`) and what it shows.
pub type Lost = (String, String);

/// A value of a column, for the list a filter is set with.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterValue {
    /// As the cells show it; empty for empty cells.
    pub text: String,
    /// Whether its rows are let through by this column's filter.
    pub on: bool,
    /// The engine's own, once the sheet has a filter.
    choice: Option<data::FilterChoice>,
}

impl FilterValue {
    /// A value, marked or not.
    pub fn new(text: &str, on: bool) -> Self {
        Self {
            text: text.into(),
            on,
            choice: None,
        }
    }
}

impl Book {
    /// What [`Book::act`] would delete: joining cells keeps only the first
    /// one's value.
    pub fn act_deletes(&self, name: &str) -> Vec<Lost> {
        if name == "merge" && !self.looks().merged {
            self.tool_deletes("home.mergeCenter", &[])
        } else {
            Vec::new()
        }
    }

    /// The same for [`Book::use_tool`].
    pub fn tool_deletes(&self, id: &str, given: &[(String, String)]) -> Vec<Lost> {
        let said = |key: &str| {
            (given.iter())
                .find(|(k, v)| k == key && !v.is_empty())
                .map(|(_, v)| v.as_str())
        };
        let ranges = match said("range") {
            Some(r) => RangeRef::parse(r).into_iter().collect(),
            None => self.doc().selection.ranges.clone(),
        };
        match id {
            "home.mergeCenter" | "home.mergeCells" | "home.mergeAcross" => {
                let across = id == "home.mergeAcross";
                // The same button takes apart what is joined already.
                if ranges.iter().all(|r| self.sheet().merges.contains(r)) {
                    return Vec::new();
                }
                (ranges.iter())
                    .flat_map(|r| {
                        self.values_in(*r, |c| {
                            c.col != r.start.col || !across && c.row != r.start.row
                        })
                    })
                    .collect()
            }
            "range.move" => match (ranges.last(), said("to").and_then(CellRef::parse)) {
                (Some(from), Some(to)) => self.covered(*from, to),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// What [`Book::move_to`] would cover.
    pub fn move_deletes(&self, row: u32, col: u32) -> Vec<Lost> {
        self.covered(self.doc().selection.current(), CellRef::new(row, col))
    }

    fn covered(&self, from: RangeRef, to: CellRef) -> Vec<Lost> {
        let end = to.offset(i64::from(from.height()) - 1, i64::from(from.width()) - 1);
        end.map_or_else(Vec::new, |end| {
            self.values_in(RangeRef::new(to, end), |c| !from.contains(c))
        })
    }

    fn values_in(&self, r: RangeRef, counts: impl Fn(CellRef) -> bool) -> Vec<Lost> {
        self.sheet()
            .cells
            .iter_range(r)
            .filter(|(c, cell)| counts(*c) && cell.has_content())
            .map(|(c, _)| (c.a1(), self.shown(c.row, c.col)))
            .collect()
    }

    /// The values the column of the active cell can be filtered by. Those
    /// in rows that another column's filter hides are left out, as in
    /// Excel; [`Book::filter_marked`] keeps them as they were.
    pub fn filter_values(&self) -> Vec<FilterValue> {
        let (row, col) = self.cell();
        let choices = data::filter_choices(self.wb(), self.at(), col);
        if !choices.is_empty() {
            return choices
                .into_iter()
                .map(|c| FilterValue {
                    text: match c.value {
                        Some(_) => c.label.clone(),
                        None => String::new(),
                    },
                    on: c.checked,
                    choice: Some(c),
                })
                .collect();
        }
        // No filter yet: every value there is.
        let s = self.sheet();
        let c = super::at(row, col);
        let r = match s.table_at(c) {
            Some(t) => t.range,
            None => selection::current_region(s, c),
        };
        let mut seen = std::collections::HashSet::new();
        let mut found: Vec<FilterValue> = (r.start.row + 1..=r.end.row)
            .map(|row| self.shown(row, col).trim().to_string())
            .filter(|text| seen.insert(text.clone()))
            .map(|text| FilterValue::new(&text, true))
            .collect();
        found.sort_by(
            |a, b| match (a.text.parse::<f64>(), b.text.parse::<f64>()) {
                (Ok(x), Ok(y)) => x.total_cmp(&y),
                _ => a.text.to_lowercase().cmp(&b.text.to_lowercase()),
            },
        );
        found
    }

    /// Filters the column of the active cell by a list from
    /// [`Book::filter_values`]: the rows of marked values stay.
    pub fn filter_marked(&mut self, values: &[FilterValue]) -> Result<()> {
        let (row, col) = self.cell();
        let s = self.sheet();
        if s.autofilter.is_none() && s.table_at(super::at(row, col)).is_none() {
            self.run("data.filter", json!({})).map_err(tools::plainly)?;
        }
        let mut now = data::filter_choices(self.wb(), self.at(), col);
        if now.is_empty() {
            // A table whose filter is not on yet.
            let marked: Vec<String> = (values.iter())
                .filter(|v| v.on)
                .map(|v| v.text.clone())
                .collect();
            let all = marked.len() == values.len();
            return self.filter(if all { &[] } else { &marked });
        }
        for c in &mut now {
            let same = values.iter().find(|v| match &v.choice {
                Some(own) => own.identity == c.identity,
                None if v.text.is_empty() => c.value.is_none(),
                None => c.value.as_deref() == Some(v.text.as_str()),
            });
            if let Some(v) = same {
                c.checked = v.on;
            }
        }
        let all = data::filter_choices_selection(self.wb(), self.at(), col, &now);
        let all: Vec<_> = all.iter().map(|c| (c, c.checked)).collect();
        let told = data::filter_choices_params(&gridcraft_core::col_to_letters(col), &all);
        self.run("data.filterBy", told)
            .map(|_| ())
            .map_err(tools::plainly)
    }
}
