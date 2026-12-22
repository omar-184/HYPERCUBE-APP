//! Text on the system clipboard. Android gives no way to read it here, so
//! there the text last copied in the app is used.

use std::cell::RefCell;

#[cfg(not(target_os = "android"))]
thread_local! {
    /// Kept for the app's lifetime, which some desktops need.
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

#[cfg(target_os = "android")]
thread_local! {
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(not(target_os = "android"))]
fn with<R>(f: impl FnOnce(&mut arboard::Clipboard) -> Option<R>) -> Option<R> {
    CLIPBOARD.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = arboard::Clipboard::new().ok();
        }
        c.as_mut().and_then(f)
    })
}

/// Puts text on the clipboard. False when it could not be reached.
#[cfg(not(target_os = "android"))]
pub fn copy(text: &str) -> bool {
    with(|c| c.set_text(text.to_string()).ok()).is_some()
}

/// The text on the clipboard.
#[cfg(not(target_os = "android"))]
pub fn text() -> Option<String> {
    with(|c| c.get_text().ok())
}

/// Puts text on the clipboard. False when it could not be reached.
#[cfg(target_os = "android")]
pub fn copy(text: &str) -> bool {
    LAST.with(|l| *l.borrow_mut() = Some(text.to_string()));
    crate::android::copy_text(text)
}

/// The text last copied in the app.
#[cfg(target_os = "android")]
pub fn text() -> Option<String> {
    LAST.with(|l| l.borrow().clone())
}

/// Puts text on the clipboard with its looks as HTML, for the programs
/// that take it. False when it could not be reached.
#[cfg(not(target_os = "android"))]
pub fn copy_rich(text: &str, html: &str) -> bool {
    with(|c| c.set_html(html, Some(text)).ok()).is_some()
}

/// Puts text on the clipboard (Android: without its looks).
#[cfg(target_os = "android")]
pub fn copy_rich(text: &str, _html: &str) -> bool {
    copy(text)
}

/// The HTML on the clipboard, when the program copied from gave some.
#[cfg(not(target_os = "android"))]
pub fn html() -> Option<String> {
    with(|c| c.get().html().ok())
}

/// Never there on Android.
#[cfg(target_os = "android")]
pub fn html() -> Option<String> {
    None
}

/// The picture on the clipboard, as a PNG file.
#[cfg(not(target_os = "android"))]
pub fn picture() -> Option<Vec<u8>> {
    let img = with(|c| c.get_image().ok())?;
    let rgba =
        image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

/// Never there on Android.
#[cfg(target_os = "android")]
pub fn picture() -> Option<Vec<u8>> {
    None
}
