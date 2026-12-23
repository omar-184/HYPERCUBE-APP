//! The person's choices in the Settings menu: look, language, how dates are
//! read, the name on comments, and clearing what the app keeps.

use std::cell::Cell;
use std::path::PathBuf;

use hc_ui::{Language, Theme, leftovers};
use slint::ComponentHandle;

use crate::ui::{AppWindow, ChoicesBridge, Theme as Look};
use crate::{language, save_settings, with_state};

/// The values of the rows in Settings, in the order they show them.
const LOOKS: [Option<Theme>; 3] = [None, Some(Theme::Light), Some(Theme::Dark)];
const LANGUAGES: [Option<Language>; 3] = [None, Some(Language::English), Some(Language::Arabic)];
const DATES: [Option<bool>; 3] = [None, Some(false), Some(true)];

type Then = Box<dyn FnOnce(&AppWindow)>;

thread_local! {
    /// What waits for the person's name.
    static WAITING: Cell<Option<Then>> = const { Cell::new(None) };
    /// They would rather not say, for as long as the app runs.
    static DECLINED: Cell<bool> = const { Cell::new(false) };
}

fn place<T: PartialEq>(all: &[T], one: &T) -> i32 {
    all.iter().position(|x| x == one).unwrap_or(0) as i32
}

fn pick<T: Copy>(all: &[T], i: i32) -> T {
    all[(i.max(0) as usize).min(all.len() - 1)]
}

/// Has the editors read and sign by the settings.
pub fn apply() {
    let (first, name) = with_state(|s| (s.settings.month_first, s.settings.name.clone()));
    hc_office::book::set_month_first(first.unwrap_or_else(hc_platform::region::month_first));
    hc_office::author::set(&name);
    with_state(|s| {
        if let Some(st) = &mut s.word {
            st.word.sign();
        }
    });
}

/// Shows the choices as they are set.
pub fn show(ui: &AppWindow) {
    let b = ui.global::<ChoicesBridge>();
    with_state(|s| {
        b.set_look(place(&LOOKS, &s.settings.theme));
        b.set_language(place(&LANGUAGES, &s.settings.language));
        b.set_dates(place(&DATES, &s.settings.month_first));
        b.set_name(s.settings.name.as_str().into());
        b.set_recent(s.settings.recent.len() as i32);
    });
}

/// The light and dark button on Home: the other of what is seen now.
pub fn other_look(ui: &AppWindow) {
    let dark = ui.global::<Look>().get_dark();
    set_look(ui, Some(if dark { Theme::Light } else { Theme::Dark }));
}

/// The language button on Home.
pub fn other_language(ui: &AppWindow) {
    let other = match language() {
        Language::English => Language::Arabic,
        Language::Arabic => Language::English,
    };
    set_language(ui, Some(other));
}

fn set_look(ui: &AppWindow, look: Option<Theme>) {
    with_state(|s| s.settings.theme = look);
    save_settings();
    crate::apply_look(ui);
    show(ui);
}

fn set_language(ui: &AppWindow, language: Option<Language>) {
    with_state(|s| s.settings.language = language);
    save_settings();
    crate::apply_look(ui);
    let query = ui.get_tool_query();
    crate::show_tools(ui, &query);
    crate::update_page_label(ui);
    show(ui);
    measure(ui);
}

/// Whether there is a name to sign with, or they would rather not give one.
pub fn settled() -> bool {
    DECLINED.get() || with_state(|s| !s.settings.name.is_empty())
}

/// Does `then` once the person has said what name to sign with, or that they
/// would rather not; at once when that is settled.
pub fn signed(ui: &AppWindow, then: impl FnOnce(&AppWindow) + 'static) {
    if settled() {
        then(ui);
        return;
    }
    WAITING.set(Some(Box::new(then)));
    ui.global::<ChoicesBridge>().set_ask_name(true);
}

fn answered(ui: &AppWindow) {
    ui.global::<ChoicesBridge>().set_ask_name(false);
    if let Some(then) = WAITING.take() {
        then(ui);
    }
}

fn set_name(name: &str) {
    with_state(|s| s.settings.name = hc_ui::settings::tidy_name(name));
    apply();
}

/// What "Delete temporary files" would delete. Looking can take a while, so
/// this runs beside the window. `open` are the files in the tabs.
fn temporary(updates: Option<PathBuf>, open: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = leftovers::find();
    found.extend(updates);
    #[cfg(target_os = "android")]
    found.extend(crate::android::finished_copies(open));
    #[cfg(not(target_os = "android"))]
    let _ = open;
    found
}

fn in_tabs() -> Vec<PathBuf> {
    with_state(|s| s.tabs.list().iter().map(|t| t.path.clone()).collect())
}

