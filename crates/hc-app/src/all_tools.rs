//! The "All tools" panel beside a Word file, a workbook or a presentation: every tool
//! its engine has, by tab or by search, with a form for what it asks.
//!
//! `hc_office::tools` describes the tools; the panel shows them the same way
//! for all three editors. Names are English in the engines; the Arabic ones stand
//! in `translations/ar/tools.txt`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use hc_office::OfficeError;
use hc_office::book::{Book, Go, Run, Stand};
use hc_office::deck::Deck;
use hc_office::tools::{Ask, Kind, Tool, choice_name};
use hc_office::word::Word;
use hc_office::word::zotero::is_tool as is_zotero;
use hc_ui::Language;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::ribbon::{self, tabs};
use crate::ui::{AppWindow, ToolAsk, ToolLine, ToolStep, ToolsBridge};
use crate::{deck, language, sheet, with_state, word};

/// The tab with what is done to a query.
const QUERY_TAB: &str = "Query";

/// What the panel holds between presses.
#[derive(Default)]
struct Panel {
    /// The open form: the tool, and what is given for each ask.
    form: Option<(&'static Tool, Vec<String>)>,
    /// The words an ask of the form offers, in the engine's own names.
    offered: Vec<Vec<String>>,
}

thread_local! {
    static PANEL: RefCell<Panel> = RefCell::default();
}

/// The Arabic names, by the English ones in small letters.
fn arabic() -> &'static HashMap<String, &'static str> {
    static NAMES: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        include_str!("../translations/ar/tools.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = "))
            .map(|(en, ar)| (en.to_lowercase(), ar))
            .collect()
    })
}

/// A name of the engine in the language of the app. The dots after names
/// that open a dialog there go: here the arrow shows it.
pub(crate) fn name(english: &str, lang: Language) -> String {
    let plain = english.trim_end_matches('…');
    match lang {
        Language::Arabic => arabic()
            .get(&plain.to_lowercase())
            .map_or_else(|| plain.to_string(), |ar| ar.to_string()),
        Language::English => plain.to_string(),
    }
}

/// The tools of the open file; none when it is of another kind.
pub(crate) fn tools() -> &'static [Tool] {
    if word::is_open() {
        Word::tools()
    } else if deck::is_open() {
        Deck::tools()
    } else if sheet::is_open() {
        Book::tools()
    } else {
        &[]
    }
}

/// Why the open file's engine will not use a tool now.
pub(crate) fn off(id: &str) -> Option<String> {
    if is_zotero(id) {
        return crate::zotero::off(id);
    }
    if crate::languages::is_own(id) {
        return crate::languages::off(id);
    }
    with_state(|s| match (&s.word, &s.deck, &s.sheet) {
        (Some(st), ..) => st.word.tool_off(id),
        (_, Some(st), _) => st.deck.tool_off(id),
        (.., Some(st)) => st.book.tool_off(id),
        _ => None,
    })
}

/// Whether a search in either language finds the tool.
fn found(tool: &Tool, words: &str, lang: Language) -> bool {
    tool.matches(words) || {
        let mut own = format!("{} {}", name(tool.label, lang), name(&tool.tab, lang));
        for ask in tool.asks.iter().filter(|a| a.key == "tool") {
            if let Kind::Choice(words) = &ask.kind {
                for w in words {
                    own = format!("{own} {}", name(&choice_name(w), lang));
                }
            }
        }
        let own = own.to_lowercase();
        words
            .to_lowercase()
            .split_whitespace()
            .all(|w| own.contains(w))
    }
}

/// A tool as a list shows it.
pub(crate) fn line(tool: &Tool, lang: Language, off: impl Fn(&str) -> bool) -> ToolLine {
    ToolLine {
        id: tool.id.into(),
        label: name(tool.label, lang).into(),
        head: false,
        off: off(tool.id),
        asks: !tool.asks.is_empty(),
    }
}

/// The lines to show: a tab's tools under their groups, or what a search
/// finds, under tabs.
fn lines(
    tools: &[Tool],
    tab: &str,
    query: &str,
    lang: Language,
    off: impl Fn(&str) -> bool,
) -> Vec<ToolLine> {
    let query = query.trim();
    let mut groups: Vec<(&str, Vec<&Tool>)> = Vec::new();
    for t in tools {
        let head = if query.is_empty() { &t.group } else { &t.tab };
        let shown = if query.is_empty() {
            t.tab == tab
        } else {
            found(t, query, lang)
        };
        if !shown || Book::is_debug_step(t.id) {
            continue;
        }
        match groups.iter_mut().find(|(g, _)| g == head) {
            Some((_, list)) => list.push(t),
            None => groups.push((head, vec![t])),
        }
    }
    let mut out = Vec::new();
    for (head, list) in groups {
        out.push(ToolLine {
            label: name(head, lang).into(),
            head: true,
            ..ToolLine::default()
        });
        out.extend(list.into_iter().map(|t| line(t, lang, &off)));
    }
    out
}

