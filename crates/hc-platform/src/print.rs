//! Printing through the system's own print dialog (Windows for now).
//!
//! The caller draws each page to a picture; this module asks the person
//! for the printer, pages and copies, and sends the pictures, each fitted
//! to the printable area and centred.

use image::RgbImage;

/// Why nothing (or not everything) was printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintError {
    /// This system has no printing in Hypercube yet.
    NotHere,
    /// The printer or the system refused.
    Failed(String),
}

impl std::fmt::Display for PrintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrintError::NotHere => write!(f, "Hypercube cannot print on this system yet"),
            PrintError::Failed(e) => write!(f, "printing failed: {e}"),
        }
    }
}

impl std::error::Error for PrintError {}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Printed {
    /// The person closed the dialog.
    Cancelled,
    /// This many pages went to the printer.
    Pages(usize),
}

/// True where printing works.
pub fn available() -> bool {
    cfg!(windows)
}

/// Where a `w` × `h` picture goes inside an `aw` × `ah` area: as large as
/// fits without changing its shape, centred. Gives `(x, y, width, height)`.
pub fn fit(w: u32, h: u32, aw: u32, ah: u32) -> (u32, u32, u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0, 0, 0);
    }
    let k = (aw as f64 / w as f64).min(ah as f64 / h as f64);
    let (fw, fh) = (
        ((w as f64 * k).round() as u32).min(aw),
        ((h as f64 * k).round() as u32).min(ah),
    );
    ((aw - fw) / 2, (ah - fh) / 2, fw, fh)
}

/// Whether a `w` × `h` page goes on `aw` × `ah` paper turned on its side.
pub fn on_its_side(w: u32, h: u32, aw: u32, ah: u32) -> bool {
    (w > h && aw < ah) || (w < h && aw > ah)
}

/// Shows the print dialog for a document of `pages` pages called `title`,
/// then prints the chosen pages. `draw(page, width)` draws page `page`
/// (counted from 0) about `width` pixels wide; `None` skips it. `owner` is
/// the handle of the window the dialog belongs to (Windows' `HWND`), so it
/// cannot hide behind it.
pub fn print(
    title: &str,
    pages: usize,
    owner: Option<isize>,
    draw: &mut dyn FnMut(usize, u32) -> Option<RgbImage>,
) -> Result<Printed, PrintError> {
    system::print(title, pages, owner, draw)
}

#[cfg(not(windows))]
mod system {
    use super::{PrintError, Printed};
    use image::RgbImage;

    pub fn print(
        _title: &str,
        _pages: usize,
        _owner: Option<isize>,
        _draw: &mut dyn FnMut(usize, u32) -> Option<RgbImage>,
    ) -> Result<Printed, PrintError> {
        Err(PrintError::NotHere)
    }
}

