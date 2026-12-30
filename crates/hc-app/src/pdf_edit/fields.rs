//! The fields of a form on the open PDF: drawing new ones, and the sheet with
//! their settings. Picking, moving and pulling them is in `placed.rs`.

use std::cell::RefCell;

use hc_pdf::forms::boxes::{self, BoxKind, FieldBox, Settings};
use hc_pdf::forms::{NewKind, add_field};
use hc_pdf::markup::Area;
use slint::ComponentHandle;

use super::placed::{Open, fields_now, number, open};
use super::{changed, say, size_of, with, words};
use crate::ui::{AppWindow, PlacedBridge};

/// A kind of field that can be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Make {
    Text,
    Check,
    Radio,
    Choice,
    Signature,
}

impl Make {
    pub const ALL: [Make; 5] = [
        Make::Text,
        Make::Check,
        Make::Radio,
        Make::Choice,
        Make::Signature,
    ];

    /// The name of its button.
    pub fn id(self) -> &'static str {
        match self {
            Make::Text => "text-field",
            Make::Check => "check-box",
            Make::Radio => "round-button",
            Make::Choice => "dropdown",
            Make::Signature => "sign-field",
        }
    }

    pub fn from_id(id: &str) -> Option<Make> {
        Make::ALL.into_iter().find(|m| m.id() == id)
    }

    fn kind(self) -> BoxKind {
        match self {
            Make::Text => BoxKind::Text,
            Make::Check => BoxKind::Check,
            Make::Radio => BoxKind::Radio,
            Make::Choice => BoxKind::Choice,
            Make::Signature => BoxKind::Signature,
        }
    }

    /// The box of a press without a drag: the usual size, from there on.
    pub fn usual(self, [x, y]: [f32; 2]) -> [f32; 4] {
        let (w, h) = match self {
            Make::Text | Make::Choice => (150.0, 20.0),
            Make::Check | Make::Radio => (14.0, 14.0),
            Make::Signature => (160.0, 48.0),
        };
        [x, y, x + w, y + h]
    }

    /// What new ones are called, with a number behind it.
    fn word(self) -> String {
        match self {
            Make::Text => words("Text", "نص"),
            Make::Check => words("Check box", "مربع اختيار"),
            Make::Radio => words("Choice", "اختيار"),
            Make::Choice => words("List", "قائمة"),
            Make::Signature => words("Signature", "توقيع"),
        }
    }
}

/// What the open sheet is about.
#[derive(Clone)]
pub enum About {
    /// A new field on a page, from 0.
    New(Make, usize, [f32; 4]),
    Old(FieldBox),
}

