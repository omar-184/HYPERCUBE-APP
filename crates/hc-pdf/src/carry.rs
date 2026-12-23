//! Puts pages of one or more files into a new file and carries over what
//! belongs to them: bookmarks, links, form fields and their values, layers,
//! attached files, tags, title and author.
//!
//! PDFium's own page copying leaves all of that behind. Here only what the
//! chosen pages reach is copied, object by object, so a page that was left
//! out, and what was written in its fields, is really gone from the new file.

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{Dictionary, Document as File, Object, ObjectId, StringFormat};

use crate::Result;
use crate::structure::{fail, resolve_named};

/// Nesting deeper than this is cut off (a guard against broken files).
const DEEP: usize = 64;

/// A page to take: which file, and which of its pages (from 1).
pub(crate) type Take = (usize, usize);

/// A source file and what is known of its pages.
struct Source {
    file: File,
    /// Its pages, in order.
    pages: Vec<ObjectId>,
    /// The same, by object.
    is_page: HashSet<ObjectId>,
}

/// Where one source's objects went.
#[derive(Default)]
struct Moved {
    /// Old object to new one. A page is here only if it was taken.
    to: HashMap<ObjectId, ObjectId>,
    /// Objects that belong to pages left out.
    gone: HashSet<ObjectId>,
}

struct Carrier<'a> {
    sources: &'a [Source],
    moved: Vec<Moved>,
    out: File,
    /// Objects given a new number, still to be copied.
    waiting: Vec<(usize, ObjectId, ObjectId)>,
    /// The tags go along (every page of one file, each once).
    tags: bool,
}

/// Reads the sources once, for as many new files as wanted.
pub(crate) struct Sources(Vec<Source>);

impl Sources {
    /// Reads the files; fails on one that lopdf cannot read.
    pub fn read(files: &[Vec<u8>]) -> Result<Self> {
        let read = |bytes: &Vec<u8>| -> Result<Source> {
            let file = match crate::structure::load(bytes) {
                Ok(file) => file,
                // Anyone may open it, but it says what may be done: the page
                // tools never carried that over.
                Err(_) => crate::structure::load(&crate::secure::unlock(bytes, "")?)?,
            };
            let pages: Vec<ObjectId> = file.get_pages().into_values().collect();
            Ok(Source {
                is_page: pages.iter().copied().collect(),
                pages,
                file,
            })
        };
        Ok(Self(files.iter().map(read).collect::<Result<_>>()?))
    }

    /// The pages of each file.
    pub fn counts(&self) -> Vec<usize> {
        self.0.iter().map(|s| s.pages.len()).collect()
    }

    /// The new file with the pages of `plan`, in that order.
    pub fn build(&self, plan: &[Take]) -> Result<Vec<u8>> {
        build(&self.0, plan)
    }
}

fn get<'a>(file: &'a File, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    file.dereference(dict.get(key).ok()?).ok().map(|(_, o)| o)
}

fn dict<'a>(file: &'a File, from: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    get(file, from, key)?.as_dict().ok()
}

fn array<'a>(file: &'a File, from: &'a Dictionary, key: &[u8]) -> Option<&'a Vec<Object>> {
    get(file, from, key)?.as_array().ok()
}

fn is_name(file: &File, from: &Dictionary, key: &[u8], name: &[u8]) -> bool {
    get(file, from, key).and_then(|o| o.as_name().ok()) == Some(name)
}

