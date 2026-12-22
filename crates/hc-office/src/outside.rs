//! Outside control: programs, such as AI assistants, that read and change
//! the file open in the app. They speak the Model Context Protocol (MCP):
//! a line of JSON for each question and each answer. This module only
//! answers; the app carries the lines, and only while its switch is on.
//!
//! What they can do is kept to the open file: they cannot save it, put a
//! password on it, read other files, or start macros. The person sees each
//! change on the page and can undo it.

use serde_json::{Value, json};

use crate::book::Book;
use crate::deck::Deck;
use crate::tools::{self, Kind, Tool};
use crate::word::{Copied, Word};
use crate::{OfficeError, Result, steps};

/// The app's switch for this: not an engine's tool.
pub const SWITCH: &str = "outside.switch";

/// Whether other programs can reach the app on this system.
pub const AVAILABLE: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// The switch, for the panel of each editor.
pub(crate) fn tool() -> Option<Tool> {
    AVAILABLE.then(|| Tool {
        id: SWITCH,
        label: "Outside Control On or Off",
        tab: "Review".into(),
        group: "Outside Control".into(),
        asks: Vec::new(),
    })
}

/// The file open in the app.
pub enum Open<'a> {
    /// A Word file.
    Word(&'a mut Word),
    /// A workbook, and what was copied in it.
    Excel(&'a mut Book, &'a mut Option<Copied>),
    /// A presentation.
    PowerPoint(&'a mut Deck),
}

/// An answer to a program.
#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    /// The line to send back; none when the program expects none.
    pub line: Option<String>,
    /// Whether the file was shown or changed, so the page is drawn again.
    pub used: bool,
}

/// The versions of the protocol whose messages are the ones used here.
const VERSIONS: [&str; 4] = ["2025-06-18", "2025-11-25", "2025-03-26", "2024-11-05"];

const GUIDE: &str = "Hypercube is a document app. These tools work on the one file the person has open in it: a Word file, an Excel workbook or a PowerPoint presentation. Read it first. Changes show on the page at once and can be undone; only the person can save the file.";

const STEPS: &str = "Changes the open file with steps, done in order; stops at the first that fails. Steps are short texts.
Word: start, end, select-all, find:TEXT, type:TEXT, paragraph, delete, bold, italic, underline, size:12, font:NAME, color:FF0000, style:Heading 1, left, center, right, rtl, ltr, bullets, numbers, table:3x4, replace:OLD=>NEW, undo.
Excel: sheet:NAME, at:B2, at:A1:D5, type:TEXT or type:=SUM(B1:B9) (into the cell at hand), fill:TEXT (every selected cell), bold, fill-color:FFFF00, format:0.00, merge, sort-up, row-add, col-add, chart:column, replace:OLD=>NEW, undo.
PowerPoint: slide:2, pick:ID or pick:title, type:TEXT (into what is picked), bold, size:24, add, copy-slide, delete-slide, shape:rect, text-box, table:3x4, place:X,Y,W,H, notes:TEXT, replace:OLD=>NEW, undo.
Any other tool: tool:NAME key=value key=\"two words\"; find_tools tells the names and keys.";

/// Answers a line from a program about the open file, named here.
pub fn answer(line: &str, file: Option<(&str, Open)>) -> Answer {
    let failed = |id: Value, code: i32, why: &str| Answer {
        line: Some(
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}})
                .to_string(),
        ),
        used: false,
    };
    let Ok(asked) = serde_json::from_str::<Value>(line) else {
        return failed(Value::Null, -32700, "not JSON");
    };
    let Some(id) = asked.get("id").filter(|id| !id.is_null()).cloned() else {
        // A notice, or nothing this module knows: no answer is due.
        return Answer::default();
    };
    let params = &asked["params"];
    let mut used = false;
    let result = match asked["method"].as_str() {
        Some("initialize") => {
            let wanted = params["protocolVersion"].as_str();
            let version = VERSIONS.iter().find(|v| wanted == Some(v));
            json!({
                "protocolVersion": version.unwrap_or(&VERSIONS[0]),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "hypercube", "version": env!("CARGO_PKG_VERSION")},
                "instructions": GUIDE,
            })
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools": offers()}),
        Some("tools/call") => {
            let name = params["name"].as_str().unwrap_or_default();
            if !offers().iter().any(|o| o["name"] == name) {
                return failed(id, -32602, "there is no such tool");
            }
            let done = match file {
                Some((called, open)) => call(name, &params["arguments"], called, open, &mut used),
                None => Err("No Word, Excel or PowerPoint file is open in Hypercube. Ask the person to open one.".into()),
            };
            let (text, wrong) = match done {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": wrong})
        }
        _ => return failed(id, -32601, "not known here"),
    };
    Answer {
        line: Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()),
        used,
    }
}