/// Windows printing.
///
/// This is the one place in `hc-platform` that uses `unsafe`: the print
/// dialog and the printer's drawing surface are only reachable through the
/// Win32 functions `PrintDlgW`, `StartDocW`, `StretchDIBits` and friends,
/// which the `windows` crate exposes as `unsafe`. Every pointer passed
/// lives on this function's stack or in a `Vec` that outlives the call.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use super::{PrintError, Printed, fit, on_its_side};
    use image::RgbImage;
    use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HALFTONE,
        HORZRES, LOGPIXELSX, SRCCOPY, SetStretchBltMode, StretchDIBits, VERTRES,
    };
    use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
    use windows::Win32::UI::Controls::Dialogs::{
        PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
        PrintDlgW,
    };
    use windows::core::PCWSTR;

    /// Pictures are drawn no sharper than this many dots per inch; the
    /// printer scales them up.
    const MAX_DPI: i32 = 300;

    /// Rows of blue-green-red bytes, each row padded to 4 bytes.
    fn bgr_rows(img: &RgbImage) -> Vec<u8> {
        let (w, h) = img.dimensions();
        let stride = (w as usize * 3).div_ceil(4) * 4;
        let mut out = vec![255u8; stride * h as usize];
        for (y, row) in img.rows().enumerate() {
            let line = &mut out[y * stride..];
            for (x, p) in row.enumerate() {
                line[x * 3] = p[2];
                line[x * 3 + 1] = p[1];
                line[x * 3 + 2] = p[0];
            }
        }
        out
    }

    pub fn print(
        title: &str,
        pages: usize,
        owner: Option<isize>,
        draw: &mut dyn FnMut(usize, u32) -> Option<RgbImage>,
    ) -> Result<Printed, PrintError> {
        let last = pages.clamp(1, u16::MAX as usize) as u16;
        let mut pd = PRINTDLGW {
            lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
            hwndOwner: HWND(owner.unwrap_or_default() as *mut _),
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE,
            nFromPage: 1,
            nToPage: last,
            nMinPage: 1,
            nMaxPage: last,
            nCopies: 1,
            ..Default::default()
        };
        // SAFETY: `pd` is a properly sized PRINTDLGW on this stack.
        let chosen = unsafe { PrintDlgW(&mut pd) }.as_bool();
        let free = |h: HGLOBAL| {
            if !h.is_invalid() {
                // SAFETY: the dialog allocated these handles; we own them now.
                let _ = unsafe { GlobalFree(Some(h)) };
            }
        };
        free(pd.hDevMode);
        free(pd.hDevNames);
        if !chosen {
            return Ok(Printed::Cancelled);
        }
        let hdc = pd.hDC;
        if hdc.is_invalid() {
            return Err(PrintError::Failed("no printer was chosen".into()));
        }
        let (from, to) = if pd.Flags.0 & PD_PAGENUMS.0 != 0 {
            (pd.nFromPage as usize, pd.nToPage as usize)
        } else {
            (1, pages)
        };
        // SAFETY: `hdc` is the printer surface the dialog returned.
        let (aw, ah, dpi) = unsafe {
            (
                GetDeviceCaps(Some(hdc), HORZRES),
                GetDeviceCaps(Some(hdc), VERTRES),
                GetDeviceCaps(Some(hdc), LOGPIXELSX),
            )
        };
        let name: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        let finish = |ok: bool| {
            // SAFETY: `hdc` is still the open printer surface.
            unsafe {
                if ok {
                    EndDoc(hdc);
                } else {
                    AbortDoc(hdc);
                }
                let _ = DeleteDC(hdc);
            }
        };
        // SAFETY: `info` and the name it points to live until the job ends.
        if unsafe { StartDocW(hdc, &info) } <= 0 {
            finish(false);
            return Err(PrintError::Failed(
                "the printer did not start the job".into(),
            ));
        }
        // Draw wide enough for the printer, but no sharper than MAX_DPI.
        let want = if dpi > MAX_DPI {
            (aw as i64 * MAX_DPI as i64 / dpi as i64) as u32
        } else {
            aw as u32
        };
        let mut done = 0;
        for page in from.max(1)..=to.min(pages) {
            let Some(mut img) = draw(page - 1, want.max(1)) else {
                continue;
            };
            let (paper_w, paper_h) = (aw.max(1) as u32, ah.max(1) as u32);
            if on_its_side(img.width(), img.height(), paper_w, paper_h) {
                // Its width runs along the paper's height: as sharp there.
                let long = u64::from(want) * u64::from(paper_h) / u64::from(paper_w);
                img = draw(page - 1, (long as u32).max(1)).unwrap_or(img);
                img = image::imageops::rotate270(&img);
            }
            let (x, y, w, h) = fit(img.width(), img.height(), paper_w, paper_h);
            let bits = bgr_rows(&img);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: img.width() as i32,
                    // Negative: rows run from the top.
                    biHeight: -(img.height() as i32),
                    biPlanes: 1,
                    biBitCount: 24,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            // SAFETY: `bits` holds `height` padded rows as `bmi` says, and
            // both live across the call.
            let ok = unsafe {
                StartPage(hdc) > 0 && {
                    SetStretchBltMode(hdc, HALFTONE);
                    let lines = StretchDIBits(
                        hdc,
                        x as i32,
                        y as i32,
                        w as i32,
                        h as i32,
                        0,
                        0,
                        img.width() as i32,
                        img.height() as i32,
                        Some(bits.as_ptr().cast()),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                    EndPage(hdc) > 0 && lines > 0
                }
            };
            if !ok {
                finish(false);
                return Err(PrintError::Failed(format!("page {page} was not printed")));
            }
            done += 1;
        }
        finish(true);
        Ok(Printed::Pages(done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_fit_the_paper_and_sit_in_the_middle() {
        // An A4-shaped page on slightly wider paper: full height, centred across.
        assert_eq!(fit(1000, 1414, 4800, 6600), (66, 0, 4668, 6600));
        // A landscape page on portrait paper: full width, centred down.
        assert_eq!(fit(2000, 1000, 4000, 6000), (0, 2000, 4000, 2000));
        // A tall page: full height, centred across.
        assert_eq!(fit(1000, 4000, 4000, 6000), (1250, 0, 1500, 6000));
        assert_eq!(fit(0, 10, 100, 100), (0, 0, 0, 0));
    }

    #[test]
    fn wide_pages_turn_on_tall_paper() {
        assert!(on_its_side(842, 595, 4800, 6600));
        assert!(on_its_side(595, 842, 6600, 4800));
        assert!(!on_its_side(595, 842, 4800, 6600));
        assert!(!on_its_side(500, 500, 4800, 6600));
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_say_so() {
        assert!(!available());
        let mut draw = |_: usize, _: u32| None;
        assert_eq!(print("x", 1, None, &mut draw), Err(PrintError::NotHere));
    }
}