/// Fills the list for the tab or the search.
fn list(ui: &AppWindow) {
    let bridge = ui.global::<ToolsBridge>();
    let (tools, lang) = (tools(), language());
    let tabs = tabs(tools);
    let at = (bridge.get_tab().max(0) as usize).min(tabs.len().saturating_sub(1));
    let tab = tabs.get(at).copied().unwrap_or_default();
    let names: Vec<SharedString> = tabs.iter().map(|t| name(t, lang).into()).collect();
    bridge.set_tabs(ModelRc::new(VecModel::from(names)));
    bridge.set_tab(at as i32);
    let lines = lines(tools, tab, &bridge.get_query(), lang, |id| {
        off(id).is_some()
    });
    bridge.set_lines(ModelRc::new(VecModel::from(lines)));
    show_debug(ui);
    show_query(ui);
}

/// The name of a step in the language of the app: Excel writes them in
/// English, with a number after the second of a kind.
fn step_name(step: &str, lang: Language) -> String {
    let plain = step.trim_end_matches(|c: char| c.is_ascii_digit());
    let shown = name(plain, lang);
    if shown == plain {
        return step.into();
    }
    format!("{shown} {}", &step[plain.len()..])
        .trim_end()
        .into()
}

/// Shows the steps of the query the active cell is in, on the tab of
/// queries.
fn show_query(ui: &AppWindow) {
    let bridge = ui.global::<ToolsBridge>();
    let on = tabs(tools()).get(bridge.get_tab().max(0) as usize) == Some(&QUERY_TAB);
    let query = on
        .then(|| with_state(|s| s.sheet.as_ref()?.book.query_here()))
        .flatten();
    let Some(query) = query else {
        if !bridge.get_query_name().is_empty() {
            bridge.set_query_name("".into());
            bridge.set_query_steps(ModelRc::default());
        }
        return;
    };
    let lang = language();
    let steps: Vec<SharedString> = (query.steps.iter())
        .map(|s| step_name(s, lang).into())
        .collect();
    let now = bridge.get_query_steps();
    if now.iter().ne(steps.iter().cloned()) {
        bridge.set_query_steps(ModelRc::new(VecModel::from(steps)));
    }
    bridge.set_query_name(query.name.into());
}

/// Takes a step out of the query, by its place in the panel's list.
fn remove_step(ui: &AppWindow, i: usize) {
    let step = with_state(|s| {
        let query = s.sheet.as_ref()?.book.query_here()?;
        query.steps.get(i).cloned()
    });
    let tool = tools().iter().find(|t| t.id == "query.removeStep");
    if let (Some(step), Some(tool)) = (step, tool) {
        run(ui, tool, &[("step".into(), step)]);
    }
}

/// The steps of a macro, as the panel lists them.
fn steps(run: &Run, lang: Language) -> Vec<ToolStep> {
    run.steps
        .iter()
        .map(|s| {
            // Its keys are the engine's: `cell`, `onConflict`.
            let with = s.told(|key| name(&choice_name(key), lang));
            let label = name(&s.name, lang);
            ToolStep {
                path: s.path.as_str().into(),
                label: if with.is_empty() {
                    label.into()
                } else {
                    format!("{label} ({with})").into()
                },
                depth: s.depth as i32,
                next: s.path == run.at,
                stop: run.breaks.contains(&s.path),
                off: s.skipped,
            }
        })
        .collect()
}

/// Shows the macro being debugged in place of the list, while one is.
fn show_debug(ui: &AppWindow) {
    let run = with_state(|s| {
        let book = &mut s.sheet.as_mut()?.book;
        if book.is_debugging() {
            book.debugged()
        } else {
            None
        }
    });
    let bridge = ui.global::<ToolsBridge>();
    let Some(run) = run else {
        if !bridge.get_debugged().is_empty() {
            bridge.set_debugged("".into());
            bridge.set_steps(ModelRc::default());
        }
        return;
    };
    let at = run.steps.iter().position(|s| s.path == run.at);
    bridge.set_steps(ModelRc::new(VecModel::from(steps(&run, language()))));
    bridge.set_changed_cells(run.changed.join("  ").into());
    bridge.set_step_at(at.unwrap_or(0) as i32);
    bridge.set_debugged(run.name.into());
}

/// Goes on with the macro being debugged, or ends it.
fn debug(ui: &AppWindow, go: &Go) {
    let stand = with_state(|s| {
        let st = s.sheet.as_mut()?;
        Some(st.book.debug_go(go))
    });
    let Some(stand) = stand else { return };
    sheet::show(ui, true);
    let text = match stand {
        Ok(Stand::Waits) => "",
        Ok(Stand::Finished) => "The macro is finished",
        Ok(Stand::Kept) => "Ended. What was done is kept",
        Ok(Stand::Undone) => "Ended. What was done is taken back",
        Ok(Stand::Failed(why)) => {
            // All it did was taken back.
            let text = match language() {
                Language::English => format!("The macro failed and was undone: {why}"),
                Language::Arabic => format!("فشل الماكرو وتم التراجع عنه: {why}"),
            };
            return say(ui, &text, true);
        }
        Err(e) => return say(ui, &e.to_string(), true),
    };
    say(ui, &name(text, language()), false);
}

