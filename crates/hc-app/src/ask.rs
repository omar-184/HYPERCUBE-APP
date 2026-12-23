//! A question with a few answers to press, over the whole window.

use std::cell::RefCell;
use std::collections::VecDeque;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, AskBridge};

struct Question {
    title: String,
    text: String,
    answers: Vec<SharedString>,
    then: Then,
}

type Then = Box<dyn FnOnce(&AppWindow, usize)>;

thread_local! {
    /// What the answer to the open question does.
    static THEN: RefCell<Option<Then>> = const { RefCell::new(None) };
    /// Questions that wait for the open one.
    static NEXT: RefCell<VecDeque<Question>> = const { RefCell::new(VecDeque::new()) };
}

/// Asks, after the question that is open. The first answer is the one Esc
/// gives, the last the one Enter gives.
pub fn ask(
    ui: &AppWindow,
    title: &str,
    text: &str,
    answers: &[&str],
    then: impl FnOnce(&AppWindow, usize) + 'static,
) {
    let question = Question {
        title: title.into(),
        text: text.into(),
        answers: answers.iter().map(|a| (*a).into()).collect(),
        then: Box::new(then),
    };
    if THEN.with_borrow(Option::is_some) {
        NEXT.with_borrow_mut(|n| n.push_back(question));
    } else {
        show(ui, question);
    }
}

fn show(ui: &AppWindow, q: Question) {
    THEN.set(Some(q.then));
    let bridge = ui.global::<AskBridge>();
    bridge.set_answers(ModelRc::new(VecModel::from(q.answers)));
    bridge.set_title(q.title.into());
    bridge.set_text(q.text.into());
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.global::<AskBridge>().on_answer(move |i| {
        let ui = w.unwrap();
        ui.global::<AskBridge>().set_text("".into());
        if let Some(then) = THEN.take() {
            then(&ui, i.max(0) as usize);
        }
        if THEN.with_borrow(Option::is_none)
            && let Some(q) = NEXT.with_borrow_mut(VecDeque::pop_front)
        {
            show(&ui, q);
        }
    });
}
