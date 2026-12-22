//! `hc languages`: dictionaries for more languages, in the same folder as
//! the app's.

use std::path::{Path, PathBuf};

use hc_office::languages::{all, find, install_file, installed, remove, shown};

pub const HELP: &str = "\
Dictionaries for spelling (Arabic and 74 more; nothing is downloaded by hc):
  hc languages list                          Every language, with those added
  hc languages link LANGUAGE                 Where its file can be downloaded
  hc languages add FILE.tar.zst              Checks the file and adds it
  hc languages remove LANGUAGE               Takes it off
";

/// The app's own folder.
pub fn app_folder() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Hypercube"))
}

/// The folder of the added dictionaries.
pub fn folder() -> Option<PathBuf> {
    app_folder().map(|d| hc_ui::settings::languages_folder(&d))
}

pub fn run(args: &[String]) -> Result<String, String> {
    let dir = folder().ok_or("there is no settings folder\n")?;
    run_in(&dir, args)
}

fn run_in(dir: &Path, args: &[String]) -> Result<String, String> {
    let told = |e: hc_office::OfficeError| format!("{e}\n");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["list"] => {
            let added = installed(dir);
            Ok(all()
                .iter()
                .map(|p| {
                    let has = match (p.spelling, p.hyphenation) {
                        (true, true) => "spelling, hyphenation",
                        (true, false) => "spelling",
                        _ => "hyphenation",
                    };
                    let mark = if added.contains(&p) { "added" } else { "" };
                    format!("{:5} {} [{has}; {}]\n", mark, shown(p), p.licence)
                })
                .collect())
        }
        ["link", language] => {
            let pack = find(language).map_err(told)?;
            Ok(format!("{}\nSHA-256 {}\n", pack.url, pack.sha256))
        }
        ["add", file] => {
            let pack = install_file(dir, Path::new(file)).map_err(|e| format!("{file}: {e}\n"))?;
            Ok(format!("added {}\n", shown(pack)))
        }
        ["remove", language] => {
            let pack = find(language).map_err(told)?;
            if !installed(dir).contains(&pack) {
                return Err(format!("{} was not added\n", shown(pack)));
            }
            remove(dir, pack).map_err(told)?;
            Ok(format!("removed {}\n", shown(pack)))
        }
        _ => Err(format!("usage:\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_links_and_refuses_strange_files() {
        let dir = std::env::temp_dir().join(format!("hc-languages-cli-{}", std::process::id()));
        let run = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            run_in(&dir, &args)
        };
        let list = run(&["list"]).unwrap();
        assert_eq!(list.lines().count(), 75);
        assert!(list.contains("العربية (ar)"));
        assert!(run(&["link", "ar"]).unwrap().contains("/ar.tar.zst"));
        assert!(run(&["link", "xx"]).is_err());
        assert!(run(&["add", file!()]).is_err());
        assert!(run(&["remove", "ar"]).unwrap_err().contains("not added"));
        assert!(run(&[]).is_err());
    }
}
