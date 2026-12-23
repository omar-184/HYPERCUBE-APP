//! The Licences screen in Settings: the words of `hc_core::licences`.

use hc_core::licences::ALL;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, LicencesBridge};

pub fn wire(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.global::<LicencesBridge>().on_read(move |part| {
        let Some(ui) = weak.upgrade() else { return };
        ui.global::<LicencesBridge>().set_lines(lines(part));
    });
}

/// The words of a part, a line each.
pub fn lines(part: i32) -> ModelRc<SharedString> {
    let text = usize::try_from(part).ok().and_then(|p| ALL.get(p));
    ModelRc::new(VecModel::from(
        text.map(|l| l.text.lines().map(Into::into).collect::<Vec<_>>())
            .unwrap_or_default(),
    ))
}