thread_local! {
    /// The group the last round button went into: the next one joins it.
    static GROUP: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Said when the tool is taken out.
pub fn hint(make: Option<Make>) -> String {
    match make {
        Some(_) => words(
            "Drag a box where the field goes, or click a field to change it. Esc stops.",
            "اسحب مربعًا في مكان الحقل، أو انقر حقلًا لتغييره. زر Esc للتوقف.",
        ),
        None => words(
            "Click a field to change it, or drag it to move it. Esc stops.",
            "انقر حقلًا لتغييره، أو اسحبه لنقله. زر Esc للتوقف.",
        ),
    }
}

/// The boxes with their places in the order of the Tab key, page by page.
pub fn numbered(list: &[FieldBox]) -> impl Iterator<Item = (usize, &FieldBox)> {
    let mut page = 0;
    let mut n = 0;
    list.iter().map(move |f| {
        if f.page != page {
            (page, n) = (f.page, 0);
        }
        n += 1;
        (n, f)
    })
}

/// What stands on its frame.
pub fn label(f: &FieldBox) -> String {
    match (f.kind, f.settings.choices.first()) {
        (BoxKind::Radio, Some(option)) => format!("{}: {option}", f.settings.name),
        _ => f.settings.name.clone(),
    }
}

/// `word` with the first number that no field has yet.
fn free_name(word: &str, taken: &[FieldBox]) -> String {
    (1..)
        .map(|n| format!("{word} {n}"))
        .find(|name| taken.iter().all(|f| f.field != *name))
        .unwrap_or_default()
}

/// The sheet for a new field.
pub fn open_new(ui: &AppWindow, make: Make, page: usize, bounds: [f32; 4]) {
    let all = fields_now();
    let mut settings = Settings {
        name: free_name(&make.word(), &all),
        ..Settings::default()
    };
    if make == Make::Radio {
        let group = GROUP.with_borrow(Clone::clone);
        let same: Vec<&FieldBox> = (all.iter())
            .filter(|f| f.kind == BoxKind::Radio && f.field == group)
            .collect();
        if let Some(first) = same.first() {
            settings = first.settings.clone();
        }
        let word = words("Option", "خيار");
        let option = (1..)
            .map(|n| format!("{word} {n}"))
            .find(|o| same.iter().all(|f| f.settings.choices.first() != Some(o)));
        settings.choices = option.into_iter().collect();
    }
    let here = all.iter().filter(|f| f.page == page + 1).count() + 1;
    fill(ui, make.kind(), &settings, (here, here));
    let b = ui.global::<PlacedBridge>();
    b.set_old(false);
    open(ui, Open::Field(About::New(make, page, bounds)), "field");
}

/// The sheet for a field of a page, from 1.
pub fn open_at(ui: &AppWindow, page: usize, at: usize) {
    let all = fields_now();
    let here: Vec<&FieldBox> = all.iter().filter(|f| f.page == page).collect();
    let Some(n) = here.iter().position(|f| f.at == at) else {
        return;
    };
    let field = here[n].clone();
    if field.signed {
        return say(
            ui,
            &words(
                "This field holds a signature and stays as it is.",
                "هذا الحقل يحتوي على توقيع ويبقى كما هو.",
            ),
        );
    }
    fill(ui, field.kind, &field.settings, (n + 1, here.len()));
    let b = ui.global::<PlacedBridge>();
    b.set_old(true);
    open(ui, Open::Field(About::Old(field)), "field");
}

fn fill(ui: &AppWindow, kind: BoxKind, s: &Settings, (n, count): (usize, usize)) {
    let b = ui.global::<PlacedBridge>();
    b.set_field_kind(kind.name().into());
    b.set_field_name(s.name.as_str().into());
    b.set_field_tip(s.tip.as_str().into());
    b.set_field_required(s.required);
    b.set_field_locked(s.read_only);
    b.set_field_lines(s.lines);
    let limit = s.limit.map(|n| n.to_string()).unwrap_or_default();
    b.set_field_limit(limit.into());
    b.set_field_choices(s.choices.join("\n").into());
    b.set_field_default(s.default.as_str().into());
    let on = match kind {
        BoxKind::Radio => s.choices.first().is_some_and(|c| *c == s.default),
        _ => s.default == "yes",
    };
    b.set_field_on(on);
    b.set_field_order(n.to_string().into());
    b.set_field_count(count as i32);
}

/// What the sheet says, over what the field had.
fn read(b: &PlacedBridge, kind: BoxKind, had: &Settings) -> Result<Settings, String> {
    let not = words("This is not a number", "هذا ليس رقمًا");
    let text = b.get_field_choices();
    let choices = match kind {
        BoxKind::Choice => (text.lines().map(|l| l.trim().to_string()))
            .filter(|l| !l.is_empty())
            .collect(),
        BoxKind::Radio => vec![text.trim().to_string()],
        _ => Vec::new(),
    };
    let default = match kind {
        BoxKind::Text | BoxKind::Choice => b.get_field_default().into(),
        BoxKind::Check if b.get_field_on() => "yes".into(),
        BoxKind::Radio if b.get_field_on() => choices[0].clone(),
        // Another button of the group is on from the start.
        BoxKind::Radio if had.choices.first() != Some(&had.default) => had.default.clone(),
        _ => String::new(),
    };
    let limit = match b.get_field_limit().trim() {
        "" => None,
        n if kind == BoxKind::Text => Some(number(n, &not)?).filter(|n| *n > 0),
        _ => None,
    };
    Ok(Settings {
        name: b.get_field_name().trim().into(),
        tip: b.get_field_tip().trim().into(),
        required: b.get_field_required(),
        read_only: b.get_field_locked(),
        lines: b.get_field_lines() && kind == BoxKind::Text,
        limit,
        choices,
        default,
    })
}

/// The file as it is now.
fn now() -> Result<Vec<u8>, String> {
    let file = with(|p| p.file().to_path_buf()).ok_or("no PDF is open")?;
    std::fs::read(file).map_err(|e| e.to_string())
}

/// Writes what the sheet says.
pub fn apply(ui: &AppWindow, about: &About) -> Result<(), String> {
    let b = ui.global::<PlacedBridge>();
    let told = |e: hc_pdf::PdfError| e.to_string();
    let mut bytes = now()?;
    let (page, at, new) = match about {
        About::Old(f) => (f.page, f.at, read(&b, f.kind, &f.settings)?),
        About::New(make, page, [l, t, r, bottom]) => {
            let mut new = read(&b, make.kind(), &Settings::default())?;
            let kind = match make {
                Make::Text => NewKind::Text(new.lines),
                Make::Check => NewKind::Check,
                Make::Radio => NewKind::Radio(new.choices[0].clone()),
                Make::Choice => NewKind::Choice(new.choices.clone()),
                Make::Signature => NewKind::Signature,
            };
            let (w, h) = size_of(*page);
            let area = Area {
                page: page + 1,
                x: l / w,
                y: t / h,
                w: (r - l).max(6.0) / w,
                h: (bottom - t).max(6.0) / h,
            };
            bytes = add_field(&bytes, &new.name, &kind, area).map_err(told)?;
            let all = boxes::boxes(&bytes).map_err(told)?;
            let made = all.iter().rfind(|f| f.page == page + 1);
            let made = made.ok_or("this field is no longer there")?;
            if *make == Make::Radio {
                GROUP.set(new.name.clone());
                if new.default.is_empty() {
                    new.default = made.settings.default.clone();
                }
            }
            (page + 1, made.at, new)
        }
    };
    bytes = boxes::change(&bytes, page, at, &new).map_err(told)?;
    let all = boxes::boxes(&bytes).map_err(told)?;
    let mut order: Vec<usize> = (all.iter().filter(|f| f.page == page))
        .map(|f| f.at)
        .collect();
    let not = words("This is not a number", "هذا ليس رقمًا");
    let wanted = number(&b.get_field_order(), &not)?.clamp(1, order.len().max(1)) - 1;
    if let Some(is) = order.iter().position(|a| *a == at)
        && is != wanted
    {
        order.remove(is);
        order.insert(wanted, at);
        bytes = boxes::set_order(&bytes, page, &order).map_err(told)?;
    }
    changed(ui, &bytes, page - 1)?;
    super::placed::show(ui);
    Ok(())
}

/// Takes the field of the sheet away.
pub fn remove(ui: &AppWindow, about: &About) -> Result<(), String> {
    let About::Old(f) = about else {
        return Ok(());
    };
    let bytes = boxes::remove(&now()?, f.page, f.at).map_err(|e| e.to_string())?;
    changed(ui, &bytes, f.page - 1)?;
    super::placed::show(ui);
    Ok(())
}

/// Moves a box of a page (from 0) or gives it another size.
pub fn place(ui: &AppWindow, page: usize, at: usize, to: [f32; 4]) -> Result<(), String> {
    let bytes = boxes::place(&now()?, page + 1, at, to).map_err(|e| e.to_string())?;
    changed(ui, &bytes, page)?;
    super::placed::show(ui);
    Ok(())
}

/// The sheet with everything a kind of field has: "field-text" and so on.
#[cfg(test)]
pub fn sheet_example(ui: &AppWindow, id: &str) {
    let make = Make::ALL
        .into_iter()
        .find(|m| id.ends_with(m.kind().name()));
    let settings = Settings {
        name: "Name of the patient".into(),
        choices: vec!["Cairo".into(), "Giza".into()],
        ..Settings::default()
    };
    fill(ui, make.unwrap_or(Make::Text).kind(), &settings, (2, 7));
}

#[cfg(test)]
mod tests {
    use super::super::placed::tests::{app, draw};
    use super::super::placed::{is_out, start, wire};
    use super::*;
    use slint::Model;

    fn found() -> Vec<FieldBox> {
        boxes::boxes(&now().unwrap()).unwrap()
    }

    #[test]
    fn fields_are_drawn_changed_ordered_and_removed() {
        let ui = app("fields.pdf");
        wire(&ui);
        let b = ui.global::<PlacedBridge>();
        start(&ui, "text-field");
        draw(&ui, [10.0, 10.0], [90.0, 24.0]);
        assert!(b.get_sheet() == "field" && !b.get_old());
        b.set_field_name("Name".into());
        b.set_field_required(true);
        b.set_field_limit("\u{661}\u{660}".into());
        b.set_field_default("far more than ten letters".into());
        b.invoke_apply();
        assert!(!b.get_error().is_empty() && found().is_empty());
        b.set_field_default("Mona".into());
        b.invoke_apply();
        assert_eq!(b.get_sheet(), "");
        let made = found();
        assert_eq!(made[0].settings.limit, Some(10));
        assert!(made[0].settings.required);
        assert_eq!(made[0].settings.default, "Mona");
        assert_eq!(b.get_frames().row_count(), 1);

        // Round buttons that follow each other are one group, and a press
        // alone makes one of the usual size.
        start(&ui, "round-button");
        draw(&ui, [10.0, 40.0], [10.0, 40.0]);
        b.set_field_name("Size".into());
        b.set_field_choices("Small".into());
        b.set_field_on(true);
        b.invoke_apply();
        draw(&ui, [40.0, 40.0], [40.0, 40.0]);
        assert_eq!(b.get_field_name(), "Size");
        assert!(!b.get_field_on());
        b.set_field_choices("Large".into());
        b.invoke_apply();
        let all = found();
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].settings.default, "Small");
        assert!((all[1].bounds[2] - all[1].bounds[0] - 14.0).abs() < 0.5);

        start(&ui, "dropdown");
        draw(&ui, [100.0, 40.0], [180.0, 54.0]);
        b.set_field_choices("".into());
        b.invoke_apply();
        assert!(!b.get_error().is_empty());
        b.set_field_choices("Cairo\n\nGiza\n".into());
        b.set_field_order("1".into());
        b.invoke_apply();
        assert_eq!(found()[0].settings.choices, ["Cairo", "Giza"]);

        // Fields that are there: moved, changed and removed.
        start(&ui, "form");
        draw(&ui, [50.0, 17.0], [60.0, 67.0]);
        let name = found().into_iter().find(|f| f.field == "Name").unwrap();
        assert!((name.bounds[1] - 60.0).abs() < 1.5, "{:?}", name.bounds);
        draw(&ui, [60.0, 67.0], [60.0, 67.0]);
        assert!(b.get_old() && b.get_field_name() == "Name");
        assert_eq!(b.get_field_order(), "2");
        b.set_field_name("Size".into());
        b.invoke_apply();
        assert!(!b.get_error().is_empty());
        b.invoke_remove();
        assert_eq!((b.get_sheet().as_str(), found().len()), ("", 3));
        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(found().len(), 4);
        start(&ui, "form");
        assert!(!is_out());
    }

    /// Blackening is another tool of the tabs; what it finds are marks.
    #[test]
    fn what_is_to_be_blackened_is_found_and_can_be_taken_off() {
        use hc_pdf::private::Hits;
        let ui = app("blacken.pdf");
        crate::marking::wire(&ui);
        let file = with(|p| p.file().to_path_buf());
        crate::with_state(|s| s.file = file);
        crate::marking::start(&ui, "redact");
        assert!(ui.get_mark_mode() && ui.get_mark_finds());
        let area = |x| Area {
            page: 1,
            x,
            y: 0.2,
            w: 0.2,
            h: 0.05,
        };
        let mut hits = Hits {
            areas: vec![area(0.1), area(0.5)],
            count: 2,
            pictures: vec![2, 3, 4],
        };
        crate::marking::mark_found(&ui, &hits);
        assert_eq!(ui.get_marks().row_count(), 2);
        let told = ui.get_mark_status();
        assert!(told.contains("2-4"), "{told}");
        // A press on one takes it off; a step back takes the rest.
        ui.invoke_mark_add(1, 0.55, 0.22, 0.0, 0.0);
        assert_eq!(ui.get_marks().row_count(), 1);
        hits.areas.truncate(1);
        crate::marking::mark_found(&ui, &hits);
        assert_eq!(ui.get_marks().row_count(), 1);
        ui.invoke_mark_undo();
        assert_eq!(ui.get_marks().row_count(), 0);
    }
}
