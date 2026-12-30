//! `hc pdf cert`, `hc pdf sign` and `hc pdf signatures`: signing a PDF with
//! a certificate, and telling whether a signed PDF was changed since.

use hc_pdf::markup::Area;
use hc_pdf::signing::{Identity, Later, Order, Place, Signature, State, sign, signatures};

use crate::edit_tools::{Flags, err, read, write_bytes};

/// Help text, appended to `hc --help`.
pub const HELP: &str = "\
Signing with a certificate:
  hc pdf cert make NAME OUT.pfx --password PASSWORD [--email ADDRESS]
                                      Make a key and a certificate of your own. Other
                                      programs show it as not trusted until the reader
                                      accepts it; only a bought one is trusted at once
  hc pdf cert show FILE.pfx --password PASSWORD
  hc pdf sign IN OUT AREA|FIELD --pfx FILE --password PASSWORD [--reason TEXT]
                                      Sign in a new box, or in a signature field that
                                      is there; earlier signatures stay
  hc pdf signatures IN                Who signed, and whether the file changed since
";

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

fn day(when: i64) -> String {
    chrono::DateTime::from_timestamp(when, 0)
        .map(|t| t.with_timezone(&chrono::Local))
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn identity(path: &str, f: &Flags) -> Result<Identity, String> {
    let password = f.get("--password").unwrap_or_default();
    Identity::open(&read(path)?, password).map_err(|e| format!("{path}: {e}\n"))
}

fn about(who: &Identity) -> String {
    let by = if who.is_own() {
        "made by its owner, so other programs show it as not trusted".into()
    } else {
        format!("vouched for by {}", who.issuer())
    };
    format!("{}, {by}, until {}\n", who.name(), day(who.until()))
}

/// What is known about a signature, over a few lines.
fn told(s: &Signature) -> String {
    let mut out = format!("{}: {}", s.field, s.name);
    if let Some(when) = s.time {
        out += &format!(", {}", day(when));
    }
    if s.page > 0 {
        out += &format!(", page {}", s.page);
    }
    if !s.reason.is_empty() {
        out += &format!(", \"{}\"", s.reason);
    }
    out += match (&s.state, s.later) {
        (State::Intact, Later::Nothing) => "\n  not changed since it was signed",
        (State::Intact, Later::Signatures) => {
            "\n  not changed since it was signed; other signatures came after it"
        }
        (State::Intact, Later::Content) => {
            "\n  CHANGED SINCE: what was signed is still in the file, but something was added or \
             altered after it"
        }
        (State::Changed, _) => "\n  CHANGED: the file is not what was signed",
        (State::Unknown(_), _) => "\n  cannot be checked: ",
    };
    if let State::Unknown(why) = &s.state {
        out += why;
    }
    if s.own {
        out += "\n  nobody but the signer vouches for the certificate";
    } else if !s.issuer.is_empty() {
        out += &format!(
            "\n  the certificate names {} as its issuer (not asked: Hypercube is offline)",
            s.issuer
        );
    }
    for (yes, text) in [
        (
            s.out_of_date,
            "the certificate was out of date when it signed",
        ),
        (s.weak, "signed the old way (SHA-1), which can be forged"),
        (s.stamp, "stands for the time, not for a person"),
    ] {
        if yes {
            out += &format!("\n  {text}");
        }
    }
    out + "\n"
}

/// Runs one of the commands, or `None` when it is another one.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    let (&first, rest) = all.split_first()?;
    if !["cert", "sign", "signatures"].contains(&first) {
        return None;
    }
    // Without a certificate it is a drawn signature: a picture.
    if first == "sign" && !rest.contains(&"--pfx") {
        return None;
    }
    Some(Flags::parse(rest).and_then(|f| go(first, &f)))
}

fn go(command: &str, f: &Flags) -> Result<String, String> {
    match (command, f.rest.as_slice()) {
        ("cert", ["make", name, out]) => {
            let password = f.get("--password").unwrap_or_default();
            let mail = f.get("--email").unwrap_or_default();
            let file = Identity::make(name, mail, password, now()).map_err(err)?;
            let told = write_bytes(&file, out, &[])?;
            Ok(told + "keep it and its password: nobody can make them again\n")
        }
        ("cert", ["show", file]) => Ok(about(&identity(file, f)?)),
        ("sign", [input, out, place]) => {
            let pfx = f
                .get("--pfx")
                .ok_or("give the certificate with --pfx FILE\n")?;
            let who = identity(pfx, f)?;
            let place = match place.contains(':') {
                true => Place::Area(Area::parse(place).map_err(|e| format!("{e}\n"))?),
                false => Place::Field(place.to_string()),
            };
            let reason = f.get("--reason").unwrap_or_default();
            let now = now();
            let mut shown = vec![who.name().to_owned(), day(now)];
            shown.push(reason.to_owned());
            let order = Order {
                place,
                reason,
                shown: &shown,
                now,
            };
            write_bytes(
                &sign(&read(input)?, &who, &order).map_err(err)?,
                out,
                &[input],
            )
        }
        ("signatures", [input]) => {
            let found = signatures(&read(input)?).map_err(|e| format!("{input}: {e}\n"))?;
            Ok(match found.is_empty() {
                true => format!("{input} has no signatures made with a certificate\n"),
                false => found.iter().map(told).collect(),
            })
        }
        _ => Err(format!("wrong arguments for `hc pdf {command}`\n\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_signed_and_a_change_is_told() {
        let dir = std::env::temp_dir().join(format!("hc-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let go = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            run(&args).unwrap()
        };
        let size = hc_pdf::PageSize {
            width: 400.0,
            height: 300.0,
        };
        let blank = hc_pdf::Document::blank(&[size]).unwrap();
        std::fs::write(p("in.pdf"), blank.to_bytes().unwrap()).unwrap();

        go(&["cert", "make", "Mona Ali", &p("me.pfx"), "--password", "k"]).unwrap();
        let shown = go(&["cert", "show", &p("me.pfx"), "--password", "k"]).unwrap();
        assert!(shown.starts_with("Mona Ali, made by its owner"), "{shown}");
        assert!(go(&["cert", "show", &p("me.pfx"), "--password", "x"]).is_err());

        let none = go(&["signatures", &p("in.pdf")]).unwrap();
        assert!(none.contains("no signatures"), "{none}");
        let pfx = ["--pfx", &p("me.pfx"), "--password", "k"];
        let sign = |input: &str, out: &str, place: &str| {
            let head = ["sign", &p(input), &p(out), place, "--reason", "I agree"];
            go(&[&head[..], &pfx[..]].concat()).unwrap()
        };
        sign("in.pdf", "s1.pdf", "1:0.1,0.1,0.4,0.2");
        sign("s1.pdf", "s2.pdf", "1:0.5,0.1,0.4,0.2");
        let told = go(&["signatures", &p("s2.pdf")]).unwrap();
        assert!(told.contains("Signature1: Mona Ali, 20"), "{told}");
        assert!(told.contains("other signatures came after it"), "{told}");
        assert!(told.contains("page 1, \"I agree\""), "{told}");

        let mut bytes = std::fs::read(p("s1.pdf")).unwrap();
        let at = bytes.windows(9).position(|w| w == b"/MediaBox").unwrap();
        bytes[at + 1] = b'N';
        std::fs::write(p("s3.pdf"), bytes).unwrap();
        let told = go(&["signatures", &p("s3.pdf")]).unwrap();
        assert!(told.contains("CHANGED: "), "{told}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
