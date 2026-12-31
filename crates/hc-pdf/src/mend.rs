//! Streams whose stated length is wrong. Viewers find the real end of such
//! a stream and show the page as if nothing were the matter; the engine that
//! writes changes leaves the stream out, so a page would lose its drawing by
//! adding a link to it. Here those streams are read the way viewers do, and
//! so are files whose list of their own parts is wrong.

use std::collections::BTreeSet;

use lopdf::xref::XrefEntry;
use lopdf::{Object, ObjectId};

use crate::{PdfError, Result};

/// A stream as it stands in the file: its dictionary without the closing
/// `>>`, and what it holds.
type Raw<'a> = (ObjectId, &'a [u8], &'a [u8]);

/// Opens a file with everything in it that viewers find there.
pub(crate) fn open(bytes: &[u8]) -> Result<lopdf::Document> {
    // The engine that draws pages looks for the parts of a file itself when
    // the file's list of them is wrong, and writes a right list.
    let whole = || with_streams(&crate::Document::from_bytes(bytes.to_vec())?.to_bytes()?);
    match with_streams(bytes) {
        Ok(doc) if doc.is_encrypted() || doc.encryption_state.is_some() => Ok(doc),
        Ok(doc) if !lacks_parts(&doc, bytes) => Ok(doc),
        Ok(_) => whole(),
        Err(e) => whole().map_err(|_| e),
    }
}

/// Whether something in the file names a part that stands in the file, but
/// was not found. A name that leads nowhere is common and does no harm.
fn lacks_parts(doc: &lopdf::Document, bytes: &[u8]) -> bool {
    fn names(o: &Object, doc: &lopdf::Document, out: &mut BTreeSet<ObjectId>) {
        match o {
            Object::Reference(id) if !doc.objects.contains_key(id) => {
                out.insert(*id);
            }
            Object::Array(list) => list.iter().for_each(|o| names(o, doc, out)),
            Object::Dictionary(d) => d.iter().for_each(|(_, o)| names(o, doc, out)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, o)| names(o, doc, out)),
            _ => {}
        }
    }
    let mut missing = BTreeSet::new();
    let all = doc.objects.values();
    all.for_each(|o| names(o, doc, &mut missing));
    doc.trailer
        .iter()
        .for_each(|(_, o)| names(o, doc, &mut missing));
    if missing.is_empty() {
        return false;
    }
    bytes
        .windows(4)
        .enumerate()
        .any(|(at, w)| w == b" obj" && before(&bytes[..at]).is_some_and(|id| missing.contains(&id)))
}

/// The two numbers at the end of `text`.
fn before(text: &[u8]) -> Option<ObjectId> {
    let text = &text[text.len().saturating_sub(20)..];
    let mut words = text.rsplit(|b| !b.is_ascii_digit());
    let mut next = || std::str::from_utf8(words.next()?).ok();
    let generation = next()?.parse().ok()?;
    Some((next()?.parse().ok()?, generation))
}

/// Opens a file and puts back the streams the engine left out.
pub(crate) fn with_streams(bytes: &[u8]) -> Result<lopdf::Document> {
    let mut doc = lopdf::Document::load_mem(bytes).map_err(crate::told::opening)?;
    if doc.is_encrypted() {
        return Ok(doc);
    }
    // Places in the file count from its header.
    let head = find(bytes, b"%PDF-").unwrap_or(0);
    let bytes = &bytes[head..];
    let lost: Vec<Raw> = (doc.reference_table.entries.iter())
        .filter_map(|(number, entry)| match entry {
            XrefEntry::Normal { offset, generation } => {
                let id = (*number, *generation);
                let missing = match doc.objects.get(&id) {
                    // The engine keeps the dictionary alone, or nothing.
                    None | Some(Object::Dictionary(_)) => true,
                    Some(Object::Stream(s)) => s.start_position.is_some() && s.content.is_empty(),
                    Some(_) => false,
                };
                missing.then(|| raw(bytes, *offset as usize, id)).flatten()
            }
            _ => None,
        })
        .collect();
    if lost.is_empty() {
        return Ok(doc);
    }
    // A file that was unlocked on opening holds these streams locked.
    if doc.encryption_state.is_some() {
        return Err(damaged());
    }
    let mended = lopdf::Document::load_mem(&small_file(&lost)).map_err(|_| damaged())?;
    for (id, ..) in lost {
        let stream = mended.objects.get(&id).ok_or_else(damaged)?;
        doc.objects.insert(id, stream.clone());
    }
    Ok(doc)
}

