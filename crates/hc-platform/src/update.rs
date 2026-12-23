//! The update check: the one network call the app makes.
//!
//! It asks GitHub for this repository's latest release and reads only its
//! version number and page address. Nothing about the user or their files
//! is sent: the request is a plain `GET` with the program's name and
//! version as its user agent. Nothing is downloaded or installed; the app
//! only says that a newer version is out and links to its page.
//!
//! The request goes through the system's own web client, so it uses the
//! system's proxy settings and certificates and adds no TLS library to the
//! program: WinHTTP on Windows, and on Android Java's `HttpURLConnection`,
//! which the app hands in with [`set_web_client`] (this crate has no Java
//! bridge). On other systems [`latest`] says the check is not there yet.

use std::sync::OnceLock;

use std::cmp::Ordering;
use std::fmt;

/// Where releases are listed: the `owner/name` of this repository.
pub fn repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_end_matches('/')
        .trim_start_matches("https://github.com/")
}

/// This program's version.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Its version, without a leading `v` (like `0.1.0`).
    pub version: String,
    /// Its page on GitHub.
    pub page: String,
}

/// Why the check gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// The check does not exist on this system yet.
    NotHere,
    /// No connection, a timeout, or a reply that made no sense.
    Failed(String),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::NotHere => {
                write!(f, "the update check is not available on this system yet")
            }
            CheckError::Failed(why) => write!(f, "the update check failed: {why}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// The numbers of a version like `v0.1.0` or `0.1.0-beta` (the part after
/// a `-` is ignored). `None` when it does not start with a number.
pub fn numbers(version: &str) -> Option<Vec<u64>> {
    let v = version.trim().trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next().unwrap_or(v);
    let parts: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// Whether `other` is a later version than `this`.
pub fn is_newer(other: &str, this: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (numbers(other), numbers(this)) else {
        return false;
    };
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a.cmp(&b) == Ordering::Greater
}

/// The string value of `"key": "..."` at the top level of a JSON object,
/// with the usual escapes read. Enough for GitHub's release reply, which
/// lists `tag_name` and `html_url` before any nested object; nested keys of
/// the same name are skipped by tracking the depth.
pub fn json_string(json: &str, key: &str) -> Option<String> {
    let bytes = json.as_bytes();
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let (text, end) = read_string(json, i)?;
                i = end;
                if depth == 1 && text == key {
                    // a key: skip spaces and the colon, then read a string value
                    let rest = json[i..].trim_start();
                    let rest = rest.strip_prefix(':')?.trim_start();
                    if rest.starts_with('"') {
                        let at = json.len() - rest.len();
                        return read_string(json, at).map(|(v, _)| v);
                    }
                    return None;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Reads the JSON string starting at the quote at byte `at`; gives its text
/// and the byte after its closing quote.
fn read_string(json: &str, at: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = json[at + 1..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, at + 1 + i + 1)),
            '\\' => {
                let (_, e) = chars.next()?;
                match e {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex: String = (0..4)
                            .filter_map(|_| chars.next().map(|(_, h)| h))
                            .collect();
                        let code = u32::from_str_radix(&hex, 16).ok()?;
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

/// Reads GitHub's reply about the latest release.
pub fn parse_release(json: &str) -> Option<Release> {
    let tag = json_string(json, "tag_name")?;
    numbers(&tag)?;
    let page = json_string(json, "html_url")
        .filter(|u| u.starts_with("https://github.com/"))
        .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", repository()));
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page,
    })
}

/// A web client for systems where this crate has none of its own: given
/// the host and path of an `https` `GET`, it gives the reply's status and
/// text, or why it failed.
pub type WebClient = fn(&str, &str) -> Result<(u32, String), String>;

static CLIENT: OnceLock<WebClient> = OnceLock::new();

/// Hands in the system's web client (Android). Only the first one counts.
pub fn set_web_client(client: WebClient) {
    let _ = CLIENT.set(client);
}

/// Whether this build can make the check at all (the Home screen hides the
/// switch where it cannot, instead of promising a check that never runs).
pub fn available() -> bool {
    cfg!(windows) || CLIENT.get().is_some()
}

/// Asks GitHub for the latest release. `Ok(None)` when the repository has
/// no release yet. Waits at most about ten seconds.
pub fn latest() -> Result<Option<Release>, CheckError> {
    let path = format!("/repos/{}/releases/latest", repository());
    let (status, body) = system::get("api.github.com", &path)?;
    match status {
        200 => parse_release(&body)
            .map(Some)
            .ok_or_else(|| CheckError::Failed("the reply had no version".into())),
        404 => Ok(None),
        other => Err(CheckError::Failed(format!("GitHub answered {other}"))),
    }
}

/// A newer release than this program, if there is one.
pub fn newer() -> Result<Option<Release>, CheckError> {
    Ok(latest()?.filter(|r| is_newer(&r.version, current())))
}

/// Opens a web page in the user's browser.
pub fn open_page(url: &str) -> std::io::Result<()> {
    if !url.starts_with("https://") {
        return Err(std::io::Error::other("only https pages are opened"));
    }
    start(url)
}

/// Opens a link the user clicked in a file: a web page, or a new message
/// to an address. Nothing else, as the file may come from anyone.
pub fn open_link(url: &str) -> std::io::Result<()> {
    let kind = url.split(':').next().unwrap_or_default().to_lowercase();
    if !matches!(kind.as_str(), "https" | "http" | "mailto") || url.contains(char::is_control) {
        return Err(std::io::Error::other(
            "only web pages and mail addresses are opened",
        ));
    }
    start(url)
}

fn start(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(url).spawn().map(|_| ())
}

#[cfg(not(windows))]
mod system {
    use super::CheckError;

    pub fn get(host: &str, path: &str) -> Result<(u32, String), CheckError> {
        match super::CLIENT.get() {
            Some(client) => client(host, path).map_err(CheckError::Failed),
            None => Err(CheckError::NotHere),
        }
    }
}

/// The web request on Windows, through WinHTTP.
///
/// This is the second place in `hc-platform` that uses `unsafe`: WinHTTP is
/// reachable only through Win32 functions, which the `windows` crate
/// exposes as `unsafe`. Every handle is closed by [`Handle`]'s drop, every
/// string passed is a `Vec<u16>` that outlives the call, and the read
/// buffer's length is the one passed.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use super::CheckError;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::PCWSTR;

    /// The largest reply read (GitHub's release replies are a few KB, more
    /// with long release notes).
    const MAX_REPLY: usize = 4 << 20;

    struct Handle(*mut core::ffi::c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let _ = unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn failed(what: &str) -> CheckError {
        let e = windows::core::Error::from_thread();
        CheckError::Failed(format!("{what} ({})", e.code()))
    }

    pub fn get(host: &str, path: &str) -> Result<(u32, String), CheckError> {
        let agent = wide(&format!("Hypercube/{}", super::current()));
        let session = Handle(unsafe {
            WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        });
        if session.0.is_null() {
            return Err(failed("no web access"));
        }
        // resolve, connect, send, receive: milliseconds each
        unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 10000) }
            .map_err(|_| failed("timeouts"))?;
        let host_w = wide(host);
        let connect = Handle(unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), 443, 0) });
        if connect.0.is_null() {
            return Err(failed("could not reach GitHub"));
        }
        let verb = wide("GET");
        let path_w = wide(path);
        let request = Handle(unsafe {
            WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        });
        if request.0.is_null() {
            return Err(failed("request"));
        }
        let headers: Vec<u16> =
            "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                .encode_utf16()
                .collect();
        unsafe { WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0) }
            .map_err(|_| failed("could not reach GitHub"))?;
        unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }
            .map_err(|_| failed("no answer from GitHub"))?;
        let mut status: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status as *mut u32).cast()),
                &mut len,
                std::ptr::null_mut(),
            )
        }
        .map_err(|_| failed("answer"))?;
        let mut body = Vec::new();
        loop {
            let mut available: u32 = 0;
            unsafe { WinHttpQueryDataAvailable(request.0, &mut available) }
                .map_err(|_| failed("reading the answer"))?;
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read: u32 = 0;
            unsafe {
                WinHttpReadData(
                    request.0,
                    body[start..].as_mut_ptr().cast(),
                    available,
                    &mut read,
                )
            }
            .map_err(|_| failed("reading the answer"))?;
            body.truncate(start + read as usize);
            if read == 0 || body.len() > MAX_REPLY {
                break;
            }
        }
        Ok((status, String::from_utf8_lossy(&body).into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(is_newer("v0.1.0", "0.0.4"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(!is_newer("v0.1.0-beta", "0.1.0"));
        assert_eq!(numbers("v1.2.3+build"), Some(vec![1, 2, 3]));
    }

    #[test]
    #[cfg(not(windows))]
    fn a_handed_in_web_client_makes_the_check() {
        fn fake(host: &str, path: &str) -> Result<(u32, String), String> {
            assert_eq!(host, "api.github.com");
            assert!(path.ends_with("/releases/latest"), "{path}");
            Ok((200, r#"{"tag_name":"v99.0.0"}"#.into()))
        }
        set_web_client(fake);
        assert!(available());
        let r = newer().unwrap().unwrap();
        assert_eq!(r.version, "99.0.0");
        assert!(r.page.ends_with("/releases/latest"));
    }

    #[test]
    fn github_replies_are_read() {
        let reply = r#"{
          "url": "https://api.github.com/repos/omar-184/HYPERCUBE-APP/releases/1",
          "html_url": "https://github.com/omar-184/HYPERCUBE-APP/releases/tag/v0.2.0",
          "author": {"login": "x", "html_url": "https://github.com/x", "tag_name": "v9.9.9"},
          "tag_name": "v0.2.0",
          "name": "Hypercube 0.2 \"\u0627\" \\ ok",
          "body": "notes"
        }"#;
        let r = parse_release(reply).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(
            r.page,
            "https://github.com/omar-184/HYPERCUBE-APP/releases/tag/v0.2.0"
        );
        assert_eq!(
            json_string(reply, "name").unwrap(),
            "Hypercube 0.2 \"ا\" \\ ok"
        );
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_none());
        assert!(parse_release(r#"{"tag_name":"latest"}"#).is_none());
        // a page that is not on GitHub is not trusted
        let odd =
            parse_release(r#"{"tag_name":"0.3.0","html_url":"https://example.com/x"}"#).unwrap();
        assert!(
            odd.page.starts_with("https://github.com/") && odd.page.ends_with("/releases/latest")
        );
    }

    #[test]
    fn the_repository_is_this_one() {
        assert_eq!(repository(), "omar-184/HYPERCUBE-APP");
        assert!(numbers(current()).is_some());
    }

    #[test]
    fn only_https_pages_are_opened() {
        assert!(open_page("file:///etc/passwd").is_err());
    }
}
