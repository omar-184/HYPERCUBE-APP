//! The switches in the settings menu for what may reach outside the app:
//! Zotero, dictionary and font downloads and outside control. The "All tools" panel
//! has the same three.

use slint::ComponentHandle;

use crate::ui::{AppWindow, ReachBridge};
use crate::{languages, outside, with_state, zotero};

/// Shows the switches as they are set.
pub fn show(ui: &AppWindow) {
    let bridge = ui.global::<ReachBridge>();
    let (zotero, languages, outside) =
        with_state(|s| (s.settings.zotero, s.settings.languages, s.settings.outside));
    bridge.set_zotero(zotero);
    bridge.set_languages(languages);
    bridge.set_outside(outside);
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<ReachBridge>();
    // Neither can work on a tablet or a phone.
    bridge.set_programs(hc_office::outside::AVAILABLE);
    let w = ui.as_weak();
    bridge.on_press_zotero(move || zotero::switch(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_press_languages(move || languages::switch(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_press_outside(move || outside::switch(&w.unwrap()));
    show(ui);
}
