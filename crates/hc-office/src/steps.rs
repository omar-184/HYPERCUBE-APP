//! Changes to an open Office file as short lines of text: `bold`,
//! `type:Report`, `tool:insert.table rows=3 cols=4`. `hc office` runs them
//! on files, and outside programs on the file open in the app.

use std::path::Path;

use crate::book::{ACTIONS, Book};
use crate::deck::{Deck, Held};
use crate::word::{Copied, Edit, Move, Word};

/// What is told a tool: names and values.
type Given = Vec<(String, String)>;

/// Reads `NAME key=value key="two words"`, the part of a step after `tool:`.
pub fn parse(step: &str) -> Result<(&str, Given), String> {
    let step = step.trim();
    let (name, mut rest) = step.split_once(char::is_whitespace).unwrap_or((step, ""));
    let mut given = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Ok((name, given));
        }
        let (key, after) = rest
            .split_once('=')
            .filter(|(k, _)| !k.contains(char::is_whitespace))
            .ok_or_else(|| format!("{rest}: give key=value"))?;
        let Some(quoted) = after.strip_prefix('"') else {
            let (value, more) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
            given.push((key.into(), value.into()));
            rest = more;
            continue;
        };
        let mut value = String::new();
        let mut chars = quoted.char_indices();
        rest = loop {
            match chars.next() {
                None => return Err(format!("{key}: the quote is not closed")),
                Some((i, '"')) => break &quoted[i + 1..],
                Some((i, '\\')) => match quoted[i + 1..].chars().next() {
                    // LaTeX has commands such as \nu.
                    Some('n') if key != "latex" => {
                        chars.next();
                        value.push('\n');
                    }
                    Some('"') => {
                        chars.next();
                        value.push('"');
                    }
                    // A plain backslash, as in Windows paths.
                    _ => value.push('\\'),
                },
                Some((_, c)) => value.push(c),
            }
        };
        given.push((key.into(), value));
    }
}

/// What a tool answered, as the line a step says.
pub fn said(name: &str, answer: String) -> Option<String> {
    (!answer.is_empty()).then(|| format!("{name}: {answer}"))
}

/// Says which values a step on a sheet deleted: nobody is there to be asked.
fn deleted(step: &str, lost: &[crate::book::Lost]) -> Option<String> {
    let mut cells: Vec<String> = (lost.iter().take(20))
        .map(|(cell, text)| format!("{cell} ({text})"))
        .collect();
    if lost.len() > cells.len() {
        cells.push(format!("and {} more", lost.len() - cells.len()));
    }
    (!lost.is_empty()).then(|| format!("{step}: deleted {}", cells.join(", ")))
}

/// One step. Says what it did when that is not plain from the step.
pub fn word(w: &mut Word, step: &str) -> Result<Option<String>, String> {
    match step {
        "start" => w.go(Move::Start, false),
        "end" => w.go(Move::End, false),
        "select-all" => w.select_all(),
        "copy" | "cut" => {
            w.copy(step == "cut").ok_or("nothing is selected")?;
        }
        "paste" => w.paste(&Copied::default()).map_err(|e| e.0)?,
        "undo" => {
            if !w.undo() {
                return Err("there is nothing to undo".into());
            }
        }
        _ => {
            if let Some(text) = step.strip_prefix("find:") {
                let (n, of) = w.find(text, false).ok_or(format!("{text}: not found"))?;
                return Ok(Some(format!("found {text} ({n} of {of})")));
            }
            if let Some(both) = step.strip_prefix("replace:") {
                let (old, new) = both.split_once("=>").ok_or("give replace:OLD=>NEW")?;
                let n = w.replace_all(old, new).map_err(|e| e.0)?;
                return Ok(Some(format!("replaced {old} {n} times")));
            }
            if let Some(tool) = step.strip_prefix("tool:") {
                let (name, given) = parse(tool)?;
                let answer = w.use_tool(name, &given).map_err(|e| e.0)?;
                return Ok(said(name, answer));
            }
            let edit = match step.strip_prefix("picture:") {
                Some(file) => {
                    Edit::Picture(std::fs::read(file).map_err(|e| format!("{file}: {e}"))?)
                }
                None => Edit::named(step).ok_or(format!("{step}: no such step"))?,
            };
            w.edit(&edit).map_err(|e| format!("{step}: {e}"))?;
        }
    }
    Ok(None)
}

/// Shows the sheet with this name.
pub fn go_to(b: &mut Book, sheet: &str) -> Result<(), String> {
    let at = b
        .tabs()
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(sheet));
    b.go_to(at.ok_or(format!("{sheet}: there is no such sheet"))?);
    Ok(())
}

