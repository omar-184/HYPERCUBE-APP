//! Screenshots: of the screen without Hypercube in front of it, for the
//! Scan screen, and of a window, the screen or a part of it as a picture in
//! the open Office file.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use hc_platform::screenshot::{self, WindowInfo};
use image::RgbImage;
use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};

use crate::ui::{AppWindow, CaptureBridge};
use crate::{all_tools, deck, sheet, word};

thread_local! {
    /// The windows on offer, in the order shown.
    static WINDOWS: RefCell<Vec<WindowInfo>> = const { RefCell::new(Vec::new()) };
    /// The screen as it was taken, until its part is chosen.
    static TAKEN: RefCell<Option<RgbImage>> = const { RefCell::new(None) };
    /// The tab of the file that asked.
    static TAB: Cell<i32> = const { Cell::new(0) };
}

/// Whether this system has screenshots.
pub fn available() -> bool {
    screenshot::available()
}

/// Hides the window, takes the screen and brings the window back. `work`
/// goes on with the picture away from the window's thread, `then` on it.
pub fn screen<T: Send + 'static>(
    ui: &AppWindow,
    work: impl FnOnce(RgbImage) -> Result<T, String> + Send + 'static,
    then: impl FnOnce(&AppWindow, Result<T, String>) + Send + 'static,
) {
    ui.window().set_minimized(true);
    let weak = ui.as_weak();
    // Give the window time to get out of the way.
    slint::Timer::single_shot(Duration::from_millis(700), move || {
        std::thread::spawn(move || {
            let done = screenshot::screen()
                .map_err(|e| e.to_string())
                .and_then(work);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.window().set_minimized(false);
                then(&ui, done);
            });
        });
    });
}

/// Asks what to take a picture of.
pub fn start(ui: &AppWindow) {
    if !available() {
        let why = screenshot::ScreenshotError::NotHere.to_string();
        failed(ui, why);
        return;
    }
    // Without the list there is still the screen.
    offer(ui, screenshot::windows().unwrap_or_default());
}

fn offer(ui: &AppWindow, windows: Vec<WindowInfo>) {
    let names: Vec<_> = windows.iter().map(|w| w.title.trim().into()).collect();
    WINDOWS.set(windows);
    TAB.set(ui.get_active_tab());
    let bridge = ui.global::<CaptureBridge>();
    bridge.set_windows(ModelRc::new(VecModel::from(names)));
    bridge.set_step("choose".into());
}

fn close(ui: &AppWindow) {
    TAKEN.take();
    WINDOWS.take();
    let bridge = ui.global::<CaptureBridge>();
    bridge.set_step("".into());
    bridge.set_picture(Image::default());
}

fn failed(ui: &AppWindow, why: String) {
    all_tools::say(ui, &why, true);
}

/// Shows the screen, to choose a part of it.
fn show_part(ui: &AppWindow, img: RgbImage) {
    let bridge = ui.global::<CaptureBridge>();
    let (w, h) = img.dimensions();
    let pixels = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(img.as_raw(), w, h);
    bridge.set_picture(Image::from_rgb8(pixels));
    bridge.set_ratio(w as f32 / h.max(1) as f32);
    bridge.set_left(0.0);
    bridge.set_top(0.0);
    bridge.set_right(0.0);
    bridge.set_bottom(0.0);
    TAKEN.set(Some(img));
    bridge.set_step("part".into());
}

/// The part between two shares of each side; all of it where they leave
/// next to nothing.
fn part_of(img: &RgbImage, [left, top, right, bottom]: [f32; 4]) -> RgbImage {
    let dots = |share: f32, all: u32| (share.clamp(0.0, 1.0) * all as f32).round() as u32;
    let (x0, x1) = (dots(left, img.width()), dots(right, img.width()));
    let (y0, y1) = (dots(top, img.height()), dots(bottom, img.height()));
    if x1 < x0 + 3 || y1 < y0 + 3 {
        return img.clone();
    }
    image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image()
}

