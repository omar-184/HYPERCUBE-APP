//! The list of comments beside the pages: who wrote what and when, with
//! their answers; looking through it, answering, changing and deleting.

use hc_pdf::comments::{Change, Comment, Kind};
use hc_ui::Language;
use slint::{ComponentHandle, ModelRc, VecModel};

use super::{focus, notes, size_of, with, words};
use crate::ui::{AppWindow, PdfBridge, PdfChip, PdfNote};
use crate::{language, reader, with_state};

/// What the list shows, and what is written in it.
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    /// Only these kinds: the name of a group, "" for all.
    group: String,
    /// Only what this person wrote.
    by: Option<String>,
    /// Only what has these words.
    query: String,
    pub writing: Option<Writing>,
    /// The answer that is picked, by page and place.
    pub answer: Option<(usize, usize)>,
}

/// Words that are being written in the list.
#[derive(Clone, Copy, PartialEq)]
pub struct Writing {
    page: usize,
    at: usize,
    /// A new answer to it, not its own words.
    answer: bool,
}

thread_local! {
    /// The rows and buttons that the window has now.
    static ROWS: std::cell::RefCell<Vec<PdfNote>> = const { std::cell::RefCell::new(Vec::new()) };
    static CHIPS: std::cell::RefCell<Vec<PdfChip>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The groups of kinds the list can be narrowed to.
const GROUPS: [(&str, &str, &str); 4] = [
    ("marks", "On text", "على النص"),
    ("notes", "Notes and text", "ملاحظات ونصوص"),
    ("drawings", "Drawings", "رسومات"),
    ("stamps", "Stamps", "أختام"),
];

fn group(kind: Kind) -> &'static str {
    match kind {
        k if k.on_words() => "marks",
        Kind::Note | Kind::Text | Kind::Other => "notes",
        Kind::Stamp => "stamps",
        _ => "drawings",
    }
}

/// What a kind is called, and its sign.
fn about(kind: Kind) -> ((&'static str, &'static str), &'static str) {
    let id = format!("note:{}", kind.name());
    let id = match kind {
        Kind::Stamp => "stamp",
        Kind::Squiggly => "note:underline",
        Kind::Polygon | Kind::Polyline => "note:line",
        Kind::Other => "note:note",
        _ => &id,
    };
    let icon = crate::ribbon::icon(id);
    let name = match kind {
        Kind::Highlight => ("Highlight", "تظليل"),
        Kind::Underline => ("Underline", "تسطير"),
        Kind::StrikeOut => ("Strike out", "شطب"),
        Kind::Squiggly => ("Wavy underline", "تسطير متموج"),
        Kind::Note => ("Note", "ملاحظة"),
        Kind::Text => ("Text box", "مربع نص"),
        Kind::Pen => ("Pen", "قلم"),
        Kind::Marker => ("Highlighter", "قلم تظليل"),
        Kind::Line => ("Line", "خط"),
        Kind::Arrow => ("Arrow", "سهم"),
        Kind::Box => ("Box", "مربع"),
        Kind::Ellipse => ("Ellipse", "شكل بيضوي"),
        Kind::Polygon => ("Polygon", "مضلع"),
        Kind::Polyline => ("Joined lines", "خطوط متصلة"),
        Kind::Stamp => ("Stamp", "ختم"),
        Kind::Other => ("Comment", "تعليق"),
    };
    (name, icon)
}

/// What a reviewer said of a comment in Acrobat.
fn state(state: &str) -> String {
    let (english, arabic) = match state {
        "Accepted" => ("Accepted", "مقبول"),
        "Rejected" => ("Rejected", "مرفوض"),
        "Cancelled" => ("Cancelled", "ملغى"),
        "Completed" => ("Completed", "مكتمل"),
        "Marked" => ("Marked", "معلّم"),
        other => (other, other),
    };
    words(english, arabic)
}

/// The day and the time, as the person reads dates.
fn date(when: i64, month_first: bool) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(when, 0).single() else {
        return String::new();
    };
    let form = if month_first {
        "%-m/%-d/%Y %H:%M"
    } else {
        "%-d/%-m/%Y %H:%M"
    };
    t.format(form).to_string()
}

pub(super) fn month_first() -> bool {
    with_state(|s| s.settings.month_first).unwrap_or_else(hc_platform::region::month_first)
}

