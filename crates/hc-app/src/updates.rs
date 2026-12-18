//! The update check on the Home screen: on unless switched off, run once
//! each time the app opens, in the background, and quiet when it fails.

use std::cell::RefCell;

use hc_platform::update;
use slint::{ComponentHandle, SharedString};

use crate::ui::{AppWindow, UpdateBridge};
use crate::{save_settings, with_state};

thread_local! {
    /// The page of the newer release found, for "See what's new".
    static PAGE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Shows the switch, wires it, and starts the check when it is on.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<UpdateBridge>();
    let on = with_state(|s| s.settings.check_updates);
    bridge.set_check(on);
    bridge.set_available(update::available());
    let w = ui.as_weak();
    bridge.on_set_check(move |on| {
        let ui = w.unwrap();
        with_state(|s| s.settings.check_updates = on);
        save_settings();
        let bridge = ui.global::<UpdateBridge>();
        bridge.set_check(on);
        if !on {
            bridge.set_newer(SharedString::new());
        }
    });
    bridge.on_open_page(|| {
        let Some(page) = PAGE.with(|p| p.borrow().clone()) else {
            return;
        };
        #[cfg(target_os = "android")]
        if !crate::android::open_page(&page) {
            eprintln!("could not open {page}");
        }
        #[cfg(not(target_os = "android"))]
        if let Err(e) = update::open_page(&page) {
            eprintln!("could not open {page}: {e}");
        }
    });
    if on && update::available() {
        start(ui);
    }
}

fn start(ui: &AppWindow) {
    let w = ui.as_weak();
    let spawned = std::thread::Builder::new()
        .name("update check".into())
        .spawn(move || {
            let found = match update::newer() {
                Ok(found) => found,
                // no connection or not on this system: say nothing
                Err(e) => {
                    eprintln!("{e}");
                    None
                }
            };
            let Some(release) = found else { return };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                let bridge = ui.global::<UpdateBridge>();
                if bridge.get_check() {
                    PAGE.with(|p| *p.borrow_mut() = Some(release.page.clone()));
                    bridge.set_newer(release.version.into());
                }
            });
        });
    if let Err(e) = spawned {
        eprintln!("could not start the update check: {e}");
    }
}
