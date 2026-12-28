//! Python in cells. The code is kept in the file, with the result Excel
//! last worked out. Neither the engine nor this app runs Python: a cell
//! with new code shows `#BLOCKED!` until Excel runs it.

use gridcraft_model::python::{is_py_formula, normalize_code};
use gridcraft_model::{Cell, PyCode};
use serde_json::{Value, json};

use super::Book;
use crate::tools::Tool;
use crate::{OfficeError, Result};

const SET: &str = "python.set";
const OUTPUT: &str = "python.output";

/// What is said after code was put in a cell.
const NOT_RUN: &str =
    "The code is kept in the file. Hypercube does not run Python; Excel works out the result";

/// Where the tools stand in the panel.
pub(super) fn place(all: &mut [Tool]) {
    for tool in all.iter_mut().filter(|t| t.id.starts_with("python.")) {
        tool.tab = "Formulas".into();
        tool.group = "Python".into();
        if tool.id == SET {
            tool.label = "Python in a Cell";
        }
    }
}

impl Book {
    fn python_at(&self, row: u32, col: u32) -> Option<&PyCode> {
        self.sheet()
            .cell(super::at(row, col))
            .and_then(|c: &Cell| c.py.as_deref())
    }

    /// The Python code of a cell of this sheet, if it has any.
    pub fn python(&self, row: u32, col: u32) -> Option<&str> {
        self.python_at(row, col).map(|p| p.code.as_str())
    }

    /// The code as the formula it is typed as.
    pub(super) fn python_formula(&self, row: u32, col: u32) -> Option<String> {
        let py = self.python_at(row, col)?;
        Some(format!("={}", py.to_formula()))
    }

    /// Python typed in a cell as a formula: `=PY("1+1",0)`. None when it is
    /// something else.
    pub(super) fn enter_python(&mut self, text: &str) -> Option<Result<()>> {
        if !text.starts_with('=') || !is_py_formula(text) {
            return None;
        }
        let Some(py) = PyCode::from_formula(text) else {
            return Some(Err(OfficeError(
                "Write Python as =PY(\"code\",0), or use \"Python in a Cell\" under All tools"
                    .into(),
            )));
        };
        let output = if py.object { "object" } else { "value" };
        let told = json!({ "code": py.code, "output": output });
        let done = self.run(SET, told).map(|_| ());
        Some(done.map_err(crate::tools::plainly))
    }

    /// Does what the tools about Python name. None for any other tool.
    pub(super) fn use_python(&mut self, id: &str, told: &Value) -> Option<Result<String>> {
        if id != SET && id != OUTPUT {
            return None;
        }
        let (row, col) = self.cell();
        let mut told = told.clone();
        // The form gives lines.
        if let Value::Array(lines) = &told["code"] {
            let lines: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
            told["code"] = json!(lines.join("\n"));
        }
        let code = told["code"].as_str().map(normalize_code);
        let same = id == SET && self.python(row, col) == code.as_deref();
        let done = self.run(id, told).map_err(crate::tools::plainly);
        Some(done.map(|_| {
            // Code that did not change keeps its result.
            let kept = self.python_at(row, col).is_some_and(|p| p.output.is_some());
            if same && kept {
                String::new()
            } else {
                NOT_RUN.into()
            }
        }))
    }

    /// What the cell in view has now for one of a tool's asks, to start
    /// from: its Python code, or how the chosen chart or timeline is set.
    pub fn now(&self, id: &str, key: &str) -> String {
        let (row, col) = self.cell();
        match (id, key) {
            (SET, "code") => self.python(row, col).unwrap_or_default().to_string(),
            _ => (self.axis_now(id, key))
                .or_else(|| self.timeline_now(id, key))
                .or_else(|| self.map_now(id, key))
                .or_else(|| self.plot_now(id, key))
                .or_else(|| self.query_now(id, key))
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_kept_and_not_run() {
        let mut b = Book::blank(false);
        let code = "x = 2\nx * 3 # \"six\"";
        let given = [("code".to_string(), code.to_string())];
        assert_eq!(b.use_tool(SET, &given).unwrap(), NOT_RUN);
        assert_eq!(b.python(0, 0), Some(code));
        assert_eq!(b.now(SET, "code"), code);
        assert_eq!(b.shown(0, 0), "#BLOCKED!");
        // The cell shows it as a formula, which can be typed again.
        let typed = b.typed(0, 0);
        assert!(typed.starts_with("=PY("), "{typed}");
        b.pick(1, 0);
        b.enter(&typed).unwrap();
        assert_eq!(b.python(1, 0), Some(code));
        assert!(b.enter("=PY(A1)").is_err());

        let bytes = b.to_bytes("a.xlsx").unwrap();
        let mut b = Book::open("a.xlsx", &bytes, None).unwrap();
        assert_eq!(b.python(0, 0), Some(code));
        b.pick(0, 0);
        b.use_tool(OUTPUT, &[("mode".into(), "object".into())])
            .unwrap();
        assert!(b.python_at(0, 0).unwrap().object);
        b.act("undo").unwrap();
        assert!(!b.python_at(0, 0).unwrap().object);
        // Something else typed over it takes its place.
        b.enter("5").unwrap();
        assert_eq!((b.python(0, 0), b.shown(0, 0)), (None, "5".into()));
        assert!(b.use_tool(OUTPUT, &[]).is_err());
    }
}