/// What programs are offered.
fn offers() -> Vec<Value> {
    let input = |properties: Value, needed: &[&str]| json!({"type": "object", "properties": properties, "required": needed});
    vec![
        json!({
            "name": "read_file",
            "description": "Reads the text of the open file: paragraphs of a Word file, the cells of the sheet in view, or the slides with the ID of each thing on them.",
            "inputSchema": input(json!({"from": {"type": "integer", "minimum": 1, "description": "The first line to read, for long files"}}), &[]),
            "annotations": {"readOnlyHint": true},
        }),
        json!({
            "name": "find_tools",
            "description": "Finds editing tools for the open file by words such as \"table\" or \"page number\"; the exact name of one tells what it can be told.",
            "inputSchema": input(json!({"words": {"type": "string"}}), &["words"]),
            "annotations": {"readOnlyHint": true},
        }),
        json!({
            "name": "change_file",
            "description": STEPS,
            "inputSchema": input(json!({"steps": {"type": "array", "items": {"type": "string"}, "minItems": 1}}), &["steps"]),
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false},
        }),
    ]
}

type Said = std::result::Result<String, String>;

fn call(name: &str, given: &Value, called: &str, mut open: Open, used: &mut bool) -> Said {
    match name {
        "read_file" => {
            let from = given["from"].as_u64().unwrap_or(1).max(1) as usize;
            let text = read(&open).map_err(|e| e.0)?;
            Ok(format!("{called}\n{}", part(&text, from)))
        }
        "find_tools" => {
            let words = given["words"].as_str().unwrap_or_default();
            let all: Vec<Tool> = known(&open)
                .iter()
                .filter(|t| refused(t, &[]).is_none())
                .cloned()
                .collect();
            tools::list(&all, words).map(|t| part(&t, 1))
        }
        _ => {
            let steps: Option<Vec<&str>> = given["steps"]
                .as_array()
                .and_then(|all| all.iter().map(Value::as_str).collect());
            let steps = steps
                .filter(|s| !s.is_empty())
                .ok_or("give steps, a list of texts")?;
            let mut said = String::new();
            for (i, step) in steps.iter().enumerate() {
                let done = allowed(step, known(&open)).and_then(|()| {
                    *used = true;
                    match &mut open {
                        Open::Word(w) => steps::word(w, step),
                        Open::Excel(b, copied) => steps::book(b, step, copied),
                        Open::PowerPoint(d) => steps::deck(d, step),
                    }
                });
                match done {
                    Ok(Some(line)) => said.push_str(&format!("{line}\n")),
                    Ok(None) => {}
                    Err(e) => {
                        return Err(format!(
                            "{said}Step {} ({step}) failed: {e}\nThe {i} steps before it were done.",
                            i + 1
                        ));
                    }
                }
            }
            Ok(format!(
                "{said}Done. The person can undo this and has to save the file themselves."
            ))
        }
    }
}

fn known(open: &Open) -> &'static [Tool] {
    match open {
        Open::Word(_) => Word::tools(),
        Open::Excel(..) => Book::tools(),
        Open::PowerPoint(_) => Deck::tools(),
    }
}

