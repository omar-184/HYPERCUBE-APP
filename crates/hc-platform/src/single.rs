//! One window for one person: a second start of the app passes its files to
//! the window already open and ends, so the two never write over each
//! other's settings and no file is open twice.
//!
//! The two starts talk on this computer only: through a named pipe on
//! Windows, which refuses other computers, and a socket file in the app's
//! own folder elsewhere. Neither is a network connection.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a start waits for the open window to take its files. Past that
/// the open window hangs, and the new start gets its own.
const PATIENCE: Duration = Duration::from_secs(8);
/// More than any list of files needs; what claims to be longer is refused.
const LONGEST: u32 = 4 << 20;

/// What a start finds.
pub enum Start {
    /// The window already open has taken the files: this start can end.
    Handed,
    /// This is the first: later starts come to this door.
    First(Door),
    /// Nothing can be passed on: this start opens a window all the same.
    Alone,
}

/// Where later starts bring their files.
pub struct Door(system::Door);

impl Door {
    /// Calls `take` (on a thread of its own) with what each later start
    /// brings, for as long as the program runs.
    pub fn open(self, take: impl Fn(Vec<PathBuf>) + Send + 'static) {
        let mut door = self.0;
        let _ = std::thread::Builder::new()
            .name("later starts".into())
            .spawn(move || {
                loop {
                    match door.next() {
                        Ok(mut visitor) => {
                            if let Ok(files) = hear(&mut visitor) {
                                door.done(visitor);
                                take(files);
                            } else {
                                door.done(visitor);
                            }
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(500)),
                    }
                }
            });
    }
}

/// Passes `files` to the window that is open, or becomes the first one.
/// `folder` is the app's own folder; starts with another folder are apart.
pub fn start(folder: &Path, files: &[PathBuf]) -> Start {
    let Some(message) = pack(files) else {
        return Start::Alone;
    };
    let until = Instant::now() + PATIENCE;
    // Several files opened at once in the file manager start the app
    // several times in the same moment: one of them becomes the first, and
    // the others find it on another round.
    while Instant::now() < until {
        match system::claim(folder) {
            Ok(Some(door)) => return Start::First(Door(door)),
            Ok(None) => {}
            Err(_) => return Start::Alone,
        }
        if let Ok(there) = system::knock(folder) {
            let left = until.saturating_duration_since(Instant::now());
            return if tell(there, message, left) {
                Start::Handed
            } else {
                Start::Alone
            };
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Start::Alone
}

/// Whether the app is open with that folder. Nothing is passed to it.
pub fn is_open(folder: &Path) -> bool {
    system::is_open(folder)
}

/// The files, whole paths, each ended by a zero. `None` when a name cannot
/// be written that way.
fn pack(files: &[PathBuf]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for f in files {
        // An option like `--scan` stays as it is.
        let whole = if f.to_string_lossy().starts_with("--") {
            f.clone()
        } else {
            std::path::absolute(f).ok()?
        };
        out.extend_from_slice(whole.to_str()?.as_bytes());
        out.push(0);
    }
    Some(out)
}

fn unpack(message: &[u8]) -> Vec<PathBuf> {
    message
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .filter_map(|p| std::str::from_utf8(p).ok())
        .map(PathBuf::from)
        .collect()
}

/// Says `message` and waits, but not for ever, until it is taken.
fn tell(mut there: impl Read + Write + Send + 'static, message: Vec<u8>, wait: Duration) -> bool {
    let (say, hear) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut talk = || -> io::Result<()> {
            there.write_all(
                &u32::try_from(message.len())
                    .unwrap_or(u32::MAX)
                    .to_le_bytes(),
            )?;
            there.write_all(&message)?;
            there.read_exact(&mut [0])
        };
        let _ = say.send(talk().is_ok());
    });
    hear.recv_timeout(wait).unwrap_or(false)
}

fn hear(from: &mut (impl Read + Write)) -> io::Result<Vec<PathBuf>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = vec![0; length as usize];
    from.read_exact(&mut message)?;
    from.write_all(&[1])?;
    Ok(unpack(&message))
}

#[cfg(unix)]
mod system {
    use std::fs::{File, TryLockError};
    use std::io;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::time::Duration;

    pub struct Door {
        listener: UnixListener,
        /// Held for as long as the program runs; the system lets go of it
        /// however the program ends.
        _lock: File,
    }

    /// `None` when another start is the first.
    pub fn claim(folder: &Path) -> io::Result<Option<Door>> {
        std::fs::create_dir_all(folder)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join("window.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e),
        }
        let socket = folder.join("window.sock");
        // Left by a start that crashed.
        let _ = std::fs::remove_file(&socket);
        Ok(Some(Door {
            listener: UnixListener::bind(&socket)?,
            _lock: lock,
        }))
    }

    pub fn is_open(folder: &Path) -> bool {
        File::open(folder.join("window.lock"))
            .is_ok_and(|lock| matches!(lock.try_lock(), Err(TryLockError::WouldBlock)))
    }

    pub fn knock(folder: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(folder.join("window.sock"))
    }

    impl Door {
        pub fn next(&mut self) -> io::Result<UnixStream> {
            let (visitor, _) = self.listener.accept()?;
            visitor.set_read_timeout(Some(Duration::from_secs(5)))?;
            Ok(visitor)
        }

        pub fn done(&mut self, _visitor: UnixStream) {}
    }
}

