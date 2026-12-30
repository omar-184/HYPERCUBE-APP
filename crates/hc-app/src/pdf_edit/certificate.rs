//! Signing the open PDF with a certificate, making one, and showing who
//! signed a file and whether it was changed since. A file is signed only by
//! a press on Sign, with the password typed for it: no password is kept.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use hc_pdf::markup::Area;
use hc_pdf::signing::{Identity, Later, Order, Place, Signature, State, sign, signatures};
use slint::{ComponentHandle, ModelRc, VecModel};

use super::placed::{aside, strings};
use super::{May, changed, say, show, size_of, with, words};
use crate::ui::{AppWindow, CertBridge, SignedBy};
use crate::{errors, file_name, with_state};

/// Where the signature goes.
#[derive(Debug, Clone)]
pub enum Spot {
    /// A box on a page, from 0.
    Box(usize, [f32; 4]),
    /// The field of this name, on a page from 0.
    Field(usize, String),
}

#[derive(Default)]
struct Desk {
    spot: Option<Spot>,
    /// The certificates to choose from; the last may be one from outside.
    files: Vec<PathBuf>,
    foreign: Option<PathBuf>,
}

thread_local! {
    static DESK: RefCell<Desk> = RefCell::new(Desk::default());
}

pub fn hint() -> String {
    words(
        "Drag a box where the signature goes, or click a signature field. Esc stops.",
        "اسحب مربعًا في مكان التوقيع، أو انقر حقل توقيع. زر Esc للتوقف.",
    )
}

/// The box of a press without a drag.
pub fn usual([x, y]: [f32; 2]) -> [f32; 4] {
    [x, y, x + 200.0, y + 60.0]
}

/// The folder of this device for `what`, made if need be.
pub fn folder(what: &str) -> Result<PathBuf, String> {
    let settings = with_state(|s| s.settings_path.clone());
    let app = settings.as_deref().and_then(Path::parent);
    let dir = app.ok_or("there is no folder to keep it in")?.join(what);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Writes a file that only the person's own account may read.
pub fn keep_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    hc_core::files::write(path, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).ok();
    }
    Ok(())
}

fn kept() -> Vec<PathBuf> {
    let list = folder("certificates").and_then(|d| std::fs::read_dir(d).map_err(|e| e.to_string()));
    let mut all: Vec<PathBuf> = (list.into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "pfx"))
        .collect();
    all.sort();
    all
}