/// Tools that reach past the open file's own contents, by how their names
/// start.
const REFUSED: [&str; 12] = [
    "outside.",
    "zotero.",
    "languages.",
    "file.",
    "macro.",
    "tools.macros",
    "control.assign",
    "insert.button",
    "mailings.finish",
    "mailings.printDocuments",
    "font.remove",
    "review.addToDictionary",
];

/// Why a program may not use a tool, told these things.
fn refused(tool: &Tool, given: &[(String, String)]) -> Option<&'static str> {
    if REFUSED.iter().any(|r| tool.id.starts_with(r)) {
        return Some("only the person can use this tool");
    }
    let bad = |a: &tools::Ask| {
        matches!(a.kind, Kind::File | Kind::Files | Kind::Picture)
            || a.key.to_lowercase().contains("password")
    };
    let wants = |a: &tools::Ask| a.needed || given.iter().any(|(k, _)| *k == a.key);
    tool.asks
        .iter()
        .any(|a| bad(a) && wants(a))
        .then_some("files and passwords can only be given by the person")
}

fn allowed(step: &str, all: &[Tool]) -> std::result::Result<(), String> {
    let (what, value) = step.split_once(':').unwrap_or((step, ""));
    match what {
        "picture" | "lock" | "unlock" => {
            Err("files and passwords can only be given by the person".into())
        }
        "tool" => {
            let (name, given) = steps::parse(value)?;
            let tool = tools::find(all, name).map_err(|e| e.0)?;
            refused(tool, &given).map_or(Ok(()), |why| Err(why.into()))
        }
        _ => Ok(()),
    }
}

/// The text of the file, line by line.
fn read(open: &Open) -> Result<String> {
    match open {
        Open::Word(w) => Ok(w.text()),
        Open::Excel(b, _) => {
            let names: Vec<String> = b.tabs().into_iter().map(|t| t.name).collect();
            let cells = String::from_utf8(b.to_bytes("cells.csv")?)
                .map_err(|e| OfficeError(e.to_string()))?;
            let cells = cells.trim_start_matches('\u{feff}');
            Ok(format!(
                "Sheets: {}. Now at {}. The cells of the sheet in view, from A1:\n{cells}",
                names.join(", "),
                b.address()
            ))
        }
        Open::PowerPoint(d) => {
            let mut out = String::new();
            for i in 0..d.count() {
                let hidden = if d.hidden(i) { " (hidden)" } else { "" };
                out.push_str(&format!("Slide {}{hidden}\n", i + 1));
                for t in d.things(i) {
                    out.push_str(&format!(
                        "  {} {}: {}\n",
                        t.id,
                        t.kind,
                        t.text.replace('\n', " / ")
                    ));
                }
                let notes = d.notes(i);
                if !notes.trim().is_empty() {
                    out.push_str(&format!("  notes: {}\n", notes.replace('\n', " / ")));
                }
            }
            Ok(out)
        }
    }
}

/// The most letters told at once.
const MOST: usize = 60_000;

