//! Changing the fields a form has: their settings, places and order, and
//! taking them away. Fields of any program can be changed.
//!
//! Places are in points on the page as it is seen, from its top left corner.

use super::*;
use crate::editor::drawing::{around, at, back};
use crate::editor::things::{page_id, seen_page};

/// What a box is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    /// Typed text.
    Text,
    /// Yes or no.
    Check,
    /// One of a group of round buttons.
    Radio,
    /// A dropdown or a list.
    Choice,
    /// A button that does something.
    Button,
    /// A place for a signature.
    Signature,
}

impl BoxKind {
    /// Short English name, as `hc` prints it.
    pub fn name(self) -> &'static str {
        match self {
            BoxKind::Text => "text",
            BoxKind::Check => "check",
            BoxKind::Radio => "radio",
            BoxKind::Choice => "choice",
            BoxKind::Button => "button",
            BoxKind::Signature => "signature",
        }
    }
}

/// How a field behaves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Its name, without the names of the groups above it.
    pub name: String,
    /// What is shown when the pointer rests on it, and read aloud.
    pub tip: String,
    /// Whether it has to be filled in.
    pub required: bool,
    /// Whether it cannot be filled in.
    pub read_only: bool,
    /// Whether a text goes on in more lines.
    pub lines: bool,
    /// The most letters a text can have.
    pub limit: Option<usize>,
    /// What a list offers, or the option this round button stands for.
    pub choices: Vec<String>,
    /// What it holds before it is filled in; "yes" for a check box.
    pub default: String,
}

/// A box on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldBox {
    /// Page, from 1.
    pub page: usize,
    /// Its place among all that is attached to the page; it names the box
    /// until something is removed or put in another order.
    pub at: usize,
    /// Left, top, right, bottom.
    pub bounds: [f32; 4],
    /// What it is for.
    pub kind: BoxKind,
    /// Its full name.
    pub field: String,
    /// Whether it holds a signature already.
    pub signed: bool,
    /// How it behaves.
    pub settings: Settings,
}

fn gone() -> PdfError {
    refuse("this field is no longer there")
}

fn attached(doc: &lopdf::Document, page: ObjectId) -> Vec<Object> {
    let list = dict_of(doc, page).and_then(|p| p.get(b"Annots").ok());
    let list = list.and_then(|a| deref(doc, a).as_array().ok());
    list.cloned().unwrap_or_default()
}

fn attach(doc: &mut lopdf::Document, page: ObjectId, list: Vec<Object>) -> Result<()> {
    let page = doc.get_dictionary_mut(page).map_err(fail)?;
    if let Some(id) = page.get(b"Annots").ok().and_then(|o| o.as_reference().ok()) {
        doc.objects.insert(id, Object::Array(list));
    } else {
        page.set("Annots", Object::Array(list));
    }
    Ok(())
}

/// A field with one of its boxes.
fn find(doc: &lopdf::Document, page: usize, place: usize) -> Result<(Raw, ObjectId)> {
    let id = page_id(doc, page)?;
    let widget = (attached(doc, id).get(place))
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(gone)?;
    let raw = raw_fields(doc).into_iter();
    let raw = raw.into_iter().find(|r| r.widgets.contains(&widget));
    Ok((raw.ok_or_else(gone)?, widget))
}

fn box_kind(raw: &Raw) -> BoxKind {
    match kind_of(raw) {
        FieldKind::Text => BoxKind::Text,
        FieldKind::Check => BoxKind::Check,
        FieldKind::Radio => BoxKind::Radio,
        FieldKind::Choice => BoxKind::Choice,
        FieldKind::Other if raw.ft == b"Sig" => BoxKind::Signature,
        FieldKind::Other => BoxKind::Button,
    }
}

fn words(doc: &lopdf::Document, dict: &Dictionary, key: &[u8]) -> String {
    let text = dict.get(key).ok().and_then(|o| deref(doc, o).as_str().ok());
    text.map(text_string).unwrap_or_default()
}

