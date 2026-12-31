//! Putting a signature into a file.

use std::collections::BTreeMap;
use std::io::Write;

use lopdf::{Dictionary, Object, ObjectId, Stream, dictionary};
use sha2::{Digest, Sha256};

use super::asn::{self, OCTETS, OID, SEQ, SET, oid};
use super::{Identity, refuse};
use crate::comments::{letters, time};
use crate::forms;
use crate::markup::Area;
use crate::structure::{fail, load, write};
use crate::{PdfError, Result};

/// Where the signature is shown.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// In a new box on a page.
    Area(Area),
    /// In the signature field with this name.
    Field(String),
}

/// What to sign with, where, and what is told about it.
#[derive(Debug, Clone)]
pub struct Order<'a> {
    /// Where it is shown.
    pub place: Place,
    /// Why it is signed; may be empty.
    pub reason: &'a str,
    /// What is written in the box, a line each: the first one is large.
    pub shown: &'a [String],
    /// Now, in seconds since 1970.
    pub now: i64,
}

/// Signs a file. A file with signatures keeps them: everything new goes
/// behind what is there.
pub fn sign(bytes: &[u8], who: &Identity, order: &Order) -> Result<Vec<u8>> {
    if who.until() < order.now {
        return Err(refuse("the certificate is out of date; use another one"));
    }
    let given = load(bytes)?;
    if given.encryption_state.is_some() {
        return Err(refuse("the file has a password; unlock it first"));
    }
    let signed = !super::signatures(bytes)?.is_empty();
    let base = if signed {
        bytes.to_vec()
    } else {
        write(&mut { given })?
    };
    let was = crate::mend::with_streams(&base)?;
    if signed && closed(&was) {
        return Err(refuse(
            "whoever signed this file first allowed nothing to be added to it",
        ));
    }
    let mut doc = was.clone();
    let id = doc.new_object_id();
    // Named now, written last: the engine does not know it.
    let (field, widget) = place(&mut doc, &order.place)?;
    doc.get_dictionary_mut(field)
        .map_err(fail)?
        .set("V", Object::Reference(id));
    let look = look(&mut doc, widget, order.shown)?;
    let shown = doc.get_dictionary_mut(widget).map_err(fail)?;
    shown.set("AP", dictionary! { "N" => look });
    // Printed, and not to be moved.
    shown.set("F", 132);
    let form = forms::acro_form_id(&mut doc)?;
    doc.get_dictionary_mut(form)
        .map_err(fail)?
        .set("SigFlags", 3);

    let changed: BTreeMap<ObjectId, &Object> = (doc.objects.iter())
        .filter(|(id, o)| was.objects.get(id) != Some(o))
        .map(|(id, o)| (*id, o))
        .collect();
    let mut out = base;
    let mut places = BTreeMap::new();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let from = start(&out)?;
    for (id, object) in changed {
        places.insert(id, out.len() - from.base);
        writeln!(out, "{} {} obj", id.0, id.1).map_err(io)?;
        object_text(&mut out, object);
        out.extend_from_slice(b"\nendobj\n");
    }
    // The signature: room is left for what is known only at the end.
    places.insert(id, out.len() - from.base);
    write!(
        out,
        "{} 0 obj\n<</Type/Sig/Filter/Adobe.PPKLite/SubFilter/adbe.pkcs7.detached/M({})/Name ",
        id.0,
        time::write(order.now)
    )
    .map_err(io)?;
    object_text(&mut out, &forms::pdf_text(who.name()));
    if !order.reason.trim().is_empty() {
        out.extend_from_slice(b"/Reason ");
        object_text(&mut out, &forms::pdf_text(order.reason.trim()));
    }
    out.extend_from_slice(b"/ByteRange [");
    let range = out.len();
    const RANGE: usize = 48;
    out.extend_from_slice(&[b' '; RANGE]);
    out.extend_from_slice(b"]/Contents ");
    let hole = out.len();
    let room = 2 * container(who, &[0; 32], order.now)?.len() + 64;
    out.push(b'<');
    out.resize(out.len() + room, b'0');
    out.push(b'>');
    let after = out.len();
    out.extend_from_slice(b">>\nendobj\n");
    list(&mut out, &doc, places, &from)?;

    let covers = format!("0 {hole} {after} {}", out.len() - after);
    if covers.len() > RANGE {
        return Err(refuse("the file is too large to sign"));
    }
    out[range..range + covers.len()].copy_from_slice(covers.as_bytes());
    let digest = Sha256::new()
        .chain_update(&out[..hole])
        .chain_update(&out[after..])
        .finalize();
    let made = container(who, &digest, order.now)?;
    let hex: String = made.iter().map(|b| format!("{b:02x}")).collect();
    if hex.len() > room {
        return Err(refuse("the key could not sign"));
    }
    out[hole + 1..hole + 1 + hex.len()].copy_from_slice(hex.as_bytes());
    // Read back what was made, before anyone relies on it.
    let good = (super::signatures(&out)?.iter())
        .any(|s| s.state == super::State::Intact && s.later == super::Later::Nothing);
    if !good {
        return Err(refuse(
            "the signature did not turn out right; nothing was signed",
        ));
    }
    Ok(out)
}

