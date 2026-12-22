//! A question with a few answers to press, over the whole window.

use std::cell::RefCell;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, AskBridge};

type Then = Box<dyn FnOnce(&AppWindow, usize)>;

thread_local! {
    /// What the answer to the open question does.
    static THEN: RefCell<Option<Then>> = const { RefCell::new(None) };
}

/// Asks. The first answer is the one Esc gives, the last the one Enter
/// gives.
pub fn ask(
    ui: &AppWindow,
    title: &str,
    text: &str,
    answers: &[&str],
    then: impl FnOnce(&AppWindow, usize) + 'static,
) {
    THEN.set(Some(Box::new(then)));
    let bridge = ui.global::<AskBridge>();
    let answers: Vec<SharedString> = answers.iter().map(|a| (*a).into()).collect();
    bridge.set_answers(ModelRc::new(VecModel::from(answers)));
    bridge.set_title(title.into());
    bridge.set_text(text.into());
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.global::<AskBridge>().on_answer(move |i| {
        let ui = w.unwrap();
        ui.global::<AskBridge>().set_text("".into());
        if let Some(then) = THEN.take() {
            then(&ui, i.max(0) as usize);
        }
    });
}
