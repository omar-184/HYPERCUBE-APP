//! Form fields: listing a file's fields, filling them in, and adding new
//! text boxes, check boxes and dropdown lists.
//!
//! This works on the file's bytes with lopdf: PDFium can read fields but
//! cannot create them. Filled-in text is drawn by the reader (the file asks
//! for new appearances), so it shows in any language the reader's fonts
//! cover; check boxes carry their own drawing.

use std::collections::HashMap;

use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat};

use crate::markup::{Area, Frame};
use crate::structure::{fail, load, text_string, write};

fn refuse(why: impl Into<String>) -> PdfError {
    PdfError::Invalid(why.into())
}
use crate::{PdfError, Result};

/// What kind of field it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Typed text.
    Text,
    /// A check box: yes or no.
    Check,
    /// One choice out of a group of round buttons.
    Radio,
    /// A dropdown or list of choices.
    Choice,
    /// A push button or signature field (listed, not filled).
    Other,
}

impl FieldKind {
    /// Short English name, as `hc pdf form` prints it.
    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Check => "check",
            FieldKind::Radio => "radio",
            FieldKind::Choice => "choice",
            FieldKind::Other => "other",
        }
    }
}

/// A field found in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Full name ("parent.child").
    pub name: String,
    /// Its kind.
    pub kind: FieldKind,
    /// Current value: the text, "yes"/"no" for a check box, the chosen
    /// option for round buttons and choices ("" when none).
    pub value: String,
    /// The options of round buttons and choices.
    pub options: Vec<String>,
    /// Page of its first box, from 1 (0 when not placed on a page).
    pub page: usize,
    /// Whether the file marks it as not to be changed.
    pub read_only: bool,
}

const READ_ONLY: i64 = 1;
const MULTILINE: i64 = 1 << 12;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDITABLE: i64 = 1 << 18;

/// A field as found while walking the tree.
struct Raw {
    id: ObjectId,
    name: String,
    ft: Vec<u8>,
    ff: i64,
    widgets: Vec<ObjectId>,
}

fn dict_of(doc: &lopdf::Document, id: ObjectId) -> Option<&Dictionary> {
    doc.get_object(id).ok()?.as_dict().ok()
}

fn deref<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> &'a Object {
    doc.dereference(obj).map(|(_, o)| o).unwrap_or(obj)
}

