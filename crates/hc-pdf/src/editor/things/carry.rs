//! A file kept open while its pictures and shapes are changed one after the
//! other, and things carried from one page or file to another.

use std::collections::BTreeMap;

use lopdf::{Object, ObjectId, Stream};

use super::{Change, Sheet, Things, add_name, change_in, load, unreadable, write};
use crate::Result;
use crate::editor::drawing::{Matrix, back, nums, then};

/// A file that was read for its pictures and shapes.
#[derive(Clone)]
pub struct Drawn {
    doc: lopdf::Document,
}

/// Pictures and shapes taken along, with all they need.
#[derive(Clone)]
pub struct Lifted {
    /// What draws each of them, on the page they are from.
    parts: Vec<Stream>,
    objects: BTreeMap<ObjectId, Object>,
    /// The page as it was seen, to its own numbers.
    from: Matrix,
}

impl Drawn {
    /// Reads a file.
    pub fn open(bytes: &[u8]) -> Result<Drawn> {
        Ok(Drawn { doc: load(bytes)? })
    }

    /// The file with the changes.
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        write(&mut self.doc)
    }

    /// The pictures and shapes of a page.
    pub fn things(&self, page: usize) -> Result<Things> {
        super::read(&self.doc, page)
    }

    /// See [`change`](super::change). After an error the file is no longer to
    /// be used.
    pub fn change(&mut self, page: usize, changes: &[(usize, Change)]) -> Result<Vec<usize>> {
        change_in(&mut self.doc, page, changes)
    }

    /// See [`add_picture`](super::add_picture).
    pub fn add_picture(
        &mut self,
        page: usize,
        file: &[u8],
        place: Option<[f32; 4]>,
    ) -> Result<usize> {
        super::add_picture_in(&mut self.doc, page, file, place)
    }

    /// Takes things of a page along; the page stays as it is.
    pub fn lift(&self, page: usize, things: &[usize]) -> Result<Lifted> {
        let sheet = Sheet::read(&self.doc, page)?;
        let list = sheet.things(&self.doc).list;
        let mut places = things.to_vec();
        places.sort_unstable();
        let mut parts = Vec::new();
        for n in places {
            let thing = list.get(n).ok_or_else(unreadable)?;
            let item = &sheet.drawing.items[thing.item];
            parts.push(sheet.form_of(item).ok_or_else(unreadable)?);
        }
        let mut objects = BTreeMap::new();
        let mut wanted = Vec::new();
        for part in &parts {
            let mut part = Object::Dictionary(part.dict.clone());
            each_reference(&mut part, &mut |id| wanted.push(*id));
        }
        while let Some(id) = wanted.pop() {
            if objects.contains_key(&id) {
                continue;
            }
            let mut object = self.doc.objects.get(&id).cloned().unwrap_or(Object::Null);
            // Not the pages themselves, which something may point back to.
            let kind = object.as_dict().ok().and_then(|d| d.get(b"Type").ok());
            if let Some(b"Page" | b"Pages" | b"Catalog") = kind.and_then(|k| k.as_name().ok()) {
                object = Object::Null;
            }
            each_reference(&mut object, &mut |id| wanted.push(*id));
            objects.insert(id, object);
        }
        Ok(Lifted {
            parts,
            objects,
            from: sheet.to_page,
        })
    }

    /// Puts things that were taken along on a page, over everything else and
    /// moved to the right and down by so much. Gives where they are in the
    /// list.
    pub fn put(&mut self, page: usize, lifted: &Lifted, by: (f32, f32)) -> Result<Vec<usize>> {
        let mut sheet = Sheet::read(&self.doc, page)?;
        let before = sheet.things(&self.doc).list.len();
        // All is still in this file when something is doubled in it.
        let there = (lifted.objects.iter()).all(|(id, o)| self.doc.objects.get(id) == Some(o));
        let mut new: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        if !there {
            for id in lifted.objects.keys() {
                new.insert(*id, self.doc.new_object_id());
            }
        }
        let rename = |id: &mut ObjectId| *id = new.get(id).copied().unwrap_or(*id);
        for (id, to) in &new {
            let mut own = lifted.objects[id].clone();
            each_reference(&mut own, &mut |id| rename(id));
            self.doc.objects.insert(*to, own);
        }
        let shift = [1.0, 0.0, 0.0, 1.0, f64::from(by.0), f64::from(by.1)];
        let from = back(&lifted.from).ok_or_else(unreadable)?;
        let place = then(&then(&from, &shift), &sheet.to_page);
        let mut last = String::new();
        for part in &lifted.parts {
            let mut form = Object::Stream(part.clone());
            each_reference(&mut form, &mut |id| rename(id));
            let form = Object::Reference(self.doc.add_object(form));
            let name = add_name(&mut sheet.resources, b"XObject", "Hc", form);
            last.push_str(&format!("q {}cm /{name} Do Q\n", nums(&place)));
        }
        let data = sheet.drawing.with(Vec::new(), last.as_bytes());
        sheet.put(&mut self.doc, data)?;
        let after = self.things(page)?.list.len();
        Ok((before..after).collect())
    }
}

/// Calls `f` for every place in an object that points to another.
pub(in crate::editor) fn each_reference(object: &mut Object, f: &mut impl FnMut(&mut ObjectId)) {
    match object {
        Object::Reference(id) => f(id),
        Object::Array(list) => list.iter_mut().for_each(|o| each_reference(o, f)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| each_reference(o, f)),
        Object::Stream(s) => (s.dict.iter_mut()).for_each(|(_, o)| each_reference(o, f)),
        _ => {}
    }
}