/// After a change to the document or what is selected: which tools can be
/// used now.
pub fn refresh(ui: &AppWindow) {
    ribbon::refresh(ui);
    let bridge = ui.global::<ToolsBridge>();
    if !bridge.get_open() {
        return;
    }
    show_debug(ui);
    show_query(ui);
    if !bridge.get_tool().is_empty() {
        return;
    }
    let lines = bridge.get_lines();
    for (i, mut line) in lines.iter().enumerate() {
        let now = !line.head && off(&line.id).is_some();
        if line.off != now {
            line.off = now;
            lines.set_row_data(i, line);
        }
    }
}

/// Closes the panel; the page takes the keyboard again.
pub fn close(ui: &AppWindow) {
    if tools().is_empty() {
        ribbon::close(ui);
    }
    let bridge = ui.global::<ToolsBridge>();
    bridge.set_open(false);
    back(ui);
}

/// From a form to the list.
fn back(ui: &AppWindow) {
    PANEL.with_borrow_mut(|p| *p = Panel::default());
    let bridge = ui.global::<ToolsBridge>();
    bridge.set_tool("".into());
    bridge.set_asks(ModelRc::default());
    say(ui, "", false);
}

fn toggle(ui: &AppWindow) {
    let bridge = ui.global::<ToolsBridge>();
    if bridge.get_open() {
        close(ui);
        focus(ui);
    } else {
        back(ui);
        // It opens at the ribbon's tab.
        let at = tabs(tools()).iter().position(|t| *t == ribbon::tab());
        bridge.set_tab(at.unwrap_or(0) as i32);
        bridge.set_query("".into());
        list(ui);
        bridge.set_open(true);
    }
}

/// Takes away what the last tool answered.
pub fn hush(ui: &AppWindow) {
    say(ui, "", false);
}

/// Uses a tool from the ribbon. The panel opens only for one that asks for
/// something.
pub fn use_tool(ui: &AppWindow, id: &str) {
    let Some(tool) = tools().iter().find(|t| t.id == id) else {
        return;
    };
    if id == deck::video::VIDEO && deck::video::asks_to_stop(ui) {
        return;
    }
    let open = ui.global::<ToolsBridge>().get_open();
    if !open && off(id).is_none() && tool.asks.iter().any(|a| !by_hand(tool, a)) {
        toggle(ui);
    }
    press(ui, id);
    if !ui.global::<ToolsBridge>().get_open() {
        focus(ui);
    }
}

/// Opens the panel at a tool.
pub fn open_at(ui: &AppWindow, id: &str) {
    if !ui.global::<ToolsBridge>().get_open() {
        toggle(ui);
    }
    press(ui, id);
}

fn focus(ui: &AppWindow) {
    if word::is_open() {
        word::focus(ui);
    } else if deck::is_open() {
        deck::focus(ui);
    } else if sheet::is_open() {
        sheet::focus(ui);
    }
}

pub fn say(ui: &AppWindow, text: &str, failed: bool) {
    let bridge = ui.global::<ToolsBridge>();
    // Long answers need the panel's room, and time to be read.
    if !bridge.get_open()
        && !tools().is_empty()
        && (text.contains('\n') || text.chars().count() > 160)
    {
        toggle(ui);
    }
    bridge.set_answer(crate::errors::told(text));
    bridge.set_failed(failed);
}

/// The words offered for an ask, in the engine's names; the first, empty
/// one leaves it to the engine.
fn words(tool: &Tool, ask: &Ask) -> Vec<String> {
    let mut words = match &ask.kind {
        Kind::Switch => vec!["yes".into(), "no".into()],
        Kind::Choice(words) => words.clone(),
        Kind::Text => with_state(|s| match (&mut s.word, &mut s.deck, &mut s.sheet) {
            (Some(st), ..) => st.word.choices(tool.id, &ask.key),
            (_, Some(st), _) => st.deck.choices(tool.id, &ask.key),
            (.., Some(st)) => st.book.choices(tool.id, &ask.key),
            _ => Vec::new(),
        }),
        _ => Vec::new(),
    };
    if !words.is_empty() && !ask.needed {
        words.insert(0, String::new());
    }
    words
}

/// How a word is shown in the list of an ask.
fn shown(ask: &Ask, word: &str, lang: Language) -> SharedString {
    match (&ask.kind, word) {
        (_, "") => "—".into(),
        (Kind::Switch, "yes") => name("Yes", lang).into(),
        (Kind::Switch, _) => name("No", lang).into(),
        (Kind::Choice(_), _) => name(&choice_name(word), lang).into(),
        // An engine's own lists: `fallOver`. Names from the document stay.
        _ if !word.contains(' ') && word.starts_with(char::is_lowercase) => {
            name(&choice_name(word), lang).into()
        }
        _ => word.into(),
    }
}

/// The name of a tool of the open file, in the language of the app.
pub fn label(id: &str) -> String {
    let tool = tools().iter().find(|t| t.id == id);
    tool.map_or_else(String::new, |t| name(t.label, language()))
}

/// Whether a tool is used on the page itself.
fn on_page(id: &str) -> bool {
    if word::is_open() {
        Word::by_hand(id)
    } else if sheet::is_open() {
        Book::by_hand(id)
    } else {
        Deck::by_hand(id)
    }
}

