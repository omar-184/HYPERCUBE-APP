//! Form fields: listing a file's fields, filling them in, and adding new ones.
//!
//! This works on the file's bytes with lopdf: PDFium can read fields but
//! cannot create them. Filled-in text is drawn by the reader (the file asks
//! for new appearances), so it shows in any language the reader's fonts
//! cover; check boxes carry their own drawing. [`boxes`] changes the fields
//! a form has already, those of other programs too.

pub mod boxes;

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
const REQUIRED: i64 = 1 << 1;
/// One of the round buttons stays on.
const ALWAYS_ONE: i64 = 1 << 14;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const EDITABLE: i64 = 1 << 18;
const PASSWORD: i64 = 1 << 13;

/// A field as found while walking the tree.
pub(crate) struct Raw {
    pub id: ObjectId,
    pub name: String,
    pub ft: Vec<u8>,
    ff: i64,
    pub widgets: Vec<ObjectId>,
}

impl Raw {
    /// Whether its boxes are parts of their own.
    fn grouped(&self, doc: &lopdf::Document) -> bool {
        dict_of(doc, self.id).is_some_and(|d| matches!(d.get(b"Kids"), Ok(Object::Array(_))))
    }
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

/// The most characters a text field takes, when it has a limit.
fn longest(doc: &lopdf::Document, raw: &Raw) -> Option<usize> {
    let most = raw
        .widgets
        .iter()
        .chain([&raw.id])
        .find_map(|id| inherited(doc, *id, b"MaxLen"))?;
    usize::try_from(most.as_i64().ok()?).ok().filter(|n| *n > 0)
}

pub(crate) fn raw_fields(doc: &lopdf::Document) -> Vec<Raw> {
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
pub(crate) fn annotation_pages(doc: &lopdf::Document) -> HashMap<ObjectId, usize> {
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
    // Text to draw into boxes here: (field, its boxes, text, several lines).
    let mut drawn: Vec<(ObjectId, Vec<ObjectId>, String, bool)> = Vec::new();
    // A change a reader must draw itself (a list, a password).
    let mut reader_draws = false;
    for (name, value) in values {
        let raw = raws
            .iter()
            .find(|r| r.name == *name)
            .ok_or_else(|| refuse(format!("the form has no field named `{name}`")))?;
        if raw.ff & READ_ONLY != 0 {
            return Err(refuse(format!("`{name}` is read-only")));
        }
        match kind_of(raw) {
            FieldKind::Text => {
                if let Some(most) = longest(&doc, raw)
                    && value.chars().count() > most
                {
                    return Err(refuse(format!("`{name}` takes at most {most} characters")));
                }
                changes.push((raw.id, b"V", pdf_text(value)));
                if raw.ff & PASSWORD != 0 {
                    reader_draws = true;
                } else {
                    let several = raw.ff & MULTILINE != 0;
                    drawn.push((raw.id, raw.widgets.clone(), value.clone(), several));
                }
            }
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
                if raw.ff & COMBO != 0 {
                    let shown = options
                        .iter()
                        .find(|(e, _)| *e == export)
                        .map_or(export.clone(), |(_, s)| s.clone());
                    drawn.push((raw.id, raw.widgets.clone(), shown, false));
                } else {
                    reader_draws = true;
                }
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
    if drawn.is_empty() || !crate::available() {
        return write(&mut doc);
    }
    if !reader_draws {
        // Readers would redraw every box with a built-in font, which has
        // no Arabic, over the looks drawn here.
        let id = acro_form_id(&mut doc)?;
        if let Ok(form) = doc.get_object_mut(id).and_then(Object::as_dict_mut) {
            form.remove(b"NeedAppearances");
        }
    }
    draw_values(doc, &drawn)
}

/// The text size a field asks for in its `/DA` ("/Helv 10 Tf 0 g"); `None`
/// for 0 (fit the box) or none given.
fn da_size(doc: &lopdf::Document, field: ObjectId, widget: ObjectId) -> Option<f32> {
    let da = [widget, field].into_iter().find_map(|id| {
        dict_of(doc, id)?
            .get(b"DA")
            .ok()
            .and_then(|d| d.as_str().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
    })?;
    let words: Vec<&str> = da.split_whitespace().collect();
    let at = words.iter().position(|w| *w == "Tf")?;
    let size: f32 = words.get(at.checked_sub(1)?)?.parse().ok()?;
    (size > 0.0).then_some(size)
}

/// Draws each value into its boxes with the fonts here, so Arabic shows
/// joined in every reader: the text is drawn as a stamp's look by PDFium,
/// and that look then becomes the box's.
fn draw_values(
    mut doc: lopdf::Document,
    drawn: &[(ObjectId, Vec<ObjectId>, String, bool)],
) -> Result<Vec<u8>> {
    use crate::markup::{Align, Look};
    use pdfium_render::prelude::{PdfColor, PdfPoints, PdfRect};
    let pages = annotation_pages(&doc);
    // Boxes are found again after PDFium saves by a key of their own.
    let mut jobs = Vec::new();
    for (n, (field, widgets, text, several)) in drawn.iter().enumerate() {
        for (k, w) in widgets.iter().enumerate() {
            let Some(&page) = pages.get(w) else { continue };
            let Some(d) = dict_of(&doc, *w) else { continue };
            let rect: Vec<f32> = d
                .get(b"Rect")
                .ok()
                .and_then(|r| deref(&doc, r).as_array().ok())
                .map(|a| a.iter().filter_map(|v| v.as_float().ok()).collect())
                .unwrap_or_default();
            let [x0, y0, x1, y1] = rect[..] else { continue };
            let q = [*w, *field]
                .iter()
                .find_map(|id| dict_of(&doc, *id)?.get(b"Q").ok()?.as_i64().ok())
                .unwrap_or(0);
            let colour = |key: &[u8]| -> Option<PdfColor> {
                let mk = deref(&doc, d.get(b"MK").ok()?).as_dict().ok()?;
                let c: Vec<f32> = deref(&doc, mk.get(key).ok()?)
                    .as_array()
                    .ok()?
                    .iter()
                    .filter_map(|v| v.as_float().ok())
                    .collect();
                let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                match c[..] {
                    [g] => Some(PdfColor::new(b(g), b(g), b(g), 255)),
                    [r, g, bl] => Some(PdfColor::new(b(r), b(g), b(bl), 255)),
                    [c, m, y, k] => Some(PdfColor::new(
                        b((1.0 - c) * (1.0 - k)),
                        b((1.0 - m) * (1.0 - k)),
                        b((1.0 - y) * (1.0 - k)),
                        255,
                    )),
                    _ => None,
                }
            };
            // The box's own turn, else its page's.
            let turn = d
                .get(b"MK")
                .ok()
                .and_then(|mk| deref(&doc, mk).as_dict().ok())
                .and_then(|mk| mk.get(b"R").ok())
                .and_then(|r| r.as_i64().ok())
                .or_else(|| {
                    let page_id = doc.get_pages().get(&(page as u32)).copied()?;
                    inherited(&doc, page_id, b"Rotate")?.as_i64().ok()
                })
                .unwrap_or(0);
            let look = Look {
                turn: turn as i32,
                frame: Some((colour(b"BG"), colour(b"BC"))),
                size: da_size(&doc, *field, *w),
                one_line: !several,
                align: Some(match q {
                    1 => Align::Centre,
                    2 => Align::End,
                    _ => Align::Start,
                }),
            };
            let key = format!("{n}-{k}");
            doc.get_object_mut(*w)
                .and_then(Object::as_dict_mut)
                .map_err(fail)?
                .set("HCDraw", Object::string_literal(key.clone()));
            jobs.push((
                key,
                page,
                x0.min(x1),
                y0.min(y1),
                x0.max(x1),
                y0.max(y1),
                text,
                look,
            ));
        }
    }
    let mut pdf = crate::Document::from_bytes(write(&mut doc)?)?;
    let mut marks: HashMap<String, String> = HashMap::new();
    for (key, page, l, b, r, t, text, look) in jobs {
        let rect = PdfRect::new(
            PdfPoints::new(b),
            PdfPoints::new(l),
            PdfPoints::new(t),
            PdfPoints::new(r),
        );
        let mark = pdf.text_look(page, rect, text, PdfColor::new(0, 0, 0, 255), look)?;
        marks.insert(mark, key);
    }
    let mut doc = load(&pdf.to_bytes()?)?;
    // Stamps by their mark, boxes by their key.
    let mut looks: HashMap<String, (ObjectId, Object)> = HashMap::new();
    let mut boxes: HashMap<String, ObjectId> = HashMap::new();
    for (id, obj) in &doc.objects {
        let Ok(d) = obj.as_dict() else { continue };
        let text = |k: &[u8]| {
            d.get(k)
                .ok()
                .and_then(|v| v.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned())
        };
        if let Some(key) = text(b"T").and_then(|m| marks.get(&m).cloned())
            && let Ok(ap) = d.get(b"AP")
        {
            looks.insert(key, (*id, ap.clone()));
        }
        if let Some(key) = text(b"HCDraw") {
            boxes.insert(key, *id);
        }
    }
    for (key, w) in &boxes {
        let Some((stamp, ap)) = looks.get(key) else {
            continue;
        };
        let normal = deref(&doc, ap)
            .as_dict()
            .ok()
            .and_then(|d| d.get(b"N").ok())
            .cloned();
        if let Ok(d) = doc.get_object_mut(*w).and_then(Object::as_dict_mut) {
            d.remove(b"HCDraw");
            if let Some(n) = normal {
                let mut ap = Dictionary::new();
                ap.set("N", n);
                d.set("AP", Object::Dictionary(ap));
            }
        }
        // The stamp itself goes.
        let stamp = *stamp;
        for (_, page_id) in doc.get_pages() {
            let annots = doc
                .get_dictionary(page_id)
                .ok()
                .and_then(|p| p.get(b"Annots").ok())
                .cloned();
            match annots {
                Some(Object::Array(mut a)) => {
                    a.retain(|o| o.as_reference().ok() != Some(stamp));
                    if let Ok(p) = doc.get_dictionary_mut(page_id) {
                        p.set("Annots", Object::Array(a));
                    }
                }
                Some(Object::Reference(r)) => {
                    if let Ok(Object::Array(a)) = doc.get_object_mut(r) {
                        a.retain(|o| o.as_reference().ok() != Some(stamp));
                    }
                }
                _ => {}
            }
        }
        doc.objects.remove(&stamp);
    }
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
    /// A round button that stands for this option. Buttons with one name are
    /// a group, of which one can be on.
    Radio(String),
    /// A place for a signature.
    Signature,
}

pub(crate) fn inherited<'a>(
    doc: &'a lopdf::Document,
    page: ObjectId,
    key: &[u8],
) -> Option<&'a Object> {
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

pub(crate) fn page_frame(doc: &lopdf::Document, page: ObjectId) -> Result<Frame> {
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
pub(crate) fn acro_form_id(doc: &mut lopdf::Document) -> Result<ObjectId> {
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

pub(crate) fn numbers(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|&n| Object::Real(n)).collect())
}

/// Marks a drawing of a box that was made here, so that it can be made anew
/// when the box gets another size.
const OUR_LOOK: &str = "HypercubeLook";

/// The drawings of a check box or a round button, by the name of its state.
fn looks(
    doc: &mut lopdf::Document,
    (w, h): (f32, f32),
    turn: i32,
    round: bool,
    on: &[u8],
    zadb: ObjectId,
) -> Object {
    let yes = doc.add_object(check_look(w, h, turn, true, round, zadb));
    let off = doc.add_object(check_look(w, h, turn, false, round, zadb));
    let mut states = Dictionary::new();
    states.set(on, Object::Reference(yes));
    states.set("Off", Object::Reference(off));
    Object::Dictionary(Dictionary::from_iter([("N", Object::Dictionary(states))]))
}

/// A check box drawing, upright for the reader on a turned page.
fn check_look(w: f32, h: f32, turn: i32, checked: bool, round: bool, zadb: ObjectId) -> Stream {
    // Four curves that make a circle around the middle of the box.
    let circle = |radius: f32| {
        let (x, y, k) = (w / 2.0, h / 2.0, radius * 0.5523);
        let r = radius;
        format!(
            "{:.2} {y:.2} m {:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c \
             {:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c \
             {:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c \
             {:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c h",
            x + r,
            x + r,
            y + k,
            x + k,
            y + r,
            y + r,
            x - k,
            y + r,
            x - r,
            y + k,
            x - r,
            x - r,
            y - k,
            x - k,
            y - r,
            y - r,
            x + k,
            y - r,
            x + r,
            y - k,
            x + r,
        )
    };
    let small = w.min(h) / 2.0;
    let mut ops = if round {
        format!("q 1 g 0.55 G 1 w {} B Q\n", circle((small - 0.5).max(0.5)))
    } else {
        format!(
            "q 1 g 0 0 {w:.2} {h:.2} re f 0.55 G 1 w 0.5 0.5 {:.2} {:.2} re S Q\n",
            w - 1.0,
            h - 1.0
        )
    };
    if checked && round {
        ops.push_str(&format!("q 0 g {} f Q\n", circle(small * 0.5)));
    } else if checked {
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
        (OUR_LOOK, Object::Boolean(true)),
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

/// Attaches a box to a page.
pub(crate) fn onto_page(doc: &mut lopdf::Document, page_id: ObjectId, id: ObjectId) -> Result<()> {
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
    Ok(())
}

/// The name of a state in the file for an option of a round button.
fn state_name(option: &str) -> Result<Vec<u8>> {
    match option.trim() {
        "" => Err(refuse("give the round button an option to stand for")),
        o if o.eq_ignore_ascii_case("off") => Err(refuse("a round button cannot be called `Off`")),
        o => Ok(o.as_bytes().to_vec()),
    }
}

/// Puts a field into the form's list.
pub(crate) fn into_form(doc: &mut lopdf::Document, form: ObjectId, id: ObjectId) -> Result<()> {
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
    Ok(())
}

/// Adds a field named `name` filling `area`. Names must be new and must
/// not contain a dot (dots join a parent's name to a child's).
pub fn add_field(bytes: &[u8], name: &str, kind: &NewKind, area: Area) -> Result<Vec<u8>> {
    let name = name.trim();
    if name.is_empty() || name.contains('.') {
        return Err(refuse("give the field a name without dots"));
    }
    let mut doc = load(bytes)?;
    let same = raw_fields(&doc).into_iter().find(|f| f.name == name);
    let group = match (&same, kind) {
        (None, _) => None,
        // One more button of a group.
        (Some(f), NewKind::Radio(option)) if kind_of(f) == FieldKind::Radio && f.grouped(&doc) => {
            let wanted = state_name(option)?;
            if (f.widgets.iter()).any(|w| on_state(&doc, *w).as_ref() == Some(&wanted)) {
                return Err(refuse(format!(
                    "`{name}` already has the option `{option}`"
                )));
            }
            Some(f.id)
        }
        (Some(_), _) => {
            return Err(refuse(format!(
                "the form already has a field named `{name}`"
            )));
        }
    };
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
            field.set("AP", looks(&mut doc, (vw, vh), turn, false, b"Yes", zadb));
        }
        NewKind::Radio(option) => {
            let option = state_name(option)?;
            field.set("DA", Object::string_literal("/ZaDb 0 Tf 0 g"));
            field.set("AS", Object::Name(b"Off".to_vec()));
            mk.set("CA", Object::string_literal("l"));
            field.set("AP", looks(&mut doc, (vw, vh), turn, true, &option, zadb));
        }
        NewKind::Signature => {
            field.set("FT", Object::Name(b"Sig".to_vec()));
            mk = Dictionary::new();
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
    let radio = matches!(kind, NewKind::Radio(_));
    if radio {
        field.remove(b"T");
    }
    let id = doc.add_object(field);
    onto_page(&mut doc, page_id, id)?;
    // The group a round button belongs to, with the button in it.
    let id = match group {
        Some(group) => {
            let link = doc.get_dictionary_mut(id).map_err(fail)?;
            link.set("Parent", Object::Reference(group));
            let list = doc.get_dictionary_mut(group).map_err(fail)?;
            if let Ok(Object::Array(kids)) = list.get_mut(b"Kids") {
                kids.push(Object::Reference(id));
            }
            needs_appearances(&mut doc)?;
            return write(&mut doc);
        }
        None if radio => {
            let group = doc.add_object(Dictionary::from_iter([
                ("FT", Object::Name(b"Btn".to_vec())),
                ("Ff", Object::Integer(RADIO | ALWAYS_ONE)),
                ("T", pdf_text(name)),
                ("V", Object::Name(b"Off".to_vec())),
                ("Kids", Object::Array(vec![Object::Reference(id)])),
            ]));
            let link = doc.get_dictionary_mut(id).map_err(fail)?;
            link.set("Parent", Object::Reference(group));
            group
        }
        None => id,
    };

    into_form(&mut doc, form, id)?;
    if *kind != NewKind::Signature {
        needs_appearances(&mut doc)?;
    }
    write(&mut doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_past_a_fields_limit_is_refused() {
        let plain = crate::Document::blank(&[crate::PageSize {
            width: 300.0,
            height: 300.0,
        }])
        .unwrap()
        .to_bytes()
        .unwrap();
        let area = Area {
            page: 1,
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.1,
        };
        let made = add_field(&plain, "ID", &NewKind::Text(false), area).unwrap();
        let mut doc = load(&made).unwrap();
        let id = raw_fields(&doc)[0].id;
        doc.get_dictionary_mut(id).unwrap().set("MaxLen", 5);
        let mut made = Vec::new();
        doc.save_to(&mut made).unwrap();
        let put = |v: &str| fill(&made, &[("ID".into(), v.into())]);
        assert!(put("12345").is_ok() && put("مريضة").is_ok());
        let said = put("123456").unwrap_err().to_string();
        assert!(said.contains("at most 5 characters"), "{said}");
    }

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