fn collect(
    doc: &lopdf::Document,
    id: ObjectId,
    parent: &str,
    ft: &[u8],
    ff: i64,
    out: &mut Vec<Raw>,
    depth: u8,
) {
    let Some(dict) = dict_of(doc, id) else { return };
    if depth > 32 {
        return;
    }
    let own = dict
        .get(b"T")
        .ok()
        .and_then(|t| deref(doc, t).as_str().ok())
        .map(text_string);
    let name = match (&own, parent.is_empty()) {
        (Some(t), true) => t.clone(),
        (Some(t), false) => format!("{parent}.{t}"),
        (None, _) => parent.to_string(),
    };
    let ft = dict
        .get(b"FT")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(<[u8]>::to_vec)
        .unwrap_or_else(|| ft.to_vec());
    let ff = dict
        .get(b"Ff")
        .ok()
        .and_then(|o| deref(doc, o).as_i64().ok())
        .unwrap_or(ff);
    let kids: Vec<ObjectId> = dict
        .get(b"Kids")
        .ok()
        .and_then(|k| deref(doc, k).as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default();
    let mut widgets = Vec::new();
    for kid in kids {
        match dict_of(doc, kid) {
            Some(k) if k.has(b"T") => collect(doc, kid, &name, &ft, ff, out, depth + 1),
            Some(_) => widgets.push(kid),
            None => {}
        }
    }
    if widgets.is_empty() && !dict.has(b"Kids") {
        widgets.push(id);
    }
    if !widgets.is_empty() {
        out.push(Raw {
            id,
            name,
            ft,
            ff,
            widgets,
        });
    }
}

fn raw_fields(doc: &lopdf::Document) -> Vec<Raw> {
    let mut out = Vec::new();
    let Some(form) = acro_form(doc) else {
        return out;
    };
    let roots: Vec<ObjectId> = form
        .get(b"Fields")
        .ok()
        .and_then(|f| deref(doc, f).as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default();
    for id in roots {
        collect(doc, id, "", b"", 0, &mut out, 0);
    }
    out
}

fn acro_form(doc: &lopdf::Document) -> Option<&Dictionary> {
    let catalog = doc.catalog().ok()?;
    deref(doc, catalog.get(b"AcroForm").ok()?).as_dict().ok()
}

/// Which page each annotation sits on.
fn annotation_pages(doc: &lopdf::Document) -> HashMap<ObjectId, usize> {
    let mut map = HashMap::new();
    for (number, page_id) in doc.get_pages() {
        let Some(page) = dict_of(doc, page_id) else {
            continue;
        };
        if let Some(annots) = page
            .get(b"Annots")
            .ok()
            .and_then(|a| deref(doc, a).as_array().ok())
        {
            for a in annots {
                if let Ok(id) = a.as_reference() {
                    map.insert(id, number as usize);
                }
            }
        }
    }
    map
}

/// The "on" name of a check box or round button box ("Yes", "Choice1", ...).
fn on_state(doc: &lopdf::Document, widget: ObjectId) -> Option<Vec<u8>> {
    let w = dict_of(doc, widget)?;
    let ap = deref(doc, w.get(b"AP").ok()?).as_dict().ok()?;
    let normal = deref(doc, ap.get(b"N").ok()?).as_dict().ok()?;
    normal
        .iter()
        .map(|(k, _)| k)
        .find(|k| k.as_slice() != b"Off")
        .cloned()
}

fn name_text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

fn choice_options(doc: &lopdf::Document, field: &Dictionary) -> Vec<(String, String)> {
    let Some(opt) = field
        .get(b"Opt")
        .ok()
        .and_then(|o| deref(doc, o).as_array().ok())
    else {
        return Vec::new();
    };
    opt.iter()
        .filter_map(|o| match deref(doc, o) {
            Object::String(s, _) => {
                let t = text_string(s);
                Some((t.clone(), t))
            }
            Object::Array(pair) if pair.len() >= 2 => {
                let export = deref(doc, &pair[0]).as_str().ok().map(text_string)?;
                let shown = deref(doc, &pair[1]).as_str().ok().map(text_string)?;
                Some((export, shown))
            }
            _ => None,
        })
        .collect()
}

fn value_of(doc: &lopdf::Document, field: &Dictionary) -> Option<Object> {
    field.get(b"V").ok().map(|v| deref(doc, v).clone())
}

fn kind_of(raw: &Raw) -> FieldKind {
    match raw.ft.as_slice() {
        b"Tx" => FieldKind::Text,
        b"Ch" => FieldKind::Choice,
        b"Btn" if raw.ff & PUSH_BUTTON != 0 => FieldKind::Other,
        b"Btn" if raw.ff & RADIO != 0 => FieldKind::Radio,
        b"Btn" => FieldKind::Check,
        _ => FieldKind::Other,
    }
}

/// Lists the file's form fields, in the file's order.
pub fn fields(bytes: &[u8]) -> Result<Vec<Field>> {
    let doc = load(bytes)?;
    Ok(list(&doc))
}

fn list(doc: &lopdf::Document) -> Vec<Field> {
    let pages = annotation_pages(doc);
    raw_fields(doc)
        .into_iter()
        .filter_map(|raw| {
            let dict = dict_of(doc, raw.id)?;
            let kind = kind_of(&raw);
            let v = value_of(doc, dict);
            let (value, options) = match kind {
                FieldKind::Text => (
                    v.and_then(|v| v.as_str().ok().map(text_string))
                        .unwrap_or_default(),
                    Vec::new(),
                ),
                FieldKind::Check => {
                    let on = v
                        .as_ref()
                        .and_then(|v| v.as_name().ok())
                        .is_some_and(|n| n != b"Off");
                    (if on { "yes" } else { "no" }.to_string(), Vec::new())
                }
                FieldKind::Radio => {
                    let chosen = v
                        .as_ref()
                        .and_then(|v| v.as_name().ok())
                        .filter(|n| *n != b"Off")
                        .map(name_text)
                        .unwrap_or_default();
                    let mut options: Vec<String> = raw
                        .widgets
                        .iter()
                        .filter_map(|w| on_state(doc, *w))
                        .map(|n| name_text(&n))
                        .collect();
                    options.dedup();
                    (chosen, options)
                }
                FieldKind::Choice => {
                    let options = choice_options(doc, dict);
                    let value = match v {
                        Some(Object::String(s, _)) => text_string(&s),
                        Some(Object::Array(a)) => a
                            .first()
                            .and_then(|o| o.as_str().ok())
                            .map(text_string)
                            .unwrap_or_default(),
                        _ => String::new(),
                    };
                    let shown = options
                        .iter()
                        .find(|(e, _)| *e == value)
                        .map(|(_, s)| s.clone())
                        .unwrap_or(value);
                    (shown, options.into_iter().map(|(_, s)| s).collect())
                }
                FieldKind::Other => (String::new(), Vec::new()),
            };
            Some(Field {
                page: raw
                    .widgets
                    .iter()
                    .find_map(|w| pages.get(w).copied())
                    .unwrap_or(0),
                name: raw.name,
                kind,
                value,
                options,
                read_only: raw.ff & READ_ONLY != 0,
            })
        })
        .collect()
}

/// A text string the way PDF stores it: plain bytes for printable ASCII,
/// UTF-16 with a byte-order mark for anything else (Arabic included).
pub(crate) fn pdf_text(s: &str) -> Object {
    if s.chars().all(|c| (' '..='~').contains(&c)) {
        Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in s.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, StringFormat::Hexadecimal)
    }
}

fn yes_no(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "yes" | "y" | "true" | "1" | "on" | "x" | "✓" | "نعم" => Some(true),
        "no" | "n" | "false" | "0" | "off" | "" | "لا" => Some(false),
        _ => None,
    }
}

