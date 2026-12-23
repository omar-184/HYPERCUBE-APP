//! A macro run one step at a time. While one is, the workbook takes no
//! other change and is not saved: the run is kept as one change, or taken
//! back whole.

use std::collections::BTreeSet;

use gridcraft_model::{CompareOp, RepeatOf, Step as Made, StepKind};
use serde_json::{Value, json};

use super::Book;
use crate::tools::{Ask, Kind, Tool};
use crate::{OfficeError, Result};

pub(super) const START: &str = "macro.debug";
const STEP: &str = "macro.debugStep";
const GO: &str = "macro.debugGo";
const BREAK: &str = "macro.debugBreak";
const STOP: &str = "macro.debugStop";

/// Said while a macro is being debugged and something else is asked for.
pub(super) const BUSY: &str = "Finish or stop the macro first";

/// One step of the macro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Its place: `3`, or `2.1` inside step 2.
    pub path: String,
    /// How many steps it is inside.
    pub depth: usize,
    /// What it does, by its name in the panel: `Bold`, `Repeat`, `If`, `Stop`.
    pub name: String,
    /// With what: `range` and `A1:B2`. The first is empty where the second
    /// says it all.
    pub with: Vec<(String, String)>,
    /// It is switched off, and is passed over.
    pub skipped: bool,
}

/// Where a run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The macro's name.
    pub name: String,
    /// All its steps, in order.
    pub steps: Vec<Step>,
    /// The step that is next.
    pub at: String,
    /// The steps the run stops before.
    pub breaks: BTreeSet<String>,
    /// The cells changed so far: `Sheet1!A1:B2`.
    pub changed: Vec<String>,
}

/// What to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Go {
    /// One step.
    Step,
    /// On to the next stop, or to the end.
    On,
    /// On until this step is next.
    To(String),
    /// End here and keep what was done.
    Keep,
    /// End here and take back what was done.
    Undo,
}

/// How a run stands after that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stand {
    /// It waits before a step.
    Waits,
    /// All steps were done.
    Finished,
    /// It was ended, and what it did was kept.
    Kept,
    /// It was ended, and what it did was taken back.
    Undone,
    /// A step failed, for this reason, and all was taken back.
    Failed(String),
}

/// Names the engine's own tool by what it does here.
pub(super) fn place(all: &mut [Tool]) {
    for tool in all.iter_mut().filter(|t| t.id == START) {
        tool.label = "Debug a Macro";
        tool.tab = "Automate".into();
        tool.group = "Macros".into();
    }
}

/// The tools for the panel, besides the engine's one that starts.
pub(super) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind, needed| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: String::new(),
        needed,
    };
    [
        (STEP, "Debugger: One Step", vec![]),
        (
            GO,
            "Debugger: Go On",
            vec![ask("to", "Until step", Kind::Text, false)],
        ),
        (
            BREAK,
            "Debugger: Stop Before a Step",
            vec![ask("step", "Step", Kind::Text, true)],
        ),
        (
            STOP,
            "Debugger: End",
            vec![ask("keep", "Keep what was done", Kind::Switch, false)],
        ),
    ]
    .into_iter()
    .map(|(id, label, asks)| Tool {
        id,
        label,
        tab: "Automate".into(),
        group: "Macros".into(),
        asks,
    })
    .collect()
}

/// Whether a tool goes on with a macro that is being debugged. The panel has
/// buttons for these beside the steps.
pub(super) fn goes_on(id: &str) -> bool {
    [STEP, GO, BREAK, STOP].contains(&id)
}

/// The steps with their places, those inside others after them.
fn list(steps: &[Made], before: &str, depth: usize, out: &mut Vec<Step>) {
    for (i, made) in steps.iter().enumerate() {
        let path = format!("{before}{}", i + 1);
        let (name, with) = match &made.kind {
            StepKind::Command { id, params } => (command(id), told(params)),
            StepKind::Repeat { over, of, .. } => {
                let each = match of {
                    RepeatOf::Rows => "each row",
                    RepeatOf::Columns => "each column",
                };
                ("Repeat".into(), vec![(each.into(), over.clone())])
            }
            StepKind::If {
                cell, op, value, ..
            } => ("If".into(), vec![(String::new(), asked(cell, *op, value))]),
            StepKind::Stop { message, .. } => {
                ("Stop".into(), vec![(String::new(), message.clone())])
            }
        };
        out.push(Step {
            path: path.clone(),
            depth,
            name,
            with,
            skipped: !made.enabled,
        });
        match &made.kind {
            StepKind::Repeat { body, .. } => list(body, &format!("{path}."), depth + 1, out),
            StepKind::If {
                then, otherwise, ..
            } => {
                list(then, &format!("{path}.then."), depth + 1, out);
                list(otherwise, &format!("{path}.else."), depth + 1, out);
            }
            _ => {}
        }
    }
}