/// Whether a form field is not shown, since the hand on the page answers
/// it: where a stroke goes.
fn by_hand(tool: &Tool, ask: &Ask) -> bool {
    if sheet::is_open() {
        // The painter takes its cells from the next selection.
        return tool.id == "edit.formatPainter";
    }
    if !word::is_open() {
        return Deck::told_by_hand(tool.id, &ask.key);
    }
    Word::by_hand(tool.id)
        && tool.id != "picture.crop"
        && !matches!(ask.key.as_str(), "tool" | "color" | "width")
}

/// What a form needs said that its fields do not.
fn hint(id: &str, lang: Language) -> &'static str {
    let (english, arabic) = match id {
        "picture.crop" => (
            "Leave all of it empty to crop by the picture's edges.",
            "اتركها فارغة لتقتص الصورة من حوافها.",
        ),
        "shape.freeform" => (
            "Freeform and Curve: click for each point, then double-click, press Enter, or click the first point. Scribble: draw in one go.",
            "الشكل الحر والمنحنى: انقر لكل نقطة ثم انقر نقرًا مزدوجًا أو اضغط Enter أو انقر النقطة الأولى. الخربشة: ارسم دفعة واحدة.",
        ),
        "draw.eyedropper" => (
            "It takes a color from the slide for the shape or words you picked.",
            "تأخذ لونًا من الشريحة للشكل أو الكلمات التي حددتها.",
        ),
        "insert.zoom" => (
            "Give the slides it shows, such as 3 or 2, 5. For sections give their numbers instead. A summary makes a new slide with all of them. In the show, a click moves into the slide.",
            "اكتب الشرائح التي يعرضها، مثل 3 أو 2, 5. وللأقسام اكتب أرقامها بدلًا من ذلك. والملخص ينشئ شريحة جديدة تضمها كلها. وفي العرض يدخل النقر إلى الشريحة.",
        ),
        "insert.mapChart" => (
            "Select the countries or states and a value for each first. The map is in the app: nothing is fetched from the internet.",
            "حدّد أولًا الدول أو الولايات وقيمة لكل منها. الخريطة داخل التطبيق، ولا يُجلب شيء من الإنترنت.",
        ),
        "insert.solidChart" | "chart.solidType" => (
            "A pie of pie shows the small slices in a second pie or bar beside the first. Its slices are chosen with Second Plot of the Pie.",
            "تعرض الدائرة من دائرة الشرائح الصغيرة في دائرة ثانية أو شريط بجانب الأولى. وتُختار شرائحها من «الرسم الثاني للدائرة».",
        ),
        "chart.secondPlot" => (
            "The amount is how many of the last slices go to the second plot, or the value or percent below which a slice goes there. Automatic needs none.",
            "المقدار هو عدد الشرائح الأخيرة التي تنتقل إلى الرسم الثاني، أو القيمة أو النسبة التي تنتقل إليه كل شريحة أقل منها. والتلقائي لا يحتاج إلى مقدار.",
        ),
        "query.fromFile" => (
            "The file comes in as a table on a new sheet, and what you do to it on the Query tab is kept as steps. When the file changes, Refresh reads it again and does the steps again.",
            "يدخل الملف جدولًا في ورقة جديدة، ويُحفظ ما تفعله به في تبويب الاستعلام خطوات. وعندما يتغير الملف يقرؤه «تحديث» من جديد ويعيد الخطوات.",
        ),
        "query.splitColumn" => (
            "Write the sign between the parts, such as - or a comma. Write space or tab for those.",
            "اكتب العلامة بين الأجزاء، مثل - أو فاصلة. وللمسافة اكتب: مسافة، وللجدولة اكتب: tab.",
        ),
        "query.groupBy" => (
            "One row for each value of the column, with a total of another column. Count needs no other column.",
            "صف واحد لكل قيمة في العمود، مع إجمالي عمود آخر. والعدد لا يحتاج إلى عمود آخر.",
        ),
        "query.removeDuplicates" => (
            "Leave the column empty to compare whole rows.",
            "اترك العمود فارغًا لمقارنة الصفوف كاملة.",
        ),
        "insert.model3d" => (
            "GLB, glTF, OBJ, STL, PLY, FBX and 3MF files are read, on this device only. Pictures that belong to an OBJ or glTF file must be in the same folder. Afterwards, turn the model with the 3D Model tab.",
            "تُقرأ ملفات GLB و glTF و OBJ و STL و PLY و FBX و 3MF على هذا الجهاز فقط. ويجب أن تكون الصور التابعة لملف OBJ أو glTF في المجلد نفسه. وبعد الإدراج أدر النموذج من تبويب «نموذج ثلاثي الأبعاد».",
        ),
        "model3d.rotate" => (
            "The model turns about its x axis (up and down), then y (left and right), then z (like the hands of a clock). An angle left empty stays as it is.",
            "يدور النموذج حول المحور x (أعلى وأسفل) ثم y (يمينًا ويسارًا) ثم z (مثل عقارب الساعة). والزاوية المتروكة فارغة تبقى كما هي.",
        ),
        "zoom.options" => (
            "Return to Zoom: after the slide the show comes back here. With 0 seconds the slide comes with its own transition.",
            "العودة إلى التكبير: يعود العرض إلى هنا بعد الشريحة. ومع 0 ثانية تأتي الشريحة بانتقالها الخاص.",
        ),
        "file.encrypt" => (
            "The file is locked when you save it. A lost password cannot be found again. Leave it empty to take the password off.",
            "يُقفل الملف عند حفظه. لا يمكن استعادة كلمة المرور إذا ضاعت. اتركها فارغة لإزالة كلمة المرور.",
        ),
        "list.define" => (
            "A line for each level: the kind of number, then how it looks, such as\ndecimal %1.\nlowerLetter (%2)\nbullet •",
            "سطر لكل مستوى: نوع الترقيم ثم شكله، مثل\ndecimal %1.\nlowerLetter (%2)\nbullet •",
        ),
        deck::video::VIDEO => (
            "Left empty: 1080 pixels high, and 5 seconds for each slide that has no time of its own.",
            "إذا تُركت فارغة: ارتفاع 1080 بكسل، و5 ثوانٍ لكل شريحة ليس لها توقيت خاص.",
        ),
        _ => ("", ""),
    };
    match lang {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

/// Puts a tool in the hand, to use on the page.
fn pick_up(ui: &AppWindow, tool: &Tool, given: &[(String, String)]) {
    let done = if sheet::is_open() {
        Some(sheet::pick_up(tool.id, given))
    } else {
        with_state(|s| match (&mut s.word, &mut s.deck) {
            (Some(st), _) => Some(st.word.pick_up(tool.id, given)),
            (_, Some(st)) => Some(st.pick_up(tool.id, given)),
            _ => None,
        })
    };
    if word::is_open() {
        word::show(ui, false);
    } else if sheet::is_open() {
        sheet::show(ui, false);
    } else {
        deck::show(ui, false);
    }
    match (done, language()) {
        (Some(Err(e)), _) => say(ui, &cannot(&e.to_string()), true),
        (_, Language::English) => say(
            ui,
            "Now use it on the page. Esc or Done puts it down.",
            false,
        ),
        (_, Language::Arabic) => say(
            ui,
            "استخدمها الآن على الصفحة. اضغط Esc أو «تم» عند الانتهاء.",
            false,
        ),
    }
}

fn press(ui: &AppWindow, id: &str) {
    let Some(tool) = tools().iter().find(|t| t.id == id) else {
        return;
    };
    if let Some(why) = off(id) {
        say(ui, &cannot(&why), true);
        return;
    }
    if tool.id == deck::video::VIDEO && deck::video::asks_to_stop(ui) {
        return;
    }
    if tool.asks.is_empty() {
        run(ui, tool, &[]);
        return;
    }
    if tool.asks.iter().all(|a| by_hand(tool, a)) {
        if on_page(tool.id) {
            pick_up(ui, tool, &[]);
            focus(ui);
        } else {
            run(ui, tool, &[]);
        }
        return;
    }
    let lang = language();
    let offered: Vec<Vec<String>> = tool.asks.iter().map(|a| words(tool, a)).collect();
    // What must be given starts with the first word there is.
    let given: Vec<String> = offered
        .iter()
        .zip(&tool.asks)
        .map(|(w, ask)| w.first().cloned().unwrap_or_else(|| now(tool.id, &ask.key)))
        .collect();
    let asks: Vec<ToolAsk> = tool
        .asks
        .iter()
        .zip(&offered)
        .zip(&given)
        .map(|((ask, words), given)| {
            let kind = match ask.kind {
                _ if !words.is_empty() => "choice",
                _ if ask.key == "password" => "password",
                Kind::Color => "color",
                Kind::Lines | Kind::Rows => "lines",
                Kind::File | Kind::Picture | Kind::Files => "file",
                Kind::Number | Kind::Place => "number",
                _ => "text",
            };
            let kind = if by_hand(tool, ask) { "" } else { kind };
            let choices: Vec<SharedString> = words.iter().map(|w| shown(ask, w, lang)).collect();
            ToolAsk {
                label: name(&ask.label, lang).into(),
                kind: kind.into(),
                needed: ask.needed,
                choices: ModelRc::new(VecModel::from(choices)),
                at: 0,
                value: if words.is_empty() {
                    given.into()
                } else {
                    SharedString::default()
                },
                hint: match lang {
                    Language::Arabic => {
                        let hint = name(&ask.hint, lang);
                        hint.replace(" to ", " إلى ").into()
                    }
                    Language::English => ask.hint.as_str().into(),
                },
            }
        })
        .collect();
    PANEL.with_borrow_mut(|p| {
        p.form = Some((tool, given));
        p.offered = offered;
    });
    say(ui, hint(tool.id, lang), false);
    let bridge = ui.global::<ToolsBridge>();
    bridge.set_asks(ModelRc::new(VecModel::from(asks)));
    bridge.set_tool(name(tool.label, lang).into());
}

/// What a form starts from: what the active cell or the picked equation has now.
fn now(id: &str, key: &str) -> String {
    with_state(|s| match (&s.deck, &s.sheet) {
        (Some(st), _) => Some(st.deck.now(id, key)),
        (_, Some(st)) => Some(st.book.now(id, key)),
        _ => None,
    })
    .unwrap_or_default()
}

/// Keeps what is given for ask `i`.
fn give(i: usize, value: String) {
    PANEL.with_borrow_mut(|p| {
        if let Some((_, given)) = &mut p.form
            && let Some(slot) = given.get_mut(i)
        {
            *slot = value;
        }
    });
}

/// Shows a value given with a press rather than typed.
fn show_value(ui: &AppWindow, i: usize, text: &str) {
    let asks = ui.global::<ToolsBridge>().get_asks();
    if let Some(mut ask) = asks.row_data(i) {
        ask.value = text.into();
        asks.set_row_data(i, ask);
    }
}

fn pick_file(ui: &AppWindow, i: usize) {
    let kind = PANEL.with_borrow(|p| {
        let (tool, _) = p.form.as_ref()?;
        Some((
            tool.asks.get(i)?.kind.clone(),
            tool.id.starts_with("query."),
            tool.id == "insert.model3d",
        ))
    });
    let Some((kind, of_query, of_model)) = kind else {
        return;
    };
    let mut dialog = crate::dialog::FileDialog::new();
    match kind {
        Kind::Picture => {
            dialog = dialog.add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "svg"]);
        }
        Kind::Files => dialog = dialog.add_filter("Pictures", &["png", "jpg", "jpeg", "gif"]),
        Kind::File if of_query => {
            let ends = ["csv", "tsv", "txt", "xlsx", "xlsm", "xls", "ods"];
            dialog = dialog.add_filter("CSV / Excel", &ends);
        }
        Kind::File if of_model => {
            dialog = dialog.add_filter("3D", &hc_office::models::KINDS);
        }
        _ => {}
    }
    let w = ui.as_weak();
    let put = move |files: Vec<std::path::PathBuf>| {
        let Some(ui) = w.upgrade() else { return };
        let paths: Vec<String> = files
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect();
        let names: Vec<String> = files.iter().map(|f| crate::file_name(f)).collect();
        give(i, paths.join("\n"));
        show_value(&ui, i, &names.join(", "));
    };
    if kind == Kind::Files {
        dialog.pick_files(put);
    } else {
        dialog.pick_file(move |file| put(vec![file]));
    }
}