fn damaged() -> PdfError {
    PdfError::Open("it is damaged, and a change would lose part of it".into())
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

fn trim(data: &[u8]) -> &[u8] {
    let blank = |b: &u8| matches!(b, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ');
    &data[data.iter().take_while(|b| blank(b)).count()..]
}

/// The stream that starts at a place of the file, when there is one.
fn raw(bytes: &[u8], at: usize, id: ObjectId) -> Option<Raw<'_>> {
    let mut rest = trim(bytes.get(at..)?);
    for word in [id.0.to_string(), id.1.to_string(), "obj".into()] {
        rest = trim(rest.strip_prefix(word.as_bytes())?);
    }
    if !rest.starts_with(b"<<") {
        return None;
    }
    // The dictionary ends at the `>>` right before the word "stream".
    let object = &rest[..find(rest, b"endobj").unwrap_or(rest.len())];
    let mut from = 0;
    let (end, data) = loop {
        let end = from + find(&object[from..], b">>")?;
        let next = trim(&rest[end + 2..]);
        if let Some(data) = next.strip_prefix(b"stream") {
            break (end, data);
        }
        from = end + 1;
    };
    let data = (data.strip_prefix(b"\r\n"))
        .or_else(|| data.strip_prefix(b"\n"))
        .or_else(|| data.strip_prefix(b"\r"))
        .unwrap_or(data);
    let data = &data[..find(data, b"endstream").or_else(|| find(data, b"endobj"))?];
    let data = (data.strip_suffix(b"\r\n"))
        .or_else(|| data.strip_suffix(b"\n"))
        .or_else(|| data.strip_suffix(b"\r"))
        .unwrap_or(data);
    Some((id, &rest[..end], data))
}

/// A file of nothing but these streams, with their true lengths.
fn small_file(streams: &[Raw]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = String::from("xref\n0 1\n0000000000 65535 f \n");
    for (id, dict, data) in streams {
        table += &format!("{} 1\n{:010} {:05} n \n", id.0, out.len(), id.1);
        out.extend_from_slice(format!("{} {} obj\n", id.0, id.1).as_bytes());
        out.extend_from_slice(dict);
        // Of two entries with one name the last one counts.
        out.extend_from_slice(format!("\n/Length {}>>\nstream\n", data.len()).as_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }
    let size = streams.iter().map(|s| s.0.0 + 1).max().unwrap_or(1);
    let at = out.len();
    table += &format!("trailer\n<</Size {size}>>\nstartxref\n{at}\n%%EOF\n");
    out.extend_from_slice(table.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page whose drawing states `length` (empty for no length at all).
    fn page(length: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut places = Vec::new();
        for body in [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents 4 0 R>>".into(),
            format!("<</A<</B 1>>{length}>>\nstream\n1 0 0 rg 10 10 50 50 re f\nendstream"),
        ] {
            places.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", places.len()).as_bytes());
        }
        let at = out.len();
        out.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
        for place in places {
            out.extend_from_slice(format!("{place:010} 00000 n \n").as_bytes());
        }
        let end = format!("trailer\n<</Size 5/Root 1 0 R>>\nstartxref\n{at}\n%%EOF\n");
        out.extend_from_slice(end.as_bytes());
        out
    }

    #[test]
    fn a_wrong_list_of_the_parts_is_not_a_lost_page() {
        let good = page("/Length 25");
        let text = String::from_utf8(good).unwrap();
        // Lines one letter short, as some programs write them.
        let bad = text.replace(" n \n", " n\n").replace(" f \n", " f\n");
        let doc = open(bad.as_bytes()).unwrap();
        let pages = doc.get_pages();
        let drawing = doc.get_page_content(pages[&1]).unwrap();
        assert!(String::from_utf8_lossy(&drawing).contains("10 10 50 50 re f"));
    }

    #[test]
    fn a_drawing_with_a_wrong_length_is_not_lost() {
        for length in [
            "/Length 25",
            "/Length 3",
            "/Length 0",
            "/Length 9999",
            "/Length 77 0 R",
            "",
        ] {
            let doc = open(&page(length)).unwrap();
            let drawing = doc.objects[&(4, 0)].as_stream().unwrap();
            assert_eq!(drawing.content, b"1 0 0 rg 10 10 50 50 re f", "{length}");
            assert!(drawing.dict.has(b"A"), "{length}");
            assert_eq!(drawing.dict.get(b"Length").unwrap().as_i64().unwrap(), 25);
        }
    }
}
