//! `hc office tools` and the `tool:` step: every tool of the Word,
//! Excel and PowerPoint editors, by name.

use hc_office::book::Book;
use hc_office::deck::Deck;
use hc_office::tools::{Kind, Tool};
use hc_office::word::Word;

pub const HELP: &str = "\
Every tool of the Office editors, as in their \"All tools\" panel:
  hc office tools word|excel|powerpoint         All of them, by tab and group
  hc office tools word|excel|powerpoint WORDS   Those with these words
  hc office tools word|excel|powerpoint NAME    What a tool can be told
  They are steps of `hc office word`, `hc office excel` and `hc office deck`:
      'tool:references.toc'
      'tool:insert.table rows=3 cols=4'
      'tool:insert.link url=https://example.org text=\"Read more\"'
    Quote what has spaces; \\n in quotes starts a new line.
";

/// What may be given for an ask, for people.
fn told(kind: &Kind) -> String {
    match kind {
        Kind::Switch => "yes or no".into(),
        Kind::Number => "a number".into(),
        Kind::Place => "which one, from 1".into(),
        Kind::Choice(words) => words.join(", "),
        Kind::Color => "a colour, RRGGBB".into(),
        Kind::Text => "text".into(),
        Kind::Lines => "lines of text".into(),
        Kind::Places => "which ones, such as 1, 3-5".into(),
        Kind::Points => "points on the page, such as 72,90 100,120".into(),
        Kind::Rows => "rows, with tabs or commas between the cells".into(),
        Kind::File | Kind::Picture => "a file".into(),
        Kind::Files => "files, a line each".into(),
    }
}

/// `hc office tools ...`; None for other commands.
pub fn run(args: &[&str]) -> Option<Result<String, String>> {
    let ["tools", rest @ ..] = args else {
        return None;
    };
    let [app, words @ ..] = rest else {
        return Some(Err("give word, excel or powerpoint\n".into()));
    };
    let tools = match *app {
        "word" => Word::tools(),
        "excel" => Book::tools(),
        "powerpoint" => Deck::tools(),
        _ => return Some(Err(format!("{app}: give word, excel or powerpoint\n"))),
    };
    Some(list(tools, &words.join(" ")))
}

fn list(tools: &[Tool], words: &str) -> Result<String, String> {
    if let Some(tool) = tools.iter().find(|t| t.id == words) {
        let mut out = format!(
            "{}: {} ({}, {})\n",
            tool.id, tool.label, tool.tab, tool.group
        );
        for ask in &tool.asks {
            let needed = if ask.needed { " (needed)" } else { "" };
            out.push_str(&format!("  {}={}{needed}\n", ask.key, told(&ask.kind)));
        }
        return Ok(out);
    }
    let mut out = String::new();
    let mut place = None;
    let mut found: Vec<&Tool> = tools.iter().filter(|t| t.matches(words)).collect();
    // Tabs and groups in the order they are first met.
    let first = |t: &Tool| {
        (
            tools.iter().position(|o| o.tab == t.tab),
            tools
                .iter()
                .position(|o| o.tab == t.tab && o.group == t.group),
        )
    };
    found.sort_by_key(|t| first(t));
    for tool in &found {
        let here = (&tool.tab, &tool.group);
        if place != Some(here) {
            out.push_str(&format!("{}, {}\n", tool.tab, tool.group));
            place = Some(here);
        }
        out.push_str(&format!("  {:<34} {}\n", tool.id, tool.label));
    }
    if found.is_empty() {
        return Err(format!("{words}: no tool has these words\n"));
    }
    out.push_str(&format!("{} tools\n", found.len()));
    Ok(out)
}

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
                    Some('n') => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_describes_the_tools() {
        let all = run(&["tools", "word"]).unwrap().unwrap();
        assert!(all.contains("references.toc"), "{all}");
        let some = run(&["tools", "powerpoint", "transition"])
            .unwrap()
            .unwrap();
        assert!(some.contains("transition.set"), "{some}");
        assert!(!some.contains("format.bold"), "{some}");
        let one = run(&["tools", "word", "insert.table"]).unwrap().unwrap();
        assert!(one.contains("  rows=a number (needed)\n"), "{one}");
        for wrong in [&["tools"][..], &["tools", "x"], &["tools", "word", "qqq"]] {
            assert!(run(wrong).unwrap().is_err(), "{wrong:?}");
        }
        assert!(run(&["info"]).is_none());
    }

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
        assert!(parse("a.b rows").is_err());
        assert!(parse(r#"a.b t="x"#).is_err());
    }
}
