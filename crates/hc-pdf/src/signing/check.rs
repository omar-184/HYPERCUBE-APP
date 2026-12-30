//! Finding the signatures of a file, and telling whether what they cover is
//! still as it was signed.

use std::collections::HashMap;

use lopdf::{Dictionary, Document, Object, ObjectId};
use sha2::{Digest, Sha256};

use super::asn::{self, Node, OCTETS, SEQ, SET, oid};
use super::cert::{Cert, Hash, KIND};
use crate::Result;
use crate::comments::time;
use crate::forms;
use crate::structure::text_string;

/// What became of the text a signature covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// It is as it was signed.
    Intact,
    /// It was changed, or the signature is not real.
    Changed,
    /// That cannot be told, for this reason.
    Unknown(String),
}

/// What was added to the file behind the text a signature covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Later {
    /// Nothing: it covers the whole file.
    Nothing,
    /// Other signatures; the pages look as they did.
    Signatures,
    /// Something people see: on a page, in a form, or a page.
    Content,
}

/// A signature in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The name of its field.
    pub field: String,
    /// The page it is shown on, from 1 (0 when on none).
    pub page: usize,
    /// Whose certificate it was made with.
    pub name: String,
    /// Who vouches for the certificate.
    pub issuer: String,
    /// Nobody but the signer vouches for the certificate.
    pub own: bool,
    /// When the signer's computer said it was signed, since 1970.
    pub time: Option<i64>,
    /// Why, in the signer's words.
    pub reason: String,
    /// The certificate was out of date, or not yet in use, when it signed.
    pub out_of_date: bool,
    /// It is made in an old way (SHA-1) that can be forged.
    pub weak: bool,
    /// It stands for a time, not for a person.
    pub stamp: bool,
    /// Whether what it covers is as it was.
    pub state: State,
    /// What came to the file since.
    pub later: Later,
}

/// What the signature in a file says, apart from the file.
struct Told {
    cert: Cert,
    time: Option<i64>,
    right: std::result::Result<bool, &'static str>,
    weak: bool,
    stamp: bool,
}

/// All signatures of a file, in the order of the form.
pub fn signatures(bytes: &[u8]) -> Result<Vec<Signature>> {
    if !crate::secure::is_signed(bytes) {
        return Ok(Vec::new());
    }
    let doc = crate::mend::with_streams(bytes)?;
    if doc.is_encrypted() {
        return Err(crate::PdfError::Open(
            "the file has a password; unlock it first".into(),
        ));
    }
    let pages = forms::annotation_pages(&doc);
    let mut out = Vec::new();
    for field in forms::raw_fields(&doc) {
        if field.ft != b"Sig" {
            continue;
        }
        let value = (doc.get_dictionary(field.id).ok())
            .and_then(|d| d.get(b"V").ok())
            .and_then(|v| doc.dereference(v).ok())
            .and_then(|(_, v)| v.as_dict().ok());
        let Some(value) = value else { continue };
        let page = field.widgets.iter().find_map(|w| pages.get(w));
        out.push(one(
            bytes,
            &doc,
            value,
            field.name,
            page.copied().unwrap_or(0),
        ));
    }
    Ok(out)
}

