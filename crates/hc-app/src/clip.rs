//! Text and pictures on the system clipboard.

#[cfg(not(target_os = "android"))]
use std::cell::RefCell;

#[cfg(not(target_os = "android"))]
thread_local! {
    /// Kept for the app's lifetime, which some desktops need.
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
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
    crate::android::copy_text(text)
}

/// The text on the clipboard.
#[cfg(target_os = "android")]
pub fn text() -> Option<String> {
    crate::android::clipboard_text()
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

/// The HTML on the clipboard, when the app copied from gave some.
#[cfg(target_os = "android")]
pub fn html() -> Option<String> {
    crate::android::clipboard_html()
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

/// Puts a picture, from the bytes of its file, on the clipboard.
#[cfg(not(target_os = "android"))]
pub fn copy_picture(file: &[u8]) -> bool {
    let Ok(img) = image::load_from_memory(file) else {
        return false;
    };
    let img = img.to_rgba8();
    let (width, height) = (img.width() as usize, img.height() as usize);
    let bytes = img.into_raw().into();
    let data = arboard::ImageData {
        width,
        height,
        bytes,
    };
    with(|c| c.set_image(data).ok()).is_some()
}

/// Android: pictures stay in the app.
#[cfg(target_os = "android")]
pub fn copy_picture(_file: &[u8]) -> bool {
    false
}

/// The first picture on the clipboard, as a PNG file.
#[cfg(target_os = "android")]
pub fn picture() -> Option<Vec<u8>> {
    let files = crate::android::paste_pictures();
    let data = files.first().and_then(|f| std::fs::read(f).ok());
    for f in &files {
        std::fs::remove_file(f).ok();
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::load_from_memory(&data?)
        .ok()?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}
