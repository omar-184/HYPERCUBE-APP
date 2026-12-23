//! Optimize for Web: a linearized copy of a PDF (ISO 32000-1, annex F).
//!
//! In a linearized file the first page and everything it needs come
//! first, so a browser or viewer can show page one while the rest is still
//! downloading, and fetch any other page by itself. Hint tables say where
//! each page's objects start and which shared objects it uses.
//!
//! Every object is written on its own (no object streams), numbered as the
//! annex asks: the objects after the first page from 1, the first page's
//! from the end. Pages' inherited attributes are copied onto each page so
//! that page one needs nothing from the page tree written later.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use lopdf::{Dictionary, Object, ObjectId};

use crate::structure::{fail, load};
use crate::{PdfError, Result};

/// Whether the file says it is linearized: a `/Linearized` dictionary in
/// its first kilobyte.
pub fn is_linearized(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    head.windows(11).any(|w| w == b"/Linearized")
}

/// Catalog entries a viewer needs as the file opens (F.3.4).
const OPEN_KEYS: [&[u8]; 5] = [
    b"ViewerPreferences",
    b"PageMode",
    b"Threads",
    b"OpenAction",
    b"AcroForm",
];

/// Kinds of objects, the part of the file each goes to, earlier first
/// (the catalog itself always comes first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cat {
    Open,
    FirstShared,
    FirstPrivate,
    OtherShared,
    OtherPrivate,
    ThumbShared,
    ThumbPrivate,
    PagesObj,
    OutlinesObj,
    Outlines,
    Other,
}

/// An object's kind and, for a page's own objects, the page (from 0).
#[derive(Debug, Clone, Copy)]
struct Slot {
    cat: Cat,
    page: usize,
}

impl Slot {
    /// What an object is once `other` is known to use it too.
    fn with(self, other: Slot) -> Slot {
        let lo = self.cat.min(other.cat);
        let hi = self.cat.max(other.cat);
        let page = if self.page == 0 || other.page == 0 {
            self.page.max(other.page)
        } else {
            self.page.min(other.page)
        };
        let cat = match lo {
            Cat::Open | Cat::FirstShared => lo,
            Cat::FirstPrivate if matches!(hi, Cat::OtherPrivate | Cat::OtherShared) => {
                Cat::FirstShared
            }
            Cat::FirstPrivate => Cat::FirstPrivate,
            Cat::OtherShared => Cat::OtherShared,
            Cat::OtherPrivate if hi == Cat::OtherPrivate && self.page != other.page => {
                Cat::OtherShared
            }
            Cat::OtherPrivate => Cat::OtherPrivate,
            Cat::ThumbShared => Cat::ThumbShared,
            Cat::ThumbPrivate if hi == Cat::ThumbPrivate && self.page != other.page => {
                Cat::ThumbShared
            }
            _ => lo,
        };
        Slot { cat, page }
    }
}

fn is_type(obj: &Object, name: &[u8]) -> bool {
    match obj {
        Object::Dictionary(d) => d
            .get(b"Type")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == name),
        _ => false,
    }
}

/// The references inside `obj`, in the order they are written, leaving out
/// a page's `/Parent` (the way back up the page tree) and `/Thumb` (its
/// thumbnail picture, which goes with the rest of the document).
fn refs(obj: &Object, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|o| refs(o, out)),
        Object::Dictionary(d) => dict_refs(d, out),
        // A stream's length is written out directly.
        Object::Stream(s) => {
            let mut d = s.dict.clone();
            d.remove(b"Length");
            dict_refs(&d, out);
        }
        _ => {}
    }
}

fn dict_refs(d: &Dictionary, out: &mut Vec<ObjectId>) {
    let page = d
        .get(b"Type")
        .and_then(Object::as_name)
        .is_ok_and(|n| n == b"Page" || n == b"Pages");
    for (k, v) in d.iter() {
        if !(page && (k == b"Parent" || k == b"Thumb")) {
            refs(v, out);
        }
    }
}