fn io(e: std::io::Error) -> PdfError {
    refuse(e.to_string())
}

/// Writes an object the way a file holds it.
fn object_text(out: &mut Vec<u8>, object: &Object) {
    let hex = |out: &mut Vec<u8>, text: &[u8]| {
        out.push(b'<');
        out.extend(text.iter().flat_map(|b| format!("{b:02X}").into_bytes()));
        out.push(b'>');
    };
    let name = |out: &mut Vec<u8>, name: &[u8]| {
        out.push(b'/');
        for b in name {
            if b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(b) {
                out.push(*b);
            } else {
                out.extend(format!("#{b:02X}").into_bytes());
            }
        }
    };
    let dict = |out: &mut Vec<u8>, dict: &Dictionary| {
        out.extend_from_slice(b"<<");
        for (key, value) in dict.iter() {
            name(out, key);
            out.push(b' ');
            object_text(out, value);
        }
        out.extend_from_slice(b">>");
    };
    match object {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(yes) => out.extend(yes.to_string().into_bytes()),
        Object::Integer(n) => out.extend(n.to_string().into_bytes()),
        Object::Real(n) => out.extend(n.to_string().into_bytes()),
        Object::Name(n) => name(out, n),
        // Written by its bytes, nothing in a text needs care.
        Object::String(text, _) => hex(out, text),
        Object::Array(list) => {
            out.push(b'[');
            for (n, o) in list.iter().enumerate() {
                if n > 0 {
                    out.push(b' ');
                }
                object_text(out, o);
            }
            out.push(b']');
        }
        Object::Dictionary(d) => dict(out, d),
        Object::Stream(s) => {
            let mut head = s.dict.clone();
            head.set("Length", s.content.len() as i64);
            dict(out, &head);
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&s.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => out.extend(format!("{} {} R", id.0, id.1).into_bytes()),
    }
}

/// Whether the first signature forbids every change.
fn closed(doc: &lopdf::Document) -> bool {
    let get = |d: &Dictionary, key: &[u8]| -> Option<Object> {
        Some(doc.dereference(d.get(key).ok()?).ok()?.1.clone())
    };
    let level = || {
        let perms = get(doc.catalog().ok()?, b"Perms")?;
        let first = get(perms.as_dict().ok()?, b"DocMDP")?;
        let list = get(first.as_dict().ok()?, b"Reference")?;
        let one = doc.dereference(list.as_array().ok()?.first()?).ok()?.1;
        let rules = get(one.as_dict().ok()?, b"TransformParams")?;
        get(rules.as_dict().ok()?, b"P")?.as_i64().ok()
    };
    level() == Some(1)
}

/// The field to sign in and its box on the page, made if need be.
fn place(doc: &mut lopdf::Document, place: &Place) -> Result<(ObjectId, ObjectId)> {
    let fields = forms::raw_fields(doc);
    let area = match place {
        Place::Field(name) => {
            let field = fields
                .iter()
                .find(|f| f.name == *name && f.ft == b"Sig")
                .ok_or_else(|| refuse(format!("there is no signature field named `{name}`")))?;
            let has = |id: ObjectId| {
                let value = doc.get_dictionary(id).ok().and_then(|d| d.get(b"V").ok());
                value.is_some_and(|v| doc.dereference(v).is_ok_and(|(_, o)| !o.is_null()))
            };
            if has(field.id) {
                return Err(refuse(format!("the field `{name}` is signed already")));
            }
            let widget = *field
                .widgets
                .first()
                .ok_or_else(|| refuse(format!("the field `{name}` is on no page")))?;
            return Ok((field.id, widget));
        }
        Place::Area(area) => area,
    };
    let pages = doc.get_pages();
    let page = *pages.get(&(area.page as u32)).ok_or(PdfError::NoSuchPage {
        page: area.page,
        pages: pages.len(),
    })?;
    let area = area
        .clipped()
        .ok_or_else(|| refuse("the area is off the page"))?;
    let rect = forms::page_frame(doc, page)?.corners(&area);
    let name = (1..)
        .map(|n| format!("Signature{n}"))
        .find(|n| fields.iter().all(|f| f.name != *n))
        .unwrap_or_default();
    let id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Sig",
        "T" => forms::pdf_text(&name),
        "Rect" => forms::numbers(&rect),
        "P" => page,
    });
    let form = forms::acro_form_id(doc)?;
    forms::into_form(doc, form, id)?;
    forms::onto_page(doc, page, id)?;
    Ok((id, id))
}

