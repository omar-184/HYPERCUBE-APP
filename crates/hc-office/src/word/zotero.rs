//! Citations from the Zotero program on this computer.
//!
//! Zotero listens on 127.0.0.1 for word processors. One command goes there
//! ([`Command`]); Zotero shows its own window to pick a reference, then asks
//! for the changes to the document one by one. A [`Link`] keeps that talk on
//! a thread of its own and answers from the document when [`Link::poll`] is
//! called, so the app stays usable while Zotero's window is open.
//!
//! Nothing here runs unless it is asked for: the app does so only after its
//! Zotero switch was turned on. The engine's client talks to this computer
//! only and refuses any other address.

use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::Value;
use wordcraft_zotero::client::{Options, run_command, run_on_session};
use wordcraft_zotero::{Bridge, Call, Command, Headless, Host, Outcome};

use super::Word;
use crate::tools::Tool;
use crate::{OfficeError, Result};

/// The tools' names, what people read, and the command each sends.
const TOOLS: [(&str, &str, Command); 6] = [
    (
        "zotero.citation",
        "Citation from Zotero",
        Command::AddEditCitation,
    ),
    (
        "zotero.bibliography",
        "Bibliography from Zotero",
        Command::AddEditBibliography,
    ),
    ("zotero.note", "Note from Zotero", Command::AddNote),
    ("zotero.refresh", "Refresh Citations", Command::Refresh),
    (
        "zotero.style",
        "Citation Style and Language",
        Command::SetDocPrefs,
    ),
    ("zotero.unlink", "Unlink Citations", Command::RemoveCodes),
];

/// The switch that lets the app talk to Zotero: the app's own tool.
pub const SWITCH: &str = "zotero.switch";

/// Whether this system can run Zotero beside the app.
pub const AVAILABLE: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// The tools for the panel, the switch first.
pub(super) fn tools() -> Vec<Tool> {
    if !AVAILABLE {
        return Vec::new();
    }
    std::iter::once((SWITCH, "Zotero On or Off"))
        .chain(TOOLS.iter().map(|(id, label, _)| (*id, *label)))
        .map(|(id, label)| Tool {
            id,
            label,
            tab: "References".into(),
            group: "Zotero".into(),
            asks: Vec::new(),
        })
        .collect()
}

fn command(id: &str) -> Result<Command> {
    TOOLS
        .iter()
        .find(|(name, ..)| *name == id)
        .map(|(.., command)| *command)
        .ok_or_else(|| OfficeError(format!("no such tool: {id}")))
}

/// Whether a tool is one of Zotero's, not the engine's.
pub fn is_tool(id: &str) -> bool {
    id.starts_with("zotero.")
}

/// A question of Zotero, with the number each answer has there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// What it asks.
    pub text: String,
    /// What can be answered; the usual one last.
    pub answers: Vec<(Answer, i64)>,
}

/// What a question can be answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Go on.
    Ok,
    /// Leave it.
    Cancel,
    /// Yes.
    Yes,
    /// No.
    No,
}

fn answers(kind: i64) -> Vec<(Answer, i64)> {
    match kind {
        1 => vec![(Answer::Cancel, 0), (Answer::Ok, 1)],
        2 => vec![(Answer::No, 0), (Answer::Yes, 1)],
        3 => vec![(Answer::Cancel, 0), (Answer::No, 1), (Answer::Yes, 2)],
        _ => vec![(Answer::Ok, 1)],
    }
}

/// How a command went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Zotero is at work, or waits for the person in its own window.
    Waiting,
    /// Zotero asks something; [`Link::answer`] goes on.
    Asks(Question),
    /// Done, or closed in Zotero without a change (`false`).
    Done(bool),
    /// It could not be done, and why.
    Failed(String),
}

type Said = std::result::Result<Value, String>;

struct Asked {
    call: Call,
    reply: Sender<Said>,
}

/// One command under way. Dropping it ends the talk.
pub struct Link {
    calls: Receiver<Asked>,
    done: Receiver<std::result::Result<Outcome, String>>,
    bridge: Bridge,
    question: Option<(Question, Sender<Said>)>,
}