fn settings(doc: &lopdf::Document, raw: &Raw, widget: ObjectId) -> Settings {
    let empty = Dictionary::new();
    let dict = dict_of(doc, raw.id).unwrap_or(&empty);
    let kind = box_kind(raw);
    let given = inherited(doc, raw.id, b"DV");
    let choices = match kind {
        BoxKind::Choice => (choice_options(doc, dict).into_iter())
            .map(|(_, shown)| shown)
            .collect(),
        BoxKind::Radio => (on_state(doc, widget).iter())
            .map(|n| name_text(n))
            .collect(),
        _ => Vec::new(),
    };
    let default = match (kind, given) {
        (BoxKind::Check, Some(Object::Name(n))) if n != b"Off" => "yes".into(),
        (BoxKind::Radio, Some(Object::Name(n))) if n != b"Off" => name_text(n),
        (BoxKind::Text, Some(Object::String(s, _))) => text_string(s),
        (BoxKind::Choice, Some(Object::String(s, _))) => {
            let export = text_string(s);
            let all = choice_options(doc, dict);
            let shown = all.into_iter().find(|(e, _)| *e == export);
            shown.map_or(export, |(_, s)| s)
        }
        _ => String::new(),
    };
    Settings {
        name: words(doc, dict, b"T"),
        tip: words(doc, dict, b"TU"),
        required: raw.ff & REQUIRED != 0,
        read_only: raw.ff & READ_ONLY != 0,
        lines: kind == BoxKind::Text && raw.ff & MULTILINE != 0,
        limit: longest(doc, raw),
        choices,
        default,
    }
}

/// The boxes of all fields, page by page in the order the Tab key goes.
pub fn boxes(bytes: &[u8]) -> Result<Vec<FieldBox>> {
    let doc = load(bytes)?;
    let mut fields = HashMap::new();
    for raw in raw_fields(&doc) {
        let raw = std::rc::Rc::new(raw);
        for w in &raw.widgets {
            fields.insert(*w, raw.clone());
        }
    }
    let mut out = Vec::new();
    for (page, id) in doc.get_pages() {
        let (to_page, _) = seen_page(&doc, id)?;
        let Some(seen) = back(&to_page) else { continue };
        for (place, o) in attached(&doc, id).iter().enumerate() {
            let Ok(widget) = o.as_reference() else {
                continue;
            };
            let (Some(raw), Some(dict)) = (fields.get(&widget), dict_of(&doc, widget)) else {
                continue;
            };
            let Some([a, b, c, d]) = rect(&doc, dict) else {
                continue;
            };
            let Some(bounds) = around(&[at(&seen, [a, b]), at(&seen, [c, d])]) else {
                continue;
            };
            out.push(FieldBox {
                page: page as usize,
                at: place,
                bounds: bounds.map(|v| v as f32),
                kind: box_kind(raw),
                field: raw.name.clone(),
                signed: raw.ft == b"Sig" && inherited(&doc, raw.id, b"V").is_some(),
                settings: settings(&doc, raw, widget),
            });
        }
    }
    Ok(out)
}

fn rect(doc: &lopdf::Document, dict: &Dictionary) -> Option<[f64; 4]> {
    let list = deref(doc, dict.get(b"Rect").ok()?).as_array().ok()?;
    let list: Vec<f64> = (list.iter())
        .filter_map(|o| deref(doc, o).as_float().ok())
        .map(f64::from)
        .collect();
    list.try_into().ok()
}

/// Refuses to touch a field that is signed: its signature would be lost.
fn unsigned(doc: &lopdf::Document, raw: &Raw) -> Result<()> {
    if raw.ft == b"Sig" && inherited(doc, raw.id, b"V").is_some() {
        return Err(refuse("this field holds a signature and stays as it is"));
    }
    Ok(())
}