/// The name of a command in the panel, or its own for one that is not there.
fn command(id: &str) -> String {
    let name = |t: &Tool| t.label.trim_end_matches('…').to_string();
    match id {
        "cell.set" => "Type".into(),
        "range.setValues" => "Type in cells".into(),
        "selection.set" => "Select".into(),
        "edit.paste" => "Paste".into(),
        "edit.copy" => "Copy".into(),
        "edit.cut" => "Cut".into(),
        _ => Book::tools()
            .iter()
            .find(|t| t.id == id)
            .map_or_else(|| id.to_string(), name),
    }
}

/// The question an `If` asks, with signs that read the same everywhere.
fn asked(cell: &str, op: CompareOp, value: &Value) -> String {
    let sign = match op {
        CompareOp::Eq => "=",
        CompareOp::Ne => "≠",
        CompareOp::Gt => ">",
        CompareOp::Ge => "≥",
        CompareOp::Lt => "<",
        CompareOp::Le => "≤",
        CompareOp::Empty => return format!("{cell} = \"\""),
        CompareOp::NotEmpty => return format!("{cell} ≠ \"\""),
        CompareOp::Contains => "∋",
    };
    format!("{cell} {sign} {}", plain(value))
}

fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_string)
}

fn told(params: &Value) -> Vec<(String, String)> {
    params
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.clone(), plain(v)))
        .collect()
}

impl Step {
    /// With what, in one line, its keys and switches as `name` calls them.
    pub fn told(&self, name: impl Fn(&str) -> String) -> String {
        let one = |(k, v): &(String, String)| {
            let v = match v.as_str() {
                "true" => name("yes"),
                "false" => name("no"),
                v => v.to_string(),
            };
            match k.as_str() {
                "" => v,
                k => format!("{}: {v}", name(k)),
            }
        };
        let text = self.with.iter().map(one).collect::<Vec<_>>().join(", ");
        match text.char_indices().nth(120) {
            Some((cut, _)) => format!("{}…", &text[..cut]),
            None => text,
        }
    }
}

impl Book {
    /// The macro being debugged, if one is.
    pub fn debugged(&mut self) -> Option<Run> {
        let mut run = self.debug.take()?;
        // The run may have ended in another way; then there is none.
        let now = self.run(START, json!({ "action": "state" })).ok()?;
        self.told(&mut run, &now);
        self.debug = Some(run.clone());
        Some(run)
    }

