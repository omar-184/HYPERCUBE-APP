//! Drawn, typed and photographed signatures kept for next time: in the
//! app's own folder, on this device only.

use std::path::{Path, PathBuf};

use hc_pdf::markup::Strokes;

use crate::marking::Signature;
use crate::pdf_edit::{folder, keep_private};

const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

/// All that are kept, the oldest first.
pub fn all() -> Vec<(PathBuf, Signature)> {
    let list = folder("signatures").and_then(|d| std::fs::read_dir(d).map_err(|e| e.to_string()));
    let number = |p: &Path| p.file_stem()?.to_str()?.parse::<u32>().ok();
    let mut found: Vec<(u32, PathBuf, Signature)> = (list.into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter_map(|p| Some((number(&p)?, p.clone(), read(&p)?)))
        .collect();
    found.sort_by_key(|(n, ..)| *n);
    found.into_iter().map(|(_, p, s)| (p, s)).collect()
}

fn read(file: &Path) -> Option<Signature> {
    let ending = file.extension()?.to_str()?;
    if PICTURES.contains(&ending) {
        return Some(Signature::Picture(file.to_path_buf()));
    }
    let text = std::fs::read_to_string(file).ok()?;
    match ending {
        "name" => Some(Signature::Typed(text)),
        "pen" => drawn(&text),
        _ => None,
    }
}

/// The first line is how wide the pad was for its height, and each other
/// line a stroke.
fn drawn(text: &str) -> Option<Signature> {
    let mut lines = text.lines();
    let ratio = lines.next()?.parse().ok()?;
    let point = |p: &str| {
        let (x, y) = p.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    };
    let strokes: Option<Strokes> = lines
        .map(|l| l.split(' ').map(point).collect::<Option<Vec<_>>>())
        .collect();
    strokes.map(|s| Signature::Drawn(s, ratio))
}

/// Keeps one more, unless it is kept already.
pub fn keep(what: &Signature) -> Result<(), String> {
    let (ending, bytes) = match what {
        Signature::Typed(name) => ("name".to_owned(), name.clone().into_bytes()),
        Signature::Drawn(strokes, ratio) => {
            let mut text = format!("{ratio}\n");
            for stroke in strokes.iter().filter(|s| !s.is_empty()) {
                let points: Vec<String> = stroke.iter().map(|(x, y)| format!("{x},{y}")).collect();
                text += &(points.join(" ") + "\n");
            }
            ("pen".to_owned(), text.into_bytes())
        }
        Signature::Picture(file) => {
            let ending = file.extension().unwrap_or_default().to_string_lossy();
            let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
            (ending.to_lowercase(), bytes)
        }
    };
    let dir = folder("signatures")?;
    let there = all();
    let same = |p: &Path| std::fs::read(p).is_ok_and(|b| b == bytes);
    if there.iter().any(|(p, _)| same(p)) {
        return Ok(());
    }
    let number = |p: &PathBuf| p.file_stem()?.to_str()?.parse::<u32>().ok();
    let last = there.iter().filter_map(|(p, _)| number(p)).max();
    let file = dir.join(format!("{}.{ending}", last.unwrap_or(0) + 1));
    keep_private(&file, &bytes)
}