/// Moves a box or gives it another size.
pub fn place(bytes: &[u8], page: usize, at_place: usize, bounds: [f32; 4]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let (raw, widget) = find(&doc, page, at_place)?;
    unsigned(&doc, &raw)?;
    let page = page_id(&doc, page)?;
    let (to_page, (w, h)) = seen_page(&doc, page)?;
    let [l, t, r, b] = bounds.map(f64::from);
    let (l, r) = (l.min(r).max(0.0), l.max(r).min(w));
    let (t, b) = (t.min(b).max(0.0), t.max(b).min(h));
    // Not a number makes these false as well.
    if !(r - l >= 4.0 && b - t >= 4.0) {
        return Err(refuse("the area is off the page"));
    }
    let new = around(&[at(&to_page, [l, t]), at(&to_page, [r, b])]).ok_or_else(gone)?;
    let old = dict_of(&doc, widget).and_then(|d| rect(&doc, d));
    let resized = old.is_none_or(|o| {
        let side = |r: &[f64; 4], i: usize| (r[i + 2] - r[i]).abs();
        (0..2).any(|i| (side(&o, i) - side(&new, i)).abs() > 0.05)
    });
    let dict = doc.get_dictionary_mut(widget).map_err(fail)?;
    dict.set("Rect", numbers(&new.map(|v| v as f32)));
    if resized {
        look_again(&mut doc, &raw, widget, ((r - l) as f32, (b - t) as f32))?;
        return redrawn(doc, &raw);
    }
    write(&mut doc)
}

/// Makes the look of a check box or a round button anew when it was made
/// here. Those of other programs are pulled along by the reader.
fn look_again(
    doc: &mut lopdf::Document,
    raw: &Raw,
    widget: ObjectId,
    size: (f32, f32),
) -> Result<()> {
    let round = match box_kind(raw) {
        BoxKind::Check => false,
        BoxKind::Radio => true,
        _ => return Ok(()),
    };
    let ours = (|| {
        let ap = deref(doc, dict_of(doc, widget)?.get(b"AP").ok()?);
        let states = deref(doc, ap.as_dict().ok()?.get(b"N").ok()?);
        let look = states.as_dict().ok()?.get(b"Off").ok()?;
        let look = &deref(doc, look).as_stream().ok()?.dict;
        look.get(OUR_LOOK.as_bytes()).ok()
    })()
    .is_some();
    if !ours {
        return Ok(());
    }
    let on = on_state(doc, widget).unwrap_or_else(|| b"Yes".to_vec());
    let turn = (dict_of(doc, widget))
        .and_then(|d| deref(doc, d.get(b"MK").ok()?).as_dict().ok())
        .and_then(|mk| mk.get(b"R").ok()?.as_i64().ok())
        .unwrap_or(0);
    let form = acro_form_id(doc)?;
    let (_, zadb) = form_fonts(doc, form)?;
    let ap = looks(doc, size, turn as i32, round, &on, zadb);
    doc.get_dictionary_mut(widget).map_err(fail)?.set("AP", ap);
    Ok(())
}

/// Writes the file with the text of a field drawn anew in its boxes.
fn redrawn(mut doc: lopdf::Document, raw: &Raw) -> Result<Vec<u8>> {
    // The flags may be new.
    let raw = raw_fields(&doc).into_iter().find(|r| r.id == raw.id);
    let raw = raw.ok_or_else(gone)?;
    let dict = dict_of(&doc, raw.id).ok_or_else(gone)?;
    let value = match inherited(&doc, raw.id, b"V") {
        Some(Object::String(s, _)) => text_string(s),
        _ => String::new(),
    };
    let text = match box_kind(&raw) {
        BoxKind::Text if raw.ff & PASSWORD == 0 => value,
        BoxKind::Choice if raw.ff & COMBO != 0 => {
            let all = choice_options(&doc, dict);
            let shown = all.into_iter().find(|(e, _)| *e == value);
            shown.map_or(value, |(_, s)| s)
        }
        BoxKind::Text | BoxKind::Choice => {
            needs_appearances(&mut doc)?;
            return write(&mut doc);
        }
        _ => return write(&mut doc),
    };
    if !crate::available() {
        needs_appearances(&mut doc)?;
        return write(&mut doc);
    }
    let several = raw.ff & MULTILINE != 0;
    draw_values(doc, &[(raw.id, raw.widgets, text, several)])
}

