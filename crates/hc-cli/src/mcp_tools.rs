//! `hc mcp`: lets an AI assistant work on the file open in the app. The
//! assistant runs this command and writes and reads lines here; they are
//! passed on to the app, which answers only while its "Outside Control"
//! switch is on.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;

use hc_office::outside::answer;
use hc_ui::outside::Door;
use serde_json::{Value, json};

pub const HELP: &str = "\
Outside control (off until switched on in the app: All tools, Review):
  hc mcp                                    For AI assistants that speak MCP:
                                            they run this command, and can then
                                            read and change the Word, Excel or
                                            PowerPoint file open in the app
";

const OFF: &str = "Hypercube is not open, or its outside control is off. Ask the person to open Hypercube with the file, then All tools, Review, Outside Control On or Off.";

pub fn run(args: &[String]) -> Result<String, String> {
    if !args.is_empty() {
        return Err(format!("usage:\n{HELP}"));
    }
    let app = crate::language_tools::app_folder().ok_or("there is no settings folder\n")?;
    let mut to = std::io::stdout().lock();
    pass(&app, std::io::stdin().lock(), &mut to).map_err(|e| format!("{e}\n"))?;
    Ok(String::new())
}

type Talk = BufReader<TcpStream>;

fn connect(app: &Path) -> Option<Talk> {
    let door = Door::find(app)?;
    let mut to = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).ok()?;
    to.write_all(format!("{}\n", door.secret).as_bytes()).ok()?;
    Some(BufReader::new(to))
}

/// Sends a question on and waits for its answer.
fn send(talk: &mut Talk, line: &str) -> Option<String> {
    talk.get_mut()
        .write_all(format!("{line}\n").as_bytes())
        .ok()?;
    let mut told = String::new();
    talk.read_line(&mut told).ok()?;
    told.ends_with('\n').then(|| told.trim_end().to_string())
}

fn pass(app: &Path, from: impl BufRead, to: &mut impl Write) -> std::io::Result<()> {
    let mut talk: Option<Talk> = None;
    for line in from.lines() {
        let line = line?;
        let asked: Value = serde_json::from_str(&line).unwrap_or_default();
        // The greeting and the list of tools are the same without the app,
        // so an assistant can start before it.
        let told = if asked["method"] == "tools/call" && asked.get("id").is_some() {
            // The app may have been closed and opened since the last one.
            // A question that was sent is not sent again: it may have been
            // done.
            let mut now = talk.take().filter(alive).or_else(|| connect(app));
            let told = now.as_mut().and_then(|t| send(t, &line));
            talk = now.filter(|_| told.is_some());
            Some(told.unwrap_or_else(|| off(&asked["id"])))
        } else if line.trim().is_empty() {
            None
        } else {
            answer(&line, None).line
        };
        if let Some(told) = told {
            writeln!(to, "{told}")?;
            to.flush()?;
        }
    }
    Ok(())
}

/// Whether the app is still at the other end.
fn alive(talk: &Talk) -> bool {
    let end = talk.get_ref();
    if end.set_nonblocking(true).is_err() {
        return false;
    }
    let waiting = end
        .peek(&mut [0])
        .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock);
    end.set_nonblocking(false).is_ok() && waiting
}

fn off(id: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": {
        "content": [{"type": "text", "text": OFF}], "isError": true,
    }})
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_greets_alone_and_passes_calls_to_the_app() {
        let app = std::env::temp_dir().join(format!("hc-mcp-{}", std::process::id()));
        let talk = |lines: &str| {
            let mut out = Vec::new();
            pass(&app, lines.as_bytes(), &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let call =
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_file"}}"#;
        let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let told = talk(&format!("{hello}\n{call}\n"));
        assert_eq!(told.lines().count(), 2, "{told}");
        assert!(
            told.contains("serverInfo") && told.contains("not open"),
            "{told}"
        );

        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let door = Door {
            port: listener.local_addr().unwrap().port(),
            secret: "s3cret".into(),
        };
        door.open(&app).unwrap();
        let stand_in = std::thread::spawn(move || {
            let mut from = BufReader::new(listener.accept().unwrap().0);
            let mut heard = Vec::new();
            for _ in 0..3 {
                let mut line = String::new();
                from.read_line(&mut line).unwrap();
                if !heard.is_empty() {
                    from.get_mut().write_all(b"{\"told\":1}\n").unwrap();
                }
                heard.push(line.trim().to_string());
            }
            heard
        });
        assert_eq!(
            talk(&format!("{call}\n{call}\n")),
            "{\"told\":1}\n{\"told\":1}\n"
        );
        assert_eq!(stand_in.join().unwrap(), ["s3cret", call, call]);
        std::fs::remove_dir_all(&app).unwrap();
    }
}
