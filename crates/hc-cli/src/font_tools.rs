//! `hc fonts`: fonts for Word files and presentations, in the same folder
//! as the app's.

use std::path::Path;

use hc_office::fonts::{add, added, remove, search};

pub const HELP: &str = "\
Fonts for Word files and presentations (2067 free ones; nothing is downloaded by hc):
  hc fonts list [WORDS]                      The fonts with these words in their
                                             names; \"arabic\": with Arabic letters
  hc fonts link NAME                         Where its files can be downloaded
  hc fonts add FILE...                       Checks font files and adds them
  hc fonts added                             The fonts that were added
  hc fonts remove NAME                       Takes one off
";

pub fn run(args: &[String]) -> Result<String, String> {
    let told = |e: hc_office::OfficeError| format!("{e}\n");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["list", ref words @ ..] => {
            let found = search(&words.join(" "));
            if found.is_empty() {
                return Err(format!("no font is called \"{}\"\n", words.join(" ")));
            }
            Ok(found
                .iter()
                .map(|f| {
                    let arabic = if f.arabic { "; Arabic" } else { "" };
                    let size: u64 = f.files.iter().map(|f| f.size).sum();
                    let kb = size.div_ceil(1024);
                    format!("{} [{}{arabic}; {kb} KB]\n", f.name, f.licence)
                })
                .collect())
        }
        ["link", ref name @ ..] if !name.is_empty() => {
            let name = name.join(" ");
            let found = search(&name);
            match found[..] {
                [font] => Ok(font
                    .files
                    .iter()
                    .map(|f| format!("{}\nSHA-256 {}\n", f.url(), f.sha256))
                    .collect()),
                [] => Err(format!("no font is called \"{name}\"\n")),
                _ => Err(format!(
                    "{} fonts have \"{name}\" in their names; see: hc fonts list {name}\n",
                    found.len()
                )),
            }
        }
        ["add", ref files @ ..] if !files.is_empty() => {
            let mut said = String::new();
            for file in files {
                let font = add(Path::new(file)).map_err(|e| format!("{said}{file}: {e}\n"))?;
                let checked = if font.published {
                    "the published file"
                } else {
                    "not in the list, so not compared with a published file"
                };
                said += &format!("added {} ({checked})\n", font.name);
            }
            Ok(said)
        }
        ["added"] => Ok(added().iter().map(|n| format!("{n}\n")).collect()),
        ["remove", ref name @ ..] if !name.is_empty() => {
            let name = name.join(" ");
            remove(&name).map_err(told)?;
            Ok(format!("removed {name}\n"))
        }
        _ => Err(format!("usage:\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_links_and_refuses_strange_files() {
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            run(&args)
        };
        assert_eq!(run(&["list"]).unwrap().lines().count(), 2067);
        assert_eq!(
            run(&["list", "cairo"]).unwrap(),
            "Cairo [OFL; Arabic; 586 KB]\n"
        );
        assert!(run(&["list", "arabic"]).unwrap().contains("Amiri ["));
        assert!(run(&["list", "qqqq"]).is_err());
        let link = run(&["link", "Noto", "Naskh", "Arabic"]).unwrap();
        assert!(link.starts_with("https://") && link.contains("\nSHA-256 "));
        assert!(run(&["link", "noto"]).unwrap_err().contains("fonts have"));
        // Without a folder nothing is added.
        assert!(run(&["add", file!()]).is_err());
        assert!(run(&["remove", "Cairo"]).is_err());
        assert!(run(&[]).is_err());
    }
}