/// A page's own value, or the one it has from the page tree above it.
fn inherited(file: &File, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut at = page;
    for _ in 0..DEEP {
        let d = file.get_dictionary(at).ok()?;
        if let Ok(value) = d.get(key) {
            return Some(value.clone());
        }
        at = d.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

fn refs(list: &[Object]) -> impl Iterator<Item = ObjectId> + '_ {
    list.iter().filter_map(|o| o.as_reference().ok())
}

/// The annotations of a page.
fn notes(file: &File, page: ObjectId) -> Vec<Object> {
    file.get_dictionary(page)
        .ok()
        .and_then(|d| array(file, d, b"Annots"))
        .cloned()
        .unwrap_or_default()
}

/// Whether a form field still shows somewhere; those that do not are put
/// into `gone`. With `only`, a field that shows on none of those places goes
/// too: it may hold something of a page left out.
fn field_stays(
    file: &File,
    field: ObjectId,
    only: Option<&HashSet<ObjectId>>,
    gone: &mut HashSet<ObjectId>,
    depth: usize,
) -> bool {
    if gone.contains(&field) || depth > DEEP {
        return false;
    }
    let Ok(d) = file.get_dictionary(field) else {
        return false;
    };
    let kids: Vec<ObjectId> = array(file, d, b"Kids")
        .map(|k| refs(k).collect())
        .unwrap_or_default();
    if kids.is_empty() {
        let stays = only.is_none_or(|o| o.contains(&field));
        if !stays {
            gone.insert(field);
        }
        return stays;
    }
    let mut any = false;
    for kid in kids {
        any |= field_stays(file, kid, only, gone, depth + 1);
    }
    if !any {
        gone.insert(field);
    }
    any
}

impl Carrier<'_> {
    fn file(&self, src: usize) -> &File {
        &self.sources[src].file
    }

    /// The new place of an object, copying it later if it has none yet;
    /// `None` for what was left out.
    fn refer(&mut self, src: usize, id: ObjectId) -> Option<ObjectId> {
        if let Some(&new) = self.moved[src].to.get(&id) {
            return Some(new);
        }
        let source = &self.sources[src];
        if source.is_page.contains(&id) || self.moved[src].gone.contains(&id) {
            return None;
        }
        let object = source.file.get_object(id).ok()?;
        // The page tree is made anew.
        if let Ok(d) = object.as_dict()
            && is_name(&source.file, d, b"Type", b"Pages")
        {
            return None;
        }
        let new = self.out.new_object_id();
        self.moved[src].to.insert(id, new);
        self.waiting.push((src, id, new));
        Some(new)
    }

    fn copy(&mut self, src: usize, object: &Object, depth: usize) -> Object {
        if depth > DEEP {
            return Object::Null;
        }
        match object {
            Object::Reference(id) => self.refer(src, *id).map_or(Object::Null, Object::Reference),
            Object::Array(list) => Object::Array(
                list.iter()
                    .filter_map(|o| {
                        let new = self.copy(src, o, depth + 1);
                        // What was left out leaves no hole.
                        let left_out = new.is_null() && !o.is_null();
                        (!left_out).then_some(new)
                    })
                    .collect(),
            ),
            Object::Dictionary(d) => Object::Dictionary(self.copy_dict(src, d, depth)),
            Object::Stream(s) => {
                let mut new = s.clone();
                new.dict = self.copy_dict(src, &s.dict, depth);
                Object::Stream(new)
            }
            other => other.clone(),
        }
    }

    /// The place a link or bookmark goes to, in the new file.
    fn place(&mut self, src: usize, dest: &Object) -> Option<Object> {
        let sources = self.sources;
        let source = &sources[src];
        let list = resolve_named(&source.file, dest, 0)?.as_array().ok()?;
        let page = match list.first()? {
            Object::Reference(id) => *id,
            // Some writers give a page index (from 0) instead.
            Object::Integer(i) => *source.pages.get(usize::try_from(*i).ok()?)?,
            _ => return None,
        };
        let page = *self.moved[src].to.get(&page)?;
        let mut new = vec![Object::Reference(page)];
        for o in &list[1..] {
            new.push(self.copy(src, o, 1));
        }
        Some(Object::Array(new))
    }

    fn copy_dict(&mut self, src: usize, d: &Dictionary, depth: usize) -> Dictionary {
        let sources = self.sources;
        let file = &sources[src].file;
        let goes = is_name(file, d, b"S", b"GoTo");
        let signature = is_name(file, d, b"FT", b"Sig");
        let mut new = Dictionary::new();
        for (key, value) in d.iter() {
            let value = match key.as_slice() {
                b"Dest" => self.place(src, value),
                b"D" if goes => self.place(src, value),
                // A link inside the file whose page was left out goes nowhere.
                b"A" if self.dead(src, value) => None,
                b"StructParent" | b"StructParents" if !self.tags => None,
                // A signature is for the file as it was.
                b"V" if signature => None,
                _ => Some(self.copy(src, value, depth + 1)),
            };
            if let Some(value) = value
                && !value.is_null()
            {
                new.set(key.clone(), value);
            }
        }
        new
    }

    /// Whether an action opens a page that was left out.
    fn dead(&mut self, src: usize, action: &Object) -> bool {
        let sources = self.sources;
        let file = &sources[src].file;
        let Ok((_, Object::Dictionary(a))) = file.dereference(action) else {
            return false;
        };
        is_name(file, a, b"S", b"GoTo")
            && a.get(b"D")
                .ok()
                .is_none_or(|dest| self.place(src, dest).is_none())
    }

    /// Copies what is waiting, and what that refers to.
    fn finish(&mut self) {
        let sources = self.sources;
        while let Some((src, old, new)) = self.waiting.pop() {
            if let Ok(object) = sources[src].file.get_object(old) {
                let object = self.copy(src, object, 0);
                self.out.objects.insert(new, object);
            }
        }
    }

    /// Copies a page to its new place. A page taken again gets notes and
    /// links of its own.
    fn page(&mut self, src: usize, old: ObjectId, new: ObjectId, tree: ObjectId, again: bool) {
        let sources = self.sources;
        let file = &sources[src].file;
        let Ok(d) = file.get_dictionary(old) else {
            return;
        };
        let mut page = Dictionary::new();
        for (key, value) in d.iter() {
            // Threads of text run over pages that may not be here.
            if matches!(key.as_slice(), b"Parent" | b"Annots" | b"B")
                || key.as_slice() == b"StructParents" && !self.tags
            {
                continue;
            }
            let value = self.copy(src, value, 1);
            if !value.is_null() {
                page.set(key.clone(), value);
            }
        }
        for key in [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"] {
            if page.get(key).is_err()
                && let Some(value) = inherited(file, old, key)
            {
                let value = self.copy(src, &value, 1);
                page.set(key, value);
            }
        }
        let mut list = Vec::new();
        for note in notes(file, old) {
            let id = note.as_reference().ok();
            let copied = if let (true, Ok((_, Object::Dictionary(n)))) =
                (again || id.is_none(), file.dereference(&note))
            {
                let mut n = self.copy_dict(src, n, 1);
                if is_name(file, &n, b"Subtype", b"Widget") {
                    // The form holds the first copy; this one only shows
                    // what was filled in, as a stamp does.
                    let mut stamp = Dictionary::new();
                    for key in [&b"AP"[..], b"AS", b"Rect", b"F", b"OC"] {
                        if let Ok(value) = n.get(key) {
                            stamp.set(key, value.clone());
                        }
                    }
                    if stamp.get(b"AP").is_err() {
                        continue;
                    }
                    stamp.set("Type", Object::Name(b"Annot".to_vec()));
                    stamp.set("Subtype", Object::Name(b"Stamp".to_vec()));
                    n = stamp;
                }
                Some(self.out.add_object(n))
            } else {
                id.and_then(|id| self.refer(src, id))
            };
            let Some(copied) = copied else { continue };
            self.finish();
            if let Ok(n) = self.out.get_dictionary_mut(copied) {
                n.set("P", Object::Reference(new));
            }
            list.push(Object::Reference(copied));
        }
        if !list.is_empty() {
            page.set("Annots", list);
        }
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(tree));
        self.out.objects.insert(new, Object::Dictionary(page));
    }

    /// The bookmarks under `first` whose pages were taken.
    fn bookmarks(
        &mut self,
        src: usize,
        first: ObjectId,
        parent: ObjectId,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Vec<(ObjectId, Dictionary)> {
        let sources = self.sources;
        let file = &sources[src].file;
        let mut list = Vec::new();
        let mut next = Some(first);
        while let Some(id) = next {
            if depth > DEEP || !seen.insert(id) {
                break;
            }
            let Ok(item) = file.get_dictionary(id) else {
                break;
            };
            next = item.get(b"Next").and_then(Object::as_reference).ok();
            let new_id = self.out.new_object_id();
            let under = match item.get(b"First").and_then(Object::as_reference) {
                Ok(child) => self.bookmarks(src, child, new_id, seen, depth + 1),
                Err(_) => Vec::new(),
            };
            let inside = item.get(b"Dest").is_ok()
                || dict(file, item, b"A").is_some_and(|a| is_name(file, a, b"S", b"GoTo"));
            let mut new = Dictionary::new();
            for key in [&b"Title"[..], b"Dest", b"A", b"C", b"F"] {
                if let Ok(value) = item.get(key) {
                    let mut one = Dictionary::new();
                    one.set(key, value.clone());
                    for (k, v) in self.copy_dict(src, &one, 1) {
                        new.set(k, v);
                    }
                }
            }
            let mut opens = new.get(b"Dest").is_ok() || new.get(b"A").is_ok();
            if !opens && let Some((_, child)) = under.first() {
                // Its own page is gone, but not all of what is below it.
                for key in [&b"Dest"[..], b"A"] {
                    if let Ok(value) = child.get(key) {
                        new.set(key, value.clone());
                        opens = true;
                    }
                }
            }
            // Headings that never opened anything stay with their file.
            if !opens && (inside || under.is_empty()) {
                continue;
            }
            let open = item
                .get(b"Count")
                .and_then(Object::as_i64)
                .is_ok_and(|n| n > 0);
            new.set("Parent", Object::Reference(parent));
            self.chain(&mut new, under, Some(open));
            list.push((new_id, new));
        }
        list
    }

    /// Ties bookmarks to one another and to the one above them.
    fn chain(
        &mut self,
        above: &mut Dictionary,
        list: Vec<(ObjectId, Dictionary)>,
        open: Option<bool>,
    ) {
        let ids: Vec<ObjectId> = list.iter().map(|(id, _)| *id).collect();
        let (Some(first), Some(last)) = (ids.first(), ids.last()) else {
            return;
        };
        above.set("First", Object::Reference(*first));
        above.set("Last", Object::Reference(*last));
        let shown: i64 = list
            .iter()
            .map(|(_, d)| 1 + d.get(b"Count").and_then(Object::as_i64).unwrap_or(0).max(0))
            .sum();
        above.set("Count", if open == Some(false) { -shown } else { shown });
        for (i, (id, mut item)) in list.into_iter().enumerate() {
            if i > 0 {
                item.set("Prev", Object::Reference(ids[i - 1]));
            }
            if let Some(next) = ids.get(i + 1) {
                item.set("Next", Object::Reference(*next));
            }
            self.out.objects.insert(id, Object::Dictionary(item));
        }
    }

    /// The form: every file's fields that still show, each name once.
    fn form(&mut self, files: &[usize]) -> Option<Dictionary> {
        let sources = self.sources;
        let mut form = Dictionary::new();
        let mut fields: Vec<Object> = Vec::new();
        let mut names: HashSet<Vec<u8>> = HashSet::new();
        for &src in files {
            let file = &sources[src].file;
            let Some(old) = file.catalog().ok().and_then(|c| dict(file, c, b"AcroForm")) else {
                continue;
            };
            for key in [&b"DA"[..], b"Q", b"NeedAppearances"] {
                if form.get(key).is_err()
                    && let Ok(value) = old.get(key)
                {
                    let value = self.copy(src, value, 1);
                    form.set(key, value);
                }
            }
            if let Some(resources) = dict(file, old, b"DR") {
                let mut all = form
                    .get(b"DR")
                    .and_then(Object::as_dict)
                    .cloned()
                    .unwrap_or_default();
                for (kind, value) in resources.iter() {
                    let Ok((_, Object::Dictionary(new))) = file.dereference(value) else {
                        if all.get(kind).is_err() {
                            let value = self.copy(src, value, 1);
                            all.set(kind.clone(), value);
                        }
                        continue;
                    };
                    let mut had = all
                        .get(kind)
                        .and_then(Object::as_dict)
                        .cloned()
                        .unwrap_or_default();
                    for (name, value) in self.copy_dict(src, new, 1) {
                        if had.get(&name).is_err() {
                            had.set(name, value);
                        }
                    }
                    all.set(kind.clone(), had);
                }
                form.set("DR", all);
            }
            let list = array(file, old, b"Fields").cloned().unwrap_or_default();
            let mut taken_here = Vec::new();
            for field in refs(&list) {
                let Some(new) = self.refer(src, field) else {
                    continue;
                };
                self.finish();
                let name = self
                    .out
                    .get_dictionary(new)
                    .ok()
                    .and_then(|d| d.get(b"T").ok())
                    .and_then(|t| t.as_str().ok())
                    .map(<[u8]>::to_vec);
                if let Some(name) = name {
                    let free = free_name(&name, |n| names.contains(n));
                    if free != name
                        && let Ok(d) = self.out.get_dictionary_mut(new)
                    {
                        d.set("T", Object::String(free.clone(), StringFormat::Literal));
                    }
                    taken_here.push(free);
                }
                fields.push(Object::Reference(new));
            }
            // Two fields of one file may share a name on purpose.
            names.extend(taken_here);
        }
        if fields.is_empty() {
            return None;
        }
        form.set("Fields", fields);
        Some(form)
    }

    /// The layers of every file, hidden ones still hidden.
    fn layers(&mut self, files: &[usize]) -> Option<Dictionary> {
        let sources = self.sources;
        let mut all: Option<Dictionary> = None;
        for &src in files {
            let file = &sources[src].file;
            let Some(old) = (file.catalog().ok()).and_then(|c| dict(file, c, b"OCProperties"))
            else {
                continue;
            };
            let mut new = self.copy_dict(src, old, 1);
            if let Some(d) = dict(file, old, b"D") {
                let d = self.copy_dict(src, d, 1);
                new.set("D", d);
            }
            let Some(have) = &mut all else {
                all = Some(new);
                continue;
            };
            join(have, &new, b"OCGs");
            if let (Ok(have), Ok(new)) = (
                have.get_mut(b"D").and_then(Object::as_dict_mut),
                new.get(b"D").and_then(Object::as_dict),
            ) {
                for key in [&b"OFF"[..], b"Order", b"RBGroups", b"AS", b"Locked"] {
                    join(have, new, key);
                }
            }
        }
        all
    }

    /// Files attached to the sources, by name.
    fn attached(&mut self, files: &[usize]) -> Vec<Object> {
        let sources = self.sources;
        let mut all: BTreeMap<Vec<u8>, Object> = BTreeMap::new();
        for &src in files {
            let file = &sources[src].file;
            let tree = file
                .catalog()
                .ok()
                .and_then(|c| dict(file, c, b"Names"))
                .and_then(|n| dict(file, n, b"EmbeddedFiles"));
            let mut found = Vec::new();
            if let Some(tree) = tree {
                named(file, tree, &mut found, 0);
            }
            for (name, value) in found {
                let name = free_name(&name, |n| all.contains_key(n));
                let value = self.copy(src, &value, 1);
                if !value.is_null() {
                    all.insert(name, value);
                }
            }
        }
        all.into_iter()
            .flat_map(|(name, value)| [Object::String(name, StringFormat::Literal), value])
            .collect()
    }
}

