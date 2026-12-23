//! Links in a file that anyone may have made: which of them may be opened,
//! and how they are shown before they are.

/// The most letters of an address that are shown.
const SHOWN: usize = 240;

/// Why a link is not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Neither a web page nor a mail address, or not written as one.
    Kind,
    /// Only secure pages (https) are opened on this system.
    NotSecure,
}

/// A link that may be opened once the user agrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Where it really leads: the web site, or who gets the mail.
    pub to: String,
    /// The address, cut where it is very long.
    pub shown: String,
    /// Whether it starts a mail.
    pub mail: bool,
}

/// Looks at a link before it is opened. `secure_only` where nothing but
/// https can be opened.
pub fn look(url: &str, secure_only: bool) -> Result<Link, Refused> {
    // Signs that are not seen but change how the address reads.
    let hidden = |c: char| {
        c.is_control()
            || (c.is_whitespace() && c != ' ')
            || matches!(c, '\u{61c}' | '\u{ad}' | '\u{feff}' | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    };
    if url.contains(hidden) {
        return Err(Refused::Kind);
    }
    let (kind, rest) = url.split_once(':').ok_or(Refused::Kind)?;
    let kind = kind.to_ascii_lowercase();
    let mail = kind == "mailto";
    let to = if mail {
        rest.split('?').next()
    } else if matches!(kind.as_str(), "http" | "https") {
        // What stands before an @ is a name to sign in with, often made to
        // look like the site.
        rest.strip_prefix("//")
            .and_then(|r| r.split(['/', '\\', '?', '#']).next())
            .and_then(|r| r.rsplit('@').next())
    } else {
        None
    };
    let to = to.filter(|t| !t.is_empty()).ok_or(Refused::Kind)?;
    if secure_only && kind != "https" {
        return Err(Refused::NotSecure);
    }
    let mut shown: String = url.chars().take(SHOWN).collect();
    if shown.len() < url.len() {
        shown.push('…');
    }
    Ok(Link {
        to: to.to_string(),
        shown,
        mail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_site_is_named() {
        let site = |url| look(url, false).map(|l| l.to);
        assert_eq!(site("https://who.int/a?b"), Ok("who.int".into()));
        assert_eq!(
            site("https://who.int@evil.example/x"),
            Ok("evil.example".into())
        );
        assert_eq!(
            site("HTTP://evil.example\\@who.int"),
            Ok("evil.example".into())
        );
        let mail = look("mailto:ward@hospital.example?subject=x", false).unwrap();
        assert!(mail.mail && mail.to == "ward@hospital.example");
    }

    #[test]
    fn other_links_are_refused() {
        for url in [
            "file:///etc/passwd",
            "ms-settings:",
            "javascript:x",
            "who.int",
            "https:who.int",
            "https://",
            "mailto:?x",
            "https://who.int/\u{202e}fdp",
            "https://who.int/a\u{2003}b",
        ] {
            assert_eq!(look(url, false), Err(Refused::Kind), "{url}");
        }
        assert_eq!(look("http://who.int", true), Err(Refused::NotSecure));
        assert_eq!(look("mailto:a@b.example", true), Err(Refused::NotSecure));
        assert!(look("https://who.int", true).is_ok());
    }

    #[test]
    fn a_long_address_is_cut() {
        let url = format!("https://who.int/{}", "ا".repeat(500));
        let shown = look(&url, false).unwrap().shown;
        assert_eq!(shown.chars().count(), SHOWN + 1);
    }
}
