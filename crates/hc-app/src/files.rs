//! Getting files in and pages out: files dropped on the window, the
//! "Open Office Files" and "Convert to PDF" tools, and printing.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use hc_ui::Language;
use hc_ui::scan::is_picture;
use slint::ComponentHandle;
#[cfg(not(target_os = "android"))]
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};

use crate::ui::{AppWindow, ScanBridge};
use crate::{language, open, scan};

thread_local! {
    /// Files dropped in the last moment; one drop of several files
    /// arrives as one event per file.
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// What a drop of `files` does: pictures go to the Scan screen (all of
/// them), and the first other file opens.
pub(crate) fn sort_drop(files: &[PathBuf]) -> (Vec<PathBuf>, Option<PathBuf>) {
    let pictures = files.iter().filter(|f| is_picture(f)).cloned().collect();
    let other = files.iter().find(|f| !is_picture(f)).cloned();
    (pictures, other)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn take_drop(ui: &AppWindow) {
    let files = DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()));
    open_files(ui, &files);
}

/// Where the results made from `source` go: `Ok(None)` is beside it. When
/// they could not stay there (a read-only folder, a file opened out of a
/// mail) the person picks a folder; `Err` when they do not.
pub(crate) fn results_folder(source: &Path) -> Result<Option<PathBuf>, ()> {
    let Some(dir) = source.parent() else {
        return Ok(None);
    };
    #[cfg(target_os = "android")]
    {
        // Copies of what other apps sent are cleared away one day.
        let documents = crate::android::documents();
        Ok(documents.filter(|d| dir.starts_with(d.join("Opened"))))
    }
    #[cfg(not(target_os = "android"))]
    if hc_core::files::keeps(dir) {
        Ok(None)
    } else {
        crate::dialog::FileDialog::new()
            .pick_folder()
            .map(Some)
            .ok_or(())
    }
}

/// Opens files given to the app all at once (dropped on the window, or
/// sent to it on a phone): pictures go to the Scan screen, else the first
/// other file opens.
pub(crate) fn open_files(ui: &AppWindow, files: &[PathBuf]) {
    let (pictures, other) = sort_drop(files);
    if !pictures.is_empty() {
        if ui.global::<ScanBridge>().get_open() {
            scan::add_paths(ui, pictures);
        } else {
            scan::open_with(ui, pictures);
        }
    } else if let Some(file) = other {
        // A newer version of an open file may have come from another app.
        #[cfg(target_os = "android")]
        crate::tabs::close_unchanged(ui, &file);
        ui.global::<ScanBridge>().set_open(false);
        open(ui, file);
    }
}

/// Lets files be dropped on the window (phones have no dropping: files
/// come through "Open with" and Share instead).
#[cfg(target_os = "android")]
pub(crate) fn wire_drop(_ui: &AppWindow) {}

/// Lets files be dropped on the window, and shortcuts be typed with the
/// Arabic keyboard on (a window has one place that sees its events first).
#[cfg(not(target_os = "android"))]
pub(crate) fn wire_drop(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |window, event| {
        if let Some(key) = crate::keys::instead(event) {
            window.dispatch_event(key);
            return EventResult::PreventDefault;
        }
        match event {
            winit::event::WindowEvent::Resized(s) => {
                crate::window::changed(window, slint::PhysicalSize::new(s.width, s.height));
            }
            winit::event::WindowEvent::Moved(_) => crate::window::changed(window, window.size()),
            _ => {}
        }
        if let winit::event::WindowEvent::DroppedFile(path) = event {
            let first = DROPPED.with(|d| {
                let mut d = d.borrow_mut();
                d.push(path.clone());
                d.len() == 1
            });
            if first {
                let weak = weak.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
                    if let Some(ui) = weak.upgrade() {
                        take_drop(&ui);
                    }
                });
            }
            return EventResult::PreventDefault;
        }
        EventResult::Propagate
    });
}

const OFFICE: &[&str] = &[
    "docx", "DOCX", "xlsx", "XLSX", "xlsm", "csv", "CSV", "pptx", "PPTX", "doc", "DOC", "xls",
    "XLS", "ppt", "PPT",
];

/// "Open Office Files": pick a Word, Excel or PowerPoint file and open it.
pub(crate) fn open_office(ui: &AppWindow) {
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("Word, Excel, PowerPoint", OFFICE)
        .pick_file(move |path| {
            if let Some(ui) = w.upgrade() {
                open(&ui, path);
            }
        });
}

/// Where a converted file goes: `name.pdf` next to it, or
/// `name (2).pdf` and so on when that exists.
pub(crate) fn pdf_name(input: &Path) -> PathBuf {
    let plain = input.with_extension("pdf");
    if !plain.exists() {
        return plain;
    }
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    (2..)
        .map(|n| input.with_file_name(format!("{stem} ({n}).pdf")))
        .find(|p| !p.exists())
        .unwrap_or(plain)
}

/// "Convert to PDF": office files, Markdown and pictures become a PDF next
/// to them, which then opens.
pub(crate) fn convert_to_pdf(ui: &AppWindow) {
    let lang = language();
    let mut all: Vec<&str> = OFFICE.to_vec();
    all.extend(["md", "MD", "markdown"]);
    all.extend(hc_ui::scan::PICTURE_EXTENSIONS);
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter(
            match lang {
                Language::English => "Office files, Markdown and pictures",
                Language::Arabic => "ملفات أوفيس و Markdown والصور",
            },
            &all,
        )
        .pick_file(move |input| {
            if let Some(ui) = w.upgrade() {
                convert_picked(&ui, input, lang);
            }
        });
}