/// Adds one dictionary's list to the same list of another.
fn join(have: &mut Dictionary, more: &Dictionary, key: &[u8]) {
    let Ok(more) = more.get(key).and_then(Object::as_array) else {
        return;
    };
    match have.get_mut(key).and_then(Object::as_array_mut) {
        Ok(list) => list.extend(more.iter().cloned()),
        Err(_) => have.set(key, more.clone()),
    }
}

/// `name`, or with a number after it when that is taken.
fn free_name(name: &[u8], taken: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let wide = name.starts_with(&[0xFE, 0xFF]);
    let mut free = name.to_vec();
    let mut n = 2;
    while taken(&free) {
        free = name.to_vec();
        for b in format!("_{n}").bytes() {
            if wide {
                free.push(0);
            }
            free.push(b);
        }
        n += 1;
    }
    free
}

/// The entries of a name tree.
fn named(file: &File, node: &Dictionary, out: &mut Vec<(Vec<u8>, Object)>, depth: usize) {
    if depth > DEEP {
        return;
    }
    for pair in array(file, node, b"Names")
        .map_or(&[][..], |n| n)
        .chunks_exact(2)
    {
        if let Ok((_, Object::String(name, _))) = file.dereference(&pair[0]) {
            out.push((name.clone(), pair[1].clone()));
        }
    }
    for kid in refs(array(file, node, b"Kids").map_or(&[][..], |k| k)) {
        if let Ok(kid) = file.get_dictionary(kid) {
            named(file, kid, out, depth + 1);
        }
    }
}