/// Shows the certificates, with `chosen` picked.
fn list(ui: &AppWindow, chosen: Option<&Path>) {
    let files = DESK.with_borrow_mut(|d| {
        d.files = kept();
        d.files.extend(d.foreign.clone());
        d.files.clone()
    });
    let name = |p: &PathBuf| {
        let name = p.file_stem().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let b = ui.global::<CertBridge>();
    b.set_names(strings(files.iter().map(name)));
    let at = files.iter().position(|f| Some(f.as_path()) == chosen);
    b.set_chosen(at.unwrap_or(0) as i32);
    chose(ui);
}

/// The certificate that is chosen now.
fn chosen(ui: &AppWindow) -> Option<PathBuf> {
    let at = ui.global::<CertBridge>().get_chosen();
    DESK.with_borrow(|d| d.files.get(usize::try_from(at).ok()?).cloned())
}

fn chose(ui: &AppWindow) {
    let file = chosen(ui);
    let foreign = DESK.with_borrow(|d| d.foreign.is_some() && d.foreign == file);
    let b = ui.global::<CertBridge>();
    b.set_foreign(foreign);
    b.set_password("".into());
    b.set_error("".into());
}

fn show_sheet(ui: &AppWindow, name: &str) {
    let b = ui.global::<CertBridge>();
    b.set_error("".into());
    b.set_busy(false);
    b.set_sheet(name.into());
    crate::window::raise_keyboard();
}

/// The sheet for a signature in this place.
pub fn open(ui: &AppWindow, spot: Spot) {
    let last = chosen(ui);
    DESK.with_borrow_mut(|d| d.spot = Some(spot));
    list(ui, last.as_deref());
    show_sheet(ui, "sign");
}

fn failed(ui: &AppWindow, why: &str) {
    let b = ui.global::<CertBridge>();
    b.set_busy(false);
    b.set_error(errors::told(why));
}

fn close(ui: &AppWindow) {
    let b = ui.global::<CertBridge>();
    // Out of sight, no password stays behind.
    for clear in [
        CertBridge::set_password,
        CertBridge::set_new_password,
        CertBridge::set_again,
    ] {
        clear(&b, "".into());
    }
    b.set_busy(false);
    b.set_sheet("".into());
}

fn begin_make(ui: &AppWindow) {
    let b = ui.global::<CertBridge>();
    if b.get_name().is_empty() {
        b.set_name(with_state(|s| s.settings.name.clone()).into());
    }
    b.set_new_password("".into());
    b.set_again("".into());
    show_sheet(ui, "make");
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

/// A name that a file can have on every system.
fn plain(name: &str) -> String {
    let name: String = (name.trim().chars())
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|.".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    match name.trim() {
        "" => "certificate".into(),
        name => name.into(),
    }
}

fn make(ui: &AppWindow) {
    let b = ui.global::<CertBridge>();
    if b.get_busy() {
        return;
    }
    let password = b.get_new_password().to_string();
    if password != b.get_again().as_str() {
        let why = words(
            "The two passwords are not the same.",
            "كلمتا المرور غير متطابقتين.",
        );
        return failed(ui, &why);
    }
    let (name, email) = (b.get_name().to_string(), b.get_email().to_string());
    b.set_error("".into());
    b.set_busy(true);
    let dir = folder("certificates");
    aside(
        ui,
        move || {
            let file =
                Identity::make(&name, &email, &password, now()).map_err(|e| e.to_string())?;
            let to = crate::dialog::free_name(&dir?, &format!("{}.pfx", plain(&name)));
            keep_private(&to, &file)?;
            Ok::<_, String>((to, password))
        },
        |ui, made| match made {
            Ok((file, password)) => {
                list(ui, Some(&file));
                show_sheet(ui, "sign");
                let b = ui.global::<CertBridge>();
                b.set_password(password.into());
                b.set_new_password("".into());
                b.set_again("".into());
            }
            Err(e) => failed(ui, &e),
        },
    );
}

fn pick_file(ui: &AppWindow) {
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("PFX", &["pfx", "p12", "PFX", "P12"])
        .pick_file(move |file| {
            let Some(ui) = w.upgrade() else { return };
            DESK.with_borrow_mut(|d| d.foreign = Some(file.clone()));
            list(&ui, Some(&file));
        });
}

fn copy_out(ui: &AppWindow) {
    let Some(file) = chosen(ui) else { return };
    let dialog = crate::dialog::FileDialog::new()
        .add_filter("PFX", &["pfx"])
        .set_file_name(file_name(&file));
    let Some(out) = dialog.save_file() else {
        return;
    };
    let done = std::fs::read(&file).and_then(|b| hc_core::files::write(&out, b));
    match done {
        Ok(()) => crate::dialog::written(&out, true),
        Err(e) => failed(ui, &e.to_string()),
    }
}

fn forget(ui: &AppWindow) {
    let Some(file) = chosen(ui) else { return };
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let (title, text, answers) = (
        words("Delete this certificate?", "حذف هذه الشهادة؟"),
        words(
            &format!(
                "\u{2068}{name}\u{2069} is deleted from this device. Without a copy of it you cannot sign with it again. What it signed stays signed."
            ),
            &format!(
                "تُحذف \u{2068}{name}\u{2069} من هذا الجهاز. بدون نسخة منها لا يمكنك التوقيع بها مرة أخرى. ما وُقّع بها يبقى موقّعًا."
            ),
        ),
        [words("Cancel", "إلغاء"), words("Delete", "حذف")],
    );
    let answers = answers.each_ref().map(String::as_str);
    crate::ask::ask(ui, &title, &text, &answers, move |ui, answer| {
        if answer == 1 {
            match std::fs::remove_file(&file) {
                Ok(()) => list(ui, None),
                Err(e) => failed(ui, &e.to_string()),
            }
        }
    });
}

/// The day and the time, as people here write them.
fn day(when: i64) -> String {
    use chrono::TimeZone;
    let how = match super::note_list::month_first() {
        true => "%-m/%-d/%Y %H:%M",
        false => "%-d/%-m/%Y %H:%M",
    };
    let time = chrono::Local.timestamp_opt(when, 0).single();
    time.map(|t| t.format(how).to_string()).unwrap_or_default()
}

/// Signs, after the press on Sign.
fn put(ui: &AppWindow) {
    let b = ui.global::<CertBridge>();
    if b.get_busy() {
        return;
    }
    let Some(cert) = chosen(ui) else { return };
    let Some(spot) = DESK.with_borrow(|d| d.spot.clone()) else {
        return;
    };
    let (page, place) = match spot {
        Spot::Field(page, name) => (page, Place::Field(name)),
        Spot::Box(page, [l, t, r, bottom]) => {
            let (w, h) = size_of(page);
            let area = Area {
                page: page + 1,
                x: l / w,
                y: t / h,
                w: (r - l).max(12.0) / w,
                h: (bottom - t).max(12.0) / h,
            };
            (page, Place::Area(area))
        }
    };
    let Some(file) = with(|p| p.file().to_path_buf()) else {
        return;
    };
    let password = b.get_password().to_string();
    let reason = b.get_reason().trim().to_string();
    // Kept only once it has shown that it works.
    let keep = b.get_foreign() && b.get_keep();
    let dir = keep.then(|| folder("certificates"));
    b.set_error("".into());
    b.set_busy(true);
    let now = now();
    let when = words("Signed on ", "وُقّع في ") + &day(now);
    aside(
        ui,
        move || {
            let made = (|| {
                let read = |p: &Path| std::fs::read(p).map_err(|e| e.to_string());
                let pfx = read(&cert)?;
                let who = Identity::open(&pfx, &password).map_err(|e| e.to_string())?;
                let shown = [who.name().to_owned(), when, reason.clone()];
                let order = Order {
                    place,
                    reason: &reason,
                    shown: &shown,
                    now,
                };
                let bytes = sign(&read(&file)?, &who, &order).map_err(|e| e.to_string())?;
                let kept = match dir {
                    None => None,
                    Some(dir) => {
                        let name = cert.file_stem().unwrap_or_default().to_string_lossy();
                        let to = crate::dialog::free_name(&dir?, &format!("{}.pfx", plain(&name)));
                        keep_private(&to, &pfx)?;
                        Some(to)
                    }
                };
                Ok::<_, String>((bytes, who.is_own(), kept))
            })();
            (made, file)
        },
        move |ui, (made, file)| {
            if with(|p| p.file() == file) != Some(true) {
                return close(ui);
            }
            let done = made.and_then(|(bytes, own, kept)| {
                changed(ui, &bytes, page)?;
                Ok((own, kept))
            });
            let (own, kept) = match done {
                Ok(done) => done,
                Err(e) => return failed(ui, &e),
            };
            if kept.is_some() {
                DESK.with_borrow_mut(|d| d.foreign = None);
                list(ui, kept.as_deref());
            }
            close(ui);
            // From now on a change is asked about: it breaks the signature.
            with(|p| {
                p.may = May::Unknown;
                p.signs = true;
            });
            super::placed::lay_down(ui);
            let mut told = words(
                "Signed. Save the file to keep the signature.",
                "تم التوقيع. احفظ الملف ليبقى التوقيع.",
            );
            if own {
                told += &words(
                    " Other programs show this certificate as not trusted until the reader accepts it.",
                    " تعرض البرامج الأخرى هذه الشهادة على أنها غير موثوقة حتى يقبلها القارئ.",
                );
            }
            say(ui, &told);
        },
    );
}

/// How a signature stands, in words: for the list.
fn told(s: &Signature) -> SignedBy {
    let mut line: Vec<String> = Vec::new();
    line.extend(s.time.map(day));
    if s.page > 0 {
        let page = s.page;
        line.push(words(&format!("page {page}"), &format!("صفحة {page}")));
    }
    if !s.reason.is_empty() {
        line.push(format!("\u{2068}{}\u{2069}", s.reason));
    }
    let (state, told) = match (&s.state, s.later) {
        (State::Intact, Later::Nothing) => (
            0,
            words("Not changed since it was signed.", "لم يتغير منذ توقيعه."),
        ),
        (State::Intact, Later::Signatures) => (
            0,
            words(
                "Not changed since it was signed. Other signatures came after it.",
                "لم يتغير منذ توقيعه. أضيفت بعده توقيعات أخرى.",
            ),
        ),
        (State::Intact, Later::Content) => (
            2,
            words(
                "Changed since it was signed: something was added or altered afterwards.",
                "تغيّر بعد توقيعه: أُضيف إليه شيء أو عُدّل لاحقًا.",
            ),
        ),
        (State::Changed, _) => (
            2,
            words(
                "Not valid: the file is not what was signed.",
                "غير صالح: الملف ليس هو الذي وُقّع.",
            ),
        ),
        (State::Unknown(why), _) => (
            1,
            words("Cannot be checked: ", "لا يمكن التحقق منه: ") + &errors::told(why.as_str()),
        ),
    };
    let mut more: Vec<String> = Vec::new();
    if s.own {
        more.push(words(
            "Nobody but the signer vouches for the certificate.",
            "لا يضمن الشهادة أحد غير صاحب التوقيع.",
        ));
    } else if !s.issuer.is_empty() {
        let by = format!("\u{2068}{}\u{2069}", s.issuer);
        more.push(words(
            &format!("The certificate names {by} as its issuer."),
            &format!("تذكر الشهادة أن جهة إصدارها {by}."),
        ));
    }
    if s.out_of_date {
        more.push(words(
            "The certificate was out of date at that time.",
            "كانت الشهادة منتهية في ذلك الوقت.",
        ));
    }
    if s.weak {
        more.push(words(
            "It was signed in an old way (SHA-1) that can be forged.",
            "وُقّع بطريقة قديمة (SHA-1) يمكن تزويرها.",
        ));
    }
    if s.stamp {
        more.push(words(
            "It stands for the time, not for a person.",
            "يثبت الوقت لا هوية شخص.",
        ));
    }
    let name = match s.name.is_empty() {
        true => words("Signer not known", "الموقّع غير معروف"),
        false => s.name.clone(),
    };
    let comma = words(", ", "، ");
    SignedBy {
        name: name.into(),
        line: line.join(&comma).into(),
        state,
        told: told.into(),
        more: more.join(" ").into(),
    }
}

fn read(file: &Path) -> Result<Vec<Signature>, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    signatures(&bytes).map_err(|e| e.to_string())
}

