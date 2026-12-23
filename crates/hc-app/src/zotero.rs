//! Zotero's tools in the "All tools" panel: the switch that lets the app
//! talk to it, and the commands, which go on while Zotero's window is open.

use hc_office::word::zotero::{Answer, Link, SWITCH, State};
use hc_ui::Language;
use slint::ComponentHandle;

use crate::ui::AppWindow;
use crate::{all_tools, ask, language, reach, save_settings, with_state, word};

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Why a tool cannot be used now.
pub fn off(id: &str) -> Option<String> {
    let (on, busy) = with_state(|s| {
        let busy = s.word.as_ref().is_some_and(|st| st.zotero.is_some());
        (s.settings.zotero, busy)
    });
    if id == SWITCH {
        None
    } else if !on {
        Some(
            words(
                "press \"Zotero On or Off\" first",
                "اضغط «تشغيل Zotero أو إيقافه» أولًا",
            )
            .into(),
        )
    } else if busy {
        Some(
            words(
                "Zotero is waiting for you in its own window",
                "ينتظرك Zotero في نافذته",
            )
            .into(),
        )
    } else {
        None
    }
}

/// Uses a tool.
pub fn run(ui: &AppWindow, id: &str) {
    if id == SWITCH {
        switch(ui);
        return;
    }
    let w = ui.as_weak();
    let link = Link::start(id, move || {
        w.upgrade_in_event_loop(|ui| go_on(&ui)).ok();
    });
    match link {
        Ok(link) => {
            with_state(|s| {
                if let Some(st) = s.word.as_mut() {
                    st.zotero = Some(link);
                }
            });
            let text = words("Waiting for Zotero…", "في انتظار Zotero…");
            all_tools::say(ui, text, false);
            all_tools::refresh(ui);
        }
        Err(e) => all_tools::say(ui, &e.to_string(), true),
    }
}

/// Turns it on or off; turning it on is asked first.
pub fn switch(ui: &AppWindow) {
    if with_state(|s| s.settings.zotero) {
        set(ui, false);
        return;
    }
    ask::ask(
        ui,
        words("Turn on Zotero?", "تشغيل Zotero؟"),
        words(
            "Hypercube will talk to the Zotero program on this computer to add citations. Zotero can read and change the citations of the open Word file while it works. Nothing goes to the internet from Hypercube.",
            "سيتواصل Hypercube مع برنامج Zotero على هذا الجهاز لإضافة الاستشهادات. يستطيع Zotero قراءة الاستشهادات في ملف Word المفتوح وتغييرها أثناء عمله. لا يرسل Hypercube شيئًا إلى الإنترنت.",
        ),
        &[words("Cancel", "إلغاء"), words("Turn on", "تشغيل")],
        |ui, answer| {
            if answer == 1 {
                set(ui, true);
            }
        },
    );
}

fn set(ui: &AppWindow, on: bool) {
    with_state(|s| {
        s.settings.zotero = on;
        if !on && let Some(st) = s.word.as_mut() {
            st.zotero = None;
        }
    });
    save_settings();
    let text = if on {
        words("Zotero is on", "Zotero قيد التشغيل")
    } else {
        words("Zotero is off", "Zotero متوقف")
    };
    all_tools::say(ui, text, false);
    all_tools::refresh(ui);
    reach::show(ui);
}

/// Does what Zotero asked for in the open file.
pub fn go_on(ui: &AppWindow) {
    let Some((state, changed)) = with_state(|s| {
        let st = s.word.as_mut()?;
        let before = st.word.revision();
        let state = st.zotero.as_mut()?.poll(&mut st.word);
        if matches!(state, State::Done(_) | State::Failed(_)) {
            st.zotero = None;
        }
        Some((state, st.word.revision() != before))
    }) else {
        return;
    };
    if changed {
        word::show(ui, true);
    }
    match state {
        State::Waiting => {}
        State::Asks(question) => {
            let names: Vec<&str> = question
                .answers
                .iter()
                .map(|(a, _)| match a {
                    Answer::Ok => words("OK", "موافق"),
                    Answer::Cancel => words("Cancel", "إلغاء"),
                    Answer::Yes => words("Yes", "نعم"),
                    Answer::No => words("No", "لا"),
                })
                .collect();
            let numbers: Vec<i64> = question.answers.iter().map(|(_, n)| *n).collect();
            ask::ask(ui, "Zotero", &question.text, &names, move |ui, i| {
                with_state(|s| {
                    let link = s.word.as_mut().and_then(|st| st.zotero.as_mut());
                    if let (Some(link), Some(n)) = (link, numbers.get(i)) {
                        link.answer(*n);
                    }
                });
                go_on(ui);
            });
        }
        State::Done(done) => {
            let text = if done {
                words("Done in Zotero", "تم في Zotero")
            } else {
                words(
                    "Closed in Zotero without a change",
                    "أُغلق في Zotero دون تغيير",
                )
            };
            all_tools::say(ui, text, false);
            all_tools::refresh(ui);
        }
        State::Failed(why) => {
            let text = match language() {
                Language::Arabic if why.starts_with("Zotero is not running") => {
                    "برنامج Zotero لا يعمل: شغّله ثم حاول مرة أخرى".to_string()
                }
                _ => why,
            };
            all_tools::say(ui, &text, true);
            all_tools::refresh(ui);
        }
    }
}
