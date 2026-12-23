//! Opens links in the user's browser or mail program. The app itself makes
//! no connection for it.

use hc_ui::Language;
use hc_ui::links::{Refused, look};

use crate::ui::AppWindow;
use crate::{ask, language};

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Opens a page of the app's own choice.
pub fn open_page(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    let opened = crate::android::open_page(url);
    #[cfg(not(target_os = "android"))]
    let opened = hc_platform::update::open_page(url).is_ok();
    done(opened)
}

fn done(opened: bool) -> Result<(), String> {
    let why = || words("The browser could not be opened", "تعذّر فتح المتصفح").into();
    opened.then_some(()).ok_or_else(why)
}

fn open_link(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return open_page(url);
    #[cfg(not(target_os = "android"))]
    done(hc_platform::update::open_link(url).is_ok())
}

/// An address inside a sentence of either direction.
fn apart(address: &str) -> String {
    format!("\u{2066}{address}\u{2069}")
}

/// Opens a link that was pressed in a file. The file may come from anyone,
/// so the user sees first where it leads, unless they `agreed` to this one
/// before; `yes` hears when they do.
pub fn open(ui: &AppWindow, url: &str, agreed: bool, yes: impl FnOnce(String) + 'static) {
    let link = match look(url, cfg!(target_os = "android")) {
        Ok(link) => link,
        Err(why) => {
            let why = match why {
                Refused::Kind => words(
                    "Only links to web pages and mail addresses are opened.",
                    "لا تُفتح إلا روابط صفحات الويب وعناوين البريد.",
                ),
                Refused::NotSecure => words(
                    "Only secure links, which start with https, are opened on this device.",
                    "لا تُفتح على هذا الجهاز إلا الروابط الآمنة التي تبدأ بـ https.",
                ),
            };
            failed(ui, why);
            return;
        }
    };
    if agreed {
        go(ui, url);
        return;
    }
    let title = if link.mail {
        words(
            "Write a mail to this address?",
            "كتابة رسالة إلى هذا العنوان؟",
        )
    } else {
        words("Open this web page?", "فتح صفحة الويب هذه؟")
    };
    let (to, shown) = (apart(&link.to), apart(&link.shown));
    let text = match (link.mail, language()) {
        (true, Language::English) => format!(
            "To: {to}\n\n{shown}\n\nThe link is in this file. Your mail program opens it, outside Hypercube."
        ),
        (true, Language::Arabic) => format!(
            "إلى: {to}\n\n{shown}\n\nالرابط موجود في هذا الملف، وسيفتحه برنامج البريد خارج Hypercube."
        ),
        (false, Language::English) => format!(
            "Site: {to}\n\n{shown}\n\nThe link is in this file. Your browser opens it, outside Hypercube, and the site can tell that it was opened."
        ),
        (false, Language::Arabic) => format!(
            "الموقع: {to}\n\n{shown}\n\nالرابط موجود في هذا الملف، وسيفتحه المتصفح خارج Hypercube، ويمكن للموقع أن يعرف أنه فُتح."
        ),
    };
    let url = url.to_string();
    let answers = [words("Cancel", "إلغاء"), words("Open", "فتح")];
    ask::ask(ui, title, &text, &answers, move |ui, answer| {
        if answer == 1 {
            go(ui, &url);
            yes(url);
        }
    });
}

fn go(ui: &AppWindow, url: &str) {
    if let Err(e) = open_link(url) {
        failed(ui, &e);
    }
}

/// Says it in the middle of the window, as the show covers everything else.
fn failed(ui: &AppWindow, why: &str) {
    let title = words("The link was not opened", "لم يُفتح الرابط");
    ask::ask(ui, title, why, &[words("OK", "موافق")], |_, _| {});
}