/// The comment `c` or one of its answers has the words looked for, all in
/// small letters.
fn has(c: &Comment, all: &[Comment], what: &str) -> bool {
    let own = c.text.to_lowercase().contains(what) || c.author.to_lowercase().contains(what);
    own || below(c, all).any(|a| has(a, all, what))
}

fn below<'a>(c: &'a Comment, all: &'a [Comment]) -> impl Iterator<Item = &'a Comment> {
    (all.iter())
        .filter(|o| o.page == c.page && o.at != c.at && o.answers.or(o.part_of) == Some(c.at))
}

/// A row of the list before it is put in words.
struct Row<'a> {
    c: &'a Comment,
    /// How many comments it answers, one after the other.
    deep: usize,
}

fn put<'a>(c: &'a Comment, all: &'a [Comment], deep: usize, out: &mut Vec<Row<'a>>) {
    // A file can say that two comments answer each other.
    if deep > 20 {
        return;
    }
    // The sign that goes with struck out words says nothing itself.
    if c.part_of.is_none() || c.answers.is_some() || !c.text.is_empty() {
        out.push(Row { c, deep });
    }
    for a in below(c, all) {
        put(a, all, deep + 1, out);
    }
}

/// The comments the list shows, in the order of reading, answers under what
/// they answer; and how many comments there are without the answers.
fn rows<'a>(all: &'a [Comment], panel: &Panel) -> (Vec<Row<'a>>, usize) {
    let mut first: Vec<&Comment> = (all.iter())
        .filter(|c| c.answers.or(c.part_of).is_none())
        .collect();
    let count = first.len();
    let what = panel.query.trim().to_lowercase();
    first.retain(|c| {
        (panel.group.is_empty() || group(c.kind) == panel.group)
            && (panel.by.as_ref())
                .is_none_or(|by| c.author == *by || below(c, all).any(|a| a.author == *by))
            && (what.is_empty() || has(c, all, &what))
    });
    first.sort_by(|a, b| (a.page.cmp(&b.page)).then(a.bounds[1].total_cmp(&b.bounds[1])));
    let mut out = Vec::new();
    for c in first {
        put(c, all, 0, &mut out);
    }
    (out, count)
}