fn apply(ui: &AppWindow) {
    let Some((tool, given)) = PANEL.with_borrow(|p| p.form.clone()) else {
        return;
    };
    let given: Vec<(String, String)> = tool
        .asks
        .iter()
        .zip(given)
        // An axis whose limit was taken out is automatic again.
        .filter(|(_, v)| !v.is_empty() || Book::clears(tool.id))
        .map(|(a, v)| (a.key.clone(), v))
        .collect();
    if on_page(tool.id) && (tool.id != "picture.crop" || given.is_empty()) {
        pick_up(ui, tool, &given);
        focus(ui);
        return;
    }
    // A form with an empty needed field says which, in the app's language.
    if let Some(ask) = tool
        .asks
        .iter()
        .find(|a| a.needed && !given.iter().any(|(k, _)| *k == a.key))
    {
        let lang = language();
        let label = name(&ask.label, lang);
        let text = match lang {
            Language::English => format!("Fill in: {label}"),
            Language::Arabic => format!("املأ: {label}"),
        };
        say(ui, &text, true);
        return;
    }
    run(ui, tool, &given);
}

fn cannot(why: &str) -> String {
    match language() {
        Language::English => format!("Not now: {why}"),
        Language::Arabic => format!("غير متاح الآن: {why}"),
    }
}