/// Changes how a field behaves. For a round button the option belongs to
/// the one button and all else to its group.
pub fn change(bytes: &[u8], page: usize, at: usize, new: &Settings) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let (raw, widget) = find(&doc, page, at)?;
    unsigned(&doc, &raw)?;
    let had = settings(&doc, &raw, widget);
    let kind = box_kind(&raw);
    let name = new.name.trim();
    if name != had.name {
        if name.is_empty() || name.contains('.') {
            return Err(refuse("give the field a name without dots"));
        }
        let above = raw.name.strip_suffix(&had.name).unwrap_or_default();
        let full = format!("{above}{name}");
        if raw_fields(&doc).iter().any(|r| r.name == full) {
            return Err(refuse(format!(
                "the form already has a field named `{full}`"
            )));
        }
    }
    let mut ff = raw.ff;
    let mut flag = |bit: i64, on: bool| match on {
        true => ff |= bit,
        false => ff &= !bit,
    };
    flag(REQUIRED, new.required);
    flag(READ_ONLY, new.read_only);
    if kind == BoxKind::Text {
        flag(MULTILINE, new.lines);
    }

    let mut value = inherited(&doc, raw.id, b"V").cloned();
    let mut options = None;
    let wanted = new.default.trim();
    let default = match kind {
        BoxKind::Text => {
            if let (Some(most), n) = (new.limit, new.default.chars().count())
                && n > most
            {
                return Err(refuse(format!("`{name}` takes at most {most} characters")));
            }
            (!new.default.is_empty()).then(|| pdf_text(&new.default))
        }
        BoxKind::Choice => {
            let dict = dict_of(&doc, raw.id).ok_or_else(gone)?;
            let old = choice_options(&doc, dict);
            // What the file calls a choice stays when the choice does.
            let list: Vec<(String, String)> = (new.choices.iter())
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .map(|c| {
                    let kept = old.iter().find(|(_, shown)| *shown == c).cloned();
                    kept.unwrap_or((c.clone(), c))
                })
                .collect();
            if list.is_empty() {
                return Err(refuse("a dropdown needs at least one option"));
            }
            let free = raw.ff & EDITABLE != 0;
            let default = match list.iter().find(|(_, shown)| shown == wanted) {
                Some((export, _)) => Some(pdf_text(export)),
                None if wanted.is_empty() => None,
                None if free => Some(pdf_text(wanted)),
                None => {
                    let shown: Vec<&str> = list.iter().map(|(_, s)| s.as_str()).collect();
                    let shown = shown.join(", ");
                    return Err(refuse(format!("`{name}` takes one of: {shown}")));
                }
            };
            if let Some(Object::String(s, _)) = &value
                && !free
                && !list.iter().any(|(e, _)| *e == text_string(s))
            {
                value = None;
            }
            options = Some(Object::Array(
                (list.iter())
                    .map(|(e, s)| match e == s {
                        true => pdf_text(s),
                        false => Object::Array(vec![pdf_text(e), pdf_text(s)]),
                    })
                    .collect(),
            ));
            default
        }
        BoxKind::Check => {
            let on = yes_no(wanted)
                .ok_or_else(|| refuse(format!("`{name}` is a check box: use yes or no")))?;
            on.then(|| Object::Name(on_state(&doc, widget).unwrap_or_else(|| b"Yes".to_vec())))
        }
        BoxKind::Radio => {
            let option = state_name(new.choices.first().map_or("", String::as_str))?;
            let old = on_state(&doc, widget);
            if old.as_ref() != Some(&option) {
                let other =
                    |w: &ObjectId| *w != widget && on_state(&doc, *w).as_ref() == Some(&option);
                if raw.widgets.iter().any(other) {
                    let option = name_text(&option);
                    return Err(refuse(format!(
                        "`{name}` already has the option `{option}`"
                    )));
                }
                rename_state(&mut doc, widget, old.as_deref(), &option)?;
                if matches!((&value, &old), (Some(Object::Name(v)), Some(o)) if v == o) {
                    value = Some(Object::Name(option.clone()));
                }
            }
            let all: Vec<Vec<u8>> = (raw.widgets.iter())
                .filter_map(|w| on_state(&doc, *w))
                .collect();
            // The option may have been renamed just now.
            let wanted = match old {
                Some(o) if name_text(&o) == wanted => option,
                _ => wanted.as_bytes().to_vec(),
            };
            match all.contains(&wanted) {
                true => Some(Object::Name(wanted)),
                false if wanted.is_empty() => None,
                false => {
                    let all: Vec<String> = all.iter().map(|n| name_text(n)).collect();
                    let all = all.join(", ");
                    return Err(refuse(format!("`{name}` takes one of: {all}")));
                }
            }
        }
        BoxKind::Button | BoxKind::Signature => None,
    };
    // A field that nobody filled in shows what it holds before.
    let empty = |v: &Option<Object>| match v {
        Some(Object::String(s, _)) => s.is_empty(),
        Some(Object::Name(n)) => n == b"Off",
        Some(_) => false,
        None => true,
    };
    let before = inherited(&doc, raw.id, b"DV").cloned();
    if default != before && (empty(&value) || value == before) {
        value = default.clone();
    }
    let boxed = matches!(kind, BoxKind::Check | BoxKind::Radio);
    if boxed {
        let on = match &value {
            Some(Object::Name(n)) => n.clone(),
            _ => b"Off".to_vec(),
        };
        for w in &raw.widgets {
            let state = on_state(&doc, *w).filter(|s| *s == on);
            let state = state.unwrap_or_else(|| b"Off".to_vec());
            let dict = doc.get_dictionary_mut(*w).map_err(fail)?;
            dict.set("AS", Object::Name(state));
        }
        value = Some(Object::Name(on));
    }
    for w in &raw.widgets {
        // A box can have settings of its own, over those of its field.
        if *w != raw.id {
            let dict = doc.get_dictionary_mut(*w).map_err(fail)?;
            for key in [&b"Ff"[..], b"MaxLen", b"DV", b"TU"] {
                dict.remove(key);
            }
        }
    }
    let above = |doc: &lopdf::Document, key: &[u8]| {
        let up = dict_of(doc, raw.id)?.get(b"Parent").ok()?;
        inherited(doc, up.as_reference().ok()?, key).map(|_| ())
    };
    let limit_above = above(&doc, b"MaxLen").is_some();
    let default_above = above(&doc, b"DV").is_some();
    let field = doc.get_dictionary_mut(raw.id).map_err(fail)?;
    field.set("Ff", Object::Integer(ff));
    if name != had.name {
        field.set("T", pdf_text(name));
    }
    match new.tip.trim() {
        "" => drop(field.remove(b"TU")),
        tip => field.set("TU", pdf_text(tip)),
    }
    if kind == BoxKind::Text {
        match new.limit {
            Some(n) => field.set("MaxLen", n as i64),
            // The one above it counts for others too.
            None if limit_above => field.set("MaxLen", 0),
            None => drop(field.remove(b"MaxLen")),
        }
    }
    if let Some(options) = options {
        field.set("Opt", options);
        field.remove(b"I");
    }
    if !matches!(kind, BoxKind::Button | BoxKind::Signature) {
        match default {
            Some(v) => field.set("DV", v),
            None if default_above => field.set("DV", Object::Null),
            None => drop(field.remove(b"DV")),
        }
        match value {
            Some(v) => field.set("V", v),
            None => field.set("V", Object::string_literal("")),
        }
    }
    redrawn(doc, &raw)
}