/// A pipe's end where others come in exists only as Win32 functions, which
/// the `windows` crate exposes as `unsafe`. The handle they give is owned by
/// a `File`, which reads, writes and closes it.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use std::fs::File;
    use std::hash::{Hash, Hasher};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE,
    };
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    use windows::core::HSTRING;

    /// Any program: `AllowSetForegroundWindow`'s `ASFW_ANY`.
    const ANY: u32 = u32::MAX;
    /// The other end may learn who we are, not act as us:
    /// `SECURITY_IDENTIFICATION`.
    const IDENTIFY: u32 = 0x0001_0000;

    pub struct Door(File);

    /// The folder is each person's own, so its name tells people apart.
    fn name(folder: &Path) -> String {
        let mut hash = std::hash::DefaultHasher::new();
        folder.hash(&mut hash);
        format!(r"\\.\pipe\Hypercube-{:016x}", hash.finish())
    }

    /// `None` when another start is the first.
    pub fn claim(folder: &Path) -> io::Result<Option<Door>> {
        // SAFETY: the name lives past the call, which copies it; without
        // security attributes only this person and administrators may write.
        let pipe = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name(folder)),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            let e = io::Error::last_os_error();
            // Windows says "busy" of a pipe that is there with all the ends it
            // may have (one), and "access denied" of one that may have more.
            let taken = e.kind() == io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(ERROR_PIPE_BUSY.0.cast_signed());
            return if taken { Ok(None) } else { Err(e) };
        }
        // SAFETY: the handle was just made, is valid, and has no other owner.
        Ok(Some(Door(unsafe { File::from_raw_handle(pipe.0) })))
    }

    pub fn is_open(folder: &Path) -> bool {
        // The pipe is there for as long as the app. Without a look at it
        // that takes no turn, this comes to the door and leaves again.
        match File::options()
            .read(true)
            .write(true)
            .security_qos_flags(IDENTIFY)
            .open(name(folder))
        {
            Ok(_) => true,
            Err(e) => e.raw_os_error() == Some(ERROR_PIPE_BUSY.0.cast_signed()),
        }
    }

    pub fn knock(folder: &Path) -> io::Result<File> {
        let there = File::options()
            .read(true)
            .write(true)
            .security_qos_flags(IDENTIFY)
            .open(name(folder))?;
        // The open window may come to the front in our place.
        // SAFETY: takes a number and keeps nothing.
        let _ = unsafe { AllowSetForegroundWindow(ANY) };
        Ok(there)
    }

    impl Door {
        fn handle(&self) -> HANDLE {
            HANDLE(self.0.as_raw_handle())
        }

        pub fn next(&mut self) -> io::Result<File> {
            // SAFETY: the pipe is open for as long as `self`.
            if let Err(e) = unsafe { ConnectNamedPipe(self.handle(), None) }
                // It was there before we looked.
                && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
            {
                self.leave();
                return Err(e.into());
            }
            self.0.try_clone()
        }

        pub fn done(&mut self, visitor: File) {
            // Waits until our answer is read.
            let _ = visitor.sync_all();
            drop(visitor);
            self.leave();
        }

        fn leave(&self) {
            // SAFETY: the pipe is open for as long as `self`.
            let _ = unsafe { DisconnectNamedPipe(self.handle()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hc-single-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_later_start_passes_its_files_on() {
        let dir = folder("pass");
        assert!(!is_open(&dir));
        let Start::First(door) = start(&dir, &[]) else {
            panic!("the first start is the first");
        };
        let (say, hear) = std::sync::mpsc::channel();
        door.open(move |files| say.send(files).unwrap());
        for files in [
            vec![PathBuf::from("--scan"), dir.join("صورة 1.jpg")],
            vec![],
            vec![dir.join("a b.pdf"), dir.join("c.docx")],
        ] {
            assert!(matches!(start(&dir, &files), Start::Handed));
            assert_eq!(hear.recv_timeout(PATIENCE).unwrap(), files);
        }
        // Looking whether it is open hands nothing over, and later starts
        // still find it.
        assert!(is_open(&dir));
        assert!(matches!(start(&dir, &[]), Start::Handed));
        assert_eq!(hear.recv_timeout(PATIENCE).unwrap(), Vec::<PathBuf>::new());
        // A start with another folder is apart.
        let other = folder("other");
        assert!(matches!(start(&other, &[]), Start::First(_)));
        let _ = std::fs::remove_dir_all(&other);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn starts_in_the_same_moment_have_one_first() {
        let dir = folder("moment");
        let (say, hear) = std::sync::mpsc::channel();
        let starts: Vec<_> = (0..6)
            .map(|i| {
                let (dir, say) = (dir.clone(), say.clone());
                std::thread::spawn(move || {
                    let file = dir.join(format!("{i}.pdf"));
                    match start(&dir, std::slice::from_ref(&file)) {
                        Start::First(door) => {
                            say.send(file).unwrap();
                            door.open(move |files| {
                                files.into_iter().for_each(|f| say.send(f).unwrap());
                            });
                            1
                        }
                        Start::Handed => 0,
                        Start::Alone => panic!("start {i} is alone"),
                    }
                })
            })
            .collect();
        let firsts: i32 = starts.into_iter().map(|s| s.join().unwrap()).sum();
        assert_eq!(firsts, 1);
        let mut got: Vec<PathBuf> = (0..6)
            .map(|_| hear.recv_timeout(PATIENCE).unwrap())
            .collect();
        got.sort();
        assert_eq!(
            got,
            (0..6)
                .map(|i| dir.join(format!("{i}.pdf")))
                .collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
