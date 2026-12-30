//! "Edit this scan": the page on screen is read, the numbers on it are shown
//! beside the original ink, and then real text takes the place of the ink.
//!
//! Reading is done beside the window, from the file as it is; the page
//! changes in one step that Undo takes back.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use hc_ocr::source::{Picture, not_checked_note};
use hc_ocr::{Page, retype};
use hc_pdf::Document;
use hc_ui::Language;
use slint::ComponentHandle;

use super::{changed, say, set_on, with, words};
use crate::ui::AppWindow;
use crate::{language, ocr, with_state};

/// A page that was read and waits for its numbers to be checked.
pub struct Scan {
    /// The open PDF, and the file that stood for it when the page was read.
    path: PathBuf,
    from: PathBuf,
    /// Counted from 1.
    page: usize,
    /// The file with the page straightened.
    bytes: Vec<u8>,
    pub picture: Picture,
}

impl Scan {
    pub fn page(&self) -> usize {
        self.page
    }
}

static READING: AtomicBool = AtomicBool::new(false);

/// Whether the PDF is still as it was read.
fn as_read(scan: &Scan) -> bool {
    with(|p| p.path == scan.path && p.file() == scan.from) == Some(true)
}

fn went_on(ui: &AppWindow) {
    say(
        ui,
        &words(
            "The PDF was changed in the meantime, so the page was left as it is. Press Edit This Scan again.",
            "تغيّر الملف في هذه الأثناء، فبقيت الصفحة كما هي. اضغط «تحرير الصفحة الممسوحة» مرة أخرى.",
        ),
    );
}

fn read(path: PathBuf, from: PathBuf, page: usize, lang: Language) -> Result<(Scan, Page), String> {
    let bytes = std::fs::read(&from).map_err(|e| e.to_string())?;
    let doc = Document::from_bytes(bytes.clone()).map_err(|e| e.to_string())?;
    if !doc.is_scan_or_read(page).map_err(|e| e.to_string())? {
        return Err("this page has text of its own: press Edit PDF to change it".into());
    }
    drop(doc);
    let rec = ocr::engine(lang)?;
    let (bytes, read) = retype::read(&*rec, bytes, page).map_err(|e| e.to_string())?;
    if read.page.is_empty() {
        return Err("No text was found on this page.".into());
    }
    let scan = Scan {
        path,
        from,
        page,
        bytes,
        picture: read.picture,
    };
    Ok((scan, read.page))
}

/// Reads the page on screen. The file may be changed: that was asked.
pub fn start(ui: &AppWindow) {
    if READING.swap(true, Ordering::Relaxed) {
        return;
    }
    let page = with_state(|s| s.current) + 1;
    let Some((path, from)) = with(|p| (p.path.clone(), p.file().to_path_buf())) else {
        READING.store(false, Ordering::Relaxed);
        return;
    };
    // The question whether to read it is answered.
    ui.global::<crate::ui::OcrBridge>().set_picture_page(false);
    say(ui, &words("Reading this page…", "جارٍ قراءة هذه الصفحة…"));
    let lang = language();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = read(path, from, page, lang);
        READING.store(false, Ordering::Relaxed);
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok((scan, _)) if !as_read(&scan) => went_on(&ui),
            Ok((scan, page)) => {
                say(&ui, "");
                if let Some((scan, page)) = ocr::check_scan(&ui, scan, page) {
                    // There is no number to look at.
                    put(&ui, scan, page, BTreeSet::new(), true);
                }
            }
            Err(e) => say(&ui, &e),
        });
    });
}

/// Puts the text on the page. `stay` are the lines that stay ink; without
/// `checked` the file says that its numbers are not checked.
pub fn put(ui: &AppWindow, scan: Scan, page: Page, stay: BTreeSet<usize>, checked: bool) {
    if !as_read(&scan) {
        return went_on(ui);
    }
    say(
        ui,
        &words("Putting the text on the page…", "جارٍ وضع النص في الصفحة…"),
    );
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let made = make(&scan, &page, &stay, checked);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !as_read(&scan) {
                return went_on(&ui);
            }
            match made {
                Ok((_, done)) if done.typed == 0 => say(
                    &ui,
                    &words(
                        "No line could be read well enough, so the page was left as it is.",
                        "لم يُقرأ أي سطر بوضوح كافٍ، فبقيت الصفحة كما هي.",
                    ),
                ),
                Ok((bytes, done)) => match changed(&ui, &bytes, scan.page - 1) {
                    Ok(()) => {
                        set_on(&ui, true);
                        say(&ui, &told(done));
                    }
                    Err(e) => say(&ui, &e),
                },
                Err(e) => say(&ui, &e),
            }
        });
    });
}