/// Lines from this one on, as many as one answer holds.
fn part(text: &str, from: usize) -> String {
    let mut out = String::new();
    let mut letters = 0;
    for (i, line) in text.lines().enumerate().skip(from - 1) {
        letters += line.chars().count() + 1;
        if letters > MOST && !out.is_empty() {
            out.push_str(&format!("There is more: read from line {}.\n", i + 1));
            break;
        }
        // One line longer than all that is cut.
        out.extend(line.chars().take(MOST));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new::{Kind as New, blank};

    fn ask(method: &str, params: Value) -> String {
        json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}).to_string()
    }

    fn told(a: &Answer) -> (String, bool) {
        let v: Value = serde_json::from_str(a.line.as_ref().unwrap()).unwrap();
        assert_eq!(v["id"], 7);
        let r = &v["result"];
        let text = r["content"][0]["text"].as_str().unwrap().to_string();
        (text, r["isError"] == true)
    }

    fn steps(steps: &[&str]) -> String {
        ask(
            "tools/call",
            json!({"name": "change_file", "arguments": {"steps": steps}}),
        )
    }

    fn reading() -> String {
        ask("tools/call", json!({"name": "read_file"}))
    }

    #[test]
    fn it_greets_and_lists_as_the_protocol_says() {
        let a = answer(
            &ask("initialize", json!({"protocolVersion": "2025-03-26"})),
            None,
        );
        let v: Value = serde_json::from_str(&a.line.unwrap()).unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(v["result"]["serverInfo"]["name"], "hypercube");
        let notice = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(answer(notice, None), Answer::default());
        let a = answer(&ask("tools/list", json!({})), None);
        assert!(a.line.unwrap().contains("change_file"));
        for wrong in [
            "{",
            &ask("x", json!({})),
            &ask("tools/call", json!({"name": "x"})),
        ] {
            assert!(
                answer(wrong, None).line.unwrap().contains("error"),
                "{wrong}"
            );
        }
        assert!(told(&answer(&reading(), None)).1, "no file is open");
    }

    #[test]
    fn a_word_file_is_read_and_changed_but_not_past_its_page() {
        let mut w = Word::open("a.docx", &blank(New::Word, false).unwrap()).unwrap();
        let mut say = |line: &str| answer(line, Some(("a.docx", Open::Word(&mut w))));
        let a = say(&steps(&[
            "type:Sodium 128",
            "paragraph",
            "tool:insert.table rows=2 cols=2",
        ]));
        assert!(a.used && !told(&a).1, "{a:?}");
        let (text, _) = told(&say(&reading()));
        assert!(text.starts_with("a.docx\nSodium 128\n"), "{text}");
        for no in [
            "picture:/etc/hostname",
            "tool:insert.picture path=/etc/hostname",
            "tool:file.encrypt password=x",
            "tool:tools.macros run=x",
            "tool:zotero.citation",
            "tool:outside.switch",
        ] {
            let a = say(&steps(&[no]));
            assert!(told(&a).1 && !a.used, "{no}");
        }
        let (text, wrong) = told(&say(&steps(&["end", "qqq", "type:x"])));
        assert!(wrong && text.contains("Step 2 (qqq)"), "{text}");
        let find = ask(
            "tools/call",
            json!({"name": "find_tools", "arguments": {"words": ""}}),
        );
        let (list, _) = told(&say(&find));
        assert!(
            list.contains("picture.change") && !list.contains("languages."),
            "{list}"
        );
    }

    #[test]
    fn workbooks_and_presentations_too() {
        let mut b = Book::open("a.xlsx", &blank(New::Excel, false).unwrap(), None).unwrap();
        let mut copied = None;
        let mut say = |l: &str| answer(l, Some(("a.xlsx", Open::Excel(&mut b, &mut copied))));
        let a = say(&steps(&["type:Hb", "sheet-add", "at:B2", "type:=6*7"]));
        assert!(!told(&a).1, "{a:?}");
        let (text, _) = told(&say(&reading()));
        assert!(text.contains(",42") && !text.contains("Hb"), "{text}");
        assert!(told(&say(&steps(&["lock:x"]))).1);

        let mut d = Deck::open("a.pptx", &blank(New::PowerPoint, false).unwrap()).unwrap();
        let mut say = |l: &str| answer(l, Some(("a.pptx", Open::PowerPoint(&mut d))));
        let a = say(&steps(&["pick:title", "type:حالة سريرية"]));
        assert!(!told(&a).1, "{a:?}");
        let (text, _) = told(&say(&reading()));
        assert!(text.contains("title: حالة سريرية"), "{text}");
    }

    #[test]
    fn long_files_come_in_parts() {
        let text = "x".repeat(99) + "\n";
        let first = part(&text.repeat(1000), 1);
        assert!(
            first.ends_with("There is more: read from line 601.\n"),
            "{}",
            &first[59_000..]
        );
        assert_eq!(part(&text.repeat(1000), 601).lines().count(), 400);
    }
}