/// The drawing of a signature: its lines as large as the box allows.
fn look(doc: &mut lopdf::Document, widget: ObjectId, shown: &[String]) -> Result<ObjectId> {
    let dict = doc.get_dictionary(widget).map_err(fail)?;
    let page = dict.get(b"P").and_then(Object::as_reference).ok();
    let rect: Vec<f64> = (dict.get(b"Rect").and_then(|r| doc.dereference(r)))
        .and_then(|(_, r)| r.as_array())
        .map(|a| a.iter().filter_map(|n| n.as_float().ok()).map(f64::from))
        .map(Iterator::collect)
        .unwrap_or_default();
    let (w, h) = match rect[..] {
        [l, b, r, t] => ((r - l).abs(), (t - b).abs()),
        _ => (0.0, 0.0),
    };
    let page = page.or_else(|| {
        let number = *forms::annotation_pages(doc).get(&widget)?;
        doc.get_pages().get(&(number as u32)).copied()
    });
    let turn = match page {
        Some(page) => forms::page_frame(doc, page)?.turn(),
        None => 0,
    };
    let (w, h) = if turn % 180 == 0 { (w, h) } else { (h, w) };
    let ops = drawing(shown, w, h);
    let (cos, sin) = match turn {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    };
    let font = |name: &str| {
        dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => name,
            "Encoding" => "WinAnsiEncoding",
        }
    };
    let numbers = |v: &[f64]| Object::Array(v.iter().map(|n| Object::Real(*n as f32)).collect());
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "BBox" => numbers(&[0.0, 0.0, w, h]),
        "Matrix" => numbers(&[cos, sin, -sin, cos, 0.0, 0.0]),
        "Resources" => dictionary! {
            "Font" => dictionary! { "Hv" => font("Helvetica"), "Hb" => font("Helvetica-Bold") },
        },
    };
    Ok(doc.add_object(Stream::new(dict, ops.into_bytes())))
}