/// Uses a tool and says what came of it.
fn run(ui: &AppWindow, tool: &'static Tool, given: &[(String, String)]) {
    if is_zotero(tool.id) {
        crate::zotero::run(ui, tool.id);
        return;
    }
    if crate::outside::is_own(tool.id) {
        crate::outside::switch(ui);
        return;
    }
    if let Some(how) = deck::begins(tool.id) {
        close(ui);
        deck::start_show(ui, how, how == deck::How::Rehearse);
        return;
    }
    if tool.id == deck::video::VIDEO {
        close(ui);
        deck::video::make(ui, given);
        return;
    }
    if crate::languages::is_own(tool.id) {
        crate::languages::run(ui, tool.id, given);
        return;
    }
    if hc_office::author::signs(tool.id) {
        let given = given.to_vec();
        crate::choices::signed(ui, move |ui| run_on_file(ui, tool, &given));
        return;
    }
    run_on_file(ui, tool, given);
}

fn run_on_file(ui: &AppWindow, tool: &'static Tool, given: &[(String, String)]) {
    // What is being typed in a cell goes there first.
    if sheet::is_open() && !sheet::flush(ui) {
        return;
    }
    if sheet::is_open() && asks_to_read(ui, tool, given) {
        return;
    }
    if sheet::is_open() {
        let lost = sheet::lost_by(|b| b.tool_deletes(tool.id, given));
        if !lost.is_empty() {
            let given = given.to_vec();
            sheet::ask_to_delete(ui, &lost, move |ui| use_now(ui, tool, &given));
            return;
        }
    }
    use_now(ui, tool, given);
}

