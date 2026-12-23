//! Dictionaries for more languages, and fonts, in the "All tools" panel. The switch
//! allows downloads; the download itself is the browser's, so the app makes
//! no connection for it, and the file is then added by hand.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use hc_office::fonts::{self, Font};
use hc_office::languages::{self, GET, SWITCH};
use hc_ui::Language;
use slint::fontique_012::fontique::Blob;

use crate::ui::AppWindow;
use crate::{all_tools, ask, language, links, reach, save_settings, with_state};

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Whether a tool is used here, not in the open file.
pub fn is_own(id: &str) -> bool {
    id == SWITCH || id == GET || id == fonts::GET
}

/// Why a tool cannot be used now.
pub fn off(id: &str) -> Option<String> {
    (id != SWITCH && !with_state(|s| s.settings.languages)).then(|| {
        words(
            "press \"Dictionary and Font Downloads On or Off\" first",
            "اضغط «تشغيل تنزيل القواميس والخطوط أو إيقافه» أولًا",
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
    if id == fonts::GET {
        get_font(ui, wanted);
        return;
    }
    let opened = languages::find(wanted)
        .map_err(|e| match language() {
            Language::English => e.to_string(),
            Language::Arabic => "اختر لغة من القائمة".into(),
        })
        .and_then(|pack| links::open_page(&pack.url));
    match opened {
        Ok(()) => all_tools::say(
            ui,
            words(
                "Your browser is downloading it. Then press \"Dictionary from a File\" and pick the file.",
                "يجري تنزيله في المتصفح. بعد ذلك اضغط «قاموس من ملف» واختر الملف.",
            ),
            false,
        ),
        Err(e) => failed(ui, &e),
    }
}

thread_local! {
    /// The files of added fonts the window has.
    static SHOWN: RefCell<HashSet<PathBuf>> = RefCell::default();
}

/// Gives the added fonts to the window, for the cells of Excel files. One
/// that is removed stays there until the app closes.
pub fn show_fonts() {
    for file in fonts::added_files() {
        if !SHOWN.with_borrow_mut(|s| s.insert(file.clone())) {
            continue;
        }
        if let Ok(data) = std::fs::read(&file) {
            let data = Blob::new(Arc::new(data));
            slint::fontique_012::shared_collection().register_fonts(data, None);
        }
    }
}

fn failed(ui: &AppWindow, why: &str) {
    let text = match language() {
        Language::English => format!("That could not be done: {why}"),
        Language::Arabic => format!("تعذّر ذلك: {why}"),
    };
    all_tools::say(ui, &text, true);
}

/// The most fonts named in an answer.
const MOST_NAMED: usize = 100;

/// Downloads the font meant by these words, or names the ones it could be.
fn get_font(ui: &AppWindow, wanted: &str) {
    match fonts::search(wanted)[..] {
        [font] => {
            for file in &font.files {
                if let Err(e) = links::open_page(&file.url()) {
                    failed(ui, &e);
                    return;
                }
            }
            all_tools::say(ui, &downloading(font, language()), false);
        }
        [] => failed(
            ui,
            words(
                "no font has this name. Write part of a name, or \"Arabic\" for the fonts with Arabic letters.",
                "لا يوجد خط بهذا الاسم. اكتب جزءًا من الاسم، أو «عربي» للخطوط ذات الحروف العربية.",
            ),
        ),
        ref several => all_tools::say(ui, &which(several, language()), false),
    }
}

fn downloading(font: &Font, lang: Language) -> String {
    let (n, name) = (font.files.len(), font.name);
    match (lang, n) {
        (Language::English, 1) => format!(
            "Your browser is downloading {name}. Then press \"Font from a File\" and pick the file."
        ),
        (Language::English, _) => format!(
            "Your browser is downloading {name}: {n} files, for bold and italic too. Then press \"Font from a File\" for each."
        ),
        (Language::Arabic, 1) => {
            format!("يجري تنزيل {name} في المتصفح. بعد ذلك اضغط «خط من ملف» واختر الملف.")
        }
        (Language::Arabic, _) => format!(
            "يجري تنزيل {name} في المتصفح، وعدد ملفاته {n} لتشمل العريض والمائل. بعد ذلك اضغط «خط من ملف» لكل ملف."
        ),
    }
}

/// The fonts that words could mean, a line each.
fn which(fonts: &[&Font], lang: Language) -> String {
    let mut text = String::from(match lang {
        Language::English => "Write one of these names:",
        Language::Arabic => "اكتب أحد هذه الأسماء:",
    });
    for f in fonts.iter().take(MOST_NAMED) {
        text += "\n";
        text += f.name;
    }
    if fonts.len() > MOST_NAMED {
        text += match lang {
            Language::English => "\nThere are more: write more of the name.",
            Language::Arabic => "\nيوجد غيرها: اكتب جزءًا أطول من الاسم.",
        };
    }
    text
}

/// What the tools for dictionaries and fonts answered (`Added: Cairo`, then
/// perhaps a sentence), in the language of the app.
pub fn told(answer: &str, lang: Language) -> String {
    let line = |line: &str| match line.split_once(": ") {
        Some((done, what)) => format!("{}: {what}", all_tools::name(done, lang)),
        None => all_tools::name(line, lang),
    };
    answer.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// Turns it on or off; turning it on is asked first.
pub fn switch(ui: &AppWindow) {
    if with_state(|s| s.settings.languages) {
        set(ui, false);
        return;
    }
    ask::ask(
        ui,
        words(
            "Allow dictionary and font downloads?",
            "السماح بتنزيل القواميس والخطوط؟",
        ),
        words(
            "Your browser gets them from GitHub: dictionaries from the Craft project, fonts from Google Fonts and Noto. Only the one you pick is asked for: nothing about you or your files is sent. Each file is checked when you add it.",
            "ينزّلها متصفحك من GitHub: القواميس من مشروع Craft، والخطوط من Google Fonts وNoto. لا يُطلب سوى ما تختاره، ولا يُرسل شيء عنك أو عن ملفاتك. يُفحص كل ملف عند إضافته.",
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
        words(
            "Dictionary and font downloads are on",
            "تنزيل القواميس والخطوط مسموح",
        )
    } else {
        words(
            "Dictionary and font downloads are off",
            "تنزيل القواميس والخطوط متوقف",
        )
    };
    all_tools::say(ui, text, false);
    all_tools::refresh(ui);
    reach::show(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_in_the_language_of_the_app() {
        let said = "Added: Cairo\nThis is the file that was published";
        assert_eq!(told(said, Language::English), said);
        assert_eq!(
            told(said, Language::Arabic),
            "أُضيف: Cairo\nهذا هو الملف المنشور نفسه"
        );
        for line in [
            "Removed",
            "This font is not in the app's list, so its file was not compared with a published one",
        ] {
            assert_ne!(all_tools::name(line, Language::Arabic), line);
        }
        let arabic = which(&fonts::search("arabic"), Language::English);
        assert_eq!(arabic.lines().count(), 68);
        let all = which(&fonts::search(""), Language::Arabic);
        assert_eq!(all.lines().count(), MOST_NAMED + 2);
        let amiri = fonts::search("Amiri")[0];
        assert!(downloading(amiri, Language::English).contains("4 files"));
    }
}