/// Asks readers to redraw field text from the values (so typed text in
/// any language shows), and drops an XFA form, which would otherwise hide
/// the values in readers that prefer it.
fn needs_appearances(doc: &mut lopdf::Document) -> Result<()> {
    let id = acro_form_id(doc)?;
    let form = doc
        .get_object_mut(id)
        .and_then(Object::as_dict_mut)
        .map_err(fail)?;
    form.set("NeedAppearances", Object::Boolean(true));
    form.remove(b"XFA");
    Ok(())
}

/// Fills in fields by full name. Check boxes take yes/no (also نعم/لا);
/// round buttons and choices take one of their options. Returns the new
/// file; names or values that do not fit are refused with a message.
pub fn fill(bytes: &[u8], values: &[(String, String)]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let raws = raw_fields(&doc);
    let mut changes: Vec<(ObjectId, &'static [u8], Object)> = Vec::new();
    for (name, value) in values {
        let raw = raws
            .iter()
            .find(|r| r.name == *name)
            .ok_or_else(|| refuse(format!("the form has no field named `{name}`")))?;
        if raw.ff & READ_ONLY != 0 {
            return Err(refuse(format!("`{name}` is read-only")));
        }
        match kind_of(raw) {
            FieldKind::Text => changes.push((raw.id, b"V", pdf_text(value))),
            FieldKind::Check => {
                let on = yes_no(value)
                    .ok_or_else(|| refuse(format!("`{name}` is a check box: use yes or no")))?;
                let mut state = b"Off".to_vec();
                for w in &raw.widgets {
                    let s = if on {
                        on_state(&doc, *w).unwrap_or_else(|| b"Yes".to_vec())
                    } else {
                        b"Off".to_vec()
                    };
                    changes.push((*w, b"AS", Object::Name(s.clone())));
                    state = s;
                }
                changes.push((raw.id, b"V", Object::Name(state)));
            }
            FieldKind::Radio => {
                let wanted = value.trim();
                let mut chosen: Option<Vec<u8>> = None;
                for w in &raw.widgets {
                    let on = on_state(&doc, *w);
                    let hit = !wanted.is_empty()
                        && on
                            .as_ref()
                            .is_some_and(|n| name_text(n).eq_ignore_ascii_case(wanted));
                    if hit {
                        chosen = on.clone();
                    }
                    let state = if hit {
                        on.unwrap_or_default()
                    } else {
                        b"Off".to_vec()
                    };
                    changes.push((*w, b"AS", Object::Name(state)));
                }
                if chosen.is_none() && !wanted.is_empty() {
                    let options: Vec<String> = raw
                        .widgets
                        .iter()
                        .filter_map(|w| on_state(&doc, *w))
                        .map(|n| name_text(&n))
                        .collect();
                    return Err(refuse(format!(
                        "`{name}` takes one of: {}",
                        options.join(", ")
                    )));
                }
                changes.push((
                    raw.id,
                    b"V",
                    Object::Name(chosen.unwrap_or_else(|| b"Off".to_vec())),
                ));
            }
            FieldKind::Choice => {
                let dict = dict_of(&doc, raw.id).ok_or_else(|| fail("broken field"))?;
                let options = choice_options(&doc, dict);
                let wanted = value.trim();
                let export = options
                    .iter()
                    .find(|(e, s)| s == wanted || e == wanted)
                    .map(|(e, _)| e.clone());
                let export = match export {
                    Some(e) => e,
                    None if wanted.is_empty() || raw.ff & EDITABLE != 0 => wanted.to_string(),
                    None => {
                        let shown: Vec<&str> = options.iter().map(|(_, s)| s.as_str()).collect();
                        return Err(refuse(format!(
                            "`{name}` takes one of: {}",
                            shown.join(", ")
                        )));
                    }
                };
                changes.push((raw.id, b"V", pdf_text(&export)));
            }
            FieldKind::Other => {
                return Err(refuse(format!(
                    "`{name}` is a button or signature box and cannot be filled"
                )));
            }
        }
    }
    for (id, key, value) in changes {
        doc.get_object_mut(id)
            .and_then(Object::as_dict_mut)
            .map_err(fail)?
            .set(key, value);
    }
    needs_appearances(&mut doc)?;
    write(&mut doc)
}

/// A field to add.
#[derive(Debug, Clone, PartialEq)]
pub enum NewKind {
    /// A text box; `true` for several lines.
    Text(bool),
    /// A check box.
    Check,
    /// A dropdown list with these options.
    Choice(Vec<String>),
}

fn inherited<'a>(doc: &'a lopdf::Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = page;
    for _ in 0..32 {
        let dict = dict_of(doc, id)?;
        if let Ok(v) = dict.get(key) {
            return Some(deref(doc, v));
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn page_frame(doc: &lopdf::Document, page: ObjectId) -> Result<Frame> {
    let rect = |key: &[u8]| -> Option<[f32; 4]> {
        let a = inherited(doc, page, key)?.as_array().ok()?;
        let v: Vec<f32> = a
            .iter()
            .filter_map(|o| deref(doc, o).as_float().ok())
            .collect();
        (v.len() == 4).then(|| {
            [
                v[0].min(v[2]),
                v[1].min(v[3]),
                v[0].max(v[2]),
                v[1].max(v[3]),
            ]
        })
    };
    let [l, b, r, t] = rect(b"CropBox")
        .or_else(|| rect(b"MediaBox"))
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let turn = inherited(doc, page, b"Rotate")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0) as i32;
    Ok(Frame::new(l, b, r - l, t - b, turn))
}

/// The form dictionary's object, made if the file has none (a dictionary
/// written straight into the catalog is moved into its own object).
fn acro_form_id(doc: &mut lopdf::Document) -> Result<ObjectId> {
    let current = doc.catalog().map_err(fail)?.get(b"AcroForm").ok().cloned();
    let id = match current {
        Some(Object::Reference(id)) => id,
        Some(Object::Dictionary(d)) => doc.add_object(d),
        _ => doc.add_object(Dictionary::from_iter([(
            "Fields",
            Object::Array(Vec::new()),
        )])),
    };
    doc.catalog_mut()
        .map_err(fail)?
        .set("AcroForm", Object::Reference(id));
    Ok(id)
}

fn font(base: &str) -> Dictionary {
    let mut d = Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(base.as_bytes().to_vec())),
    ]);
    if base == "Helvetica" {
        d.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    }
    d
}