    fn told(&self, run: &mut Run, now: &Value) {
        run.at = now["current"]["step"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        run.changed = now["changed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect();
    }

    /// Whether a macro is being debugged.
    pub fn is_debugging(&self) -> bool {
        self.debug.is_some()
    }

    fn start_debugging(&mut self, mut params: Value) -> Result<Stand> {
        let name = params["name"].as_str().unwrap_or_default().to_lowercase();
        let made = self
            .wb()
            .macros
            .iter()
            .find(|m| m.name.to_lowercase() == name)
            .ok_or_else(|| OfficeError("there is no such macro".into()))?;
        let mut steps = Vec::new();
        list(&made.steps, "", 0, &mut steps);
        let mut run = Run {
            name: made.name.clone(),
            steps,
            at: String::new(),
            breaks: breaks(&made.steps, ""),
            changed: Vec::new(),
        };
        params["action"] = json!("start");
        params["breakpointsOnly"] = json!(true);
        params["breakpoints"] = json!(run.breaks);
        let now = self.run(START, params).map_err(crate::tools::plainly)?;
        self.told(&mut run, &now);
        Ok(self.stand(run, &now))
    }

    fn stand(&mut self, run: Run, now: &Value) -> Stand {
        let state = now["state"].as_str().unwrap_or_default();
        if state == "paused" {
            self.debug = Some(run);
            return Stand::Waits;
        }
        self.debug = None;
        match state {
            "finished" => Stand::Finished,
            "failed" => Stand::Failed(now["message"].as_str().unwrap_or_default().into()),
            _ if now["kept"] == json!(true) => Stand::Kept,
            _ => Stand::Undone,
        }
    }

    /// Goes on with the macro being debugged, or ends it.
    pub fn debug_go(&mut self, go: &Go) -> Result<Stand> {
        let mut run = self.debug.clone().ok_or_else(|| OfficeError(NONE.into()))?;
        let mut params = match go {
            Go::Step => json!({ "action": "step" }),
            Go::On => json!({ "action": "continue" }),
            Go::To(path) => json!({ "action": "runTo", "step": path }),
            Go::Keep => json!({ "action": "stop", "keep": true }),
            Go::Undo => json!({ "action": "stop", "keep": false }),
        };
        params["breakpoints"] = json!(run.breaks);
        let now = match self.run(START, params) {
            Ok(now) => now,
            Err(e) => {
                // It still waits, unless it ended in another way.
                if self.run(START, json!({ "action": "state" })).is_err() {
                    self.debug = None;
                }
                return Err(crate::tools::plainly(e));
            }
        };
        self.told(&mut run, &now);
        Ok(self.stand(run, &now))
    }

    /// Has the run stop before a step, or no longer.
    pub fn debug_break(&mut self, path: &str) -> Result<()> {
        let run = self
            .debug
            .as_mut()
            .ok_or_else(|| OfficeError(NONE.into()))?;
        if !run.steps.iter().any(|s| s.path == path) {
            return Err(OfficeError(format!("there is no step {path}")));
        }
        if !run.breaks.remove(path) {
            run.breaks.insert(path.into());
        }
        Ok(())
    }

    /// Why one of the debugger's tools cannot be used now. None for any
    /// other tool.
    pub(super) fn debug_off(&self, id: &str) -> Option<Option<String>> {
        goes_on(id).then(|| (!self.is_debugging()).then(|| NONE.into()))
    }

    /// The steps that can be named to the debugger's tools.
    pub(super) fn debug_choices(&self, id: &str) -> Option<Vec<String>> {
        let run = self.debug.as_ref();
        (id == GO || id == BREAK).then(|| {
            run.map_or_else(Vec::new, |r| {
                r.steps.iter().map(|s| s.path.clone()).collect()
            })
        })
    }

    /// Does what the debugger's tools name. None for any other tool.
    pub(super) fn use_debugger(
        &mut self,
        id: &str,
        given: &[(String, String)],
        told: &Value,
    ) -> Option<Result<String>> {
        let value = |key: &str| {
            let found = given.iter().find(|(k, v)| k == key && !v.is_empty());
            found.map(|(_, v)| v.clone())
        };
        let stand = match id {
            START => self.start_debugging(told.clone()),
            STEP => self.debug_go(&Go::Step),
            GO => self.debug_go(&value("to").map_or(Go::On, Go::To)),
            STOP => self.debug_go(match told["keep"] == json!(true) {
                true => &Go::Keep,
                false => &Go::Undo,
            }),
            BREAK => self
                .debug_break(&value("step").unwrap_or_default())
                .map(|()| Stand::Waits),
            _ => return None,
        };
        Some(stand.and_then(|s| match s {
            Stand::Waits => Ok(self.debugged().map_or_else(String::new, |r| r.text())),
            Stand::Finished => Ok("The macro is finished".into()),
            Stand::Kept => Ok("Ended. What was done is kept".into()),
            Stand::Undone => Ok("Ended. What was done is taken back".into()),
            Stand::Failed(why) => Err(OfficeError(why)),
        }))
    }
}

const NONE: &str = "no macro is being debugged";

impl Run {
    /// The steps, a line each: `>` before the next one, `*` before those it
    /// stops at. Then the cells changed so far.
    fn text(&self) -> String {
        let mut out = String::new();
        for s in &self.steps {
            let next = if s.path == self.at { '>' } else { ' ' };
            let stops = if self.breaks.contains(&s.path) {
                '*'
            } else {
                ' '
            };
            let pad = "  ".repeat(s.depth);
            out += &format!("{next}{stops} {pad}{} {}", s.path, s.name);
            let with = s.told(str::to_string);
            if !with.is_empty() {
                out += &format!(" ({with})");
            }
            out.push('\n');
        }
        if !self.changed.is_empty() {
            out += &format!("Changed: {}\n", self.changed.join(", "));
        }
        out.trim_end().to_string()
    }
}

/// The steps the macro itself says to stop before.
fn breaks(steps: &[Made], before: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (i, made) in steps.iter().enumerate() {
        let path = format!("{before}{}", i + 1);
        match &made.kind {
            StepKind::Repeat { body, .. } => out.extend(breaks(body, &format!("{path}."))),
            StepKind::If {
                then, otherwise, ..
            } => {
                out.extend(breaks(then, &format!("{path}.then.")));
                out.extend(breaks(otherwise, &format!("{path}.else.")));
            }
            _ => {}
        }
        if made.breakpoint {
            out.insert(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_macro() -> Book {
        let mut b = Book::blank(false);
        b.run(
            "macro.save",
            json!({ "macro": { "name": "Fill", "output": { "onConflict": "overwrite" }, "steps": [
                { "type": "command", "id": "cell.set", "params": { "cell": "A1", "input": "1" } },
                { "type": "command", "id": "cell.set", "params": { "cell": "A2", "input": "2" } },
                { "type": "if", "cell": "A1", "op": "eq", "value": 1, "then": [
                    { "type": "command", "id": "home.bold", "params": { "range": "A1", "on": true } }
                ] },
                { "type": "command", "id": "cell.set", "params": { "cell": "A3", "input": "3" }, "breakpoint": true }
            ] } }),
        )
        .unwrap();
        b
    }

    fn start(b: &mut Book) -> String {
        b.use_tool(START, &[("name".into(), "fill".into())])
            .unwrap()
    }

    #[test]
    fn a_macro_goes_step_by_step() {
        let mut b = with_macro();
        assert_eq!(b.tool_off(STEP).as_deref(), Some(NONE));
        let said = start(&mut b);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 5, "{said}");
        assert!(lines[0].starts_with(">  1 Type (cell: A1"), "{said}");
        assert!(lines[3].starts_with("     3.then.1 Bold"), "{said}");
        assert!(lines[4].starts_with(" * 4 Type"), "{said}");
        assert_eq!(b.shown(0, 0), "");

        assert_eq!(b.debug_go(&Go::Step).unwrap(), Stand::Waits);
        assert_eq!(b.shown(0, 0), "1");
        let run = b.debugged().unwrap();
        assert_eq!((run.at.as_str(), run.changed.len()), ("2", 1));
        // Nothing else changes the workbook, and it is not saved half done.
        assert!(b.enter("9").is_err());
        assert_eq!(b.to_bytes("a.xlsx").unwrap_err().0, BUSY);

        assert_eq!(b.debug_go(&Go::To("3".into())).unwrap(), Stand::Waits);
        assert_eq!(b.debugged().unwrap().at, "3");
        assert_eq!(b.debug_go(&Go::On).unwrap(), Stand::Waits);
        assert_eq!(b.debugged().unwrap().at, "4");
        assert_eq!(b.debug_go(&Go::Step).unwrap(), Stand::Finished);
        assert_eq!((b.shown(2, 0), b.is_debugging()), ("3".into(), false));
        // It is one change.
        b.act("undo").unwrap();
        assert_eq!((b.shown(0, 0), b.shown(2, 0)), ("".into(), "".into()));
        assert!(b.to_bytes("a.xlsx").is_ok());
    }

    #[test]
    fn one_that_came_with_a_file_needs_a_yes() {
        let bytes = with_macro().to_bytes("a.xlsx").unwrap();
        let mut b = Book::open("a.xlsx", &bytes, None).unwrap();
        let mut given = vec![("name".to_string(), "Fill".to_string())];
        let why = b.use_tool(START, &given).unwrap_err().0;
        assert_eq!(
            why,
            "Run macro 'Fill'? It came with a workbook you opened. Choose Yes under Approve to allow it"
        );
        assert!(!b.is_debugging());
        given.push(("approve".into(), "yes".into()));
        b.use_tool(START, &given).unwrap();
        assert!(b.is_debugging());
    }

    #[test]
    fn it_can_be_ended_either_way() {
        let mut b = with_macro();
        start(&mut b);
        b.use_tool(BREAK, &[("step".into(), "2".into())]).unwrap();
        assert!(b.debug_break("9").is_err());
        b.use_tool(GO, &[]).unwrap();
        assert_eq!(b.debugged().unwrap().at, "2");
        b.use_tool(STOP, &[]).unwrap();
        assert_eq!(b.shown(0, 0), "");
        start(&mut b);
        b.debug_go(&Go::Step).unwrap();
        assert_eq!(b.debug_go(&Go::Keep).unwrap(), Stand::Kept);
        assert_eq!(b.shown(0, 0), "1");
        assert!(
            b.use_tool(START, &[("name".into(), "none".into())])
                .is_err()
        );
    }
}
