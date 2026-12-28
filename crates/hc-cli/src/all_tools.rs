//! `hc office tools` and the `tool:` step: every tool of the Word,
//! Excel and PowerPoint editors, by name.

use hc_office::book::Book;
use hc_office::deck::Deck;
use hc_office::tools::list;
use hc_office::word::Word;

pub const HELP: &str = "\
Every tool of the Office editors, as in their \"All tools\" panel:
  hc office tools word|excel|powerpoint         All of them, by tab and group
  hc office tools word|excel|powerpoint WORDS   Those with these words
  hc office tools word|excel|powerpoint NAME    What a tool can be told
  They are steps of `hc office word`, `hc office excel` and `hc office deck`:
      'tool:references.toc'
      'tool:insert.table rows=3 cols=4'
      'tool:insert.model3d path=PART.stl view=\"Above Left\"'
      'tool:insert.link url=https://example.org text=\"Read more\"'
    Quote what has spaces; \\n in quotes starts a new line.
";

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
}