fn drawing(shown: &[String], w: f64, h: f64) -> String {
    const GAP: f64 = 1.25;
    let pad = (h * 0.08).min(w * 0.04).clamp(1.0, 8.0);
    let (room, tall) = (w - 2.0 * pad, h - 2.0 * pad);
    let mut out = format!(
        "0.1 0.2 0.45 RG 0.6 w 0.3 0.3 {:.2} {:.2} re S\n",
        w - 0.6,
        h - 0.6
    );
    if room <= 2.0 || tall <= 2.0 {
        return out;
    }
    // The first line stands out; all shrink together until they fit.
    let large = |n: usize| if n == 0 { 1.5 } else { 1.0 };
    let laid = |size: f64| -> Vec<(letters::Line, f64, bool)> {
        (shown.iter().enumerate())
            .filter(|(_, text)| !text.trim().is_empty())
            .flat_map(|(n, text)| {
                let size = size * large(n);
                letters::lines(text, room / size, n == 0)
                    .into_iter()
                    .map(move |line| (line, size, n == 0))
            })
            .collect()
    };
    let high = |lines: &[(letters::Line, f64, bool)]| -> f64 {
        lines.iter().map(|(_, size, _)| size * GAP).sum()
    };
    let mut size = (tall / 3.0).min(12.0);
    let mut lines = laid(size);
    while size > 2.0 && high(&lines) > tall {
        size *= 0.92;
        lines = laid(size);
    }
    // Counted down from the top.
    out.push_str(&format!("1 0 0 -1 0 {h:.2} cm 0.1 0.15 0.3 rg\n"));
    let mut y = pad + (tall - high(&lines)).max(0.0) / 2.0;
    for (line, size, bold) in &lines {
        let x = if line.rtl {
            w - pad - line.width * size
        } else {
            pad
        };
        letters::draw(line, &mut out, (x, y + size), *size, *bold);
        y += size * GAP;
    }
    out
}

/// The signature itself, with the certificates and the time.
fn container(who: &Identity, digest: &[u8], now: i64) -> Result<Vec<u8>> {
    let own = who
        .certs
        .first()
        .ok_or_else(|| refuse("the file has no certificate for its key"))?;
    let said =
        |kind: &[u8], value: &[u8]| asn::list(SEQ, &[&asn::put(OID, kind), &asn::put(SET, value)]);
    let hash = Sha256::digest(&own.der);
    let cert = asn::list(SEQ, &[&asn::put(OCTETS, &hash)]);
    let mut said = [
        said(oid::CONTENT_TYPE, &asn::put(OID, oid::DATA)),
        said(oid::SIGNING_TIME, &asn::time(now)),
        said(oid::MESSAGE_DIGEST, &asn::put(OCTETS, digest)),
        said(
            oid::SIGNING_CERTIFICATE,
            &asn::put(SEQ, &asn::put(SEQ, &cert)),
        ),
    ];
    // A set is written in the order of its bytes.
    said.sort();
    let said = said.concat();
    let signature = who.sign(&Sha256::digest(asn::put(SET, &said)))?;
    let sha256 = asn::list(SEQ, &[&asn::put(OID, oid::SHA256), &asn::put(0x05, &[])]);
    let one = [1u8];
    let signer = asn::list(
        SEQ,
        &[
            &asn::put(asn::INTEGER, &one),
            &own.id(),
            &sha256,
            &asn::put(0xA0, &said),
            &who.method(),
            &asn::put(OCTETS, &signature),
        ],
    );
    let mut certs: Vec<&[u8]> = who.certs.iter().map(|c| c.der.as_slice()).collect();
    certs.sort();
    let data = asn::list(
        SEQ,
        &[
            &asn::put(asn::INTEGER, &one),
            &asn::put(SET, &sha256),
            &asn::put(SEQ, &asn::put(OID, oid::DATA)),
            &asn::list(0xA0, &certs),
            &asn::put(SET, &signer),
        ],
    );
    Ok(asn::list(
        SEQ,
        &[&asn::put(OID, oid::SIGNED_DATA), &asn::put(0xA0, &data)],
    ))
}