/// Hands the list to the window.
pub fn show(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    let open = with(|p| p.notes.panel.open) == Some(true);
    b.set_list_open(open);
    if !open {
        return;
    }
    let lang = language();
    let month_first = month_first();
    let held = notes::held();
    let built = with(|p| {
        let panel = &p.notes.panel;
        let all = p.notes.read.as_ref().map(|r| &r.list[..])?;
        let (rows, count) = rows(all, panel);
        let shown = rows.iter().filter(|r| r.deep == 0).count();
        let mut out: Vec<PdfNote> = Vec::new();
        let mut page = 0;
        let mut at = None;
        for r in &rows {
            let c = r.c;
            let place = (c.page - 1, c.at);
            if c.page != page {
                page = c.page;
                out.push(PdfNote {
                    kind: 0,
                    page: page as i32,
                    ..PdfNote::default()
                });
            }
            let picked = match panel.answer {
                Some(a) => a == place,
                None => held == Some(place),
            };
            if picked {
                at = Some(out.len());
            }
            let writing = (panel.writing).filter(|w| (w.page, w.at) == place);
            let ((english, arabic), icon) = about(c.kind);
            let mut name = match lang {
                Language::English => english,
                Language::Arabic => arabic,
            }
            .to_string();
            if r.deep > 0 {
                name.clear();
            }
            let mut by: Vec<String> = Vec::new();
            if !c.author.is_empty() {
                by.push(c.author.clone());
            }
            if let Some(when) = c.when {
                // Numbers keep their order in Arabic lines.
                by.push(format!("\u{2066}{}\u{2069}", date(when, month_first)));
            }
            out.push(PdfNote {
                kind: if r.deep == 0 { 1 } else { 2 },
                page: c.page as i32,
                at: c.at as i32,
                deep: r.deep.min(4) as i32,
                icon: icon.into(),
                color: slint::Color::from_rgb_u8(
                    c.style.color[0],
                    c.style.color[1],
                    c.style.color[2],
                ),
                name: name.into(),
                by: by.join(" · ").into(),
                state: c.state.clone().unwrap_or_default().into(),
                text: c.text.as_str().into(),
                picked,
                locked: c.locked,
                writing: writing.is_some_and(|w| !w.answer),
            });
            if writing.is_some_and(|w| w.answer) {
                at = Some(out.len());
                out.push(PdfNote {
                    kind: 3,
                    page: c.page as i32,
                    at: c.at as i32,
                    deep: (r.deep + 1).min(4) as i32,
                    writing: true,
                    ..PdfNote::default()
                });
            }
        }
        // Who wrote, and which kinds there are.
        let mut names: Vec<String> = Vec::new();
        for c in all {
            if !c.author.is_empty() && !names.contains(&c.author) {
                names.push(c.author.clone());
            }
        }
        let kinds: Vec<&str> = (GROUPS.iter())
            .map(|g| g.0)
            .filter(|g| {
                (all.iter()).any(|c| c.answers.or(c.part_of).is_none() && group(c.kind) == *g)
            })
            .collect();
        Some((
            out,
            at,
            (shown, count),
            names,
            kinds,
            panel.group.clone(),
            panel.by.clone(),
        ))
    });
    let Some(Some((mut list, at, (shown, count), names, kinds, group, by))) = built else {
        // Still being read.
        return;
    };
    for r in &mut list {
        if !r.state.is_empty() {
            r.state = state(&r.state).into();
        }
    }
    b.set_list_count(
        if shown == count {
            format!("{count}")
        } else {
            words(
                &format!("{shown} of {count}"),
                &format!("{shown} من {count}"),
            )
        }
        .into(),
    );
    b.set_list_none(count == 0);
    let mut chips = Vec::new();
    if kinds.len() > 1 || names.len() > 1 || !group.is_empty() || by.is_some() {
        chips.push(PdfChip {
            id: "all".into(),
            label: words("All", "الكل").into(),
            on: group.is_empty() && by.is_none(),
        });
        if kinds.len() > 1 || !group.is_empty() {
            chips.extend(
                (GROUPS.iter())
                    .filter(|g| kinds.contains(&g.0))
                    .map(|g| PdfChip {
                        id: format!("group:{}", g.0).into(),
                        label: words(g.1, g.2).into(),
                        on: group == g.0,
                    }),
            );
        }
        if names.len() > 1 || by.is_some() {
            chips.extend(names.iter().map(|n| PdfChip {
                id: format!("by:{n}").into(),
                label: n.as_str().into(),
                on: by.as_ref() == Some(n),
            }));
        }
    }
    // Only what is new, or the list would begin at its top again.
    if CHIPS.with_borrow(|had| *had != chips) {
        CHIPS.set(chips.clone());
        b.set_chips(ModelRc::new(VecModel::from(chips)));
    }
    let same = ROWS.with_borrow(|had| *had == list);
    if !same {
        ROWS.set(list.clone());
        fill(&b, list);
        if let Some(at) = at {
            b.set_list_at(at as i32);
            b.set_list_go(b.get_list_go() + 1);
        }
    }
}

/// Changes the rows in place where they are the same ones, so that the list
/// stays where it is.
fn fill(b: &PdfBridge, list: Vec<PdfNote>) {
    use slint::Model;
    let had = b.get_list();
    if had.row_count() == list.len() {
        for (i, row) in list.into_iter().enumerate() {
            if had.row_data(i).as_ref() != Some(&row) {
                had.set_row_data(i, row);
            }
        }
    } else {
        b.set_list(ModelRc::new(VecModel::from(list)));
    }
}

pub fn toggle(ui: &AppWindow) {
    let open_now = with(|p| p.notes.panel.open) == Some(true);
    if open_now {
        finish(ui);
    }
    open(ui, !open_now);
    focus(ui);
}

pub fn open(ui: &AppWindow, open: bool) {
    with(|p| p.notes.panel.open = open);
    super::show(ui);
}

/// Writes in the list: the words of a comment, or an answer to it.
pub fn write(ui: &AppWindow, page: usize, at: usize, answer: bool) {
    if !finish(ui) {
        return;
    }
    super::allowed(ui, move |ui| {
        crate::choices::signed(ui, move |ui| {
            let text = with(|p| {
                let text = (p.notes.find(page, at)).filter(|c| !c.locked || answer);
                let text = text.map(|c| c.text.clone())?;
                let panel = &mut p.notes.panel;
                panel.open = true;
                // What is written must be seen.
                panel.group.clear();
                panel.by = None;
                panel.query.clear();
                panel.writing = Some(Writing { page, at, answer });
                Some(if answer { String::new() } else { text })
            });
            let Some(Some(text)) = text else { return };
            let b = ui.global::<PdfBridge>();
            b.set_list_query("".into());
            b.set_list_text(text.into());
            super::show(ui);
            b.set_list_focus(b.get_list_focus() + 1);
        });
    });
}