fn convert_picked(ui: &AppWindow, input: PathBuf, lang: Language) {
    ui.set_message(
        match lang {
            Language::English => "Making the PDF…",
            Language::Arabic => "جارٍ إنشاء ملف PDF…",
        }
        .into(),
    );
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let out = pdf_name(&input);
        let done = to_pdf(&input, &out).map(|missing| (out, missing));
        let _ = weak.upgrade_in_event_loop(move |ui| match done {
            // Kept on Home when a letter is missing, so the note is seen.
            Ok((out, Some(missing))) => {
                let name = crate::file_name(&out);
                ui.set_message(
                    match language() {
                        Language::English => format!("Saved {name}. {missing}"),
                        Language::Arabic => format!("حُفظ {name}. {missing}"),
                    }
                    .into(),
                );
            }
            Ok((out, None)) => open(&ui, out),
            Err(e) => ui.set_message(crate::errors::told(e)),
        });
    });
}

/// Writes `input` (office, Markdown or picture) as a PDF to `out`. Gives a
/// note when some of its letters could not be written.
pub(crate) fn to_pdf(input: &Path, out: &Path) -> Result<Option<String>, String> {
    let doc = if is_picture(input) {
        hc_pdf::Document::from_images(&[input], None, 0.0).map_err(|e| e.to_string())?
    } else {
        hc_office::convert::file_to_pdf(input).map_err(|e| e.to_string())?
    };
    doc.save(out).map_err(|e| e.to_string())?;
    Ok(missing_note(&doc))
}

/// Says which letters of a document show as an empty box in its PDF.
pub(crate) fn missing_note(doc: &hc_pdf::Document) -> Option<String> {
    let missing = doc.missing_letters();
    if missing.is_empty() {
        return None;
    }
    let letters: String = missing.iter().take(12).map(|c| format!("{c} ")).collect();
    Some(match language() {
        Language::English => {
            format!("These letters cannot be written yet and show as □: {letters}")
        }
        Language::Arabic => {
            format!("هذه الحروف لا يمكن كتابتها بعد وتظهر على شكل □: {letters}")
        }
    })
}

/// Prints the open PDF through the system's print dialog.
pub(crate) fn print(ui: &AppWindow, file: Option<PathBuf>) {
    let lang = language();
    // Android prints the PDF itself, through its own print dialog.
    #[cfg(target_os = "android")]
    {
        if let Some(file) = file
            && !crate::android::print(&file)
        {
            ui.set_message(
                match lang {
                    Language::English => "Printing could not start.",
                    Language::Arabic => "تعذر بدء الطباعة.",
                }
                .into(),
            );
        }
    }
    #[cfg(not(target_os = "android"))]
    print_here(ui, file, lang);
}

/// Prints by drawing each page (Windows).
#[cfg(not(target_os = "android"))]
fn print_here(ui: &AppWindow, file: Option<PathBuf>, lang: Language) {
    if !hc_platform::print::available() {
        ui.set_message(
            match lang {
                Language::English => "Printing works on Windows for now.",
                Language::Arabic => "الطباعة متاحة على Windows حاليًا.",
            }
            .into(),
        );
        return;
    }
    let Some(file) = file else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = (|| {
            let doc = hc_pdf::Document::open(&file).map_err(|e| e.to_string())?;
            let title = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut draw = |page: usize, width: u32| {
                let bmp = doc.render(page + 1, width).ok()?;
                image::RgbaImage::from_raw(bmp.width, bmp.height, bmp.rgba.clone())
                    .map(|img| image::DynamicImage::ImageRgba8(img).to_rgb8())
            };
            hc_platform::print::print(&title, doc.page_count(), &mut draw)
                .map_err(|e| e.to_string())
        })();
        let text: slint::SharedString = match (result, lang) {
            (Ok(hc_platform::print::Printed::Pages(n)), Language::English) => {
                format!("Sent {n} page(s) to the printer.").into()
            }
            (Ok(hc_platform::print::Printed::Pages(n)), Language::Arabic) => {
                format!("أُرسلت {n} صفحة إلى الطابعة.").into()
            }
            (Ok(hc_platform::print::Printed::Cancelled), _) => slint::SharedString::new(),
            (Err(e), _) => e.into(),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| ui.set_message(text));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_send_pictures_to_scan_and_open_the_first_file() {
        let files: Vec<PathBuf> = ["a.pdf", "b.JPG", "c.docx", "d.png"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let (pics, other) = sort_drop(&files);
        assert_eq!(pics, vec![PathBuf::from("b.JPG"), PathBuf::from("d.png")]);
        assert_eq!(other, Some(PathBuf::from("a.pdf")));
    }

    #[test]
    fn converted_files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("hc-conv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let md = dir.join("notes.md");
        std::fs::write(&md, "# Hi\n\nنص عربي.\n").unwrap();
        let out = pdf_name(&md);
        assert_eq!(out, dir.join("notes.pdf"));
        to_pdf(&md, &out).unwrap();
        assert_eq!(pdf_name(&md), dir.join("notes (2).pdf"));
        let pic =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../hc-imaging/tests/data/tilted-photo.jpg");
        let out2 = dir.join("photo.pdf");
        to_pdf(&pic, &out2).unwrap();
        assert_eq!(hc_pdf::Document::open(&out2).unwrap().page_count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