/// The engine asks for the window to come forward, and nothing else: its
/// questions are taken out before.
struct Window;

impl Host for Window {
    fn alert(&mut self, _: &str, _: i64, _: i64) -> i64 {
        0
    }
    fn activate(&mut self) {}
}

impl Link {
    /// Sends a tool's command to Zotero. `wake` is called from another
    /// thread whenever [`Link::poll`] has something to do.
    pub fn start(id: &str, wake: impl Fn() + Send + 'static) -> Result<Self> {
        Self::start_at(Options::default(), command(id)?, wake)
    }

    fn start_at(
        options: Options,
        command: Command,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let (send_call, calls) = channel();
        let (send_done, done) = channel();
        std::thread::Builder::new()
            .name("zotero".into())
            .spawn(move || {
                const CLOSED: &str = "the document was closed";
                let ended = run_command(&options, command, &mut |call| {
                    let (reply, answer) = channel();
                    let call = call.clone();
                    send_call
                        .send(Asked { call, reply })
                        .map_err(|_| CLOSED.to_string())?;
                    wake();
                    answer.recv().unwrap_or_else(|_| Err(CLOSED.into()))
                });
                send_done.send(ended.map_err(|e| e.to_string())).ok();
                wake();
            })
            .map_err(|e| OfficeError(e.to_string()))?;
        Ok(Self {
            calls,
            done,
            bridge: Bridge::new(),
            question: None,
        })
    }

    /// Does what Zotero asked for since the last time.
    pub fn poll(&mut self, word: &mut Word) -> State {
        if let Some((question, _)) = &self.question {
            return State::Asks(question.clone());
        }
        while let Ok(Asked { call, reply }) = self.calls.try_recv() {
            if call.method == "Document_displayAlert" {
                let text = call.args.get(1).and_then(Value::as_str);
                let kind = call.args.get(3).and_then(Value::as_i64);
                let question = Question {
                    text: text.unwrap_or_default().trim().to_string(),
                    answers: answers(kind.unwrap_or(0)),
                };
                self.question = Some((question.clone(), reply));
                return State::Asks(question);
            }
            let said = self.bridge.handle(&mut word.s, &mut Window, &call);
            reply.send(said).ok();
        }
        match self.done.try_recv() {
            Ok(Ok(outcome)) => told(outcome),
            Ok(Err(e)) => State::Failed(plainly(e)),
            Err(_) => State::Waiting,
        }
    }

    /// Answers Zotero's question with one of its numbers.
    pub fn answer(&mut self, number: i64) {
        if let Some((_, reply)) = self.question.take() {
            reply.send(Ok(number.into())).ok();
        }
    }
}

fn told(outcome: Outcome) -> State {
    match outcome.errors.into_iter().next() {
        Some(e) => State::Failed(e),
        None => State::Done(outcome.completed),
    }
}

/// The engine names its own app where it speaks to people.
fn plainly(e: String) -> String {
    if e.starts_with("Zotero isn't running") {
        return "Zotero is not running: start Zotero, then try again".into();
    }
    e.replace("WordCraft", "Hypercube")
}

impl Word {
    /// Runs one of Zotero's tools to its end: for `hc`, which has no window
    /// to keep going. Zotero's questions are answered as if cancelled.
    pub(super) fn use_zotero(&mut self, id: &str) -> Result<String> {
        self.zotero_at(&Options::default(), command(id)?)
    }