/// Where the last list of a file's parts is.
struct Start {
    /// What the places in the file count from.
    base: usize,
    at: usize,
    /// The list is written as a table, not as a stream.
    table: bool,
}

fn start(bytes: &[u8]) -> Result<Start> {
    const WORD: &[u8] = b"startxref";
    let lost = || refuse("the file is damaged; save a copy of it and sign that");
    let word = (bytes.windows(WORD.len()))
        .rposition(|w| w == WORD)
        .ok_or_else(lost)?;
    let digits: String = (bytes[word + WORD.len()..].iter())
        .map(|b| char::from(*b))
        .skip_while(|c| c.is_ascii_whitespace())
        .take_while(char::is_ascii_digit)
        .collect();
    let at: usize = digits.parse().map_err(|_| lost())?;
    // Some files have something in front of their beginning.
    let head = bytes.windows(5).position(|w| w == b"%PDF-").unwrap_or(0);
    [0, head]
        .into_iter()
        .find_map(|base| {
            let there = bytes.get(at + base..)?;
            let table = there.trim_ascii_start().starts_with(b"xref");
            let stream = there.trim_ascii_start().first()?.is_ascii_digit();
            (table || stream).then_some(Start { base, at, table })
        })
        .ok_or_else(lost)
}

/// Writes the list of the parts that are new, which names the one before.
fn list(
    out: &mut Vec<u8>,
    doc: &lopdf::Document,
    mut places: BTreeMap<ObjectId, usize>,
    from: &Start,
) -> Result<()> {
    let at = out.len() - from.base;
    let mut size = doc
        .max_id
        .max(places.keys().map(|k| k.0).max().unwrap_or(0))
        + 1;
    let own = (size, 0);
    if !from.table {
        size += 1;
        places.insert(own, at);
    }
    let mut trailer = dictionary! {
        "Size" => i64::from(size),
        "Prev" => from.at as i64,
    };
    for key in ["Root", "Info", "ID"] {
        if let Ok(value) = doc.trailer.get(key.as_bytes()) {
            trailer.set(key, value.clone());
        }
    }
    // Numbers that follow each other stand together.
    let mut runs: Vec<Vec<(ObjectId, usize)>> = Vec::new();
    for (id, place) in places {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|(last, _)| last.0 + 1 == id.0) => {
                run.push((id, place));
            }
            _ => runs.push(vec![(id, place)]),
        }
    }
    if from.table {
        // Strict readers want the list to begin at nothing.
        out.extend_from_slice(b"xref\n0 1\n0000000000 65535 f \n");
        for run in &runs {
            writeln!(out, "{} {}", run[0].0.0, run.len()).map_err(io)?;
            for (id, place) in run {
                writeln!(out, "{place:010} {:05} n ", id.1).map_err(io)?;
            }
        }
        out.extend_from_slice(b"trailer\n");
        object_text(out, &Object::Dictionary(trailer));
    } else {
        let mut rows = Vec::new();
        let mut index = Vec::new();
        for run in &runs {
            index.push(Object::Integer(i64::from(run[0].0.0)));
            index.push(Object::Integer(run.len() as i64));
            for (id, place) in run {
                rows.push(1);
                rows.extend_from_slice(&(*place as u64).to_be_bytes());
                rows.extend_from_slice(&id.1.to_be_bytes());
            }
        }
        trailer.set("Type", "XRef");
        trailer.set("W", vec![1.into(), 8.into(), 2.into()]);
        trailer.set("Index", index);
        writeln!(out, "{} 0 obj", own.0).map_err(io)?;
        let stream = Object::Stream(Stream::new(trailer, rows));
        object_text(out, &stream);
        out.extend_from_slice(b"\nendobj");
    }
    write!(out, "\nstartxref\n{at}\n%%EOF\n").map_err(io)
}
