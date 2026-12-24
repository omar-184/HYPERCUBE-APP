//! The window's own size and place, kept from one start to the next, and
//! whether the toolbar stays over a PDF.

use std::path::Path;

use hc_ui::bars::{Bars, Edge};
use hc_ui::place::Place;

use crate::with_state;

/// The bars over a PDF that opens: the toolbar is there from the start on a
/// computer, unless it was unpinned.
pub fn bars() -> Bars {
    let mut bars = Bars::default();
    let touch = cfg!(target_os = "android")
        || std::env::var_os("HYPERCUBE_TOUCH").is_some_and(|v| v == "1");
    if !touch && with_state(|s| s.place.toolbar) {
        bars.toggle_pin(Edge::Top);
    }
    bars
}

/// Brings a phone's or tablet's screen keyboard back after a tap on text
/// that is drawn on a page. The text field behind the page keeps the focus
/// when the person closes the keyboard, and Slint opens it only when a field
/// gets the focus or is itself tapped. Nothing happens when it is open.
pub fn raise_keyboard() {
    #[cfg(target_os = "android")]
    crate::android::show_keyboard();
}

/// What was kept, read before the window opens.
pub fn load(settings: Option<&Path>) -> Place {
    settings
        .and_then(|p| std::fs::read_to_string(Place::file_beside(p)).ok())
        .map(|t| Place::from_text(&t))
        .unwrap_or_default()
}

/// Keeps it for the next start.
#[cfg(not(target_os = "android"))]
pub fn save() {
    let (place, path) = with_state(|s| (s.place, s.settings_path.clone()));
    if let Some(path) = path {
        let _ = hc_core::files::write(Place::file_beside(&path), place.to_text());
    }
}

/// The window's handle on Windows, for the system's own dialogs.
#[cfg(not(target_os = "android"))]
pub fn handle(ui: &crate::ui::AppWindow) -> Option<isize> {
    use slint::ComponentHandle;
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    ui.window()
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        })
        .flatten()
}

/// Puts the window where it was, or in the middle of the screen, and never
/// larger than the screen.
#[cfg(not(target_os = "android"))]
pub fn place(ui: &crate::ui::AppWindow) {
    use hc_ui::place::{Area, Screen, fit};
    use slint::ComponentHandle;
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};

    let was = with_state(|s| s.place);
    // Asked for before the window is made, so it does not jump.
    if let Some(a) = was.area {
        ui.window()
            .set_size(slint::PhysicalSize::new(a.w as u32, a.h as u32));
        ui.window()
            .set_position(slint::PhysicalPosition::new(a.x, a.y));
    }
    let weak = ui.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(window) = ui.window().winit_window().await else {
            return;
        };
        let mut monitors: Vec<_> = window.available_monitors().collect();
        // The main screen first.
        if let Some(main) = window
            .primary_monitor()
            .or_else(|| window.current_monitor())
        {
            monitors.retain(|m| *m != main);
            monitors.insert(0, main);
        }
        let screens: Vec<Screen> = monitors
            .iter()
            .map(|m| Screen {
                area: Area {
                    x: m.position().x,
                    y: m.position().y,
                    w: m.size().width as i32,
                    h: m.size().height as i32,
                },
                scale: m.scale_factor() as f32,
            })
            .filter(|s| s.area.w > 0 && s.area.h > 0)
            .collect();
        if let Some(a) = fit(was.area, &screens)
            && was.area != Some(a)
        {
            let _ = window.request_inner_size(PhysicalSize::new(a.w as u32, a.h as u32));
            window.set_outer_position(PhysicalPosition::new(a.x, a.y));
        }
        if was.maximized {
            window.set_maximized(true);
        }
    });
}

/// The window was moved, or its size changes to `size` (the window itself
/// learns of it only after this).
#[cfg(not(target_os = "android"))]
pub fn changed(window: &slint::Window, size: slint::PhysicalSize) {
    use hc_ui::place::Area;
    if window.is_minimized() || window.is_fullscreen() {
        return;
    }
    let maximized = window.is_maximized();
    let at = window.position();
    with_state(|s| {
        s.place.maximized = maximized;
        // Kept apart: a window that is made small again goes back there.
        if !maximized && size.width > 0 && size.height > 0 {
            s.place.area = Some(Area {
                x: at.x,
                y: at.y,
                w: size.width as i32,
                h: size.height as i32,
            });
        }
    });
}