/// One step. Says what it did when that is not plain from the step.
pub fn book(
    b: &mut Book,
    step: &str,
    copied: &mut Option<Copied>,
) -> Result<Option<String>, String> {
    let (what, value) = step.split_once(':').unwrap_or((step, ""));
    match what {
        "at" => b.pick_named(value).map_err(|e| e.0)?,
        "sheet" => go_to(b, value)?,
        "find" => {
            if !b.find(value, false) {
                return Err(format!("{value}: not found"));
            }
            return Ok(Some(format!("found {value} in {}", b.address())));
        }
        "object" => {
            let id = value.parse().ok();
            b.choose(id);
            if b.chosen().is_none() {
                return Err(format!("{value}: there is no such object on this sheet"));
            }
        }
        "type" => b.enter(value).map_err(|e| e.0)?,
        "fill" => b.enter_all(value).map_err(|e| e.0)?,
        "fill-color" => b.act(&format!("fill:{value}")).map_err(|e| e.0)?,
        "replace" => {
            let (old, new) = value.split_once("=>").ok_or("give replace:OLD=>NEW")?;
            let n = b.replace_all(old, new).map_err(|e| e.0)?;
            return Ok(Some(format!("replaced {old} {n} times")));
        }
        "copy" | "cut" => *copied = Some(b.copy(what == "cut").map_err(|e| e.0)?),
        "paste" => {
            let from = copied.as_ref().ok_or("nothing is copied")?;
            b.paste(from).map_err(|e| e.0)?;
        }
        "lock" if !value.is_empty() => b.set_password(Some(value)),
        "unlock" => b.set_password(None),
        "tool" => {
            let (name, given) = parse(value)?;
            let lost = b.tool_deletes(name, &given);
            let answer = b.use_tool(name, &given).map_err(|e| e.0)?;
            return Ok(deleted(name, &lost).or_else(|| said(name, answer)));
        }
        _ => {
            let known = ACTIONS
                .iter()
                .any(|a| a.split(':').next().unwrap_or_default() == what);
            if !known {
                return Err(format!("{step}: no such step"));
            }
            let lost = b.act_deletes(step);
            b.act(step).map_err(|e| format!("{step}: {e}"))?;
            return Ok(deleted(step, &lost));
        }
    }
    Ok(None)
}

/// A slide number from 1 to the count, as an index.
pub fn slide(d: &Deck, text: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|n| (1..=d.count()).contains(n))
        .map(|n| n - 1)
        .ok_or_else(|| format!("{text}: a slide number from 1 to {}\n", d.count()))
}

/// The number of something on slide `i`, as given by `hc office info`.
pub fn thing(d: &Deck, i: usize, text: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .ok()
        .filter(|id| d.things(i).iter().any(|t| t.id == *id))
        .ok_or_else(|| format!("{text}: an id from `hc office info`\n"))
}

/// Left, top, width and height in points.
pub fn rect(parts: &[&str]) -> Result<[f32; 4], String> {
    let mut rect = [0.0f32; 4];
    if parts.len() != 4 {
        return Err("give X, Y, W and H in points\n".into());
    }
    for (slot, v) in rect.iter_mut().zip(parts) {
        *slot = v
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{v}: a number of points\n"))?;
    }
    Ok(rect)
}

/// A file's name without its ending.
pub fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One step. Says what it did when that is not plain from the step.
pub fn deck(d: &mut Deck, step: &str) -> Result<Option<String>, String> {
    let i = d.current();
    let plain = |e: String| e.trim_end().to_string();
    match step.split_once(':') {
        Some(("slide", n)) => {
            let n = slide(d, n).map_err(plain)?;
            d.go_to(n);
        }
        Some(("lock", password)) if !password.is_empty() => d.set_password(Some(password)),
        None if step == "unlock" => d.set_password(None),
        Some(("pick", "none")) => d.pick_nothing(),
        Some(("pick", what)) => {
            let id = match what {
                "title" | "text" => d
                    .things(i)
                    .iter()
                    .find(|t| t.kind == what)
                    .map(|t| t.id)
                    .ok_or(format!("slide {} has no {what}", i + 1))?,
                _ => thing(d, i, what).map_err(plain)?,
            };
            if !d.pick(id) {
                return Err(format!("{what}: could not be picked"));
            }
        }
        Some(("place", at)) => {
            let to = rect(&at.split(',').collect::<Vec<_>>()).map_err(plain)?;
            let picked = d.picked();
            let [id] = picked[..] else {
                return Err("pick one thing first".into());
            };
            d.place(id, to).map_err(|e| e.0)?;
        }
        Some(("picture", file)) => {
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let id = d.add_picture(&data, &stem(file)).map_err(|e| e.0)?;
            return Ok(Some(format!("added picture {id}")));
        }
        Some(("tool", tool)) => {
            let (name, given) = parse(tool)?;
            let answer = d.use_tool(name, &given).map_err(|e| e.0)?;
            return Ok(said(name, answer));
        }
        Some(("notes", text)) => d.set_notes(i, text).map_err(|e| e.0)?,
        Some(("replace", both)) => {
            let (old, new) = both.split_once("=>").ok_or("give replace:OLD=>NEW")?;
            let n = d.replace_all(old, new).map_err(|e| e.0)?;
            return Ok(Some(format!("replaced {old} {n} times")));
        }
        _ => match step {
            "undo" => {
                if !d.undo() {
                    return Err("there is nothing to undo".into());
                }
            }
            "edit" | "enter" | "tab" => {
                let key = if step == "tab" { "Tab" } else { "Enter" };
                if !d.key(key, Held::default()) {
                    return Err("pick a box first".into());
                }
                if step == "edit" {
                    let ctrl = Held {
                        ctrl: true,
                        ..Held::default()
                    };
                    d.key("End", ctrl);
                }
            }
            _ => d.act(step).map_err(|e| e.0)?,
        },
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_tool_is_told() {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(parse("references.toc").unwrap(), ("references.toc", vec![]));
        assert_eq!(
            parse(r#"a.b rows=3  title="Lab \"results\"\nنتائج" path="C:\files" on=yes"#).unwrap(),
            (
                "a.b",
                vec![
                    pair("rows", "3"),
                    pair("title", "Lab \"results\"\nنتائج"),
                    pair("path", r"C:\files"),
                    pair("on", "yes"),
                ]
            )
        );
        assert_eq!(
            parse(r#"insert.equation latex="\nu = \frac{1}{2}""#)
                .unwrap()
                .1,
            vec![pair("latex", r"\nu = \frac{1}{2}")]
        );
        assert!(parse("a.b rows").is_err());
        assert!(parse(r#"a.b t="x"#).is_err());
    }
}