/// Gives the option of a round button another name.
fn rename_state(
    doc: &mut lopdf::Document,
    widget: ObjectId,
    old: Option<&[u8]>,
    new: &[u8],
) -> Result<()> {
    let old = old.ok_or_else(gone)?;
    let dict = dict_of(doc, widget).ok_or_else(gone)?;
    let ap = dict.get(b"AP").ok().map(|o| deref(doc, o).clone());
    let Some(Object::Dictionary(mut ap)) = ap else {
        return Err(gone());
    };
    for kind in [&b"N"[..], b"D", b"R"] {
        let Some(Object::Dictionary(states)) = ap.get(kind).ok().map(|o| deref(doc, o).clone())
        else {
            continue;
        };
        let mut renamed = Dictionary::new();
        for (name, look) in states.iter() {
            let name = if name == old { new } else { name };
            renamed.set(name, look.clone());
        }
        ap.set(kind, Object::Dictionary(renamed));
    }
    let dict = doc.get_dictionary_mut(widget).map_err(fail)?;
    dict.set("AP", Object::Dictionary(ap));
    Ok(())
}

/// Takes a box away, and its field with the last one.
pub fn remove(bytes: &[u8], page: usize, at: usize) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let (raw, widget) = find(&doc, page, at)?;
    unsigned(&doc, &raw)?;
    let gone_state = on_state(&doc, widget);
    let page = page_id(&doc, page)?;
    let mut list = attached(&doc, page);
    list.retain(|o| o.as_reference().ok() != Some(widget));
    attach(&mut doc, page, list)?;

    // Up from the box to the first group that still holds something.
    let mut id = widget;
    for _ in 0..32 {
        let up = dict_of(&doc, id).and_then(|d| d.get(b"Parent").ok()?.as_reference().ok());
        doc.objects.remove(&id);
        let form = acro_form_id(&mut doc)?;
        for key in [&b"Fields"[..], b"CO"] {
            unlist(&mut doc, form, key, id);
        }
        let Some(up) = up else { break };
        unlist(&mut doc, up, b"Kids", id);
        let left = (dict_of(&doc, up))
            .and_then(|d| deref(&doc, d.get(b"Kids").ok()?).as_array().ok())
            .is_some_and(|k| !k.is_empty());
        if left {
            // The option that was chosen may be gone.
            if up == raw.id
                && let Ok(d) = doc.get_dictionary_mut(up)
            {
                for key in [&b"V"[..], b"DV"] {
                    let same = d.get(key).ok().and_then(|v| v.as_name().ok());
                    if same.is_some() && same == gone_state.as_deref() {
                        d.set(key, Object::Name(b"Off".to_vec()));
                    }
                }
            }
            break;
        }
        id = up;
    }
    write(&mut doc)
}