    fn zotero_at(&mut self, options: &Options, command: Command) -> Result<String> {
        let mut host = Headless::default();
        let ended = run_on_session(options, command, &mut Bridge::new(), &mut self.s, &mut host);
        match ended
            .map(told)
            .unwrap_or_else(|e| State::Failed(plainly(e.to_string())))
        {
            State::Failed(e) => Err(OfficeError(e)),
            State::Done(false) => Ok("Closed in Zotero without a change".into()),
            _ => Ok(String::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word::Edit;
    use serde_json::json;
    use std::net::{SocketAddr, TcpListener};
    use std::thread::{JoinHandle, sleep};
    use std::time::Duration;
    use wordcraft_zotero::wire;

    fn blank() -> Word {
        let bytes = crate::new::blank(crate::new::Kind::Word, false).unwrap();
        Word::open("a.docx", &bytes).unwrap()
    }

    /// A stand-in for Zotero that makes these calls and keeps the replies.
    fn stand_in(calls: Vec<Value>) -> (SocketAddr, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            wire::read_frame(&mut stream).unwrap().unwrap();
            let mut replies = Vec::new();
            for (i, call) in calls.into_iter().enumerate() {
                let bytes = serde_json::to_vec(&call).unwrap();
                wire::write_frame(&mut stream, 1 + i as u32, &bytes).unwrap();
                let reply = wire::read_frame(&mut stream).unwrap().unwrap();
                replies.push(String::from_utf8(reply.payload).unwrap());
            }
            replies
        });
        (addr, thread)
    }

    fn options(addr: SocketAddr) -> Options {
        Options {
            addr,
            ..Options::default()
        }
    }

    fn citation(question: bool) -> Vec<Value> {
        let mut calls = vec![
            json!(["Application_getActiveDocument", [3]]),
            json!(["Document_insertField", [1, "ReferenceMark", 0]]),
            json!(["Field_setCode", [1, 1, "ITEM CSL_CITATION {}"]]),
            json!(["Field_setText", [1, 1, "(Doe, 2020)", false]]),
            json!(["Document_complete", [1]]),
        ];
        if question {
            calls.insert(3, json!(["Document_displayAlert", [1, "Go on?", 1, 3]]));
        }
        calls
    }

    fn wait(link: &mut Link, word: &mut Word) -> State {
        for _ in 0..500 {
            match link.poll(word) {
                State::Waiting => sleep(Duration::from_millis(10)),
                state => return state,
            }
        }
        panic!("Zotero's stand-in did not finish");
    }

    #[test]
    fn a_citation_comes_in_and_a_question_waits_for_its_answer() {
        let (addr, zotero) = stand_in(citation(true));
        let mut word = blank();
        word.edit(&Edit::Type("See ".into())).unwrap();
        let at = options(addr);
        let mut link = Link::start_at(at, Command::AddEditCitation, || {}).unwrap();
        let State::Asks(question) = wait(&mut link, &mut word) else {
            panic!("no question");
        };
        assert_eq!(question.text, "Go on?");
        assert_eq!(question.answers.last(), Some(&(Answer::Yes, 2)));
        // It keeps asking until it is answered.
        assert_eq!(link.poll(&mut word), State::Asks(question));
        link.answer(2);
        assert_eq!(wait(&mut link, &mut word), State::Done(true));
        assert_eq!(zotero.join().unwrap()[3], "2");
        assert!(word.text().contains("See (Doe, 2020)"), "{}", word.text());
        // Word keeps the citation as Zotero's own field.
        let saved = Word::open("b.docx", &word.to_docx().unwrap()).unwrap();
        assert!(saved.text().contains("(Doe, 2020)"));
    }

    #[test]
    fn hc_runs_it_to_the_end() {
        let (addr, zotero) = stand_in(citation(false));
        let mut word = blank();
        word.zotero_at(&options(addr), Command::AddEditCitation)
            .unwrap();
        zotero.join().unwrap();
        assert!(word.text().contains("(Doe, 2020)"));
    }

    #[test]
    fn without_zotero_it_says_so() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = options(free.local_addr().unwrap());
        drop(free);
        let mut word = blank();
        let mut link = Link::start_at(at, Command::Refresh, || {}).unwrap();
        let State::Failed(why) = wait(&mut link, &mut word) else {
            panic!("it should fail");
        };
        assert!(why.starts_with("Zotero is not running"), "{why}");
        assert!(command("zotero.switch").is_err() && is_tool("zotero.switch"));
    }
}
