//! `hc recover`: the copies the app kept of files that were not saved when
//! it stopped.

use std::path::Path;

use hc_ui::recovery::{delete, left};

use crate::edit_tools::same_file;

pub const HELP: &str = "\
Files that were not saved when the app stopped (offered when it starts, too):
  hc recover                        list them, newest first
  hc recover save N OUT             write copy N as OUT
  hc recover delete N|all           delete copies
";

/// `hc recover ...` on the app's own folder.
pub fn run(args: &[String]) -> Result<String, String> {
    let settings = dirs::config_dir().ok_or("this system has no settings folder\n")?;
    let file = hc_ui::settings::file_in(&settings);
    run_on(file.parent().unwrap_or(&settings), args)
}

fn run_on(app: &Path, args: &[String]) -> Result<String, String> {
    let all = left(app);
    let pick = |n: &str| {
        n.parse::<usize>()
            .ok()
            .and_then(|n| all.get(n.checked_sub(1)?))
            .ok_or_else(|| format!("there is no copy {n}\n"))
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] if all.is_empty() => Ok("nothing was left unsaved\n".into()),
        [] => Ok(all
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let kind = l.copy.extension().unwrap_or_default().to_string_lossy();
                let state = if l.fresh { "new, " } else { "" };
                format!("{}  {} ({state}{kind})\n", i + 1, l.from.display())
            })
            .collect()),
        ["save", n, out] => {
            let l = pick(n)?;
            let data = std::fs::read(&l.copy).map_err(|e| format!("copy {n}: {e}\n"))?;
            let kind = l.copy.extension().unwrap_or_default();
            if !Path::new(out)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(kind))
            {
                return Err(format!(
                    "copy {n} is a .{} file; give OUT that ending\n",
                    kind.to_string_lossy()
                ));
            }
            let note = keep_old(&l.from.display().to_string(), out)?;
            hc_core::files::write(out, data).map_err(|e| format!("{out}: {e}\n"))?;
            Ok(format!("{note}wrote {out}\n"))
        }
        ["delete", "all"] => {
            all.iter().for_each(delete);
            Ok(format!("deleted {}\n", all.len()))
        }
        ["delete", n] => {
            delete(pick(n)?);
            Ok("deleted 1\n".into())
        }
        _ => Err(HELP.into()),
    }
}

/// When `input` itself is about to be written as `out`: backs it up first,
/// as Save in the app does, and says where.
pub fn keep_old(input: &str, out: &str) -> Result<String, String> {
    if !same_file(input, out) {
        return Ok(String::new());
    }
    let kept = hc_core::files::back_up(Path::new(out))
        .map_err(|e| format!("{out}: no backup could be made, so nothing was changed: {e}\n"))?;
    Ok(kept
        .map(|copy| format!("as it was before: {}\n", copy.display()))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_files_are_listed_saved_and_deleted() {
        let app = std::env::temp_dir().join(format!("hc-cli-recover-{}", std::process::id()));
        std::fs::remove_dir_all(&app).ok();
        let hc = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            run_on(&app, &args)
        };
        assert_eq!(hc(&[]).unwrap(), "nothing was left unsaved\n");
        let labs = app.join("labs.docx");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(&labs, "old").unwrap();
        let mut run = hc_ui::recovery::Copies::new(&app).unwrap();
        run.keep(&labs, false, "docx", b"typed").unwrap();
        drop(run);
        assert!(hc(&[]).unwrap().contains("labs.docx (docx)"));
        let out = labs.display().to_string();
        assert!(hc(&["save", "1", "x.pdf"]).unwrap_err().contains(".docx"));
        assert!(hc(&["save", "2", &out]).is_err());
        let said = hc(&["save", "1", &out]).unwrap();
        assert!(said.contains("labs (Hypercube backup).docx"), "{said}");
        assert_eq!(std::fs::read(&labs).unwrap(), b"typed");
        assert_eq!(hc(&["delete", "1"]).unwrap(), "deleted 1\n");
        assert_eq!(hc(&[]).unwrap(), "nothing was left unsaved\n");
        std::fs::remove_dir_all(&app).ok();
    }
}
