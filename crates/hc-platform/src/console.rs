//! The text window a command was started from.
//!
//! On Windows a program is made either for windows or for text. The app is
//! made for windows, so when it runs a command of `hc` it first has to join
//! the text window that `hc` runs in. Elsewhere there is nothing to do.

/// The setting in which `hc` names the streams that lead to its text window,
/// some of "in", "out" and "err". The others are files, pipes or nothing,
/// and stay as they are.
pub const STREAMS: &str = "HC_TEXT_WINDOW";

/// Joins the text window of the `hc` that started this program, if it has
/// one, and points the streams it named there.
pub fn join() {
    #[cfg(windows)]
    win::join(&std::env::var(STREAMS).unwrap_or_default());
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };
    use windows::core::w;

    pub fn join(streams: &str) {
        // SAFETY: takes no pointers. It fails when there is no text window,
        // as in a script without one; then only files and pipes are used.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
            return;
        }
        for (name, stream, window) in [
            ("in", STD_INPUT_HANDLE, w!("CONIN$")),
            ("out", STD_OUTPUT_HANDLE, w!("CONOUT$")),
            ("err", STD_ERROR_HANDLE, w!("CONOUT$")),
        ] {
            if !streams.split(' ').any(|s| s == name) {
                continue;
            }
            // SAFETY: `window` is a constant, ended name. The handle opened
            // stays open until the program ends, so the stream that points
            // to it stays valid.
            unsafe {
                if let Ok(handle) = CreateFileW(
                    window,
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                ) {
                    let _ = SetStdHandle(stream, handle);
                }
            }
        }
    }
}