/// Strikes something from a list of a dictionary.
fn unlist(doc: &mut lopdf::Document, holder: ObjectId, key: &[u8], what: ObjectId) {
    let keep = |list: &mut Vec<Object>| list.retain(|o| o.as_reference().ok() != Some(what));
    let Ok(dict) = doc.get_dictionary_mut(holder) else {
        return;
    };
    let id = match dict.get_mut(key) {
        Ok(Object::Array(list)) => return keep(list),
        Ok(Object::Reference(id)) => *id,
        _ => return,
    };
    if let Ok(Object::Array(list)) = doc.get_object_mut(id) {
        keep(list);
    }
}

/// Puts the boxes of a page into the order the Tab key goes through them.
/// Those that are not named follow, in the order they had.
pub fn set_order(bytes: &[u8], page: usize, order: &[usize]) -> Result<Vec<u8>> {
    let mut doc = load(bytes)?;
    let fields: std::collections::HashSet<ObjectId> = (raw_fields(&doc).into_iter())
        .flat_map(|r| r.widgets)
        .collect();
    let id = page_id(&doc, page)?;
    let mut list = attached(&doc, id);
    let is_box = |o: &Object| o.as_reference().is_ok_and(|id| fields.contains(&id));
    let places: Vec<usize> = (0..list.len()).filter(|i| is_box(&list[*i])).collect();
    let mut new: Vec<usize> = Vec::new();
    for at in order {
        if !places.contains(at) {
            return Err(gone());
        }
        if !new.contains(at) {
            new.push(*at);
        }
    }
    new.extend(places.iter().filter(|p| !order.contains(p)));
    let old = list.clone();
    for (to, from) in places.iter().zip(&new) {
        list[*to] = old[*from].clone();
    }
    attach(&mut doc, id, list)?;
    // An order by rows or columns would win over this one.
    let page = doc.get_dictionary_mut(id).map_err(fail)?;
    page.remove(b"Tabs");
    write(&mut doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: f32, y: f32) -> Area {
        Area {
            page: 1,
            x,
            y,
            w: 0.2,
            h: 0.05,
        }
    }

    /// A form with one field of each kind, on a page turned by `turn`.
    fn form(turn: i64) -> Vec<u8> {
        let size = crate::PageSize {
            width: 300.0,
            height: 400.0,
        };
        let blank = crate::Document::blank(&[size]).unwrap().to_bytes().unwrap();
        let mut doc = load(&blank).unwrap();
        let id = page_id(&doc, 1).unwrap();
        doc.get_dictionary_mut(id).unwrap().set("Rotate", turn);
        let mut out = write(&mut doc).unwrap();
        for (i, (name, kind)) in [
            ("Name", NewKind::Text(false)),
            ("Agree", NewKind::Check),
            ("City", NewKind::Choice(vec!["Giza".into(), "Cairo".into()])),
            ("Size", NewKind::Radio("Small".into())),
            ("Size", NewKind::Radio("كبير".into())),
            ("Signed", NewKind::Signature),
        ]
        .into_iter()
        .enumerate()
        {
            let place = area(0.1, 0.1 + 0.1 * i as f32);
            out = add_field(&out, name, &kind, place).unwrap();
        }
        out
    }

    fn value(bytes: &[u8], name: &str) -> String {
        let all = fields(bytes).unwrap();
        all.into_iter().find(|f| f.name == name).unwrap().value
    }

    fn put(bytes: &[u8], name: &str, value: &str) -> Result<Vec<u8>> {
        fill(bytes, &[(name.into(), value.into())])
    }

    /// The colour at a point of the first page, in points.
    fn seen(bytes: &[u8], x: f32, y: f32) -> [u8; 3] {
        let doc = crate::Document::from_bytes(bytes.to_vec()).unwrap();
        let (w, _) = {
            let size = doc.page_size(1).unwrap();
            (size.width, size.height)
        };
        let shot = doc.render(1, w as u32 * 2).unwrap();
        let i = (((y * 2.0) as u32 * shot.width + (x * 2.0) as u32) * 4) as usize;
        shot.rgba[i..i + 3].try_into().unwrap()
    }

    #[test]
    fn round_buttons_with_one_name_are_a_group() {
        let made = form(0);
        let all = fields(&made).unwrap();
        let size = all.iter().find(|f| f.name == "Size").unwrap();
        assert_eq!(size.kind, FieldKind::Radio);
        assert_eq!(size.options, ["Small", "كبير"]);
        let on = put(&made, "Size", "كبير").unwrap();
        assert_eq!(value(&on, "Size"), "كبير");
        // The second button is filled, the first is not.
        assert_eq!(seen(&on, 60.0, 210.0), [0; 3]);
        assert_eq!(seen(&on, 60.0, 170.0), [255; 3]);
        // One option stands once, and a name belongs to one field.
        let again = NewKind::Radio("Small".into());
        assert!(add_field(&made, "Size", &again, area(0.5, 0.5)).is_err());
        assert!(add_field(&made, "Name", &again, area(0.5, 0.5)).is_err());
        assert!(add_field(&made, "Size", &NewKind::Check, area(0.5, 0.5)).is_err());
    }

    #[test]
    fn boxes_are_found_moved_and_resized() {
        for turn in [0, 90, 180, 270] {
            let made = put(&form(turn), "Name", "Mona").unwrap();
            let all = boxes(&made).unwrap();
            let kinds: Vec<&str> = all.iter().map(|b| b.kind.name()).collect();
            assert_eq!(
                kinds,
                ["text", "check", "choice", "radio", "radio", "signature"]
            );
            let (w, h) = if turn % 180 == 0 {
                (300.0, 400.0)
            } else {
                (400.0, 300.0)
            };
            let want = [0.1 * w, 0.1 * h, 0.3 * w, 0.15 * h];
            for (a, b) in all[0].bounds.iter().zip(want) {
                assert!((a - b).abs() < 0.1, "{turn}: {:?}", all[0].bounds);
            }
            let to = [150.0, 200.0, 250.0, 260.0];
            let mut now = made;
            for i in [0, 1, 3] {
                now = place(&now, 1, all[i].at, to).unwrap();
                let there = boxes(&now).unwrap()[i].bounds;
                for (a, b) in there.iter().zip(to) {
                    assert!((a - b).abs() < 0.1, "{turn}: {there:?}");
                }
            }
            assert_eq!(value(&now, "Name"), "Mona");
            assert!(place(&now, 1, all[0].at, [900.0, 0.0, 950.0, 10.0]).is_err());
            assert!(place(&now, 1, 77, to).is_err());
        }
    }

    #[test]
    fn settings_are_kept_and_obeyed() {
        let made = form(0);
        let all = boxes(&made).unwrap();
        let mut name = all[0].settings.clone();
        name.name = "الاسم".into();
        name.tip = "Your full name".into();
        name.required = true;
        name.lines = true;
        name.limit = Some(10);
        name.default = "Mona".into();
        let now = change(&made, 1, all[0].at, &name).unwrap();
        assert_eq!(boxes(&now).unwrap()[0].settings, name);
        // Nobody had filled it in, so it holds what was asked.
        assert_eq!(value(&now, "الاسم"), "Mona");
        assert!(put(&now, "الاسم", "far more than ten").is_err());
        // What was typed stays when only the default changes.
        let typed = put(&now, "الاسم", "Omar").unwrap();
        name.default = "Sara".into();
        name.limit = None;
        let now = change(&typed, 1, all[0].at, &name).unwrap();
        assert_eq!(value(&now, "الاسم"), "Omar");
        assert!(put(&now, "الاسم", "far more than ten").is_ok());

        name.name = "City".into();
        assert!(change(&now, 1, all[0].at, &name).is_err());
        name.name = "a.b".into();
        assert!(change(&now, 1, all[0].at, &name).is_err());

        let mut city = all[2].settings.clone();
        city.choices = vec!["Cairo".into(), "أسوان".into()];
        city.default = "أسوان".into();
        let now = change(&now, 1, all[2].at, &city).unwrap();
        assert_eq!(value(&now, "City"), "أسوان");
        assert_eq!(boxes(&now).unwrap()[2].settings, city);
        city.default = "Giza".into();
        assert!(change(&now, 1, all[2].at, &city).is_err());
        city.choices.clear();
        assert!(change(&now, 1, all[2].at, &city).is_err());

        let mut agree = all[1].settings.clone();
        agree.default = "yes".into();
        let now = change(&now, 1, all[1].at, &agree).unwrap();
        assert_eq!(value(&now, "Agree"), "yes");

        let mut size = all[3].settings.clone();
        size.choices = vec!["Tiny".into()];
        size.default = "Tiny".into();
        size.read_only = true;
        let now = change(&now, 1, all[3].at, &size).unwrap();
        let list = fields(&now).unwrap();
        let group = list.iter().find(|f| f.name == "Size").unwrap();
        assert_eq!(group.options, ["Tiny", "كبير"]);
        assert_eq!(group.value, "Tiny");
        assert!(group.read_only && put(&now, "Size", "كبير").is_err());
        size.choices = vec!["كبير".into()];
        assert!(change(&now, 1, all[3].at, &size).is_err());
    }

    #[test]
    fn a_box_goes_and_its_field_with_the_last_one() {
        let made = put(&form(0), "Size", "Small").unwrap();
        let radio = |bytes: &[u8]| -> Vec<FieldBox> {
            let all = boxes(bytes).unwrap();
            all.into_iter().filter(|b| b.field == "Size").collect()
        };
        let one = remove(&made, 1, radio(&made)[0].at).unwrap();
        assert_eq!(radio(&one).len(), 1);
        assert_eq!(value(&one, "Size"), "");
        let none = remove(&one, 1, radio(&one)[0].at).unwrap();
        let names: Vec<String> = (fields(&none).unwrap().into_iter())
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Name", "Agree", "City", "Signed"]);
    }

    #[test]
    fn the_tab_key_goes_in_the_order_that_is_asked() {
        let made = form(0);
        let at: Vec<usize> = boxes(&made).unwrap().iter().map(|b| b.at).collect();
        let now = set_order(&made, 1, &[at[2], at[0]]).unwrap();
        let names: Vec<String> = (boxes(&now).unwrap().into_iter())
            .map(|b| b.field)
            .collect();
        assert_eq!(names, ["City", "Name", "Agree", "Size", "Size", "Signed"]);
        assert!(set_order(&made, 1, &[99]).is_err());
    }
}