/// The objects reached from `start`, depth first, without going into page
/// objects other than `top` (the object the walk starts at, when it starts
/// at one), nor into page tree nodes unless `tree`.
fn reach(
    doc: &lopdf::Document,
    start: &[ObjectId],
    top: Option<ObjectId>,
    tree: bool,
    seen: &mut HashSet<ObjectId>,
) -> Vec<ObjectId> {
    let mut order = Vec::new();
    let mut stack: Vec<ObjectId> = start.iter().rev().copied().collect();
    let first = top;
    while let Some(id) = stack.pop() {
        if seen.contains(&id) {
            continue;
        }
        let Ok(obj) = doc.get_object(id) else {
            continue;
        };
        if Some(id) != first && (is_type(obj, b"Page") || (!tree && is_type(obj, b"Pages"))) {
            continue;
        }
        seen.insert(id);
        order.push(id);
        let mut inner = Vec::new();
        refs(obj, &mut inner);
        stack.extend(inner.into_iter().rev());
    }
    order
}

/// Copies what a page inherits from its page tree nodes onto the page.
fn push_inherited(doc: &mut lopdf::Document, pages: &[ObjectId]) {
    let mut nodes = HashSet::new();
    const KEYS: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    for &page in pages {
        for key in KEYS {
            let has = doc.get_dictionary(page).is_ok_and(|d| d.has(key));
            if has {
                continue;
            }
            let mut node = doc
                .get_dictionary(page)
                .ok()
                .and_then(|d| d.get(b"Parent").ok())
                .and_then(|p| p.as_reference().ok());
            let mut found = None;
            let mut guard = 0;
            while let Some(id) = node {
                guard += 1;
                if guard > 64 {
                    break;
                }
                nodes.insert(id);
                let Ok(d) = doc.get_dictionary(id) else { break };
                if let Ok(v) = d.get(key) {
                    found = Some(v.clone());
                    break;
                }
                node = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
            }
            if let Some(v) = found
                && let Ok(d) = doc.get_dictionary_mut(page)
            {
                d.set(key.to_vec(), v);
            }
        }
    }
    // Every page has its own now; qpdf warns of those left above.
    for id in nodes {
        if !pages.contains(&id)
            && let Ok(d) = doc.get_dictionary_mut(id)
        {
            for key in KEYS {
                d.remove(key);
            }
        }
    }
}

/// Writes PDF syntax for one object, references renumbered by `map`
/// (a reference to an object that is not kept becomes `null`).
fn write_obj(out: &mut Vec<u8>, obj: &Object, map: &HashMap<ObjectId, u32>) {
    match obj {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => {
            let _ = write!(out, "{i}");
        }
        Object::Real(r) => {
            let r = if r.is_finite() { *r } else { 0.0 };
            if r.fract() == 0.0 && r.abs() < 1e9 {
                let _ = write!(out, "{}", r as i64);
            } else {
                let _ = write!(out, "{r}");
            }
        }
        Object::Name(n) => write_name(out, n),
        Object::String(s, _) => {
            out.push(b'<');
            for b in s {
                let _ = write!(out, "{b:02X}");
            }
            out.push(b'>');
        }
        Object::Array(a) => {
            out.push(b'[');
            for (i, o) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_obj(out, o, map);
            }
            out.push(b']');
        }
        Object::Dictionary(d) => write_dict(out, d, map, None),
        Object::Stream(s) => {
            write_dict(out, &s.dict, map, Some(s.content.len()));
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&s.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => match map.get(id) {
            Some(n) => {
                let _ = write!(out, "{n} 0 R");
            }
            None => out.extend_from_slice(b"null"),
        },
    }
}

fn write_dict(
    out: &mut Vec<u8>,
    d: &Dictionary,
    map: &HashMap<ObjectId, u32>,
    length: Option<usize>,
) {
    out.extend_from_slice(b"<<");
    for (k, v) in d.iter() {
        if length.is_some() && k == b"Length" {
            continue;
        }
        write_name(out, k);
        out.push(b' ');
        write_obj(out, v, map);
    }
    if let Some(n) = length {
        let _ = write!(out, "/Length {n}");
    }
    out.extend_from_slice(b">>");
}

fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &b in n {
        if (0x21..=0x7e).contains(&b) && !b"()<>[]{}/%#".contains(&b) {
            out.push(b);
        } else {
            let _ = write!(out, "#{b:02X}");
        }
    }
}

/// Packs numbers into a bit stream, high bit first.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1);
            self.n += 1;
            if self.n == 8 {
                self.out.push(self.acc as u8);
                self.acc = 0;
                self.n = 0;
            }
        }
    }

    /// Pads to a whole byte; every item group starts on one.
    fn align(&mut self) {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put(0, pad);
        }
    }
}