/// Makes sure the form has the two fonts new fields use, and returns
/// their objects (Helvetica, ZapfDingbats).
fn form_fonts(doc: &mut lopdf::Document, form: ObjectId) -> Result<(ObjectId, ObjectId)> {
    let existing = |doc: &lopdf::Document, key: &[u8]| -> Option<ObjectId> {
        let form = dict_of(doc, form)?;
        let dr = deref(doc, form.get(b"DR").ok()?).as_dict().ok()?;
        let fonts = deref(doc, dr.get(b"Font").ok()?).as_dict().ok()?;
        fonts.get(key).ok()?.as_reference().ok()
    };
    let helv = match existing(doc, b"Helv") {
        Some(id) => id,
        None => doc.add_object(font("Helvetica")),
    };
    let zadb = match existing(doc, b"ZaDb") {
        Some(id) => id,
        None => doc.add_object(font("ZapfDingbats")),
    };
    // Write the resources back as one direct dictionary.
    let mut fonts = dict_of(doc, form)
        .and_then(|f| f.get(b"DR").ok())
        .and_then(|dr| deref(doc, dr).as_dict().ok())
        .and_then(|dr| dr.get(b"Font").ok())
        .and_then(|f| deref(doc, f).as_dict().ok())
        .cloned()
        .unwrap_or_default();
    fonts.set("Helv", Object::Reference(helv));
    fonts.set("ZaDb", Object::Reference(zadb));
    let mut dr = dict_of(doc, form)
        .and_then(|f| f.get(b"DR").ok())
        .and_then(|dr| deref(doc, dr).as_dict().ok())
        .cloned()
        .unwrap_or_default();
    dr.set("Font", Object::Dictionary(fonts));
    let form = doc
        .get_object_mut(form)
        .and_then(Object::as_dict_mut)
        .map_err(fail)?;
    form.set("DR", Object::Dictionary(dr));
    if !form.has(b"DA") {
        form.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
    }
    Ok((helv, zadb))
}