/// The list of who signed the open file.
pub fn open_list(ui: &AppWindow) {
    let Some(file) = with(|p| p.file().to_path_buf()) else {
        return;
    };
    aside(
        ui,
        move || (read(&file), file),
        |ui, (found, file)| {
            if with(|p| p.file() == file) != Some(true) {
                return;
            }
            match found {
                Ok(found) => {
                    let all: Vec<SignedBy> = found.iter().map(told).collect();
                    let b = ui.global::<CertBridge>();
                    b.set_signed(ModelRc::new(VecModel::from(all)));
                    show_sheet(ui, "list");
                }
                Err(e) => say(ui, &e),
            }
        },
    );
}

/// Says that a file is signed, and how that stands, as it is opened.
pub fn greet(ui: &AppWindow) {
    let new = with(|p| {
        let new = !p.greeted && p.at == 0;
        p.greeted = true;
        new.then(|| p.file().to_path_buf())
    });
    let Some(Some(file)) = new else { return };
    aside(
        ui,
        move || (read(&file).unwrap_or_default(), file),
        |ui, (found, file)| {
            if found.is_empty() || with(|p| p.file() == file) != Some(true) {
                return;
            }
            say(ui, &summary(&found));
        },
    );
}

fn summary(found: &[Signature]) -> String {
    let broken = (found.iter()).any(|s| {
        s.state == State::Changed || s.state == State::Intact && s.later == Later::Content
    });
    let unknown = found.iter().any(|s| matches!(s.state, State::Unknown(_)));
    if broken {
        return words(
            "This PDF was changed after it was signed. Protect tab, Check Signatures, says more.",
            "تغيّر هذا الملف بعد توقيعه. التفاصيل في تبويب «الحماية» ثم «التحقق من التوقيعات».",
        );
    }
    if unknown {
        return words(
            "This PDF has a signature that cannot be checked. Protect tab, Check Signatures, says why.",
            "في هذا الملف توقيع لا يمكن التحقق منه. السبب في تبويب «الحماية» ثم «التحقق من التوقيعات».",
        );
    }
    let mut names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    names.dedup();
    let names = format!("\u{2068}{}\u{2069}", names.join(&words(", ", "، ")));
    words(
        &format!(
            "Signed by {names}, and not changed since. Protect tab, Check Signatures, says more."
        ),
        &format!(
            "وقّعه {names} ولم يتغير بعدها. التفاصيل في تبويب «الحماية» ثم «التحقق من التوقيعات»."
        ),
    )
}

