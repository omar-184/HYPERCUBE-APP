//! Outside control: while its switch is on, programs on this computer may
//! read and change the open Word, Excel or PowerPoint file. They come in
//! through `hc mcp`, which finds the port and the secret in the app's
//! folder. What they may do is up to [`hc_office::outside`].

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use hc_office::outside::{Open, SWITCH, answer};
use hc_office::word::Copied;
use hc_ui::Language;
use hc_ui::outside::Door;
use slint::ComponentHandle;

use crate::ui::{AppWindow, OutsideBridge};
use crate::{
    all_tools, ask, deck, file_name, language, reach, save_settings, sheet, with_state, word,
};

/// The longest line a program may send.
const LONGEST: u64 = 4 << 20;
/// The most programs at once.
const MOST: usize = 4;
/// How long one may stay without asking anything.
const IDLE: Duration = Duration::from_secs(60);

/// Listening for programs, until dropped.
pub struct Listening {
    stop: Arc<AtomicBool>,
    port: u16,
    app: PathBuf,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        Door::close(&self.app);
        // Wakes the listener, which then sees that it is over.
        TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).ok();
    }
}

fn words(english: &'static str, arabic: &'static str) -> &'static str {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
}

pub fn is_own(id: &str) -> bool {
    id == SWITCH
}

/// Turns it on or off; turning it on is asked first.
pub fn switch(ui: &AppWindow) {
    if with_state(|s| s.settings.outside) {
        set(ui, false);
        return;
    }
    ask::ask(
        ui,
        words("Turn on outside control?", "تشغيل التحكم الخارجي؟"),
        words(
            "Programs on this computer, such as AI assistants, will be able to read and change the open Word, Excel or PowerPoint file, patient details included. An assistant may send what it reads to its own company over the internet. Programs cannot save the file, open other files or set passwords. Turn it off when you are done; it is also off each time Hypercube starts.",
            "ستتمكن البرامج على هذا الجهاز، مثل مساعدي الذكاء الاصطناعي، من قراءة ملف Word أو Excel أو PowerPoint المفتوح وتغييره، بما فيه بيانات المرضى. قد يرسل المساعد ما يقرؤه إلى شركته عبر الإنترنت. لا تستطيع البرامج حفظ الملف ولا فتح ملفات أخرى ولا وضع كلمات مرور. أوقفه عند الانتهاء؛ ويكون متوقفًا أيضًا كلما بدأ Hypercube.",
        ),
        &[words("Cancel", "إلغاء"), words("Turn on", "تشغيل")],
        |ui, answer| {
            if answer == 1 {
                set(ui, true);
            }
        },
    );
}

fn set(ui: &AppWindow, on: bool) {
    with_state(|s| s.settings.outside = on);
    let started = start(ui);
    if started.is_err() {
        with_state(|s| s.settings.outside = false);
    }
    save_settings();
    match (started, on) {
        (Err(e), _) => {
            // Seen in the settings menu too, where no panel is open.
            let title = words("Outside control did not start", "تعذّر تشغيل التحكم الخارجي");
            ask::ask(
                ui,
                title,
                &e.to_string(),
                &[words("OK", "موافق")],
                |_, _| {},
            );
        }
        (_, true) => all_tools::say(
            ui,
            words(
                "Outside control is on. Set your assistant to run \"hc mcp\", from Hypercube's folder.",
                "التحكم الخارجي قيد التشغيل. اضبط المساعد على تشغيل «hc mcp» من مجلد Hypercube.",
            ),
            false,
        ),
        _ => all_tools::say(
            ui,
            words("Outside control is off", "التحكم الخارجي متوقف"),
            false,
        ),
    }
    all_tools::refresh(ui);
    reach::show(ui);
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.global::<OutsideBridge>()
        .on_stop(move || set(&w.unwrap(), false));
    // Left on, it would let programs in to files opened days later.
    if with_state(|s| std::mem::take(&mut s.settings.outside)) {
        save_settings();
    }
    if let Err(e) = start(ui) {
        eprintln!("outside control did not start: {e}");
    }
}

/// Listens, or stops, as the setting says.
pub fn start(ui: &AppWindow) -> std::io::Result<()> {
    let (on, app) = with_state(|s| {
        s.outside = None;
        let app = s.settings_path.as_deref().and_then(|p| p.parent());
        (s.settings.outside, app.map(PathBuf::from))
    });
    let on = on && hc_office::outside::AVAILABLE;
    ui.global::<OutsideBridge>().set_on(false);
    let Some(app) = app.filter(|_| on) else {
        return Ok(());
    };
    let w = ui.as_weak();
    let listening = listen(app, IDLE, move |line| {
        let (tell, told) = channel();
        w.upgrade_in_event_loop(move |ui| {
            tell.send(serve(&ui, &line)).ok();
        })
        .ok()?;
        told.recv().ok()
    })?;
    with_state(|s| s.outside = Some(listening));
    ui.global::<OutsideBridge>().set_on(true);
    Ok(())
}