fn numbers(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|&n| Object::Real(n)).collect())
}

/// A check box drawing, upright for the reader on a turned page.
fn check_look(w: f32, h: f32, turn: i32, checked: bool, zadb: ObjectId) -> Stream {
    let mut ops = format!(
        "q 1 g 0 0 {w:.2} {h:.2} re f 0.55 G 1 w 0.5 0.5 {:.2} {:.2} re S Q\n",
        w - 1.0,
        h - 1.0
    );
    if checked {
        let size = 0.8 * w.min(h);
        let x = (w - 0.846 * size) / 2.0;
        let y = (h - 0.7 * size) / 2.0;
        ops.push_str(&format!(
            "q 0 g BT /ZaDb {size:.2} Tf {x:.2} {y:.2} Td (4) Tj ET Q\n"
        ));
    }
    let (cos, sin) = match turn {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    };
    let dict = Dictionary::from_iter([
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Form".to_vec())),
        ("BBox", numbers(&[0.0, 0.0, w, h])),
        ("Matrix", numbers(&[cos, sin, -sin, cos, 0.0, 0.0])),
        (
            "Resources",
            Object::Dictionary(Dictionary::from_iter([(
                "Font",
                Object::Dictionary(Dictionary::from_iter([("ZaDb", Object::Reference(zadb))])),
            )])),
        ),
    ]);
    Stream::new(dict, ops.into_bytes())
}