/// Bits needed to write every number up to `max`.
fn bits_for(max: u64) -> u32 {
    64 - max.leading_zeros()
}

/// A linearized ("fast web view") copy of the PDF in `bytes`.
/// A damaged file is repaired first.
pub fn linearize(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut doc = match load(bytes) {
        Ok(doc) => doc,
        Err(e) if lopdf::Document::load_mem(bytes).is_ok_and(|d| d.is_encrypted()) => {
            return Err(e);
        }
        Err(_) => load(&crate::extract::repair(bytes)?)?,
    };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if pages.is_empty() {
        return Err(PdfError::Open("the file has no pages".into()));
    }
    push_inherited(&mut doc, &pages);
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| PdfError::Open("the file has no catalog".into()))?;

    // Where each object goes. Each page, and each entry of the catalog
    // and of the trailer, is a user; an object used by several goes where
    // the first of them in file order needs it (the rules qpdf checks).
    let mut slot: HashMap<ObjectId, Slot> = HashMap::new();
    let mut page_objs: Vec<Vec<ObjectId>> = Vec::new();
    let mut met: Vec<ObjectId> = Vec::new();
    let mut note = |id: ObjectId, s: Slot, met: &mut Vec<ObjectId>| {
        let old = slot.entry(id).or_insert_with(|| {
            met.push(id);
            Slot {
                cat: Cat::Other,
                page: 0,
            }
        });
        *old = old.with(s);
    };
    for (i, &page) in pages.iter().enumerate() {
        let mut seen = HashSet::from([root]);
        let list = reach(&doc, &[page], Some(page), false, &mut seen);
        let cat = if i == 0 {
            Cat::FirstPrivate
        } else {
            Cat::OtherPrivate
        };
        for &id in &list {
            note(id, Slot { cat, page: i }, &mut met);
        }
        page_objs.push(list);
    }
    for (i, &page) in pages.iter().enumerate() {
        let thumb = doc
            .get_dictionary(page)
            .ok()
            .and_then(|d| d.get(b"Thumb").ok())
            .and_then(|t| t.as_reference().ok());
        if let Some(thumb) = thumb {
            let mut seen = HashSet::from([root]);
            for id in reach(&doc, &[thumb], None, false, &mut seen) {
                note(
                    id,
                    Slot {
                        cat: Cat::ThumbPrivate,
                        page: i,
                    },
                    &mut met,
                );
            }
        }
    }
    let catalog_dict = doc.get_dictionary(root).map_err(fail)?.clone();
    let opens_outline = catalog_dict
        .get(b"PageMode")
        .and_then(Object::as_name)
        .is_ok_and(|n| n == b"UseOutlines")
        && catalog_dict.has(b"Outlines");
    let mut keyed = |cat: Cat, value: &Object, met: &mut Vec<ObjectId>| {
        let mut start = Vec::new();
        refs(value, &mut start);
        let mut seen = HashSet::from([root]);
        let top = value.as_reference().ok();
        for id in reach(&doc, &start, top, true, &mut seen) {
            // The outline's top dictionary is a part of its own.
            let cat = if Some(id) == top && cat == Cat::Outlines {
                Cat::OutlinesObj
            } else {
                cat
            };
            note(id, Slot { cat, page: 0 }, met);
        }
    };
    for (k, v) in doc.trailer.iter() {
        let cat = if k == b"Encrypt" {
            Cat::Open
        } else {
            Cat::Other
        };
        if !matches!(&k[..], b"Root" | b"Prev" | b"XRefStm" | b"Size") {
            keyed(cat, v, &mut met);
        }
    }
    for (k, v) in catalog_dict.iter() {
        let cat = match &k[..] {
            k if OPEN_KEYS.contains(&k) => Cat::Open,
            b"Outlines" => Cat::Outlines,
            b"Pages" => Cat::PagesObj,
            _ => Cat::Other,
        };
        keyed(cat, v, &mut met);
    }

    // The parts of the file, in order (annex F.3).
    let mut part4 = vec![root];
    let mut part6 = vec![pages[0]];
    let mut first_shared = Vec::new();
    let mut part7: Vec<Vec<ObjectId>> = pages.iter().map(|p| vec![*p]).collect();
    let mut part8 = Vec::new();
    let mut part9 = Vec::new();
    let mut outline = Vec::new();
    let mut rest = Vec::new();
    let page_set: HashSet<ObjectId> = pages.iter().copied().collect();
    for id in &met {
        if *id == root || page_set.contains(id) {
            continue;
        }
        let s = slot[id];
        match s.cat {
            Cat::Open => part4.push(*id),
            Cat::FirstPrivate => part6.push(*id),
            Cat::FirstShared => first_shared.push(*id),
            Cat::OtherShared => part8.push(*id),
            Cat::OtherPrivate => part7[s.page].push(*id),
            Cat::PagesObj | Cat::ThumbPrivate | Cat::ThumbShared => part9.push(*id),
            Cat::OutlinesObj => outline.insert(0, *id),
            Cat::Outlines => outline.push(*id),
            Cat::Other => rest.push(*id),
        }
    }
    part6.extend(first_shared);
    // The outline gets a hint table of its own wherever it goes.
    let outline_in6 = part6.len();
    let outline_in9 = part9.len();
    if opens_outline {
        part6.extend(outline.iter().copied());
    } else {
        part9.extend(outline.iter().copied());
    }
    part9.extend(rest);
    let part7: Vec<Vec<ObjectId>> = part7.into_iter().skip(1).collect();
    let is_shared = |id: &ObjectId| {
        slot.get(id)
            .is_some_and(|s| matches!(s.cat, Cat::FirstShared | Cat::OtherShared))
    };

    // Numbers: the second half from 1, then the first page's section.
    let mut map: HashMap<ObjectId, u32> = HashMap::new();
    let mut next = 1u32;
    for id in part7.iter().flatten().chain(&part8).chain(&part9) {
        map.insert(*id, next);
        next += 1;
    }
    let m = next; // first number of the first page's section
    let lin_num = m;
    next = m + 1;
    for id in part4.iter().chain(&part6) {
        map.insert(*id, next);
        next += 1;
    }
    let hint_num = next;
    let size = next + 1;

    let body = |id: &ObjectId| -> Vec<u8> {
        let mut out = Vec::new();
        let _ = writeln!(out, "{} 0 obj", map[id]);
        if let Ok(obj) = doc.get_object(*id) {
            write_obj(&mut out, obj, &map);
        } else {
            out.extend_from_slice(b"null");
        }
        out.extend_from_slice(b"\nendobj\n");
        out
    };

    // Fixed-width pieces first, filled in once offsets are known.
    let version = if doc.version.is_empty() {
        "1.4".to_string()
    } else {
        doc.version.clone()
    };
    let header = format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").into_bytes();
    let lin_dict = |l: usize, ho: usize, hl: usize, o: u32, e: usize, t: usize| -> Vec<u8> {
        format!(
            "{lin_num} 0 obj\n<</Linearized 1/L {l:010}/H[{ho:010} {hl:010}]/O {o:010}/E {e:010}/N {}/T {t:010}>>\nendobj\n",
            pages.len()
        )
        .into_bytes()
    };
    let mut trailer_tail = Vec::new();
    trailer_tail.extend_from_slice(format!("/Size {size}/Root {} 0 R", m + 1).as_bytes());
    for key in [&b"Info"[..], b"ID"] {
        if let Ok(v) = doc.trailer.get(key) {
            write_name(&mut trailer_tail, key);
            trailer_tail.push(b' ');
            write_obj(&mut trailer_tail, v, &map);
        }
    }
    let first_xref = |offsets: &[usize], prev: usize| -> Vec<u8> {
        let mut out = format!("xref\n{m} {}\n", size - m).into_bytes();
        for off in offsets {
            let _ = write!(out, "{off:010} 00000 n\r\n");
        }
        out.extend_from_slice(b"trailer\n<<");
        out.extend_from_slice(&trailer_tail);
        let _ = write!(out, "/Prev {prev:010}>>\nstartxref\n0\n%%EOF\n");
        out
    };

    let catalog: Vec<u8> = part4.iter().flat_map(&body).collect();
    let p6: Vec<Vec<u8>> = part6.iter().map(&body).collect();
    let p7: Vec<Vec<Vec<u8>>> = part7
        .iter()
        .map(|l| l.iter().map(&body).collect())
        .collect();
    let p8: Vec<Vec<u8>> = part8.iter().map(&body).collect();
    let p9: Vec<Vec<u8>> = part9.iter().map(&body).collect();

    let lin_len = lin_dict(0, 0, 0, 0, 0, 0).len();
    let xref1_len = first_xref(&vec![0; (size - m) as usize], 0).len();
    let hint_at = header.len() + lin_len + xref1_len + catalog.len();

    // Where each object would start with no hint stream (the hint tables
    // count offsets that way).
    let mut at = hint_at;
    let place = |list: &[Vec<u8>], at: &mut usize| -> Vec<usize> {
        list.iter()
            .map(|b| {
                let o = *at;
                *at += b.len();
                o
            })
            .collect()
    };
    let o6 = place(&p6, &mut at);
    let end6 = at;
    let o7: Vec<Vec<usize>> = p7.iter().map(|l| place(l, &mut at)).collect();
    let o8 = place(&p8, &mut at);
    let o9 = place(&p9, &mut at);
    let end_objects = at;

    // Page offset hint table (F.4.1).
    let shared_index: HashMap<ObjectId, usize> = part6
        .iter()
        .chain(&part8)
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let mut nobjects = vec![part6.len() as u64];
    let mut lengths = vec![(end6 - o6.first().copied().unwrap_or(end6)) as u64];
    for list in &p7 {
        nobjects.push(list.len() as u64);
        lengths.push(list.iter().map(|b| b.len() as u64).sum());
    }
    // The first page's objects all come first, so it lists none as shared.
    let shared: Vec<Vec<u64>> = page_objs
        .iter()
        .enumerate()
        .map(|(i, list)| {
            if i == 0 {
                return Vec::new();
            }
            list.iter()
                .filter(|id| is_shared(id))
                .filter_map(|id| shared_index.get(id).map(|&i| i as u64))
                .collect()
        })
        .collect();
    let min_n = *nobjects.iter().min().unwrap_or(&0);
    let max_n = *nobjects.iter().max().unwrap_or(&0);
    let min_len = *lengths.iter().min().unwrap_or(&0);
    let max_len = *lengths.iter().max().unwrap_or(&0);
    let max_shared = shared.iter().map(|s| s.len() as u64).max().unwrap_or(0);
    let max_id = shared.iter().flatten().copied().max().unwrap_or(0);
    let (bn, bl, bs, bi) = (
        bits_for(max_n - min_n),
        bits_for(max_len - min_len),
        bits_for(max_shared),
        bits_for(max_id),
    );
    let mut h = Bits::default();
    h.put(min_n, 32);
    h.put(o6.first().copied().unwrap_or(end6) as u64, 32);
    h.put(u64::from(bn), 16);
    h.put(min_len, 32);
    h.put(u64::from(bl), 16);
    h.put(0, 32); // least content stream offset: not given
    h.put(0, 16);
    h.put(0, 32); // least content stream length: not given
    h.put(0, 16);
    h.put(u64::from(bs), 16);
    h.put(u64::from(bi), 16);
    h.put(0, 16); // no fractional positions
    h.put(0, 16);
    for n in &nobjects {
        h.put(n - min_n, bn);
    }
    h.align();
    for l in &lengths {
        h.put(l - min_len, bl);
    }
    h.align();
    for s in &shared {
        h.put(s.len() as u64, bs);
    }
    h.align();
    for s in &shared {
        for id in s {
            h.put(*id, bi);
        }
    }
    h.align();
    // Numerators (0 bits each), content stream offsets and lengths: none.
    let page_table = std::mem::take(&mut h.out);

    // Shared object hint table (F.4.2): one object per group.
    let group_lens: Vec<u64> = p6.iter().chain(&p8).map(|b| b.len() as u64).collect();
    let min_g = *group_lens.iter().min().unwrap_or(&0);
    let max_g = *group_lens.iter().max().unwrap_or(&0);
    let bg = bits_for(max_g - min_g);
    let mut s = Bits::default();
    s.put(part8.first().map_or(0, |id| u64::from(map[id])), 32);
    s.put(o8.first().copied().unwrap_or(0) as u64, 32);
    s.put(part6.len() as u64, 32);
    s.put(group_lens.len() as u64, 32);
    s.put(0, 16); // every group is one object
    s.put(min_g, 32);
    s.put(u64::from(bg), 16);
    for g in &group_lens {
        s.put(g - min_g, bg);
    }
    s.align();
    for _ in &group_lens {
        s.put(0, 1); // no MD5 signatures
    }
    s.align();
    let shared_table = s.out;

    let mut hint_data = page_table;
    let shared_at = hint_data.len();
    hint_data.extend_from_slice(&shared_table);
    // Outline hint table (F.4.6, a generic one).
    let mut outline_key = String::new();
    if let Some(first) = outline.first() {
        let (at, bodies) = if opens_outline {
            (o6[outline_in6], &p6[outline_in6..])
        } else {
            (o9[outline_in9], &p9[outline_in9..])
        };
        let mut g = Bits::default();
        g.put(u64::from(map[first]), 32);
        g.put(at as u64, 32);
        g.put(outline.len() as u64, 32);
        g.put(
            bodies[..outline.len()].iter().map(|b| b.len() as u64).sum(),
            32,
        );
        outline_key = format!("/O {}", hint_data.len());
        hint_data.extend_from_slice(&g.out);
    }
    let mut hint = Vec::new();
    let _ = write!(
        hint,
        "{hint_num} 0 obj\n<</S {shared_at}{outline_key}/Length {}>>\nstream\n",
        hint_data.len()
    );
    hint.extend_from_slice(&hint_data);
    hint.extend_from_slice(b"\nendstream\nendobj\n");
    let hl = hint.len();

    // Real offsets: everything after the hint stream moves by its length.
    let shift = |o: usize| o + hl;
    let main_xref_at = end_objects + hl;
    let mut main = format!("xref\n0 {m}\n").into_bytes();
    let t = main_xref_at + main.len() - 1;
    main.extend_from_slice(b"0000000000 65535 f\r\n");
    for off in o7.iter().flatten().chain(&o8).chain(&o9) {
        let _ = write!(main, "{:010} 00000 n\r\n", shift(*off));
    }
    let first_xref_at = header.len() + lin_len;
    let _ = write!(
        main,
        "trailer\n<</Size {m}>>\nstartxref\n{first_xref_at}\n%%EOF\n"
    );
    let total = main_xref_at + main.len();

    let mut first_offsets = vec![header.len()];
    let mut o4 = header.len() + lin_len + xref1_len;
    for id in &part4 {
        first_offsets.push(o4);
        o4 += body(id).len();
    }
    first_offsets.extend(o6.iter().map(|&o| shift(o)));
    first_offsets.push(hint_at);
    let page1 = map[&pages[0]];
    let lin = lin_dict(total, hint_at, hl, page1, shift(end6), t);
    let xref1 = first_xref(&first_offsets, main_xref_at);
    if lin.len() != lin_len || xref1.len() != xref1_len {
        return Err(fail("linearizing: a fixed-width part changed size"));
    }

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&header);
    out.extend_from_slice(&lin);
    out.extend_from_slice(&xref1);
    out.extend_from_slice(&catalog);
    out.extend_from_slice(&hint);
    for b in p6.iter().chain(p7.iter().flatten()).chain(&p8).chain(&p9) {
        out.extend_from_slice(b);
    }
    out.extend_from_slice(&main);
    debug_assert_eq!(out.len(), total);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_pack_high_bit_first() {
        let mut b = Bits::default();
        b.put(0b101, 3);
        b.align();
        b.put(0xABCD, 16);
        assert_eq!(b.out, vec![0b1010_0000, 0xAB, 0xCD]);
        assert_eq!(bits_for(0), 0);
        assert_eq!(bits_for(1), 1);
        assert_eq!(bits_for(255), 8);
    }

    #[test]
    fn nothing_inherited_stays_above_the_pages() {
        let sheet = crate::PageSize {
            width: 200.0,
            height: 300.0,
        };
        let plain = crate::Document::blank(&[sheet, sheet]).unwrap();
        let mut doc = load(&plain.to_bytes().unwrap()).unwrap();
        // The size stands once, on the node above the pages.
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut size = None;
        for id in &pages {
            size = doc.get_dictionary_mut(*id).unwrap().remove(b"MediaBox");
        }
        let above = doc
            .get_dictionary(pages[0])
            .and_then(|d| d.get(b"Parent"))
            .and_then(Object::as_reference)
            .unwrap();
        let node = doc.get_dictionary_mut(above).unwrap();
        node.set("MediaBox", size.unwrap());
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();

        let done = load(&linearize(&bytes).unwrap()).unwrap();
        for (_, id) in done.get_pages() {
            let page = done.get_dictionary(id).unwrap();
            assert!(page.has(b"MediaBox"));
            let above = page.get(b"Parent").and_then(Object::as_reference).unwrap();
            assert!(!done.get_dictionary(above).unwrap().has(b"MediaBox"));
        }
    }
}