fn png(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut file = std::io::Cursor::new(Vec::new());
    img.write_to(&mut file, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(file.into_inner())
}

/// Puts the picture in the file that asked for it.
fn add(ui: &AppWindow, made: Result<Vec<u8>, String>) {
    // The system can open another file here while the picture is taken.
    if ui.get_active_tab() != TAB.get() {
        return;
    }
    match made {
        Ok(data) if word::is_open() => word::add_picture(ui, data),
        Ok(data) if deck::is_open() => deck::add_screenshot(ui, &data),
        Ok(data) if sheet::is_open() => sheet::add_picture(ui, &data),
        Ok(_) => {}
        Err(e) => failed(ui, e),
    }
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<CaptureBridge>();
    let w = ui.as_weak();
    bridge.on_window(move |i| {
        let ui = w.unwrap();
        let it = WINDOWS.with_borrow(|all| all.get(usize::try_from(i).ok()?).cloned());
        close(&ui);
        ui.invoke_focus_keys();
        let Some(it) = it else { return };
        let weak = ui.as_weak();
        // A window that does not answer must not hold this one up.
        std::thread::spawn(move || {
            let made = screenshot::window_of(&it)
                .map_err(|e| e.to_string())
                .and_then(|img| png(&img));
            let _ = weak.upgrade_in_event_loop(move |ui| add(&ui, made));
        });
    });
    let w = ui.as_weak();
    bridge.on_screen(move || {
        let ui = w.unwrap();
        close(&ui);
        ui.invoke_focus_keys();
        screen(&ui, |img| png(&img), add);
    });
    let w = ui.as_weak();
    bridge.on_part(move || {
        let ui = w.unwrap();
        close(&ui);
        ui.invoke_focus_keys();
        screen(&ui, Ok, |ui, taken| match taken {
            Ok(img) => show_part(ui, img),
            Err(e) => failed(ui, e),
        });
    });
    let w = ui.as_weak();
    bridge.on_add(move || {
        let ui = w.unwrap();
        let b = ui.global::<CaptureBridge>();
        let part = [b.get_left(), b.get_top(), b.get_right(), b.get_bottom()];
        let made = TAKEN.take().map(|img| png(&part_of(&img, part)));
        close(&ui);
        if let Some(made) = made {
            add(&ui, made);
        }
    });
    let w = ui.as_weak();
    bridge.on_close(move || close(&w.unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::with_state;
    use hc_office::new::{Kind, blank};
    use slint::Model;
    use slint::platform::{PointerEventButton, WindowEvent};

    /// Every dot is of another color than those beside it.
    fn picture(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]))
    }

    fn window() -> AppWindow {
        crate::fits::prepare();
        crate::state_for_tests();
        let ui = AppWindow::new().unwrap();
        wire(&ui);
        ui.window().set_size(slint::PhysicalSize::new(900, 700));
        ui.show().unwrap();
        ui
    }

    fn wait(ui: &AppWindow) {
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
            ui.window().take_snapshot().unwrap();
        }
    }

    /// The pictures of the open file, as the file holds them.
    fn kept(file: &[u8]) -> Vec<RgbImage> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        let mut all = Vec::new();
        for name in names.iter().filter(|n| n.ends_with(".png")) {
            let mut data = Vec::new();
            let mut part = zip.by_name(name).unwrap();
            std::io::Read::read_to_end(&mut part, &mut data).unwrap();
            all.push(image::load_from_memory(&data).unwrap().to_rgb8());
        }
        all
    }

    #[test]
    fn a_part_is_cut_out() {
        let all = picture(200, 100);
        let part = part_of(&all, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(part.dimensions(), (100, 50));
        assert_eq!(part.get_pixel(0, 0), all.get_pixel(50, 50));
        // Nothing chosen, or a slip of the hand: all of it.
        assert_eq!(part_of(&all, [0.0; 4]), all);
        assert_eq!(part_of(&all, [0.5, 0.1, 0.505, 0.9]), all);
    }

    #[test]
    fn a_part_of_the_screen_goes_in_the_document() {
        let ui = window();
        let new = blank(Kind::Word, false).unwrap();
        let word = hc_office::word::Word::open("a.docx", &new).unwrap();
        word::resume(&ui, "a.docx".into(), word::WordState::new(word));
        wait(&ui);
        let info = |id, title: &str| WindowInfo {
            id,
            title: title.into(),
            app: String::new(),
        };
        offer(&ui, vec![info(4, "Mail"), info(9, "صور")]);
        wait(&ui);
        let bridge = ui.global::<CaptureBridge>();
        assert_eq!(bridge.get_windows().row_data(1).unwrap(), "صور");
        bridge.invoke_close();
        assert_eq!(bridge.get_step(), "");

        let screen = picture(160, 90);
        show_part(&ui, screen.clone());
        wait(&ui);
        let at = |x, y| slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        // From the lower right to the upper left.
        for event in [
            WindowEvent::PointerPressed {
                position: at(600.0, 450.0),
                button,
            },
            WindowEvent::PointerMoved {
                position: at(450.0, 350.0),
            },
            WindowEvent::PointerMoved {
                position: at(300.0, 250.0),
            },
            WindowEvent::PointerReleased {
                position: at(300.0, 250.0),
                button,
            },
        ] {
            ui.window().dispatch_event(event);
        }
        wait(&ui);
        let part = [
            bridge.get_left(),
            bridge.get_top(),
            bridge.get_right(),
            bridge.get_bottom(),
        ];
        assert!(part[0] > 0.2 && part[2] > part[0] + 0.2, "{part:?}");
        assert!(part[1] > 0.2 && part[3] > part[1] + 0.2, "{part:?}");
        bridge.invoke_add();
        wait(&ui);
        assert_eq!(bridge.get_step(), "");
        let file = with_state(|s| s.word.as_ref().unwrap().word.to_docx()).unwrap();
        assert_eq!(kept(&file), [part_of(&screen, part)]);

        // Enter without a part adds all of it; Escape adds nothing.
        for (key, pictures) in [
            (slint::platform::Key::Return, 2),
            (slint::platform::Key::Escape, 2),
        ] {
            show_part(&ui, screen.clone());
            wait(&ui);
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            wait(&ui);
            assert_eq!(bridge.get_step(), "");
            let file = with_state(|s| s.word.as_ref().unwrap().word.to_docx()).unwrap();
            let kept = kept(&file);
            assert_eq!(kept.len(), pictures);
            assert!(kept.contains(&screen));
        }
        // Another file has come into view.
        ui.set_active_tab(5);
        add(&ui, png(&screen));
        let file = with_state(|s| s.word.as_ref().unwrap().word.to_docx()).unwrap();
        assert_eq!(kept(&file).len(), 2);
    }

    #[test]
    fn presentations_and_workbooks_take_them_too() {
        let ui = window();
        let shot = picture(80, 60);
        let new = blank(Kind::PowerPoint, false).unwrap();
        let deck = hc_office::deck::Deck::open("a.pptx", &new).unwrap();
        deck::resume(&ui, "a.pptx".into(), deck::DeckState::new(deck));
        wait(&ui);
        offer(&ui, Vec::new());
        close(&ui);
        add(&ui, png(&shot));
        let file = with_state(|s| s.deck.as_ref().unwrap().deck.to_pptx()).unwrap();
        assert!(kept(&file).contains(&shot));
        deck::close(&ui);

        let new = blank(Kind::Excel, false).unwrap();
        let book = hc_office::book::Book::open("a.xlsx", &new, None).unwrap();
        sheet::resume(&ui, "a.xlsx".into(), sheet::SheetState::new(book));
        wait(&ui);
        add(&ui, png(&shot));
        let file = with_state(|s| s.sheet.as_ref().unwrap().book.to_bytes("a.xlsx")).unwrap();
        assert!(kept(&file).contains(&shot));
    }
}