/// Adds a field named `name` filling `area`. Names must be new and must
/// not contain a dot (dots join a parent's name to a child's).
pub fn add_field(bytes: &[u8], name: &str, kind: &NewKind, area: Area) -> Result<Vec<u8>> {
    let name = name.trim();
    if name.is_empty() || name.contains('.') {
        return Err(refuse("give the field a name without dots"));
    }
    let mut doc = load(bytes)?;
    if list(&doc).iter().any(|f| f.name == name) {
        return Err(refuse(format!(
            "the form already has a field named `{name}`"
        )));
    }
    let pages = doc.get_pages();
    let page_id = *pages.get(&(area.page as u32)).ok_or(PdfError::NoSuchPage {
        page: area.page,
        pages: pages.len(),
    })?;
    let area = area
        .clipped()
        .ok_or_else(|| refuse("the area is off the page"))?;
    let frame = page_frame(&doc, page_id)?;
    let [l, b, r, t] = frame.corners(&area);
    let form = acro_form_id(&mut doc)?;
    let (_, zadb) = form_fonts(&mut doc, form)?;

    let turn = frame.turn();
    let mut field = Dictionary::from_iter([
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("T", pdf_text(name)),
        ("Rect", numbers(&[l, b, r, t])),
        ("F", Object::Integer(4)),
        ("P", Object::Reference(page_id)),
    ]);
    let mut mk = Dictionary::from_iter([
        ("BC", numbers(&[0.55, 0.55, 0.55])),
        ("BG", numbers(&[1.0, 1.0, 1.0])),
    ]);
    if turn != 0 {
        mk.set("R", Object::Integer(turn as i64));
    }
    // Width and height as the reader sees the box.
    let (vw, vh) = if turn % 180 == 0 {
        (r - l, t - b)
    } else {
        (t - b, r - l)
    };
    match kind {
        NewKind::Text(multiline) => {
            field.set("FT", Object::Name(b"Tx".to_vec()));
            field.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
            field.set("V", Object::string_literal(""));
            if *multiline {
                field.set("Ff", Object::Integer(MULTILINE));
            }
        }
        NewKind::Check => {
            field.set("FT", Object::Name(b"Btn".to_vec()));
            field.set("DA", Object::string_literal("/ZaDb 0 Tf 0 g"));
            field.set("V", Object::Name(b"Off".to_vec()));
            field.set("AS", Object::Name(b"Off".to_vec()));
            mk.set("CA", Object::string_literal("4"));
            let yes = doc.add_object(check_look(vw, vh, turn, true, zadb));
            let off = doc.add_object(check_look(vw, vh, turn, false, zadb));
            field.set(
                "AP",
                Object::Dictionary(Dictionary::from_iter([(
                    "N",
                    Object::Dictionary(Dictionary::from_iter([
                        ("Yes", Object::Reference(yes)),
                        ("Off", Object::Reference(off)),
                    ])),
                )])),
            );
        }
        NewKind::Choice(options) => {
            let options: Vec<&str> = options
                .iter()
                .map(|o| o.trim())
                .filter(|o| !o.is_empty())
                .collect();
            if options.is_empty() {
                return Err(refuse("a dropdown needs at least one option"));
            }
            field.set("FT", Object::Name(b"Ch".to_vec()));
            field.set("Ff", Object::Integer(COMBO));
            field.set("DA", Object::string_literal("/Helv 0 Tf 0 g"));
            field.set(
                "Opt",
                Object::Array(options.iter().map(|o| pdf_text(o)).collect()),
            );
            field.set("V", Object::string_literal(""));
        }
    }
    field.set("MK", Object::Dictionary(mk));
    let id = doc.add_object(field);

    // Into the form's list and onto the page.
    let form_dict = doc
        .get_object_mut(form)
        .and_then(Object::as_dict_mut)
        .map_err(fail)?;
    match form_dict.get_mut(b"Fields") {
        Ok(Object::Array(a)) => a.push(Object::Reference(id)),
        Ok(Object::Reference(list)) => {
            let list = *list;
            doc.get_object_mut(list)
                .and_then(Object::as_array_mut)
                .map_err(fail)?
                .push(Object::Reference(id));
        }
        _ => form_dict.set("Fields", Object::Array(vec![Object::Reference(id)])),
    }
    let page = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(fail)?;
    match page.get_mut(b"Annots") {
        Ok(Object::Array(a)) => a.push(Object::Reference(id)),
        Ok(Object::Reference(list)) => {
            let list = *list;
            doc.get_object_mut(list)
                .and_then(Object::as_array_mut)
                .map_err(fail)?
                .push(Object::Reference(id));
        }
        _ => page.set("Annots", Object::Array(vec![Object::Reference(id)])),
    }
    needs_appearances(&mut doc)?;
    write(&mut doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_and_no_in_both_languages() {
        assert_eq!(yes_no("Yes"), Some(true));
        assert_eq!(yes_no("نعم"), Some(true));
        assert_eq!(yes_no("لا"), Some(false));
        assert_eq!(yes_no(""), Some(false));
        assert_eq!(yes_no("maybe"), None);
    }

    #[test]
    fn text_is_stored_plain_or_as_utf16() {
        assert_eq!(
            pdf_text("Ali"),
            Object::String(b"Ali".to_vec(), StringFormat::Literal)
        );
        let Object::String(bytes, _) = pdf_text("علي") else {
            panic!("string")
        };
        assert_eq!(text_string(&bytes), "علي");
    }
}