fn build(sources: &[Source], plan: &[Take]) -> Result<Vec<u8>> {
    // The files in the order their pages come.
    let mut files: Vec<usize> = Vec::new();
    for (src, _) in plan {
        if !files.contains(src) {
            files.push(*src);
        }
    }
    let mut taken: Vec<HashSet<ObjectId>> = vec![HashSet::new(); sources.len()];
    let mut once = true;
    for &(src, page) in plan {
        let id = *sources[src]
            .pages
            .get(page.wrapping_sub(1))
            .ok_or_else(|| fail("no such page"))?;
        once &= taken[src].insert(id);
    }
    let whole = files
        .iter()
        .all(|&s| taken[s].len() == sources[s].is_page.len());

    let version = files
        .iter()
        .map(|&s| sources[s].file.version.clone())
        .max()
        .unwrap_or_else(|| "1.7".into());
    let mut c = Carrier {
        sources,
        moved: sources.iter().map(|_| Moved::default()).collect(),
        out: File::with_version(version),
        waiting: Vec::new(),
        tags: whole && once && files.len() == 1,
    };
    for &src in &files {
        let file = &sources[src].file;
        let on = |stays: bool| -> HashSet<ObjectId> {
            sources[src]
                .pages
                .iter()
                .filter(|p| taken[src].contains(*p) == stays)
                .flat_map(|&p| refs(&notes(file, p)).collect::<Vec<_>>())
                .collect()
        };
        let stay = on(true);
        let mut gone: HashSet<ObjectId> = on(false).difference(&stay).copied().collect();
        let fields = file
            .catalog()
            .ok()
            .and_then(|k| dict(file, k, b"AcroForm"))
            .and_then(|f| array(file, f, b"Fields"));
        for field in refs(fields.map_or(&[][..], |f| f)) {
            field_stays(file, field, (!whole).then_some(&stay), &mut gone, 0);
        }
        c.moved[src].gone = gone;
    }

    let tree = c.out.new_object_id();
    let mut order = Vec::new();
    // All pages get their numbers first: links may point ahead.
    for &(src, page) in plan {
        let old = sources[src].pages[page - 1];
        let new = c.out.new_object_id();
        let again = c.moved[src].to.contains_key(&old);
        c.moved[src].to.entry(old).or_insert(new);
        order.push((src, old, new, again));
    }
    for &(src, old, new, again) in &order {
        c.page(src, old, new, tree, again);
        c.finish();
    }
    let kids: Vec<Object> = order.iter().map(|o| Object::Reference(o.2)).collect();
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", kids.len() as i64);
    pages.set("Kids", kids);
    c.out.objects.insert(tree, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(tree));

    let outline = c.out.new_object_id();
    let mut marks = Vec::new();
    for &src in &files {
        let file = &sources[src].file;
        let first = file
            .catalog()
            .ok()
            .and_then(|k| dict(file, k, b"Outlines"))
            .and_then(|o| o.get(b"First").and_then(Object::as_reference).ok());
        if let Some(first) = first {
            marks.extend(c.bookmarks(src, first, outline, &mut HashSet::new(), 0));
        }
    }
    let marked = !marks.is_empty();
    if marked {
        let mut top = Dictionary::new();
        top.set("Type", Object::Name(b"Outlines".to_vec()));
        c.chain(&mut top, marks, None);
        c.out.objects.insert(outline, Object::Dictionary(top));
        catalog.set("Outlines", Object::Reference(outline));
    }
    if let Some(form) = c.form(&files) {
        let id = c.out.add_object(form);
        catalog.set("AcroForm", Object::Reference(id));
    }
    if let Some(layers) = c.layers(&files) {
        catalog.set("OCProperties", layers);
    }
    // An attached file belongs to the whole: a part of the pages goes
    // without it.
    if whole {
        let list = c.attached(&files);
        if !list.is_empty() {
            let mut leaf = Dictionary::new();
            leaf.set("Names", list);
            let leaf = c.out.add_object(leaf);
            let mut names = Dictionary::new();
            names.set("EmbeddedFiles", Object::Reference(leaf));
            catalog.set("Names", names);
        }
    }
    // How the first file opens is how the new one does.
    if let Some(&src) = files.first()
        && let Ok(old) = sources[src].file.catalog()
    {
        let mut keys = vec![
            &b"PageLayout"[..],
            b"PageMode",
            b"ViewerPreferences",
            b"Lang",
        ];
        if files.len() == 1 {
            keys.push(b"Metadata");
        }
        if c.tags {
            keys.extend([&b"StructTreeRoot"[..], b"MarkInfo"]);
        }
        for key in keys {
            if let Ok(value) = old.get(key) {
                let value = c.copy(src, value, 1);
                if !value.is_null() {
                    catalog.set(key, value);
                }
            }
        }
        if !marked && is_name(&c.out, &catalog, b"PageMode", b"UseOutlines") {
            catalog.remove(b"PageMode");
        }
    }
    c.finish();

    // Title and author, where the files agree.
    let info = |src: usize| -> Dictionary {
        let file = &sources[src].file;
        dict(file, &file.trailer, b"Info")
            .cloned()
            .unwrap_or_default()
    };
    if let Some(&src) = files.first() {
        let mut same = Dictionary::new();
        for (key, value) in info(src).iter() {
            let Ok((_, value)) = c.file(src).dereference(value) else {
                continue;
            };
            let agreed = files[1..].iter().all(|&s| {
                get(&sources[s].file, &info(s), key).is_some_and(|other| {
                    matches!((other, value), (Object::String(a, _), Object::String(b, _)) if a == b)
                })
            });
            if agreed && matches!(value, Object::String(..) | Object::Name(_)) {
                same.set(key.clone(), value.clone());
            }
        }
        if !same.is_empty() {
            let id = c.out.add_object(same);
            c.out.trailer.set("Info", Object::Reference(id));
        }
    }
    let id = c.out.add_object(catalog);
    c.out.trailer.set("Root", Object::Reference(id));
    crate::structure::write(&mut c.out)
}