pub fn wire(ui: &AppWindow) {
    let b = ui.global::<CertBridge>();
    let on = |f: fn(&AppWindow)| {
        let w = ui.as_weak();
        move || f(&w.unwrap())
    };
    b.on_sign(on(put));
    b.on_make(on(make));
    b.on_begin_make(on(begin_make));
    b.on_pick_file(on(pick_file));
    b.on_chose(on(chose));
    b.on_copy_out(on(copy_out));
    b.on_forget(on(forget));
    b.on_close(on(|ui| {
        close(ui);
        show(ui);
    }));
}

/// Shows a sheet as with much in it.
#[cfg(test)]
pub fn sheet_example(ui: &AppWindow, id: &str) {
    crate::state_for_tests();
    let b = ui.global::<CertBridge>();
    b.set_names(strings(["A rather long name of a certificate".into()]));
    b.set_foreign(id == "sign new");
    let signature = Signature {
        field: "Signature1".into(),
        page: 3,
        name: "Mona Ali".into(),
        issuer: "A rather long name of an authority".into(),
        own: false,
        time: Some(1_798_624_800),
        reason: "I have read all of it and agree".into(),
        out_of_date: true,
        weak: true,
        stamp: false,
        state: State::Intact,
        later: Later::Content,
    };
    let intact = Signature {
        later: Later::Nothing,
        ..signature.clone()
    };
    let all: Vec<SignedBy> = [signature, intact].iter().map(told).collect();
    b.set_signed(ModelRc::new(VecModel::from(all)));
    if id != "list" {
        b.set_error("the password is not right".into());
    }
    b.set_sheet(id.split(' ').next().unwrap_or_default().into());
}