fn one(bytes: &[u8], doc: &Document, value: &Dictionary, field: String, page: usize) -> Signature {
    let get = |key: &[u8]| Some(doc.dereference(value.get(key).ok()?).ok()?.1);
    let text = |key: &[u8]| {
        let bytes = get(key).and_then(|o| o.as_str().ok());
        let text = bytes.map(text_string).unwrap_or_default();
        // In a file with a password it may be in a cipher that is not known.
        let odd = |c: char| c.is_control() && !c.is_whitespace();
        if text.contains(odd) {
            String::new()
        } else {
            text
        }
    };
    let mut made = Signature {
        field,
        page,
        name: text(b"Name"),
        issuer: String::new(),
        own: false,
        time: time::read(&text(b"M")),
        reason: text(b"Reason"),
        out_of_date: false,
        weak: false,
        stamp: false,
        state: State::Changed,
        later: Later::Nothing,
    };
    let range: Vec<usize> = get(b"ByteRange")
        .and_then(|o| o.as_array().ok())
        .map(|a| {
            (a.iter())
                .filter_map(|n| usize::try_from(n.as_i64().ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    let Some((first, hole, last, end)) = parts(bytes, &range) else {
        return made;
    };
    let kind = get(b"SubFilter").and_then(|o| o.as_name().ok());
    if kind == Some(b"adbe.x509.rsa_sha1") {
        made.state = State::Unknown(KIND.into());
        return made;
    }
    let told = match read(&hole, &[first, last]) {
        Ok(told) => told,
        Err(why) => {
            made.state = State::Unknown(why.into());
            return made;
        }
    };
    made.name = told.cert.name.clone();
    made.issuer = told.cert.by.clone();
    made.own = told.cert.own;
    made.time = told.time.or(made.time);
    made.weak = told.weak;
    made.stamp = told.stamp;
    made.out_of_date = (made.time).is_some_and(|t| t < told.cert.from || t > told.cert.until);
    made.state = match told.right {
        Ok(true) => State::Intact,
        Ok(false) => State::Changed,
        Err(why) => State::Unknown(why.into()),
    };
    if !bytes[end..].trim_ascii().is_empty() {
        made.later = later(&bytes[..end], doc);
    }
    made
}

type Parts<'a> = (&'a [u8], Vec<u8>, &'a [u8], usize);

/// The two parts a signature covers, what stands between them, and where the
/// second part ends. Between them may be the signature only: anything else
/// there could be changed without anyone knowing.
fn parts<'a>(bytes: &'a [u8], range: &[usize]) -> Option<Parts<'a>> {
    let [0, hole, after, long] = *range else {
        return None;
    };
    let end = after.checked_add(long)?;
    let (first, last) = (bytes.get(..hole)?, bytes.get(after..end)?);
    let between = bytes.get(hole..after)?.trim_ascii();
    let hex = between.strip_prefix(b"<")?.strip_suffix(b">")?;
    let digits: Option<Vec<u8>> = (hex.iter())
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| Some(char::from(*b).to_digit(16)? as u8))
        .collect();
    let made = digits?
        .chunks(2)
        .map(|c| c[0] << 4 | c.get(1).copied().unwrap_or(0))
        .collect();
    Some((first, made, last, end))
}

const BROKEN: &str = "the signature itself cannot be read";

/// Reads a signature, and checks it against the text it covers.
fn read(made: &[u8], covers: &[&[u8]]) -> std::result::Result<Told, &'static str> {
    let whole = asn::read(made).ok_or(BROKEN)?.0.kids();
    let data = match whole[..] {
        [kind, data] if kind.body == oid::SIGNED_DATA => *data.kids().first().ok_or(BROKEN)?,
        _ => return Err(BROKEN),
    };
    let data = data.kids();
    let content = data.iter().find(|n| n.tag == SEQ).ok_or(BROKEN)?.kids();
    let certs: Vec<Cert> = (data.iter().filter(|n| n.tag == 0xA0))
        .flat_map(Node::kids)
        .filter_map(|n| Cert::read(n.whole))
        .collect();
    let signer = data.last().filter(|n| n.tag == SET).ok_or(BROKEN)?.kids();
    let signer = signer.first().ok_or(BROKEN)?.kids();
    let mut parts = signer.iter().skip(1).peekable();
    let who = parts.next().ok_or(BROKEN)?;
    let hash = parts.next().ok_or(BROKEN)?;
    let said = parts.next_if(|n| n.tag == 0xA0);
    let how = parts.next().ok_or(BROKEN)?;
    let signature = parts.next().ok_or(BROKEN)?.octets();
    let cert = (certs.iter())
        .find(|c| c.is_meant(who))
        .cloned()
        .ok_or("the certificate of the signer is not in the file")?;

    let mut told = Told {
        cert,
        time: None,
        right: Ok(false),
        weak: false,
        stamp: false,
    };
    let hash = match Hash::read(hash) {
        Ok(hash) => hash,
        Err(why) => {
            told.right = Err(why);
            return Ok(told);
        }
    };
    // A certificate that was changed belongs to nobody.
    if told.cert.vouched(&certs) == Some(false) {
        return Ok(told);
    }
    told.weak = hash == Hash::Sha1;
    // The text itself, or a text in between that names the hash of it.
    let inner = content.get(1).and_then(|n| n.kids().first().copied());
    let inner = inner.map(|n| n.octets());
    let covered = match &inner {
        None => hash.of(covers),
        Some(text) => {
            let right = if content.first().is_some_and(|n| n.body == oid::TIME_STAMP) {
                told.stamp = true;
                let (right, time) = stamp(text, covers).ok_or(BROKEN)?;
                told.time = time;
                right
            } else {
                *text == Hash::Sha1.of(covers)
            };
            if !right {
                return Ok(told);
            }
            hash.of(&[text])
        }
    };
    let digest = match said {
        None => covered,
        Some(said) => {
            let all: Vec<Vec<Node>> = said.kids().iter().map(Node::kids).collect();
            let find = |kind: &[u8]| {
                let mut found = all
                    .iter()
                    .filter(|s| s.first().is_some_and(|k| k.body == kind));
                let value = found.next()?.get(1)?.kids().first().copied();
                // Said twice, it says nothing.
                value.filter(|_| found.next().is_none())
            };
            told.time = told.time.or(find(oid::SIGNING_TIME).and_then(|n| n.time()));
            let same = find(oid::MESSAGE_DIGEST)
                .is_some_and(|n| n.tag == OCTETS && n.body == covered.as_slice());
            // The signature may name its certificate, so that nobody can put
            // another one in its place.
            let named = |kind: &[u8], plain: Hash| {
                let one = find(kind)?.kids().first()?.kids().first()?.kids();
                let named = one.iter().find(|n| n.tag == OCTETS)?;
                let hash = match one.first().filter(|n| n.tag == SEQ) {
                    Some(kind) => Hash::read(kind).ok()?,
                    None => plain,
                };
                Some(named.body == hash.of(&[&told.cert.der]))
            };
            let other = named(oid::SIGNING_CERTIFICATE, Hash::Sha256) == Some(false)
                || named(oid::SIGNING_CERTIFICATE_1, Hash::Sha1) == Some(false);
            if !same || other {
                return Ok(told);
            }
            // Signed as a set, whatever it is written as.
            let mut said = said.whole.to_vec();
            said[0] = SET;
            hash.of(&[&said])
        }
    };
    told.right = told.cert.made(how, hash, &digest, &signature);
    Ok(told)
}