/// How a page was made larger or smaller and moved: x and y times the first
/// number, plus the other two.
pub(crate) type Fit = (f32, f32, f32);

/// Moves links, notes and form fields along with their pages, which were
/// fitted to new paper (one [`Fit`] a page).
pub(crate) fn fit_notes(bytes: &[u8], fits: &[Fit]) -> Result<Vec<u8>> {
    let mut file = crate::structure::load(bytes)?;
    let pages: Vec<ObjectId> = file.get_pages().into_values().collect();
    let mut done = HashSet::new();
    for (&page, &fit) in pages.iter().zip(fits) {
        for id in refs(&notes(&file, page)).collect::<Vec<_>>() {
            if !done.insert(id) {
                continue;
            }
            let Ok(old) = file.get_dictionary(id) else {
                continue;
            };
            let mut moved = Vec::new();
            for key in [
                &b"Rect"[..],
                b"QuadPoints",
                b"L",
                b"Vertices",
                b"CL",
                b"InkList",
            ] {
                if let Some(value) = get(&file, old, key) {
                    moved.push((key, points(value, fit)));
                }
            }
            if let Ok(new) = file.get_dictionary_mut(id) {
                for (key, value) in moved {
                    new.set(key, value);
                }
            }
        }
    }
    crate::structure::write(&mut file)
}