#[cfg(test)]
mod tests {
    use super::super::placed::tests::{app, draw};
    use super::super::placed::{is_out, start};
    use super::*;
    use slint::Model;

    fn found() -> Vec<Signature> {
        read(&with(|p| p.file().to_path_buf()).unwrap()).unwrap()
    }

    #[test]
    fn a_certificate_is_made_and_signs_and_the_list_tells() {
        let ui = app("signed.pdf");
        wire(&ui);
        let home = std::env::temp_dir().join(format!("hc-cert-{}", std::process::id()));
        with_state(|s| s.settings_path = Some(home.join("settings.txt")));
        // The look for a password goes on beside the window; not here.
        with(|p| p.may = May::Yes);
        let b = ui.global::<CertBridge>();
        start(&ui, "certificate");
        assert!(is_out());
        draw(&ui, [20.0, 20.0], [120.0, 60.0]);
        assert!(b.get_sheet() == "sign" && b.get_names().row_count() == 0);
        b.invoke_begin_make();
        b.set_name("Mona: Ali".into());
        b.set_new_password("one".into());
        b.set_again("two".into());
        b.invoke_make();
        assert!(!b.get_error().is_empty() && b.get_sheet() == "make");
        b.set_again("one".into());
        b.invoke_make();
        assert_eq!(
            (b.get_sheet().as_str(), b.get_password().as_str()),
            ("sign", "one")
        );
        assert_eq!(b.get_names().row_data(0).unwrap(), "Mona  Ali");
        assert!(!b.get_foreign() && b.get_new_password().is_empty());

        // Nothing is signed with a wrong password.
        b.set_password("two".into());
        b.set_reason("I agree".into());
        b.invoke_sign();
        assert!(!b.get_error().is_empty() && found().is_empty());
        b.set_password("one".into());
        b.invoke_sign();
        assert_eq!(
            (b.get_sheet().as_str(), b.get_password().as_str()),
            ("", "")
        );
        let one = &found()[0];
        assert_eq!(
            (one.name.as_str(), one.reason.as_str()),
            ("Mona: Ali", "I agree")
        );
        assert_eq!((&one.state, one.later), (&State::Intact, Later::Nothing));
        // The tool is laid down, and a change asks first.
        assert!(!is_out() && with(|p| p.may == May::Unknown).unwrap());

        start(&ui, "signatures");
        assert_eq!(b.get_sheet(), "list");
        assert_eq!(b.get_signed().row_data(0).unwrap().state, 0);
        b.invoke_close();
        assert!(summary(&found()).contains("not changed since"));

        // A change all the same shows in the list.
        with(|p| p.may = May::Yes);
        super::super::change(&ui, 0, |doc| {
            doc.add_text(
                Area {
                    page: 1,
                    x: 0.1,
                    y: 0.7,
                    w: 0.5,
                    h: 0.1,
                },
                "more",
                [0, 0, 0],
            )
        })
        .unwrap();
        assert_eq!(found()[0].state, State::Changed);
        assert!(summary(&found()).contains("was changed after"));
        crate::pdf_edit::act(&ui, "undo");
        assert_eq!(found()[0].state, State::Intact);

        // One from outside is kept once it has signed.
        let outside = home.join("outside.pfx");
        std::fs::copy(&kept()[0], &outside).unwrap();
        open(&ui, Spot::Box(0, usual([20.0, 60.0])));
        DESK.with_borrow_mut(|d| d.foreign = Some(outside.clone()));
        list(&ui, Some(&outside));
        assert!(b.get_foreign() && b.get_names().row_count() == 2);
        b.set_password("one".into());
        b.invoke_sign();
        assert_eq!((kept().len(), found().len()), (2, 2));
        assert_eq!(found()[0].later, Later::Signatures);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn drawn_typed_and_photographed_signatures_are_kept() {
        use crate::kept_signs::{all, keep};
        use crate::marking::Signature as Drawn;
        crate::state_for_tests();
        let home = std::env::temp_dir().join(format!("hc-kept-{}", std::process::id()));
        with_state(|s| s.settings_path = Some(home.join("settings.txt")));
        assert!(all().is_empty());
        let strokes = vec![vec![(0.1, 0.2), (0.5, 0.75)], vec![(0.9, 0.9)]];
        keep(&Drawn::Drawn(strokes.clone(), 3.25)).unwrap();
        keep(&Drawn::Typed("منى علي".into())).unwrap();
        keep(&Drawn::Typed("منى علي".into())).unwrap();
        let found = all();
        assert_eq!(found.len(), 2);
        assert!(matches!(&found[0].1, Drawn::Drawn(s, r) if *s == strokes && *r == 3.25));
        assert!(matches!(&found[1].1, Drawn::Typed(n) if n == "منى علي"));

        // The sheet offers them, and one that is deleted is gone.
        let ui = app("kept.pdf");
        crate::marking::wire(&ui);
        with_state(|s| {
            s.settings_path = Some(home.join("settings.txt"));
            s.file = s.pdf.as_ref().map(|p| p.file().to_path_buf());
        });
        with(|p| p.may = May::Yes);
        crate::marking::start(&ui, "sign");
        assert!(ui.get_sign_open());
        assert_eq!((ui.get_sign_tab(), ui.get_sign_kept().row_count()), (3, 2));
        ui.invoke_sign_place();
        assert!(!ui.get_sign_open() && ui.get_mark_mode());
        std::fs::remove_dir_all(&home).ok();
    }
}