/// Asks before queries read files that the person did not pick in the open
/// workbook, which may come from someone else. True while it asks.
fn asks_to_read(ui: &AppWindow, tool: &'static Tool, given: &[(String, String)]) -> bool {
    let files = with_state(|s| Some(s.sheet.as_ref()?.book.files_to_ask(tool.id)));
    let Some(files) = files.filter(|f| !f.is_empty()) else {
        return false;
    };
    let lang = language();
    let (title, text) = match lang {
        Language::English => (
            "Let the query read these files?",
            "The workbook asks for them. Allow it only if you know the workbook and the files.",
        ),
        Language::Arabic => (
            "السماح للاستعلام بقراءة هذه الملفات؟",
            "يطلبها هذا المصنف. اسمح بذلك فقط إذا كنت تعرف المصنف والملفات.",
        ),
    };
    // A path runs from left to right in Arabic text too.
    let mut list: Vec<String> = (files.iter().take(6))
        .map(|f| format!("\u{2066}{f}\u{2069}"))
        .collect();
    if files.len() > 6 {
        list.push(match lang {
            Language::English => format!("and {} more", files.len() - 6),
            Language::Arabic => format!("و{} أخرى", files.len() - 6),
        });
    }
    let text = format!("{}\n\n{text}", list.join("\n"));
    let answers = match lang {
        Language::English => ["Cancel", "Allow"],
        Language::Arabic => ["إلغاء", "سماح"],
    };
    let given = given.to_vec();
    crate::ask::ask(ui, title, &text, &answers, move |ui, answer| {
        if answer == 1 {
            with_state(|s| {
                if let Some(st) = &mut s.sheet {
                    st.book.allow_files(&files);
                }
            });
            run_on_file(ui, tool, &given);
        }
    });
    true
}

/// After a tool of queries: back to the list with the steps, where the new
/// one shows.
fn to_steps(ui: &AppWindow, id: &str) {
    let bridge = ui.global::<ToolsBridge>();
    if !id.starts_with("query.") || !bridge.get_open() {
        return;
    }
    back(ui);
    if id == "query.fromFile" {
        let at = tabs(tools()).iter().position(|t| *t == QUERY_TAB);
        bridge.set_tab(at.unwrap_or(0) as i32);
        bridge.set_query("".into());
    }
    list(ui);
}

/// On Android a file that was picked is a copy inside the app.
fn is_copy(id: &str) -> bool {
    cfg!(target_os = "android") && matches!(id, "query.refresh" | "data.refreshAll")
}