/// Answers a line from a program with the file in view.
fn serve(ui: &AppWindow, line: &str) -> Option<String> {
    // What is being typed in a cell goes there first.
    if sheet::is_open() {
        sheet::flush(ui);
    }
    let done = with_state(|s| {
        // The switch may have been turned off since the line came.
        s.outside.as_ref()?;
        let name = s.file.as_deref().map(file_name).unwrap_or_default();
        let open = match (&mut s.word, &mut s.deck, &mut s.sheet) {
            (Some(st), ..) => Some(Open::Word(&mut st.word)),
            (_, Some(st), _) => Some(Open::PowerPoint(&mut st.deck)),
            (.., Some(st)) => Some(Open::Excel(&mut st.book, &mut s.outside_copy)),
            _ => None,
        };
        Some(answer(line, open.map(|o| (name.as_str(), o))))
    })?;
    if done.used {
        if word::is_open() {
            word::show(ui, true);
        } else if deck::is_open() {
            deck::show(ui, true);
        } else if sheet::is_open() {
            sheet::show(ui, true);
        }
    }
    done.line
}

/// What was copied in a workbook by a program.
pub type Copy = Option<Copied>;

fn secret() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Waits for programs on a thread of its own. `reply` answers a line, on
/// the program's own thread; it gives None when nothing is to be said.
fn listen(
    app: PathBuf,
    idle: Duration,
    reply: impl Fn(String) -> Option<Option<String>> + Clone + Send + 'static,
) -> std::io::Result<Listening> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let secret = secret()?;
    let stop = Arc::new(AtomicBool::new(false));
    let over = stop.clone();
    let door = Door {
        port,
        secret: secret.clone(),
    };
    door.open(&app)?;
    std::thread::Builder::new()
        .name("outside control".into())
        .spawn(move || {
            let inside = Arc::new(AtomicUsize::new(0));
            for program in listener.incoming() {
                if over.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(program) = program else { continue };
                if inside.fetch_add(1, Ordering::Relaxed) >= MOST {
                    inside.fetch_sub(1, Ordering::Relaxed);
                    continue;
                }
                let (secret, reply) = (secret.clone(), reply.clone());
                let (over, left) = (over.clone(), inside.clone());
                std::thread::spawn(move || {
                    talk(program, &secret, &over, idle, reply);
                    left.fetch_sub(1, Ordering::Relaxed);
                });
            }
        })?;
    Ok(Listening { stop, port, app })
}

/// Hears a program out: its first line is the secret, each other one a
/// question.
fn talk(
    program: TcpStream,
    secret: &str,
    over: &AtomicBool,
    idle: Duration,
    reply: impl Fn(String) -> Option<Option<String>>,
) -> Option<()> {
    program
        .set_read_timeout(Some(Duration::from_secs(5)))
        .ok()?;
    let mut to = program.try_clone().ok()?;
    let mut from = BufReader::new(program);
    let first = line(&mut from)?;
    // Every letter is looked at, so the time tells nothing.
    let same = first.len() == secret.len()
        && first
            .bytes()
            .zip(secret.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0;
    if !same {
        return None;
    }
    // One that says nothing makes room for others; `hc mcp` comes in again
    // by itself with the next question.
    from.get_ref().set_read_timeout(Some(idle)).ok()?;
    while !over.load(Ordering::Relaxed) {
        let asked = line(&mut from)?;
        // Switched off while it was thinking, even if on again since.
        if over.load(Ordering::Relaxed) {
            break;
        }
        if asked.trim().is_empty() {
            continue;
        }
        if let Some(answer) = reply(asked)? {
            to.write_all(format!("{answer}\n").as_bytes()).ok()?;
        }
    }
    None
}

fn line(from: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    let n = from.take(LONGEST).read_line(&mut line).ok()?;
    (n > 0 && line.ends_with('\n')).then(|| line.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_with_the_secret_is_heard_and_only_while_on() {
        let app = std::env::temp_dir().join(format!("hc-outside-{}", std::process::id()));
        let idle = Duration::from_millis(300);
        let on = listen(app.clone(), idle, |l| Some(Some(format!("<{l}>")))).unwrap();
        let door = Door::find(&app).unwrap();
        let talk = |first: &str| {
            let mut to = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
            to.write_all(format!("{first}\nmarhaba\n").as_bytes()).ok();
            to.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            line(&mut BufReader::new(to))
        };
        assert_eq!(talk(&door.secret).as_deref(), Some("<marhaba>"));
        assert_eq!(talk("wrong"), None);
        assert_eq!(talk(&"0".repeat(64)), None);
        // Quiet ones do not keep others out for long.
        let quiet: Vec<_> = (0..MOST)
            .map(|_| {
                let mut to = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
                to.write_all(format!("{}\n", door.secret).as_bytes())
                    .unwrap();
                to
            })
            .collect();
        std::thread::sleep(idle * 3);
        assert_eq!(talk(&door.secret).as_deref(), Some("<marhaba>"));
        drop(quiet);
        // One that was in before gets no answer once it is off.
        let mut old = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
        old.write_all(format!("{}\n", door.secret).as_bytes())
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        drop(on);
        old.write_all(b"marhaba\n").ok();
        assert_eq!(line(&mut BufReader::new(old)), None);
        assert_eq!(Door::find(&app), None);
        std::fs::remove_dir_all(&app).unwrap();
    }
}
