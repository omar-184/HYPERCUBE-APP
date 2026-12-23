//! What a damaged Office file has lost.
//!
//! The editors' engines open a file with a damaged part and leave that part
//! out: a slide is missing, a sheet is empty, a header is gone. This looks
//! at the file itself and names those parts, so that the app can say so
//! before anybody saves the file without them.

use std::io::{Cursor, Read};

use crate::package::Package;

/// The kind of a part that is shown to people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The text of a Word file.
    Text,
    /// A header.
    Header,
    /// A footer.
    Footer,
    /// Footnotes or endnotes.
    Notes,
    /// Comments.
    Comments,
    /// A slide.
    Slide,
    /// A sheet.
    Sheet,
    /// The words of a workbook's cells.
    CellText,
    /// A chart.
    Chart,
    /// A picture, sound or film.
    Media,
}

/// A part that is damaged or missing, with its number in the file's own
/// numbering (slide 3; 0 when there is only one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lost {
    /// What it is.
    pub part: Part,
    /// Which one, or 0.
    pub number: u32,
}

/// The part a file inside the package holds, by its name.
fn part_of(name: &str) -> Option<Lost> {
    let (dir, file) = name.rsplit_once('/')?;
    let stem = file.split('.').next().unwrap_or_default();
    let word = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = stem[word.len()..].parse().unwrap_or(0);
    let part = match (dir, word) {
        ("word", "document") => Part::Text,
        ("word", "header") => Part::Header,
        ("word", "footer") => Part::Footer,
        ("word", "footnotes" | "endnotes") => Part::Notes,
        ("word" | "xl" | "ppt/comments", "comments" | "comment") => Part::Comments,
        ("ppt/slides", "slide") => Part::Slide,
        ("xl/worksheets", "sheet") => Part::Sheet,
        ("xl", "sharedStrings") => Part::CellText,
        ("word/charts" | "xl/charts" | "ppt/charts", "chart") => Part::Chart,
        ("word/media" | "xl/media" | "ppt/media", _) => Part::Media,
        _ => return None,
    };
    Some(Lost { part, number })
}

/// The damaged and missing parts of a .docx, .xlsx, .xlsm or .pptx file.
/// Other files (old ones, locked ones, text) give an empty list.
pub fn find(bytes: &[u8]) -> Vec<Lost> {
    if crate::package::check_size(bytes).is_err() {
        return Vec::new();
    }
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Vec::new();
    };
    let mut lost = Vec::new();
    let mut whole = Package::default();
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let Some(Ok(name)) = zip.name_for_index(i).map(|n| n.map(|n| n.to_string())) else {
            continue;
        };
        names.push(name.to_lowercase());
        let rels = name.ends_with(".rels");
        let part = part_of(&name);
        if part.is_none() && !rels {
            continue;
        }
        let mut data = Vec::new();
        let read = zip
            .by_index(i)
            .map_err(|_| ())
            .and_then(|mut f| f.read_to_end(&mut data).map_err(|_| ()));
        let good = read.is_ok() && (!(rels || name.ends_with(".xml")) || well_formed(&data));
        if rels && good {
            whole.set(&name, data);
        } else if let (Some(part), false) = (part, good) {
            lost.push(part);
        }
    }
    // Parts that another one names but that are not there.
    let owners: Vec<String> = whole
        .names()
        .filter_map(|n| n.strip_suffix(".rels"))
        .map(|n| n.replacen("_rels/", "", 1))
        .collect();
    for owner in owners {
        for rel in whole.rels(&owner).into_iter().filter(|r| !r.external) {
            let target = resolve(&owner, &rel.target);
            if let Some(part) = part_of(&target)
                && !names.contains(&target.to_lowercase())
                && !lost.contains(&part)
            {
                lost.push(part);
            }
        }
    }
    lost.sort_by_key(|l| (l.part as u8, l.number));
    lost.dedup();
    lost
}

/// A relationship's target as a name in the package.
fn resolve(owner: &str, target: &str) -> String {
    let mut path: Vec<&str> = match target.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => owner
            .rsplit_once('/')
            .map_or(Vec::new(), |(d, _)| d.split('/').collect()),
    };
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            step => path.push(step),
        }
    }
    path.join("/")
}

/// Whether XML is all there: every tag closed, and one root.
fn well_formed(data: &[u8]) -> bool {
    // UTF-16 is allowed and rare; the engines read it.
    if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let mut open: Vec<&[u8]> = Vec::new();
    let mut seen = false;
    let mut at = 0;
    while let Some(start) = data[at..].iter().position(|&b| b == b'<') {
        let rest = &data[at + start..];
        let close = |end: &[u8]| find_in(rest, end).map(|n| n + end.len());
        let skip = if rest.starts_with(b"<!--") {
            close(b"-->")
        } else if rest.starts_with(b"<![CDATA[") {
            close(b"]]>")
        } else if rest.starts_with(b"<?") {
            close(b"?>")
        } else {
            tag_end(rest)
        };
        let Some(len) = skip else { return false };
        let tag = &rest[..len];
        if tag[1] == b'/' {
            if open.pop() != Some(name_of(&tag[2..])) {
                return false;
            }
        } else if tag[1] != b'!' && tag[1] != b'?' {
            seen = true;
            if tag[len - 2] != b'/' {
                open.push(name_of(&tag[1..]));
            }
        }
        at += start + len;
    }
    seen && open.is_empty()
}

fn find_in(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

fn name_of(tag: &[u8]) -> &[u8] {
    let end = tag
        .iter()
        .position(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
        .unwrap_or(tag.len());
    &tag[..end]
}

/// The length of the tag `rest` starts with; ">" may stand in a value.
fn tag_end(rest: &[u8]) -> Option<usize> {
    let mut quote = None;
    for (i, &b) in rest.iter().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return (i > 1).then_some(i + 1),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_files_lose_nothing() {
        for kind in [
            crate::new::Kind::Word,
            crate::new::Kind::Excel,
            crate::new::Kind::PowerPoint,
        ] {
            assert_eq!(find(&crate::new::blank(kind, true).unwrap()), []);
        }
        assert_eq!(find(b"Test,Value\n"), []);
        assert!(well_formed(
            b"<?xml version='1.0'?><a b='>'><!-- < --><c/><d></d></a>\n"
        ));
        assert!(!well_formed(b"<a><b></a>"));
        assert!(!well_formed(b"<a><b c='"));
        assert!(!well_formed(b""));
    }

    #[test]
    fn damaged_and_missing_parts_are_named() {
        let deck = crate::deck::Deck::blank(false).unwrap().to_pptx().unwrap();
        let mut p = Package::read(&deck).unwrap();
        let name = p
            .names()
            .find(|n| n.starts_with("ppt/slides/slide"))
            .unwrap()
            .to_string();
        let slide = p.get(&name).unwrap().to_vec();
        p.set(&name, slide[..slide.len() / 2].to_vec());
        let cut = find(&p.write().unwrap());
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].part, Part::Slide);

        let book = crate::new::blank(crate::new::Kind::Excel, false).unwrap();
        let mut p = Package::read(&book).unwrap();
        p.remove("xl/worksheets/sheet1.xml");
        let gone = find(&p.write().unwrap());
        assert_eq!(
            gone,
            [Lost {
                part: Part::Sheet,
                number: 1
            }]
        );
    }
}