fn use_now(ui: &AppWindow, tool: &Tool, given: &[(String, String)]) {
    let done = with_state(|s| match (&mut s.word, &mut s.deck, &mut s.sheet) {
        (Some(st), ..) => {
            if Word::pastes(tool.id) {
                st.word.clipboard(word::copied());
            }
            st.word.use_tool(tool.id, given)
        }
        (_, Some(st), _) => st.deck.use_tool(tool.id, given),
        (.., Some(st)) => st.book.use_tool(tool.id, given),
        _ => Err(OfficeError(String::new())),
    });
    if hc_office::fonts::is_tool(tool.id) {
        crate::languages::show_fonts();
    }
    if word::is_open() {
        word::keep_choices();
        word::show(ui, true);
    } else if deck::is_open() {
        deck::show(ui, true);
    } else if sheet::is_open() {
        sheet::show(ui, true);
        sheet::go_on_typing(ui);
    }
    let debugging = with_state(|s| {
        let st = s.sheet.as_ref();
        st.is_some_and(|st| st.book.is_debugging())
    });
    if debugging && done.is_ok() {
        // Its steps take the place of the form and the list.
        if !ui.global::<ToolsBridge>().get_open() {
            toggle(ui);
        }
        back(ui);
        show_debug(ui);
        return;
    }
    if done.is_ok() {
        to_steps(ui, tool.id);
    }
    match done {
        Ok(answer) if is_copy(tool.id) => {
            let more = match language() {
                Language::English => {
                    "This device gave the app a copy of the file. If the file has changed since, use Change Source and pick it again."
                }
                Language::Arabic => {
                    "أعطى هذا الجهاز التطبيقَ نسخة من الملف. إذا تغيّر الملف بعدها فاستخدم «تغيير المصدر» واختره من جديد."
                }
            };
            say(ui, &format!("{answer}\n{more}"), false);
        }
        Ok(answer) => {
            let text = match (answer.is_empty(), language()) {
                // How a switch stands now.
                (false, lang) if matches!(answer.as_str(), "On" | "Off") => name(&answer, lang),
                (false, lang)
                    if hc_office::languages::is_tool(tool.id)
                        || hc_office::fonts::is_tool(tool.id)
                        || (sheet::is_open()
                            && (tool.id == "review.thesaurus"
                                || tool.id.starts_with("python.")
                                || tool.id.starts_with("macro.debug"))) =>
                {
                    crate::languages::told(&answer, lang)
                }
                (false, _) => answer,
                // What a press on the ribbon did is there to see.
                (true, _) if !ui.global::<ToolsBridge>().get_open() => String::new(),
                (true, Language::English) => format!("Done: {}", name(tool.label, language())),
                (true, Language::Arabic) => format!("تم: {}", name(tool.label, language())),
            };
            say(ui, &text, false);
        }
        Err(e) => {
            let text = match language() {
                Language::English => format!("That could not be done: {e}"),
                Language::Arabic => format!("تعذّر ذلك: {e}"),
            };
            say(ui, &text, true);
        }
    }
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<ToolsBridge>();
    let w = ui.as_weak();
    bridge.on_toggle(move || toggle(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_close(move || {
        let ui = w.unwrap();
        close(&ui);
        focus(&ui);
    });
    let w = ui.as_weak();
    bridge.on_show_tab(move |i| {
        let ui = w.unwrap();
        ui.global::<ToolsBridge>().set_tab(i);
        list(&ui);
    });
    let w = ui.as_weak();
    bridge.on_search(move |_| {
        let ui = w.unwrap();
        hush(&ui);
        list(&ui);
    });
    let w = ui.as_weak();
    bridge.on_press(move |id| press(&w.unwrap(), &id));
    let w = ui.as_weak();
    bridge.on_back(move || {
        let ui = w.unwrap();
        back(&ui);
        refresh(&ui);
    });
    let w = ui.as_weak();
    bridge.on_set(move |i, text| {
        let i = i.max(0) as usize;
        give(i, text.to_string());
        // A swatch also fills the field, and shows as picked.
        show_value(&w.unwrap(), i, &text);
    });
    bridge.on_choose(|i, n| {
        let word = PANEL.with_borrow(|p| {
            p.offered
                .get(i.max(0) as usize)
                .and_then(|w| w.get(n.max(0) as usize))
                .cloned()
        });
        give(i.max(0) as usize, word.unwrap_or_default());
    });
    let w = ui.as_weak();
    bridge.on_pick_file(move |i| pick_file(&w.unwrap(), i.max(0) as usize));
    let w = ui.as_weak();
    bridge.on_apply(move || apply(&w.unwrap()));
    let w = ui.as_weak();
    bridge.on_debug(move |what| {
        let go = match what.as_str() {
            "step" => Go::Step,
            "on" => Go::On,
            "keep" => Go::Keep,
            _ => Go::Undo,
        };
        debug(&w.unwrap(), &go);
    });
    let w = ui.as_weak();
    bridge.on_remove_step(move |i| remove_step(&w.unwrap(), i.max(0) as usize));
    let w = ui.as_weak();
    bridge.on_stop_before(move |path| {
        let ui = w.unwrap();
        with_state(|s| {
            let st = s.sheet.as_mut()?;
            st.book.debug_break(&path).ok()
        });
        show_debug(&ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes and paper names read the same in both languages.
    fn code(name: &str) -> bool {
        name.contains(|c: char| c.is_ascii_digit() || ('٠'..='٩').contains(&c))
            || !name.contains(char::is_lowercase)
            || hc_office::tools::language_tag(name)
            || name.trim_end_matches(['.', ')']).chars().count() == 1
    }

    #[test]
    fn every_name_has_its_arabic() {
        let mut missing: Vec<String> = Vec::new();
        for tool in Word::tools()
            .iter()
            .chain(Deck::tools())
            .chain(Book::tools())
        {
            let mut names = vec![tool.label.to_string(), tool.tab.clone(), tool.group.clone()];
            for ask in &tool.asks {
                names.push(ask.label.clone());
                // Languages are listed in their own names.
                if let Kind::Choice(words) = &ask.kind
                    && !crate::languages::is_own(tool.id)
                {
                    names.extend(words.iter().map(|w| choice_name(w)));
                }
            }
            for n in names {
                let plain = n.trim_end_matches('…').to_lowercase();
                if !code(&n) && !arabic().contains_key(&plain) && !missing.contains(&n) {
                    missing.push(n);
                }
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(
            name("Reuse Slides…", Language::Arabic),
            "إعادة استخدام الشرائح"
        );
        assert_eq!(name("Reuse Slides…", Language::English), "Reuse Slides");
    }

    #[test]
    fn the_list_goes_by_tab_or_by_search() {
        let all = Word::tools();
        assert_eq!(tabs(all)[..2], ["Home", "Insert"]);
        let shown = lines(all, "References", "", Language::English, |id| {
            id == "references.updateToc"
        });
        assert!(shown[0].head);
        let toc = shown.iter().find(|l| l.id == "references.toc").unwrap();
        assert!(toc.asks && !toc.off);
        assert!(
            shown
                .iter()
                .any(|l| l.id == "references.updateToc" && l.off)
        );
        assert!(!shown.iter().any(|l| l.id == "format.bold"));

        for (lang, query) in [
            (Language::English, "contents table"),
            (Language::Arabic, "جدول المحتويات"),
        ] {
            let shown = lines(all, "Home", query, lang, |_| false);
            assert!(shown.iter().any(|l| l.id == "references.toc"), "{query}");
            assert!(shown.len() < 12, "{query}: {}", shown.len());
        }
        assert!(lines(all, "Home", "qqqq", Language::English, |_| false).is_empty());
    }

    #[test]
    fn every_tool_is_in_a_tab() {
        for all in [Word::tools(), Deck::tools(), Book::tools()] {
            let listed: usize = tabs(all)
                .iter()
                .map(|t| {
                    lines(all, t, "", Language::English, |_| false)
                        .iter()
                        .filter(|l| !l.head)
                        .count()
                })
                .sum();
            // Those that go on with a macro have buttons of their own.
            let own = all.iter().filter(|t| Book::is_debug_step(t.id)).count();
            assert_eq!(listed + own, all.len());
        }
    }
}