/// Whether a stamp of the time is one for this text, and the time.
fn stamp(text: &[u8], covers: &[&[u8]]) -> Option<(bool, Option<i64>)> {
    let parts = asn::read(text)?.0.kids();
    let meant = parts.get(2)?.kids();
    let hash = Hash::read(meant.first()?).ok()?;
    let right = meant.get(1)?.body == hash.of(covers);
    let time = parts.iter().find(|n| n.tag == 0x18).and_then(Node::time);
    Some((right, time))
}

/// What came to a file since it was signed.
fn later(signed: &[u8], now: &Document) -> Later {
    let Ok(was) = crate::mend::with_streams(signed) else {
        return Later::Content;
    };
    if Seen::of(now).same_since(&Seen::of(&was)) {
        Later::Signatures
    } else {
        Later::Content
    }
}

type Mark = [u8; 32];

/// What people see of a file, boiled down.
struct Seen {
    whole: Vec<Mark>,
    /// What lies on each page: whether it is a place for a signature.
    on: Vec<Vec<(Mark, bool)>>,
}

impl Seen {
    fn of(doc: &Document) -> Seen {
        let mut marker = Marker {
            doc,
            known: HashMap::new(),
        };
        let mut whole = Vec::new();
        let mut on = Vec::new();
        if let Ok(catalog) = doc.catalog() {
            // Where programs note signatures, and what no reader shows.
            const LEFT: [&[u8]; 8] = [
                b"AcroForm",
                b"DSS",
                b"Extensions",
                b"Metadata",
                b"Pages",
                b"Perms",
                b"StructTreeRoot",
                b"Version",
            ];
            whole.push(marker.dict(catalog, &LEFT, 0));
        }
        for id in doc.get_pages().into_values() {
            let Ok(page) = doc.get_dictionary(id) else {
                continue;
            };
            whole.push(marker.dict(page, &[b"Annots", b"StructParents", b"Metadata"], 0));
            for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
                if let Some(o) = forms::inherited(doc, id, key) {
                    whole.push(marker.mark(o, 0));
                }
            }
            let list = page.get(b"Annots").and_then(|a| doc.dereference(a));
            let list = list.and_then(|(_, a)| a.as_array());
            on.push(
                (list.into_iter().flatten())
                    .filter_map(|o| {
                        let dict = doc.dereference(o).ok()?.1.as_dict().ok()?;
                        let mark = marker.dict(dict, &[b"Ff", b"StructParent"], 1);
                        Some((mark, is_place(doc, dict)))
                    })
                    .collect(),
            );
        }
        for field in forms::raw_fields(doc) {
            if field.ft != b"Sig" {
                let value = forms::inherited(doc, field.id, b"V").map(|v| marker.mark(v, 0));
                whole.push(hash(&[field.name.as_bytes(), &value.unwrap_or_default()]));
            }
        }
        Seen { whole, on }
    }

    fn same_since(&self, was: &Seen) -> bool {
        self.whole == was.whole
            && self.on.len() == was.on.len()
            && self.on.iter().zip(&was.on).all(|(now, was)| {
                let lacks = |a: &[(Mark, bool)], b: &[(Mark, bool)]| {
                    a.iter().any(|x| !x.1 && !b.contains(x))
                };
                !lacks(now, was) && !lacks(was, now)
            })
    }
}