fn make(
    scan: &Scan,
    page: &Page,
    stay: &BTreeSet<usize>,
    checked: bool,
) -> Result<(Vec<u8>, retype::Done), String> {
    let (mut bytes, done) = retype::write(&scan.bytes, scan.page, &scan.picture, page, stay)
        .map_err(|e| e.to_string())?;
    if !checked && let Some(note) = not_checked_note(&[page]) {
        let key = hc_ocr::export::NOT_CHECKED_KEY;
        bytes = hc_pdf::secure::set_metadata(&bytes, &[(key, &note)]).map_err(|e| e.to_string())?;
    }
    Ok((bytes, done))
}

fn told(done: retype::Done) -> String {
    let (typed, left) = (done.typed, done.left);
    words(
        &format!(
            "Lines that are text now: {typed}. Lines left as the picture: {left}. The reading can be wrong: compare it with the original. Undo shows that again."
        ),
        &format!(
            "أسطر صارت نصًا: {typed}. أسطر بقيت صورة: {left}. قد تخطئ القراءة: قارنها بالأصل. زر التراجع يعيد إظهاره."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::super::pick;
    use super::*;
    use crate::ui::OcrBridge;
    use hc_ocr::Line;

    /// Two lines of ink on white, as if they had been read.
    fn scan() -> (Scan, Page) {
        let (w, h) = (400usize, 200usize);
        let mut rgb = vec![255u8; w * h * 3];
        let lines = [("Dose 2.5 mg", 40usize), ("Dose 06 mg", 120)];
        for (_, top) in lines {
            for j in top..top + 24 {
                for i in (50..200).filter(|i| i % 9 < 4) {
                    rgb[(j * w + i) * 3..][..3].fill(0);
                }
            }
        }
        let lines = lines.map(|(text, top)| {
            let (t, b) = (top as f32, top as f32 + 24.0);
            Line {
                text: text.into(),
                quad: [[48., t], [202., t], [202., b], [48., b]],
                bbox: [48., t, 202., b],
                score: 0.99,
                words: Vec::new(),
            }
        });
        let (path, from) = with(|p| (p.path.clone(), p.file().to_path_buf())).unwrap();
        let scan = Scan {
            bytes: std::fs::read(&from).unwrap(),
            path,
            from,
            page: 1,
            picture: Picture {
                rgb,
                width: w as u32,
                height: h as u32,
            },
        };
        (scan, Page::build(lines.to_vec(), w as f32, h as f32))
    }

    #[test]
    fn a_line_with_a_doubtful_number_waits_for_a_person() {
        let ui = pick::tests::open("scan.pdf");
        ocr::wire(&ui);
        let (scan, page) = scan();
        assert!(as_read(&scan));
        assert!(ocr::check_scan(&ui, scan, page).is_none());
        let b = ui.global::<OcrBridge>();
        assert!(b.get_check_open() && b.get_scan());
        // The doubtful one is shown first, beside its ink.
        assert_eq!(b.get_read(), "06");
        assert!(b.get_flagged_only() && b.get_crop().size().width > 0);
        let (stay, _) = ocr::scan_lines().unwrap();
        assert_eq!(stay.len(), 1);
        b.invoke_accept("0.6".into());
        let (stay, page) = ocr::scan_lines().unwrap();
        assert!(stay.is_empty());
        assert!(page.lines.iter().any(|l| l.text == "Dose 0.6 mg"));
        // Cancel leaves nothing behind.
        b.invoke_action("close".into());
        assert!(!b.get_check_open() && ocr::scan_lines().is_none());
    }

    #[test]
    fn the_text_goes_on_the_page_and_the_file_says_what_is_unchecked() {
        let _ui = pick::tests::open("scan2.pdf");
        let (scan, page) = scan();
        let stay = BTreeSet::from([1]);
        let (bytes, done) = make(&scan, &page, &stay, false).unwrap();
        assert_eq!((done.typed, done.left), (1, 1));
        let doc = Document::from_bytes(bytes.clone()).unwrap();
        let text = doc.page_text(1).unwrap();
        assert!(text.contains("2.5 mg") && !text.contains("06"), "{text}");
        let key = hc_ocr::export::NOT_CHECKED_KEY.as_bytes();
        let noted = |b: &[u8]| b.windows(key.len()).any(|w| w == key);
        assert!(noted(&bytes));
        assert!(!noted(&make(&scan, &page, &stay, true).unwrap().0));
    }
}
