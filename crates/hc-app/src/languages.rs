//! Dictionaries for more languages, in the "All tools" panel. The switch
//! allows downloads; the download itself is the browser's, so the app makes
//! no connection for it, and the file is then added by hand.

use hc_office::languages::{self, GET, SWITCH};
use hc_ui::Language;

use crate::ui::AppWindow;
use crate::{all_tools, ask, language, reach, save_settings, with_state};

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Whether a tool is used here, not in the open file.
pub fn is_own(id: &str) -> bool {
    id == SWITCH || id == GET
}

/// Why a tool cannot be used now.
pub fn off(id: &str) -> Option<String> {
    (id == GET && !with_state(|s| s.settings.languages)).then(|| {
        words(
            "press \"Dictionary Downloads On or Off\" first",
            "اضغط «تشغيل تنزيل القواميس أو إيقافه» أولًا",
        )
        .into()
    })
}

/// Uses a tool.
pub fn run(ui: &AppWindow, id: &str, given: &[(String, String)]) {
    if id == SWITCH {
        switch(ui);
        return;
    }
    let wanted = given.first().map_or("", |(_, v)| v.as_str());
    let opened = languages::find(wanted)
        .map_err(|e| e.to_string())
        .and_then(|pack| open_page(&pack.url));
    match opened {
        Ok(()) => all_tools::say(
            ui,
            words(
                "Your browser is downloading it. Then press \"Dictionary from a File\" and pick the file.",
                "يجري تنزيله في المتصفح. بعد ذلك اضغط «قاموس من ملف» واختر الملف.",
            ),
            false,
        ),
        Err(e) => {
            let text = match language() {
                Language::English => format!("That could not be done: {e}"),
                Language::Arabic => format!("تعذّر ذلك: {e}"),
            };
            all_tools::say(ui, &text, true);
        }
    }
}

fn open_page(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return if crate::android::open_page(url) {
        Ok(())
    } else {
        Err("no browser".into())
    };
    #[cfg(not(target_os = "android"))]
    hc_platform::update::open_page(url).map_err(|e| e.to_string())
}

/// Opens a link that was clicked in a file, in the browser or the mail
/// program. On Android only pages that are sent safely (https).
pub(crate) fn open_link(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return open_page(url);
    #[cfg(not(target_os = "android"))]
    hc_platform::update::open_link(url).map_err(|e| e.to_string())
}

/// Turns it on or off; turning it on is asked first.
pub fn switch(ui: &AppWindow) {
    if with_state(|s| s.settings.languages) {
        set(ui, false);
        return;
    }
    ask::ask(
        ui,
        words("Allow dictionary downloads?", "السماح بتنزيل القواميس؟"),
        words(
            "Dictionaries come from the Craft project's page on GitHub. Only the language you pick is asked for: nothing about you or your files is sent. Each file is checked before it is used.",
            "تأتي القواميس من صفحة مشروع Craft على GitHub. لا يُطلب سوى اللغة التي تختارها، ولا يُرسل شيء عنك أو عن ملفاتك. يُفحص كل ملف قبل استخدامه.",
        ),
        &[words("Cancel", "إلغاء"), words("Allow", "سماح")],
        |ui, answer| {
            if answer == 1 {
                set(ui, true);
            }
        },
    );
}

fn set(ui: &AppWindow, on: bool) {
    with_state(|s| s.settings.languages = on);
    save_settings();
    let text = if on {
        words("Dictionary downloads are on", "تنزيل القواميس مسموح")
    } else {
        words("Dictionary downloads are off", "تنزيل القواميس متوقف")
    };
    all_tools::say(ui, text, false);
    all_tools::refresh(ui);
    reach::show(ui);
}
