//! What a file still says about a page after its picture was blackened:
//! typed form values, bookmark titles, the title and author, the tag tree
//! (a second copy of the text for screen readers). [`Document::redact`]
//! runs this last, so the hidden words are gone from the whole file.

use std::collections::{BTreeMap, HashSet};

use lopdf::{Dictionary, Object, ObjectId};

use crate::structure::{fail, load, target_page, text_string, write};
use crate::{Document, Result, secure};

/// Object numbers of the given pages (from 1).
pub(crate) fn page_ids(doc: &Document, pages: &[usize]) -> Result<Vec<(usize, ObjectId)>> {
    let all = load(&open_bytes(doc.to_bytes()?)?)?.get_pages();
    Ok(pages
        .iter()
        .filter_map(|&n| Some((n, *all.get(&(n as u32))?)))
        .collect())
}

/// A file that opens without a password but limits changes is kept
/// locked by PDFium; its parts can only be cleaned unlocked.
fn open_bytes(bytes: Vec<u8>) -> Result<Vec<u8>> {
    if secure::is_protected(&bytes) {
        secure::unlock(&bytes, "")
    } else {
        Ok(bytes)
    }
}

/// Words worth looking for in bookmark titles: three letters or digits.
fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// Cleans `bytes`, where the pages `gone` (number, old object) were each
/// replaced by a picture. `hidden` is the text that was under the boxes.
pub(crate) fn scrub(bytes: Vec<u8>, gone: &[(usize, ObjectId)], hidden: &str) -> Result<Vec<u8>> {
    let mut doc = load(&open_bytes(bytes)?)?;
    let live = doc.get_pages();
    // Links, bookmarks and names that went to the old page go to its
    // picture, so nothing keeps the old page in the file.
    let moved: BTreeMap<ObjectId, ObjectId> = gone
        .iter()
        .filter_map(|(n, old)| Some((*old, *live.get(&(*n as u32))?)))
        .filter(|(old, new)| old != new)
        .collect();
    for object in doc.objects.values_mut() {
        point_to(object, &moved, 0);
    }
    for old in moved.keys() {
        doc.objects.remove(old);
    }

    form_values(&mut doc);
    titles(&mut doc, gone, &words(hidden));

    doc.trailer.remove(b"Info");
    let catalog = doc.catalog_mut().map_err(fail)?;
    for part in [
        "Metadata",
        "StructTreeRoot",
        "MarkInfo",
        "PieceInfo",
        "Threads",
    ] {
        catalog.remove(part.as_bytes());
    }
    doc.prune_objects();
    write(&mut doc)
}

fn point_to(object: &mut Object, moved: &BTreeMap<ObjectId, ObjectId>, depth: u8) {
    if depth > 60 {
        return;
    }
    let dict = |d: &mut Dictionary| {
        for (_, v) in d.iter_mut() {
            point_to(v, moved, depth + 1);
        }
    };
    match object {
        Object::Reference(id) => {
            if let Some(new) = moved.get(id) {
                *id = *new;
            }
        }
        Object::Array(list) => list.iter_mut().for_each(|o| point_to(o, moved, depth + 1)),
        Object::Dictionary(d) => dict(d),
        Object::Stream(s) => dict(&mut s.dict),
        _ => {}
    }
}

/// Takes out the form fields that no page shows any more.
fn form_values(doc: &mut lopdf::Document) {
    let mut shown: HashSet<ObjectId> = HashSet::new();
    for id in doc.get_pages().into_values() {
        let annots = doc
            .get_dictionary(id)
            .ok()
            .and_then(|p| p.get(b"Annots").ok())
            .and_then(|a| doc.dereference(a).ok())
            .and_then(|(_, a)| a.as_array().ok().cloned())
            .unwrap_or_default();
        shown.extend(annots.iter().filter_map(|a| a.as_reference().ok()));
    }
    let Some(form) = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"AcroForm").ok())
        .and_then(|f| doc.dereference(f).ok())
        .and_then(|(_, f)| f.as_dict().ok().cloned())
    else {
        return;
    };
    let fields = form
        .get(b"Fields")
        .ok()
        .and_then(|f| doc.dereference(f).ok())
        .and_then(|(_, f)| f.as_array().ok().cloned())
        .unwrap_or_default();
    let kept: Vec<Object> = fields
        .into_iter()
        .filter(|f| {
            f.as_reference()
                .is_ok_and(|id| still_shown(doc, id, &shown, 0))
        })
        .collect();
    let mut form = form;
    // (the same values once more, for the program that made the form)
    form.remove(b"XFA");
    // Fields worked out from ones that are gone.
    form.remove(b"CO");
    let empty = kept.is_empty();
    form.set("Fields", kept);
    if let Ok(catalog) = doc.catalog_mut() {
        if empty {
            catalog.remove(b"AcroForm");
        } else {
            catalog.set("AcroForm", form);
        }
    }
}

/// Whether a field, or one under it, is on a page; the parts that are not
/// are taken off it.
fn still_shown(
    doc: &mut lopdf::Document,
    id: ObjectId,
    shown: &HashSet<ObjectId>,
    depth: u8,
) -> bool {
    if depth > 32 {
        return false;
    }
    let Ok(field) = doc.get_dictionary(id) else {
        return false;
    };
    let kids: Option<Vec<ObjectId>> = field
        .get(b"Kids")
        .ok()
        .and_then(|k| doc.dereference(k).ok())
        .and_then(|(_, k)| k.as_array().ok())
        .map(|k| k.iter().filter_map(|k| k.as_reference().ok()).collect());
    let Some(kids) = kids else {
        return shown.contains(&id);
    };
    let kept: Vec<Object> = kids
        .into_iter()
        .filter(|&k| still_shown(doc, k, shown, depth + 1))
        .map(Object::Reference)
        .collect();
    let any = !kept.is_empty();
    if let Ok(field) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
        field.set("Kids", kept);
    }
    any
}

/// Bookmarks to a blackened page, and any that repeat a word that was
/// under a box, keep their place and lose their words: the page number
/// stands in.
fn titles(doc: &mut lopdf::Document, gone: &[(usize, ObjectId)], hidden: &HashSet<String>) {
    let pages: BTreeMap<ObjectId, usize> = doc
        .get_pages()
        .into_iter()
        .map(|(n, id)| (id, n as usize))
        .collect();
    let Some(outline) = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Outlines").ok())
        .and_then(|o| o.as_reference().ok())
    else {
        return;
    };
    let mut seen = HashSet::new();
    let mut waiting = vec![outline];
    let mut renamed: Vec<(ObjectId, String)> = Vec::new();
    while let Some(id) = waiting.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(item) = doc.get_dictionary(id) else {
            continue;
        };
        for next in [b"First".as_slice(), b"Next"] {
            if let Ok(n) = item.get(next).and_then(Object::as_reference) {
                waiting.push(n);
            }
        }
        let Some(title) = item
            .get(b"Title")
            .ok()
            .and_then(|t| doc.dereference(t).ok())
            .and_then(|(_, t)| t.as_str().ok())
            .map(text_string)
        else {
            continue;
        };
        let page = target_page(doc, &pages, item);
        let to_gone = page.is_some_and(|p| gone.iter().any(|(n, _)| *n == p));
        if to_gone || !words(&title).is_disjoint(hidden) {
            renamed.push((id, page.map_or("-".into(), |p| p.to_string())));
        }
    }
    for (id, title) in renamed {
        if let Ok(item) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
            item.set("Title", lopdf::text_string(&title));
            // (named destinations can carry the heading's words)
            item.remove(b"SE");
        }
    }
}
