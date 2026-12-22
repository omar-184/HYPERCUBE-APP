//! What tools need beyond the document: the clipboard, the comments, and
//! the levels of a list, each in words people can pick or type.

use serde_json::{Map, Value, json};

use super::{Copied, Word};
use crate::{OfficeError, Result};

/// The tools that paste what was copied, each in its own way.
const PASTES: [&str; 3] = [
    "edit.pasteMerge",
    "edit.pasteNestedTable",
    "edit.pasteSpecial",
];

fn plain(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end_matches('\n').into()
}

/// A line of a list to pick from: `3: the start of the text`.
fn line(number: u64, who: &str, text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = text.chars().take(60).collect();
    let dots = if short.len() < text.len() { "…" } else { "" };
    let who = if who.is_empty() {
        String::new()
    } else {
        format!("{who}, ")
    };
    format!("{number}: {who}{short}{dots}")
}

/// The number at the start of such a line.
fn number(line: &str) -> Option<u64> {
    line.split(':').next()?.trim().parse().ok()
}

impl Word {
    /// Tells what the system clipboard holds, for the paste tools.
    pub fn clipboard(&mut self, from: Copied) {
        self.outside = from;
    }

    /// Whether a tool pastes, and wants to know the clipboard first.
    pub fn pastes(id: &str) -> bool {
        PASTES.contains(&id)
    }

    /// What a paste command is given: text copied here goes with all its
    /// looks, anything else as its HTML or plain text gives it.
    pub(super) fn pasted(&self, from: &Copied) -> Result<Value> {
        let own = self.s.clipboard.is_some();
        let empty = from.text.is_empty() && from.html.is_empty();
        if own && (empty || plain(&self.s.clipboard_text) == plain(&from.text)) {
            return Ok(json!({ "privateClipboard": true }));
        }
        if empty {
            return Err(OfficeError("There is nothing to paste.".into()));
        }
        let mut params = json!({ "privateClipboard": false, "text": from.text });
        if !from.html.is_empty() {
            params["html"] = json!(from.html);
        }
        Ok(params)
    }

    /// The comments, and what was copied lately, to pick from.
    pub(super) fn listed(&mut self, id: &str) -> Vec<String> {
        let comments = id.starts_with("review.");
        let from = if comments {
            "review.comments"
        } else {
            "edit.clipboardItems"
        };
        let all = self.run_quiet(from);
        let all = all.as_array().into_iter().flatten();
        all.enumerate()
            .map(|(i, c)| {
                if comments {
                    let who = c["author"].as_str().unwrap_or_default();
                    let text = c["text"].as_str().unwrap_or_default();
                    line(c["id"].as_u64().unwrap_or_default(), who, text)
                } else {
                    line(i as u64 + 1, "", c["preview"].as_str().unwrap_or_default())
                }
            })
            .collect()
    }

    /// Finishes what the form gave with what only the open file knows.
    pub(super) fn complete(&self, id: &str, params: &mut Value) -> Result<()> {
        let Value::Object(map) = params else {
            return Ok(());
        };
        if PASTES.contains(&id) {
            if let Value::Object(more) = self.pasted(&self.outside)? {
                map.extend(more);
            }
        }
        let wrong = || OfficeError("pick one from the list, by its number".into());
        match id {
            "review.reply" | "review.editComment" | "review.resolveComment" => {
                if let Some(picked) = map.get_mut("id") {
                    let n = picked.as_str().and_then(number).ok_or_else(wrong)?;
                    *picked = json!(n);
                }
            }
            "edit.pasteClipboardItem" | "edit.deleteClipboardItem" => {
                let picked = map.get("index").and_then(Value::as_str);
                let n = picked.and_then(number).filter(|n| *n > 0);
                map.insert("index".into(), json!(n.ok_or_else(wrong)? - 1));
            }
            "file.encrypt" => {
                map.entry("password").or_insert(Value::Null);
            }
            "list.define" => levels(map)?,
            _ => {}
        }
        Ok(())
    }
}

/// The levels of a list, a line each: the kind of number, then how it
/// looks: `decimal %1.`, `lowerLetter (%2)`, `bullet •`.
fn levels(map: &mut Map<String, Value>) -> Result<()> {
    const KINDS: [&str; 9] = [
        "decimal",
        "lowerLetter",
        "upperLetter",
        "lowerRoman",
        "upperRoman",
        "decimalZero",
        "ordinal",
        "bullet",
        "none",
    ];
    let lines = map.remove("levels").unwrap_or_default();
    let mut out = Vec::new();
    for line in lines.as_array().into_iter().flatten() {
        let line = line.as_str().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let (kind, look) = line.split_once(' ').unwrap_or((line, ""));
        if !KINDS.contains(&kind) {
            return Err(OfficeError(format!(
                "each line starts with one of {}",
                KINDS.join(", ")
            )));
        }
        let mut level = json!({ "format": kind });
        if !look.trim().is_empty() {
            level["text"] = json!(look.trim());
        }
        out.push(level);
    }
    map.insert("levels".into(), json!(out));
    Ok(())
}
