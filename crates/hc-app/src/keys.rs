//! Shortcuts with the Arabic keyboard on: Ctrl and an Arabic letter are Ctrl
//! and the Latin letter on the same key, for every screen and every text box.

#[cfg(not(target_os = "android"))]
use std::cell::Cell;

#[cfg(not(target_os = "android"))]
use slint::winit_030::winit::{
    event::{ElementState, WindowEvent},
    keyboard::{Key, ModifiersState},
};

/// The Latin letter on the same key as an Arabic one.
fn arabic(key: &str) -> Option<&'static str> {
    Some(match key {
        "ض" => "q",
        "ص" => "w",
        "ث" => "e",
        "ق" => "r",
        "ف" => "t",
        "غ" => "y",
        "ع" => "u",
        "ه" => "i",
        "خ" => "o",
        "ح" => "p",
        "ش" => "a",
        "س" => "s",
        "ي" => "d",
        "ب" => "f",
        "ل" => "g",
        "ا" => "h",
        "ت" => "j",
        "ن" => "k",
        "م" => "l",
        "ئ" => "z",
        "ء" => "x",
        "ؤ" => "c",
        "ر" => "v",
        "لا" | "ﻻ" => "b",
        "ى" => "n",
        "ة" => "m",
        "و" => ",",
        _ => return None,
    })
}

/// The Latin letter on the key that gave `key`, in small letters.
pub(crate) fn latin(key: &str) -> String {
    arabic(key).map_or_else(|| key.to_lowercase(), str::to_string)
}

#[cfg(not(target_os = "android"))]
thread_local! {
    static HELD: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
}

/// The key the window should get in place of the one in `event`, when that
/// is Ctrl (Command on a Mac) and an Arabic letter.
#[cfg(not(target_os = "android"))]
pub(crate) fn instead(event: &WindowEvent) -> Option<slint::platform::WindowEvent> {
    use slint::platform::WindowEvent as Given;
    match event {
        WindowEvent::ModifiersChanged(m) => {
            HELD.set(m.state());
            None
        }
        WindowEvent::KeyboardInput { event, .. } => {
            let held = HELD.get();
            // Ctrl and Alt together are AltGr, which types letters.
            if !(held.control_key() || held.super_key()) || held.alt_key() {
                return None;
            }
            let Key::Character(c) = &event.logical_key else {
                return None;
            };
            let letter = arabic(c)?;
            let text = if held.shift_key() {
                letter.to_uppercase().into()
            } else {
                letter.into()
            };
            Some(match (event.state, event.repeat) {
                (ElementState::Pressed, false) => Given::KeyPressed { text },
                (ElementState::Pressed, true) => Given::KeyPressRepeated { text },
                (ElementState::Released, _) => Given::KeyReleased { text },
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_letters_give_the_shortcut_on_their_key() {
        for (key, on) in [("س", "s"), ("ن", "k"), ("خ", "o"), ("لا", "b"), ("و", ",")] {
            assert_eq!(latin(key), on);
        }
        assert_eq!(latin("S"), "s");
        assert_eq!(latin("5"), "5");
        assert_eq!(arabic("s"), None, "Latin letters are left alone");
    }
}