/// A list of x, y, x, y..., or of such lists, fitted.
fn points(value: &Object, fit: Fit) -> Object {
    let (scale, dx, dy) = fit;
    let Object::Array(list) = value else {
        return value.clone();
    };
    Object::Array(
        list.iter()
            .enumerate()
            .map(|(i, o)| match o.as_float() {
                Ok(n) => Object::Real(n * scale + if i % 2 == 0 { dx } else { dy }),
                Err(_) => points(o, fit),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use lopdf::dictionary;

    use super::*;
    use crate::forms::{NewKind, add_field, fields, fill};
    use crate::look::Target;
    use crate::markup::Area;
    use crate::structure::{Bookmark, bookmarks, set_bookmarks};
    use crate::{Document, PageSize, secure};

    /// Three pages with a number, a bookmark, a field and a link each; the
    /// link of a page goes to the next one, that of the last to the first.
    fn sample() -> Vec<u8> {
        let size = PageSize {
            width: 300.0,
            height: 400.0,
        };
        let mut d = Document::blank(&[size; 3]).unwrap();
        d.number_pages(&[1, 2, 3], crate::edit::Numbering::default())
            .unwrap();
        let mut bytes = d.to_bytes().unwrap();
        for page in 1..=3 {
            let area = Area {
                page,
                x: 0.1,
                y: 0.1,
                w: 0.5,
                h: 0.1,
            };
            let name = format!("name{page}");
            bytes = add_field(&bytes, &name, &NewKind::Text(false), area).unwrap();
            bytes = fill(&bytes, &[(name, format!("secret{page}"))]).unwrap();
        }
        let list: Vec<Bookmark> = [(1, "One", 1), (2, "Two", 2), (1, "Three", 3)]
            .map(|(level, title, page)| Bookmark {
                level,
                title: title.into(),
                page,
            })
            .into();
        bytes = set_bookmarks(&bytes, &list).unwrap();
        bytes = secure::set_metadata(&bytes, &[("Title", "Ward list")]).unwrap();
        let mut file = File::load_mem(&bytes).unwrap();
        let pages: Vec<ObjectId> = file.get_pages().into_values().collect();
        for (i, &page) in pages.iter().enumerate() {
            let link = file.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Link",
                "Rect" => vec![10.into(), 20.into(), 110.into(), 40.into()],
                "Dest" => vec![Object::Reference(pages[(i + 1) % 3]), "Fit".into()],
            });
            let mut list = notes(&file, page);
            list.push(Object::Reference(link));
            file.get_dictionary_mut(page).unwrap().set("Annots", list);
        }
        crate::structure::write(&mut file).unwrap()
    }

    fn values(bytes: &[u8]) -> Vec<(String, String)> {
        fields(bytes)
            .unwrap()
            .into_iter()
            .map(|f| (f.name, f.value))
            .collect()
    }

    fn goes(d: &Document) -> Vec<Vec<usize>> {
        (1..=d.page_count())
            .map(|p| {
                d.links(p)
                    .unwrap()
                    .into_iter()
                    .filter_map(|l| match l.target {
                        Target::Page(n) => Some(n),
                        Target::Web(_) => None,
                    })
                    .collect()
            })
            .collect()
    }

    fn titles(bytes: &[u8]) -> Vec<(usize, String, usize)> {
        bookmarks(bytes)
            .unwrap()
            .into_iter()
            .map(|b| (b.level, b.title, b.page))
            .collect()
    }

    #[test]
    fn a_new_order_keeps_everything() {
        let d = Document::from_bytes(sample()).unwrap();
        let out = d.select(&[3, 1, 2]).unwrap();
        let bytes = out.to_bytes().unwrap();
        assert_eq!(goes(&out), [vec![2], vec![3], vec![1]]);
        let one = (1, "One".to_string(), 2);
        let two = (2, "Two".to_string(), 3);
        assert_eq!(titles(&bytes), [one, two, (1, "Three".into(), 1)]);
        let mut all = values(&bytes);
        all.sort();
        let want = [1, 2, 3].map(|n| (format!("name{n}"), format!("secret{n}")));
        assert_eq!(all, want);
        assert_eq!(out.title().as_deref(), Some("Ward list"));
        // The fields can still be filled in.
        let filled = fill(&bytes, &[("name2".into(), "new".into())]).unwrap();
        assert!(values(&filled).contains(&("name2".into(), "new".into())));
    }

    #[test]
    fn nothing_of_a_removed_page_stays() {
        let d = Document::from_bytes(sample()).unwrap();
        let out = d.remove(&[2]).unwrap();
        let bytes = out.to_bytes().unwrap();
        // Page 1 linked to the one that went.
        assert_eq!(goes(&out), [vec![], vec![1]]);
        assert_eq!(
            titles(&bytes),
            [(1, "One".to_string(), 1), (1, "Three".to_string(), 2)]
        );
        assert_eq!(values(&bytes).len(), 2);
        let mut file = File::load_mem(&bytes).unwrap();
        file.decompress();
        let mut plain = Vec::new();
        file.save_to(&mut plain).unwrap();
        let holds = |what: &str| plain.windows(what.len()).any(|w| w == what.as_bytes());
        assert!(holds("secret1") && !holds("secret2"));
    }

    #[test]
    fn a_page_taken_twice_shows_the_same_twice() {
        let d = Document::from_bytes(sample()).unwrap();
        let out = d.select(&[1, 1]).unwrap();
        // What is written in the field shows on both (its blue ground only
        // where it can be filled in).
        let dark = |page| {
            let pixels = out.render(page, 600).unwrap().rgba;
            let n = pixels.chunks_exact(4).filter(|p| p[0] < 100).count();
            assert!(n > 200, "page {page}: {n}");
            n as f32
        };
        assert!((dark(1) / dark(2) - 1.0).abs() < 0.2);
        assert_eq!(values(&out.to_bytes().unwrap()).len(), 1);
    }

    #[test]
    fn joined_files_keep_their_own_fields_and_links() {
        let d = Document::from_bytes(sample()).unwrap();
        let out = Document::merge(&[&d, &d]).unwrap();
        let bytes = out.to_bytes().unwrap();
        assert_eq!(
            goes(&out),
            [vec![2], vec![3], vec![1], vec![5], vec![6], vec![4]]
        );
        assert_eq!(titles(&bytes).len(), 6);
        assert_eq!(titles(&bytes)[5].2, 6);
        // The same form twice: two answers, not one shared by both.
        let bytes = fill(&bytes, &[("name1_2".into(), "other".into())]).unwrap();
        let all = values(&bytes);
        assert_eq!(all.len(), 6);
        assert!(all.contains(&("name1".into(), "secret1".into())));
        assert!(all.contains(&("name1_2".into(), "other".into())));
        assert_eq!(out.title().as_deref(), Some("Ward list"));
    }

    #[test]
    fn links_move_with_a_page_on_new_paper() {
        let d = Document::from_bytes(sample()).unwrap();
        let paper = PageSize {
            width: 600.0,
            height: 800.0,
        };
        let out = d.resize(paper).unwrap();
        let (old, new) = (d.links(1).unwrap(), out.links(1).unwrap());
        for (a, b) in old[0].area.iter().zip(new[0].area) {
            assert!((a - b).abs() < 0.01, "{a} {b}");
        }
        assert_eq!(goes(&out)[0], [2]);
    }

    #[test]
    fn sheets_of_pages_show_the_answers() {
        let filled = Document::from_bytes(sample()).unwrap();
        let two = filled.pages_per_sheet(2, crate::pages::Paper::A4.size(), false);
        let two = two.unwrap();
        let bytes = two.to_bytes().unwrap();
        let on: Vec<usize> = titles(&bytes).iter().map(|b| b.2).collect();
        assert_eq!(on, [1, 1, 2]);
        assert!(two.engine_text(1).unwrap().contains("secret2"));
    }

    #[test]
    fn names_get_a_number_only_when_taken() {
        let taken = |n: &[u8]| n == b"a" || n == b"a_2";
        assert_eq!(free_name(b"b", taken), b"b");
        assert_eq!(free_name(b"a", taken), b"a_3");
        let wide = [0xFE, 0xFF, 0, b'a'];
        let free = free_name(&wide, |n| n == wide);
        assert_eq!(free, [0xFE, 0xFF, 0, b'a', 0, b'_', 0, b'2']);
    }
}
