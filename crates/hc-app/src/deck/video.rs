//! Making a film of the show, beside the work that goes on.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hc_office::deck::{Deck, Film};
use slint::ComponentHandle;

use super::say;
use crate::ui::AppWindow;
use crate::{file_name, language, with_state};
use hc_ui::Language;

pub use hc_office::deck::VIDEO;

thread_local! {
    /// Stops the film that is being made; its other end is gone when that
    /// is over.
    static STOP: RefCell<std::sync::Weak<AtomicBool>> = RefCell::default();
}

/// What was asked for in the form.
fn wished(given: &[(String, String)]) -> Film {
    let told = |key: &str| given.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim());
    let mut film = Film::default();
    if let Some(high) = told("height").and_then(|v| v.parse().ok()) {
        film.height = high;
    }
    if let Some(seconds) = told("seconds").and_then(|v| v.parse().ok()) {
        film.seconds = seconds;
    }
    film
}

/// While a film is being made, offers to stop that; false when none is.
pub fn asks_to_stop(ui: &AppWindow) -> bool {
    let Some(stop) = STOP.with_borrow(std::sync::Weak::upgrade) else {
        return false;
    };
    let (title, text, answers) = match language() {
        Language::English => (
            "A video is being made",
            "Only one can be made at a time.",
            ["Keep going", "Stop it"],
        ),
        Language::Arabic => (
            "يجري إنشاء فيديو",
            "يمكن إنشاء فيديو واحد فقط في كل مرة.",
            ["متابعة", "إيقاف"],
        ),
    };
    crate::ask::ask(ui, title, text, &answers, move |_, answer| {
        if answer == 1 {
            stop.store(true, Ordering::Relaxed);
        }
    });
    true
}

/// Asks where the film goes and makes it.
pub fn make(ui: &AppWindow, given: &[(String, String)]) {
    if asks_to_stop(ui) {
        return;
    }
    let film = wished(given);
    let Some(path) = with_state(|s| s.file.clone()) else {
        return;
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut dialog = crate::dialog::FileDialog::new()
        .add_filter("MP4", &["mp4"])
        .set_file_name(format!("{stem}.mp4"));
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.save_file() else {
        return;
    };
    let slides = with_state(|s| s.deck.as_ref().map(|st| st.deck.to_pptx()));
    let slides = match slides {
        Some(Ok(slides)) => slides,
        Some(Err(e)) => return failed(ui, &e.0),
        None => return,
    };
    let stop = Arc::new(AtomicBool::new(false));
    STOP.set(Arc::downgrade(&stop));
    progress(ui, 0.0);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut last = Instant::now();
        let mut told = |done: f32| {
            if last.elapsed() > Duration::from_secs(1) {
                last = Instant::now();
                let _ = weak.upgrade_in_event_loop(move |ui| progress(&ui, done));
            }
            !stop.load(Ordering::Relaxed)
        };
        let made = Deck::open("film.pptx", &slides).and_then(|d| d.film_to(film, &out, &mut told));
        drop(stop);
        let _ = weak.upgrade_in_event_loop(move |ui| match made {
            Ok(true) => {
                let name = file_name(&out);
                say(
                    &ui,
                    format!("The video is ready: {name}"),
                    format!("الفيديو جاهز: {name}"),
                );
                crate::dialog::written(&out, true);
            }
            Ok(false) => say(
                &ui,
                "The video was stopped".into(),
                "أُوقف إنشاء الفيديو".into(),
            ),
            Err(e) => failed(&ui, &e.0),
        });
    });
}

fn progress(ui: &AppWindow, done: f32) {
    let part = (done * 100.0).round();
    say(
        ui,
        format!("Making the video: {part}%"),
        format!("جارٍ إنشاء الفيديو: {part}٪"),
    );
}

fn failed(ui: &AppWindow, why: &str) {
    say(
        ui,
        format!("Could not make the video: {why}"),
        format!("تعذّر إنشاء الفيديو: {why}"),
    );
}
