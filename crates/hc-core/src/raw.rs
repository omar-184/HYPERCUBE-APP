//! Where the engines' own words for an error go. People are told a plain
//! sentence; the raw name helps whoever looks into it later. Nothing is
//! kept until someone says where ([`keep_in`]).

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The most the file grows to before it starts again.
const MOST: u64 = 128 * 1024;

static FILE: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the raw errors in this file from now on.
pub fn keep_in(file: PathBuf) {
    let _ = FILE.set(file);
}

/// Notes a raw error. Only what the engine called it: never a file's name,
/// its folder or anything written in it.
pub fn note(error: &str) {
    if let Some(file) = FILE.get() {
        let _ = add(file, error);
    }
}

fn add(file: &std::path::Path, error: &str) -> std::io::Result<()> {
    let full = std::fs::metadata(file).is_ok_and(|m| m.len() > MOST);
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(file)?;
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line: String = error.split_whitespace().collect::<Vec<_>>().join(" ");
    writeln!(out, "{when} {} {line}", crate::VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_lines_and_does_not_grow_for_ever() {
        let dir = std::env::temp_dir().join(format!("hc-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("errors.log");
        add(&file, "One(\n  Two,\n)").unwrap();
        add(&file, "Three").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("One( Two, )"));
        std::fs::write(&file, vec![b'x'; MOST as usize + 1]).unwrap();
        add(&file, "Four").unwrap();
        assert!(std::fs::metadata(&file).unwrap().len() < 100);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
