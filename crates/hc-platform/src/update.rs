//! Updates: the check for a newer version, and fetching and installing it.
//! These are the only network calls this crate makes.
//!
//! The check asks GitHub for this repository's latest release and reads its
//! version number, page address and list of files. Nothing about the user
//! or their files is sent: the request is a plain `GET` with the program's
//! name and version as its user agent.
//!
//! Nothing more happens until the user asks for it. Then [`download`]
//! fetches the one file this system needs from that release, keeps it only
//! if its size and SHA-256 are the ones GitHub lists, and the system's own
//! installer puts it in place ([`start_install`] on Windows; on Android the
//! app hands the file to Java).
//!
//! What that check is worth: it catches a broken or cut download. The
//! checksum comes from GitHub like the file does, so it does not protect
//! against someone who can change this repository's releases. The Windows
//! installer is not signed yet; Android compares signatures itself.
//!
//! Requests go through the system's own web client, so they use the
//! system's proxy settings and certificates and add no TLS library to the
//! program: WinHTTP on Windows, and on Android Java's `HttpURLConnection`,
//! which the app hands in with [`set_web_client`] (this crate has no Java
//! bridge). On other systems [`latest`] says the check is not there yet.

use std::cmp::Ordering;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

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
    /// Its files that this app could install, for every system.
    pub files: Vec<ReleaseFile>,
}

/// A file of a release, as GitHub lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    /// Its name (like `Hypercube-0.4.0-windows-x64.msi`).
    pub name: String,
    /// Its address, always in this repository's releases.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, in lower-case hexadecimal.
    pub sha256: String,
}

/// How the name of this system's file ends; `None` where the app cannot
/// install an update itself.
fn file_ending() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("-windows-x64.msi")
    } else if cfg!(all(target_os = "android", target_arch = "aarch64")) {
        Some("-android-arm64.apk")
    } else {
        None
    }
}

impl Release {
    /// The file that updates this system. `None` when there is none (a
    /// release's files are added a while after its page appears).
    pub fn file_for_this_system(&self) -> Option<&ReleaseFile> {
        self.file_ending_with(file_ending()?)
    }

    fn file_ending_with(&self, ending: &str) -> Option<&ReleaseFile> {
        self.files.iter().find(|f| f.name.ends_with(ending))
    }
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

/// Reads GitHub's reply about the latest release.
pub fn parse_release(json: &str) -> Option<Release> {
    let reply: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = reply["tag_name"].as_str()?;
    numbers(tag)?;
    let page = reply["html_url"]
        .as_str()
        .filter(|u| u.starts_with("https://github.com/"))
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://github.com/{}/releases/latest", repository()));
    let files = reply["assets"]
        .as_array()
        .map(|list| list.iter().filter_map(read_file).collect())
        .unwrap_or_default();
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page,
        files,
    })
}

/// One file of GitHub's reply; `None` when it is not one of ours, lacks a
/// checksum, is not fully uploaded, or lies outside this repository.
fn read_file(asset: &serde_json::Value) -> Option<ReleaseFile> {
    let name = asset["name"].as_str()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    if !name.starts_with(FILE_START) || !name.chars().all(plain) {
        return None;
    }
    if asset["state"].as_str().is_some_and(|s| s != "uploaded") {
        return None;
    }
    let url = asset["browser_download_url"].as_str()?;
    if !url.starts_with(&downloads()) {
        return None;
    }
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(ReleaseFile {
        name: name.to_string(),
        url: url.to_string(),
        size: asset["size"].as_u64().filter(|s| *s > 0)?,
        sha256: sha256.to_ascii_lowercase(),
    })
}

/// How every release file's name starts.
const FILE_START: &str = "Hypercube-";

/// Where this repository's release files are.
fn downloads() -> String {
    format!("https://github.com/{}/releases/download/", repository())
}

/// A web client for systems where this crate has none of its own: given
/// the host and path of an `https` `GET`, it gives the reply's status and
/// its content to read, or why it failed. It follows redirects.
pub type WebClient = fn(&str, &str) -> Result<(u32, Box<dyn Read>), String>;