/// Finds out how much there is to delete, and shows it.
fn measure(ui: &AppWindow) {
    let bridge = ui.global::<ChoicesBridge>();
    bridge.set_temporary("".into());
    bridge.set_can_delete(false);
    let (updates, open) = (crate::updates::leftover(), in_tabs());
    let lang = language();
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let size = leftovers::size(&temporary(updates, &open));
        let _ = w.upgrade_in_event_loop(move |ui| {
            let bridge = ui.global::<ChoicesBridge>();
            bridge.set_can_delete(size > 0);
            bridge.set_temporary(held(size, lang).into());
        });
    });
}

fn held(size: u64, lang: Language) -> String {
    match (size, lang) {
        (0, Language::English) => "There are none.".into(),
        (0, Language::Arabic) => "لا يوجد شيء منها.".into(),
        (n, Language::English) => format!("They take up {}.", crate::file_size(n)),
        (n, Language::Arabic) => {
            format!("حجمها \u{2066}{}\u{2069}.", crate::file_size(n))
        }
    }
}

fn delete(ui: &AppWindow) {
    let (updates, open) = (crate::updates::leftover(), in_tabs());
    let w = ui.as_weak();
    ui.global::<ChoicesBridge>().set_can_delete(false);
    std::thread::spawn(move || {
        let found = temporary(updates, &open);
        leftovers::delete(&found);
        let _ = w.upgrade_in_event_loop(move |ui| {
            // Copies that are gone cannot be opened from the list.
            with_state(|s| s.settings.recent.retain(|f| !found.contains(f)));
            save_settings();
            crate::show_recent(&ui);
            show(&ui);
            measure(&ui);
        });
    });
}

fn ask_to_delete(ui: &AppWindow) {
    if !cfg!(target_os = "android") {
        delete(ui);
        return;
    }
    // On a phone these are also the copies that open files are.
    let (title, text, answers) = match language() {
        Language::English => (
            "Delete temporary files?",
            "This deletes the app's own copies of files you opened from other apps, and takes them off the recent list. The files themselves stay where they are. Copies with changes that are not saved to the file are kept.",
            ["Cancel", "Delete"],
        ),
        Language::Arabic => (
            "حذف الملفات المؤقتة؟",
            "سيحذف هذا نسخ التطبيق من الملفات التي فتحتها من تطبيقات أخرى ويزيلها من قائمة الملفات الأخيرة. تبقى الملفات نفسها في مكانها، وتبقى النسخ التي فيها تغييرات لم تُحفظ في الملف.",
            ["إلغاء", "حذف"],
        ),
    };
    crate::ask::ask(ui, title, text, &answers, |ui, answer| {
        if answer == 1 {
            delete(ui);
        }
    });
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<ChoicesBridge>();
    let w = ui.as_weak();
    b.on_pick_look(move |i| set_look(&w.unwrap(), pick(&LOOKS, i)));
    let w = ui.as_weak();
    b.on_pick_language(move |i| set_language(&w.unwrap(), pick(&LANGUAGES, i)));
    let w = ui.as_weak();
    b.on_pick_dates(move |i| {
        with_state(|s| s.settings.month_first = pick(&DATES, i));
        save_settings();
        apply();
        show(&w.unwrap());
    });
    b.on_set_name(|name| set_name(&name));
    let w = ui.as_weak();
    b.on_clear_recent(move || {
        let ui = w.unwrap();
        ui.invoke_clear_recent();
        show(&ui);
    });
    let w = ui.as_weak();
    b.on_delete_temporary(move || ask_to_delete(&w.unwrap()));
    let w = ui.as_weak();
    b.on_give_name(move |name| {
        set_name(&name);
        save_settings();
        answered(&w.unwrap());
    });
    let w = ui.as_weak();
    b.on_no_name(move || {
        DECLINED.set(true);
        answered(&w.unwrap());
    });
    let w = ui.as_weak();
    ui.on_settings_changed(move |open| {
        let ui = w.unwrap();
        if open {
            show(&ui);
            measure(&ui);
        } else {
            save_settings();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_has_its_place_in_its_row() {
        for (i, look) in LOOKS.iter().enumerate() {
            assert_eq!(place(&LOOKS, look), i as i32);
            assert_eq!(pick(&LOOKS, i as i32), *look);
        }
        assert_eq!(pick(&DATES, -1), None);
        assert_eq!(pick(&DATES, 9), Some(true));
        assert_eq!(pick(&LANGUAGES, 2), Some(Language::Arabic));
    }

    #[test]
    fn what_there_is_to_delete_is_said_in_words() {
        assert_eq!(held(0, Language::English), "There are none.");
        assert_eq!(held(3 << 20, Language::English), "They take up 3.0 MB.");
        assert!(held(3 << 20, Language::Arabic).contains("3.0 MB"));
    }
}