/// What is written in the list goes into the file.
pub fn finish(ui: &AppWindow) -> bool {
    let Some(Some(w)) = with(|p| p.notes.panel.writing.take()) else {
        return true;
    };
    let text = (ui.global::<PdfBridge>().get_list_text())
        .replace("\r\n", "\n")
        .trim_end()
        .to_string();
    let same = with(|p| p.notes.find(w.page, w.at).is_some_and(|c| c.text == text));
    let nothing = if w.answer {
        text.is_empty()
    } else {
        same == Some(true)
    };
    if nothing {
        super::show(ui);
        return true;
    }
    let held = notes::held().filter(|h| h.0 == w.page).map(|h| h.1);
    if w.answer {
        let name = notes::author();
        return notes::edit(ui, w.page, |d| {
            d.answer(w.page + 1, w.at, &text, &name)?;
            Ok(held)
        });
    }
    notes::edit_with(ui, w.page, Some(w.at), |d| {
        d.change(w.page + 1, w.at, &[Change::Text(text)])?;
        Ok(held)
    })
}

/// Shows a comment on its page and picks it.
fn go(ui: &AppWindow, page: usize, at: usize) {
    if !finish(ui) {
        return;
    }
    // An answer belongs to the comment on the page.
    let found = with(|p| {
        let mut c = p.notes.find(page, at)?;
        let answer = c.answers.or(c.part_of).is_some();
        for _ in 0..20 {
            match c
                .answers
                .or(c.part_of)
                .and_then(|to| p.notes.find(page, to))
            {
                Some(up) => c = up,
                None => break,
            }
        }
        let found = (c.at, c.bounds);
        p.notes.panel.answer = answer.then_some((page, at));
        Some(found)
    });
    let Some(Some((top, bounds))) = found else {
        return;
    };
    // Only if it is not in view already.
    let view = (ui.get_view_width(), ui.get_view_height());
    let place = with_state(|s| reader::page_place(s, page, view.0));
    let size = size_of(page);
    if let Some([_, y, _, h]) = place {
        let up = y + bounds[1] / size.1 * h + ui.get_scroll_y();
        let down = y + bounds[3] / size.1 * h + ui.get_scroll_y();
        if up < 0.0 || down > view.1 {
            reader::go_to_place(ui, page, (bounds[1] / size.1 - 0.12).max(0.0));
        }
    }
    let answer = with(|p| p.notes.panel.answer).flatten();
    notes::hold(ui, page, top);
    with(|p| p.notes.panel.answer = answer);
    show(ui);
}

fn act(ui: &AppWindow, id: &str, page: i32, at: i32) {
    let (page, at) = (page.max(1) as usize - 1, at.max(0) as usize);
    match id {
        "go" => go(ui, page, at),
        "write" => write(ui, page, at, false),
        "answer" => write(ui, page, at, true),
        "delete" => {
            with(|p| {
                p.notes.panel.writing = None;
                p.notes.panel.answer = None;
            });
            notes::delete(ui, page, at);
        }
        "keep" => {
            finish(ui);
            focus(ui);
        }
        "leave" => {
            with(|p| p.notes.panel.writing = None);
            super::show(ui);
            focus(ui);
        }
        _ => {}
    }
}

fn narrow(ui: &AppWindow, id: &str) {
    finish(ui);
    with(|p| {
        let panel = &mut p.notes.panel;
        match id.split_once(':') {
            Some(("group", g)) if panel.group == g => panel.group.clear(),
            Some(("group", g)) => panel.group = g.into(),
            Some(("by", n)) if panel.by.as_deref() == Some(n) => panel.by = None,
            Some(("by", n)) => panel.by = Some(n.into()),
            _ => {
                panel.group.clear();
                panel.by = None;
            }
        }
    });
    show(ui);
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    let w = ui.as_weak();
    b.on_list_act(move |id, page, at| act(&w.unwrap(), &id, page, at));
    let w = ui.as_weak();
    b.on_narrow(move |id| narrow(&w.unwrap(), &id));
    let w = ui.as_weak();
    b.on_look_for(move |text| {
        let ui = w.unwrap();
        with(|p| p.notes.panel.query = text.to_string());
        show(&ui);
    });
}