static CLIENT: OnceLock<WebClient> = OnceLock::new();

/// Hands in the system's web client (Android). Only the first one counts.
pub fn set_web_client(client: WebClient) {
    let _ = CLIENT.set(client);
}

/// Whether this build can make the check at all (the Settings menu hides the
/// switch where it cannot, instead of promising a check that never runs).
pub fn available() -> bool {
    cfg!(windows) || CLIENT.get().is_some()
}

/// The largest reply about a release that is read (they are a few KB, more
/// with long release notes).
const MAX_REPLY: u64 = 4 << 20;

/// Asks GitHub for the latest release. `Ok(None)` when the repository has
/// no release yet. Waits at most about ten seconds.
pub fn latest() -> Result<Option<Release>, CheckError> {
    let path = format!("/repos/{}/releases/latest", repository());
    let (status, body) = system::get("api.github.com", &path)?;
    match status {
        200 => {
            let mut text = Vec::new();
            body.take(MAX_REPLY)
                .read_to_end(&mut text)
                .map_err(|e| CheckError::Failed(e.to_string()))?;
            parse_release(&String::from_utf8_lossy(&text))
                .map(Some)
                .ok_or_else(|| CheckError::Failed("the reply had no version".into()))
        }
        404 => Ok(None),
        other => Err(CheckError::Failed(format!("GitHub answered {other}"))),
    }
}

/// A newer release than this program, if there is one.
pub fn newer() -> Result<Option<Release>, CheckError> {
    Ok(latest()?.filter(|r| is_newer(&r.version, current())))
}

/// Why an update was not downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    /// The caller stopped it.
    Cancelled,
    /// No connection, no space, or not the file GitHub lists.
    Failed(String),
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DownloadError::Cancelled => write!(f, "the download was stopped"),
            DownloadError::Failed(why) => write!(f, "the download failed: {why}"),
        }
    }
}

impl std::error::Error for DownloadError {}

/// Downloads a release's file into `dir` and gives its path. `progress`
/// hears how many bytes are in and says whether to go on. The file gets
/// its name only once its size and SHA-256 are right; one that is already
/// there and right is not fetched again.
pub fn download(
    file: &ReleaseFile,
    dir: &Path,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<PathBuf, DownloadError> {
    let failed = |e: std::io::Error| DownloadError::Failed(e.to_string());
    let target = dir.join(&file.name);
    if is_whole(&target, file) {
        return Ok(target);
    }
    std::fs::create_dir_all(dir).map_err(failed)?;
    let path = file
        .url
        .strip_prefix("https://github.com")
        .filter(|_| file.url.starts_with(&downloads()))
        .ok_or_else(|| DownloadError::Failed("the file is not in this app's releases".into()))?;
    let (status, body) =
        system::get("github.com", path).map_err(|e| DownloadError::Failed(e.to_string()))?;
    if status != 200 {
        return Err(DownloadError::Failed(format!("GitHub answered {status}")));
    }
    let part = dir.join(format!("{}.part", file.name));
    let result = save(body, &part, file, progress);
    let result = result.and_then(|()| std::fs::rename(&part, &target).map_err(failed));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result.map(|()| target)
}

/// Writes the download to `part`, checking it on the way.
fn save(
    mut body: Box<dyn Read>,
    part: &Path,
    file: &ReleaseFile,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), DownloadError> {
    let failed = |e: std::io::Error| DownloadError::Failed(e.to_string());
    let mut out = std::fs::File::create(part).map_err(failed)?;
    let mut sum = Sha256::new();
    let mut done = 0u64;
    let mut buf = vec![0u8; 1 << 17];
    loop {
        if !progress(done) {
            return Err(DownloadError::Cancelled);
        }
        let n = match body.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(failed(e)),
        };
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > file.size {
            return Err(DownloadError::Failed("the file is too long".into()));
        }
        sum.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(failed)?;
    }
    out.sync_all().map_err(failed)?;
    if done < file.size {
        return Err(DownloadError::Failed("the connection was cut".into()));
    }
    if hex(&sum.finalize()) != file.sha256 {
        return Err(DownloadError::Failed(
            "the file does not match its checksum".into(),
        ));
    }
    Ok(())
}