/// Whether something on a page is a signature, or an empty place for one.
/// An empty place that shows something counts as something else.
fn is_place(doc: &Document, dict: &Dictionary) -> bool {
    let up = |key: &[u8]| {
        let mut dict = dict;
        for _ in 0..32 {
            if let Ok(v) = dict.get(key) {
                return Some(doc.dereference(v).ok()?.1);
            }
            dict = doc
                .dereference(dict.get(b"Parent").ok()?)
                .ok()?
                .1
                .as_dict()
                .ok()?;
        }
        None
    };
    up(b"FT").and_then(|o| o.as_name().ok()) == Some(b"Sig")
        && (!dict.has(b"AP") || up(b"V").is_some_and(|v| v.as_dict().is_ok()))
}

fn hash(parts: &[&[u8]]) -> Mark {
    let mut all = Sha256::new();
    for part in parts {
        all.update((part.len() as u64).to_be_bytes());
        all.update(part);
    }
    all.finalize().into()
}

struct Marker<'a> {
    doc: &'a Document,
    known: HashMap<ObjectId, Mark>,
}

impl Marker<'_> {
    fn dict(&mut self, dict: &Dictionary, left: &[&[u8]], depth: usize) -> Mark {
        // The way up leads to everything else.
        const UP: [&[u8]; 4] = [b"Parent", b"P", b"Prev", b"Length"];
        let mut keys: Vec<&Vec<u8>> = (dict.iter().map(|(k, _)| k))
            .filter(|k| !left.contains(&k.as_slice()) && !UP.contains(&k.as_slice()))
            .collect();
        keys.sort();
        let mut all = Vec::new();
        for key in keys {
            all.push(hash(&[key]));
            all.push(
                dict.get(key)
                    .map(|o| self.mark(o, depth + 1))
                    .unwrap_or_default(),
            );
        }
        hash(&[b"dict", &all.concat()])
    }

    fn mark(&mut self, object: &Object, depth: usize) -> Mark {
        match object {
            Object::Reference(id) => {
                if let Some(mark) = self.known.get(id) {
                    return *mark;
                }
                let name = hash(&[b"part", &id.0.to_be_bytes()]);
                // One that leads back to itself is known by its number.
                self.known.insert(*id, name);
                let Ok(there) = self.doc.get_object(*id) else {
                    return hash(&[b"none"]);
                };
                let kind = there.as_dict().ok().and_then(|d| d.get(b"Type").ok());
                let kind = kind.and_then(|k| k.as_name().ok());
                let page = matches!(kind, Some(b"Page" | b"Pages" | b"Catalog"));
                if page || depth > 150 {
                    return name;
                }
                let mark = self.mark(there, depth + 1);
                self.known.insert(*id, mark);
                mark
            }
            Object::Array(list) => {
                let all: Vec<Mark> = list.iter().map(|o| self.mark(o, depth + 1)).collect();
                hash(&[b"list", &all.concat()])
            }
            Object::Dictionary(d) => self.dict(d, &[], depth),
            Object::Stream(s) => {
                let dict = self.dict(&s.dict, &[], depth);
                hash(&[b"stream", &dict, &s.content])
            }
            Object::String(text, _) => hash(&[b"text", text]),
            Object::Name(name) => hash(&[b"name", name]),
            Object::Null => hash(&[b"none"]),
            other => hash(&[b"value", format!("{other:?}").as_bytes()]),
        }
    }
}
