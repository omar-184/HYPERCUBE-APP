//! Keeps a thing that is in a file many times only once.
//!
//! PDFium copies a stamp's pictures and fonts anew for every page it is
//! put on, so a logo on 200 pages would be in the file 200 times.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use lopdf::{Object, ObjectId};

use crate::{Document, Result};

impl Document {
    /// Drops repeated pictures, drawings and fonts, and points every use at
    /// the first of them. A file lopdf cannot read stays as it is.
    pub(crate) fn keep_once(&mut self) -> Result<()> {
        let Some(bytes) = once(&self.to_bytes()?) else {
            return Ok(());
        };
        let Ok(mut out) = Document::from_bytes(bytes) else {
            return Ok(());
        };
        if out.page_count() == self.page_count() {
            out.missing = std::mem::take(&mut self.missing);
            *self = out;
        }
        Ok(())
    }
}

/// The file with every shared thing in it once; `None` when nothing in it
/// repeats or it cannot be read.
fn once(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut doc = lopdf::Document::load_mem(bytes)
        .ok()
        .filter(|d| !d.is_encrypted())?;
    let mut changed = false;
    // A drawing can only match once the pictures it uses do, so go on until
    // nothing more is found.
    loop {
        let mut first: HashMap<u64, Vec<ObjectId>> = HashMap::new();
        let mut same: HashMap<ObjectId, ObjectId> = HashMap::new();
        for (&id, object) in &doc.objects {
            if !may_be_shared(object) {
                continue;
            }
            let alike = first.entry(key(object)).or_default();
            match alike.iter().find(|a| equal(&doc.objects[a], object)) {
                Some(&kept) => {
                    same.insert(id, kept);
                }
                None => alike.push(id),
            }
        }
        if same.is_empty() {
            break;
        }
        changed = true;
        for id in same.keys() {
            doc.objects.remove(id);
        }
        for object in doc.objects.values_mut() {
            point(object, &same);
        }
    }
    let mut out = Vec::new();
    changed.then(|| doc.save_to(&mut out).ok()).flatten()?;
    Some(out)
}

/// Only things that are drawn with: pages, fields and notes that look alike
/// are still different ones.
fn may_be_shared(object: &Object) -> bool {
    let dict = match object {
        Object::Stream(s) => &s.dict,
        Object::Dictionary(d) => d,
        _ => return false,
    };
    let is = |key: &[u8], names: &[&[u8]]| {
        dict.get(key)
            .and_then(Object::as_name)
            .is_ok_and(|n| names.contains(&n))
    };
    match object {
        Object::Stream(_) => is(b"Subtype", &[b"Image", b"Form"]) || dict.has(b"Length1"),
        _ => is(b"Type", &[b"Font", b"FontDescriptor", b"ExtGState"]),
    }
}

fn key(object: &Object) -> u64 {
    let mut h = DefaultHasher::new();
    match object {
        Object::Stream(s) => {
            s.content.hash(&mut h);
            s.dict.len().hash(&mut h);
        }
        Object::Dictionary(d) => d.len().hash(&mut h),
        _ => {}
    }
    h.finish()
}

fn equal(a: &Object, b: &Object) -> bool {
    match (a, b) {
        (Object::Stream(a), Object::Stream(b)) => a.dict == b.dict && a.content == b.content,
        (Object::Dictionary(a), Object::Dictionary(b)) => a == b,
        _ => false,
    }
}

fn point(object: &mut Object, same: &HashMap<ObjectId, ObjectId>) {
    match object {
        Object::Reference(id) => {
            if let Some(kept) = same.get(id) {
                *id = *kept;
            }
        }
        Object::Array(items) => items.iter_mut().for_each(|o| point(o, same)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| point(o, same)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| point(o, same)),
        _ => {}
    }
}