/// Windows' own number for "the file was changed from outside".
const ERROR_FILE_INVALID: i32 = 1006;

/// Opens `path` so that nothing else can write, replace or delete it
/// (Windows) and gives the open file if its SHA-256 is `sha256`.
fn hold(path: &Path, sha256: &str) -> Option<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        how.share_mode(FILE_SHARE_READ);
    }
    let mut file = how.open(path).ok()?;
    (sum_of(&mut file).ok()? == sha256.to_ascii_lowercase()).then_some(file)
}

/// The SHA-256 of a file, as `start_install` takes it.
pub fn checksum(path: &Path) -> std::io::Result<String> {
    sum_of(&mut std::fs::File::open(path)?)
}

fn sum_of(file: &mut std::fs::File) -> std::io::Result<String> {
    let mut sum = Sha256::new();
    std::io::copy(file, &mut sum)?;
    Ok(hex(&sum.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `path` is the release's file, whole and unchanged.
fn is_whole(path: &Path, file: &ReleaseFile) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    if f.metadata().map(|m| m.len()).ok() != Some(file.size) {
        return false;
    }
    sum_of(&mut f).is_ok_and(|sum| sum == file.sha256)
}

/// Removes updates downloaded earlier from the app's own download folder:
/// only the files this module makes there.
pub fn tidy(dir: &Path) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in list.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(FILE_START) || name.to_string_lossy() == HELPER {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    // only when nothing else is in it
    let _ = std::fs::remove_dir(dir);
}

/// Whether this copy of the program can be replaced by an update: on
/// Android always, on Windows when the installer put it there (a folder
/// unpacked from the .zip is the user's own to replace).
pub fn can_install() -> bool {
    if cfg!(target_os = "android") {
        return true;
    }
    if !cfg!(windows) {
        return false;
    }
    let (Some(programs), Ok(exe)) = (
        std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")),
        std::env::current_exe(),
    ) else {
        return false;
    };
    let same = |a: &Path, b: &Path| {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    };
    exe.parent()
        .is_some_and(|dir| same(dir, &Path::new(&programs).join("Hypercube")))
}

/// The copy of the program that waits for it to close and runs Windows
/// Installer (a running program cannot be replaced).
const HELPER: &str = "hypercube-update.exe";

/// The first argument that makes the program that helper.
const FINISH: &str = "--finish-update";

/// The environment variable that tells the reopened app how it went.
const RESULT: &str = "HC_UPDATE_RESULT";

/// Windows: gets a downloaded `.msi` ready to be installed as soon as this
/// program closes, which the caller does next. Windows asks the user to
/// allow it. `folder` gets the copy of this program that does the waiting;
/// `reopen` is the program to start afterwards. `sha256` is what the file
/// must still be when it is installed: the folder is one any program of
/// this user can write to.
pub fn start_install(
    msi: &Path,
    sha256: &str,
    folder: &Path,
    reopen: Option<&Path>,
) -> std::io::Result<()> {
    if !cfg!(windows) {
        return Err(std::io::Error::other(
            "updates are installed this way on Windows only",
        ));
    }
    // Windows Installer wants a full path
    let msi = std::path::absolute(msi)?;
    std::fs::create_dir_all(folder)?;
    let helper = folder.join(HELPER);
    std::fs::copy(std::env::current_exe()?, &helper)?;
    let mut cmd = std::process::Command::new(&helper);
    cmd.arg(FINISH)
        .arg(msi)
        .arg(sha256)
        .args(reopen)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    no_window(&mut cmd);
    // The helper reads this pipe until it ends, which is when this program
    // has closed: so it must stay open, and is never dropped here.
    std::mem::forget(cmd.spawn()?);
    Ok(())
}

#[cfg(windows)]
fn no_window(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_: &mut std::process::Command) {}

/// How installing an update went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The new version is in place.
    Done,
    /// The user did not allow it, or stopped it.
    Cancelled,
    /// It failed, with Windows Installer's error number.
    Failed(i32),
}

impl Outcome {
    /// What Windows Installer's exit code means.
    fn from_code(code: i32) -> Outcome {
        match code {
            // done; done, and some files change at the next restart
            0 | 1641 | 3010 => Outcome::Done,
            // stopped by the user; the permission question answered with no
            1602 | 1223 => Outcome::Cancelled,
            other => Outcome::Failed(other),
        }
    }

    fn code(self) -> i32 {
        match self {
            Outcome::Done => 0,
            Outcome::Cancelled => 1602,
            Outcome::Failed(code) => code,
        }
    }
}

/// How the update went that this program was just reopened after, if it was.
pub fn last_outcome() -> Option<Outcome> {
    let code = std::env::var(RESULT).ok()?;
    code.parse().ok().map(Outcome::from_code)
}

/// To be called first thing in `main`. When the program was started as the
/// update helper, this waits for the program that started it to close, runs
/// Windows Installer, reopens the app and gives the exit code to end with.
/// `None` means a normal start.
pub fn finish_if_asked() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != FINISH {
        return None;
    }
    let msi = PathBuf::from(args.next()?);
    let sha256 = args.next()?;
    let reopen = args.next().map(PathBuf::from);
    // ends when the program that started this one has closed
    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
    std::thread::sleep(std::time::Duration::from_millis(500));
    let outcome = install_now(&msi, &sha256.to_string_lossy());
    if let Some(app) = reopen {
        let mut cmd = std::process::Command::new(app);
        cmd.env(RESULT, outcome.code().to_string());
        let _ = cmd.spawn();
    }
    Some(if outcome == Outcome::Done {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}

/// Runs Windows Installer on `msi`: a progress window with no questions,
/// after Windows' own question whether to allow it.
/// The file is checked once more just before, and kept from being changed
/// until it is installed.
fn install_now(msi: &Path, sha256: &str) -> Outcome {
    let Some(_kept) = hold(msi, sha256) else {
        eprintln!("the update file changed after it was checked; it was not installed");
        return Outcome::Failed(ERROR_FILE_INVALID);
    };
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let msiexec = Path::new(&system).join("System32").join("msiexec.exe");
    let status = std::process::Command::new(msiexec)
        .arg("/i")
        .arg(msi)
        .args(["/passive", "/norestart"])
        .status();
    match status {
        Ok(s) => Outcome::from_code(s.code().unwrap_or(-1)),
        Err(e) => Outcome::Failed(e.raw_os_error().unwrap_or(-1)),
    }
}

/// Opens a web page in the user's browser.
pub fn open_page(url: &str) -> std::io::Result<()> {
    if !url.starts_with("https://") {
        return Err(std::io::Error::other("only https pages are opened"));
    }
    hand_over(url)
}

/// Opens a link the user pressed in a file: a web page in the browser, or a
/// mail address in the mail program. Nothing else, since a file could hold
/// an address that starts a program.
pub fn open_link(address: &str) -> std::io::Result<()> {
    let low = address.to_lowercase();
    if !["https://", "http://", "mailto:"]
        .iter()
        .any(|k| low.starts_with(k))
        || address.chars().any(|c| c.is_control() || c == '"')
    {
        return Err(std::io::Error::other("only web and mail links are opened"));
    }
    hand_over(address)
}

fn hand_over(url: &str) -> std::io::Result<()> {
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
    use super::{CheckError, Read};

    pub fn get(host: &str, path: &str) -> Result<(u32, Box<dyn Read>), CheckError> {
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
/// buffer's length is the one passed. A [`Reply`] owns its three handles
/// and closes them in the order WinHTTP wants: request, connection, session.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use super::{CheckError, Read};
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::PCWSTR;

    struct Handle(*mut core::ffi::c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                let _ = unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    /// A reply being read. The fields are dropped in this order.
    struct Reply {
        request: Handle,
        _connection: Handle,
        _session: Handle,
    }

    impl Read for Reply {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut read: u32 = 0;
            let want = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `buf` is valid for `want` bytes, and the request
            // handle is open for as long as `self` lives.
            unsafe { WinHttpReadData(self.request.0, buf.as_mut_ptr().cast(), want, &mut read) }
                .map_err(|_| std::io::Error::other("the connection was cut"))?;
            Ok(read as usize)
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn failed(what: &str) -> CheckError {
        let e = windows::core::Error::from_thread();
        CheckError::Failed(format!("{what} ({})", e.code()))
    }

    pub fn get(host: &str, path: &str) -> Result<(u32, Box<dyn Read>), CheckError> {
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
        unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 15000) }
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
        Ok((
            status,
            Box::new(Reply {
                request,
                _connection: connect,
                _session: session,
            }),
        ))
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

    const FILE: &[u8] = b"the new version";

    fn release_reply() -> String {
        let sum = hex(&Sha256::digest(FILE));
        let base = "https://github.com/omar-184/HYPERCUBE-APP/releases/download/v99.0.0";
        let asset = |name: &str, url: &str, digest: &str| {
            format!(
                r#"{{"name":"{name}","state":"uploaded","size":{},"digest":{digest},
                "uploader":{{"html_url":"https://example.com"}},"browser_download_url":"{url}"}}"#,
                FILE.len()
            )
        };
        let good = format!("\"sha256:{sum}\"");
        let list = [
            ("Hypercube-99.0.0-windows-x64.msi", base, good.as_str()),
            ("Hypercube-99.0.0-android-arm64.apk", base, &good),
            ("Hypercube-99.0.0-windows-x64.zip", base, "null"),
            ("Hypercube-../../x-windows-x64.msi", base, &good),
            ("Hypercube-1-elsewhere.msi", "https://example.com", &good),
            ("Other.msi", base, &good),
        ]
        .map(|(name, at, digest)| asset(name, &format!("{at}/{name}"), digest))
        .join(",");
        format!(r#"{{"tag_name":"v99.0.0","assets":[{list}]}}"#)
    }

    #[test]
    fn only_checked_files_of_this_repository_are_offered() {
        let r = parse_release(&release_reply()).unwrap();
        let names: Vec<&str> = r.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Hypercube-99.0.0-windows-x64.msi",
                "Hypercube-99.0.0-android-arm64.apk"
            ]
        );
        let apk = r.file_ending_with("-android-arm64.apk").unwrap();
        assert_eq!(apk.size, FILE.len() as u64);
        assert!(r.file_ending_with("-mac-arm64.dmg").is_none());
        // a release whose files are not up yet
        let bare = parse_release(r#"{"tag_name":"v99.0.0","assets":[]}"#).unwrap();
        assert!(bare.files.is_empty() && bare.file_for_this_system().is_none());
    }

    /// A folder of this test's own, removed at the end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("hc-update-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Stands in for GitHub: the release, and its files at their addresses.
    #[cfg(not(windows))]
    fn fake(host: &str, path: &str) -> Result<(u32, Box<dyn Read>), String> {
        match host {
            "api.github.com" => {
                assert!(path.ends_with("/releases/latest"), "{path}");
                Ok((200, Box::new(std::io::Cursor::new(release_reply()))))
            }
            "github.com" if path.ends_with(".msi") => Ok((200, Box::new(FILE))),
            "github.com" => Ok((404, Box::new(std::io::empty()))),
            other => panic!("asked {other}"),
        }
    }

    #[test]
    #[cfg(not(windows))]
    fn a_handed_in_web_client_makes_the_check() {
        set_web_client(fake);
        assert!(available());
        let r = newer().unwrap().unwrap();
        assert_eq!(r.version, "99.0.0");
        assert!(r.page.ends_with("/releases/latest"));
    }

    #[test]
    #[cfg(not(windows))]
    fn a_download_is_kept_only_when_it_is_right() {
        set_web_client(fake);
        let folder = Folder::new("download");
        let dir = &folder.0;
        let r = newer().unwrap().unwrap();
        let msi = r.file_ending_with(".msi").unwrap();

        let mut seen = Vec::new();
        let path = download(msi, dir, &mut |n| {
            seen.push(n);
            true
        })
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), FILE);
        assert_eq!(seen, [0, FILE.len() as u64]);
        // already there: not fetched again
        let again = download(msi, dir, &mut |_| panic!("fetched again")).unwrap();
        assert_eq!(again, path);

        // damaged on disk: fetched again
        std::fs::write(&path, b"the old version").unwrap();
        download(msi, dir, &mut |_| true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), FILE);
        std::fs::remove_file(&path).unwrap();

        let left = || std::fs::read_dir(dir).unwrap().count();
        let stopped = download(msi, dir, &mut |n| n == 0);
        assert_eq!(stopped, Err(DownloadError::Cancelled));
        assert_eq!(left(), 0);

        let fails = |file: &ReleaseFile| match download(file, dir, &mut |_| true) {
            Err(DownloadError::Failed(why)) => why,
            other => panic!("{other:?}"),
        };
        let with = |change: &dyn Fn(&mut ReleaseFile)| {
            let mut f = msi.clone();
            change(&mut f);
            f
        };
        assert!(fails(&with(&|f| f.sha256 = "0".repeat(64))).contains("checksum"));
        assert!(fails(&with(&|f| f.size += 1)).contains("cut"));
        assert!(fails(&with(&|f| f.size -= 1)).contains("too long"));
        assert!(fails(&with(&|f| f.url = "https://example.com/x.msi".into())).contains("not in"));
        assert!(fails(r.file_ending_with(".apk").unwrap()).contains("404"));
        assert_eq!(left(), 0);
    }

    #[test]
    #[cfg(not(windows))]
    fn tidying_removes_only_updates() {
        let folder = Folder::new("tidy");
        std::fs::create_dir_all(&folder.0).unwrap();
        for name in ["Hypercube-9.0.0-windows-x64.msi", HELPER, "notes.txt"] {
            std::fs::write(folder.0.join(name), "x").unwrap();
        }
        tidy(&folder.0);
        let left: Vec<_> = std::fs::read_dir(&folder.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["notes.txt"]);
    }

    #[test]
    fn installer_codes_are_understood() {
        assert_eq!(Outcome::from_code(0), Outcome::Done);
        assert_eq!(Outcome::from_code(3010), Outcome::Done);
        assert_eq!(Outcome::from_code(1602), Outcome::Cancelled);
        assert_eq!(Outcome::from_code(1603), Outcome::Failed(1603));
        for o in [Outcome::Done, Outcome::Cancelled, Outcome::Failed(1603)] {
            assert_eq!(Outcome::from_code(o.code()), o);
        }
    }

    #[test]
    fn an_update_changed_after_its_check_is_not_installed() {
        let dir = Folder::new("held");
        std::fs::create_dir_all(&dir.0).unwrap();
        let msi = dir.0.join("new.msi");
        std::fs::write(&msi, b"checked").unwrap();
        let sum = checksum(&msi).unwrap();
        assert!(hold(&msi, &sum).is_some());
        assert!(hold(&msi, &sum.to_uppercase()).is_some());
        std::fs::write(&msi, b"swapped").unwrap();
        assert!(hold(&msi, &sum).is_none());
        assert_eq!(install_now(&msi, &sum), Outcome::Failed(1006));
    }

    #[test]
    fn a_program_outside_its_installed_folder_is_not_replaced() {
        // the test program is in target/, like an unpacked .zip
        assert!(!can_install());
        assert!(finish_if_asked().is_none());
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
