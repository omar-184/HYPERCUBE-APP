//! Every sheet and button row must fit on a phone, upright and sideways, in
//! both languages: no button may be cut or lie off the screen.

use i_slint_backend_testing::{ElementHandle, ElementQuery, TestingBackend, TestingBackendOptions};
use slint::{
    ComponentHandle, Image, ModelRc, PhysicalSize, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};

use crate::ui::{
    AppWindow, AskBridge, CaptureBridge, ChoicesBridge, ContentsItem, DeckBridge, DeckThumb,
    FormRow, LicencesBridge, OcrBridge, PageItem, PageTile, PagesBridge, PasswordBridge,
    ReadBridge, RecentItem, ScanBridge, ScanLook, ScanThumb, SheetBridge, ShowBridge, ShowInk,
    TabItem, Theme, WordBridge,
};

/// Small and usual phones upright and sideways, a tablet, a small laptop.
const SIZES: [(u32, u32); 6] = [
    (360, 640),
    (390, 844),
    (640, 360),
    (844, 390),
    (800, 1280),
    (1366, 768),
];

fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.into_iter().collect::<Vec<T>>()))
}

fn texts(items: &[&str]) -> ModelRc<SharedString> {
    list(items.iter().map(|&s| s.into()))
}

fn picture(width: u32, height: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    buffer
        .make_mut_slice()
        .fill(Rgba8Pixel::new(230, 230, 225, 255));
    Image::from_rgba8(buffer)
}

pub(crate) fn prepare() {
    let backend = TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        renderer_name: Some("software".into()),
        ..Default::default()
    });
    // Each test has its own thread, and each thread its own windows.
    let _ = slint::platform::set_platform(Box::new(backend));
}

/// Runs `check` on a fresh window at every size, in English and Arabic.
fn everywhere(name: &str, open: impl Fn(&AppWindow), check: impl Fn(&AppWindow, &str)) {
    at_sizes(&SIZES, name, open, check);
}

fn at_sizes(
    sizes: &[(u32, u32)],
    name: &str,
    open: impl Fn(&AppWindow),
    check: impl Fn(&AppWindow, &str),
) {
    prepare();
    for arabic in [false, true] {
        for &(w, h) in sizes {
            let ui = AppWindow::new().unwrap();
            slint::select_bundled_translation(if arabic { "ar" } else { "" }).unwrap();
            ui.global::<Theme>().set_rtl(arabic);
            ui.set_touch(w.min(h) < 768);
            ui.window().set_size(PhysicalSize::new(w, h));
            ui.show().unwrap();
            open(&ui);
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
            let place = format!(
                "{name} {w}x{h} {}",
                if arabic { "Arabic" } else { "English" }
            );
            shot(&ui, &place);
            check(&ui, &place);
            ui.hide().unwrap();
        }
    }
}

/// Saves a picture of the window where `HC_SHOTS` says.
fn shot(ui: &AppWindow, name: &str) {
    if let Some(dir) = std::env::var_os("HC_SHOTS") {
        let shot = ui.window().take_snapshot().unwrap();
        image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
            .unwrap()
            .save(std::path::Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
    }
}

fn inside(e: &ElementHandle, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
    let (p, s) = (e.absolute_position(), e.size());
    p.x >= x0 - 0.5 && p.y >= y0 - 0.5 && p.x + s.width <= x1 + 0.5 && p.y + s.height <= y1 + 0.5
}

/// The parts of a kind in `on` (a sheet, a screen): all wholly in the
/// window and none on another.
fn all_in_view(ui: &AppWindow, place: &str, on: &str, kind: &str, at_least: usize) {
    let size = ui.window().size();
    let on = ElementQuery::from_root(ui)
        .match_descendants()
        .match_inherits(on)
        .find_first()
        .unwrap_or_else(|| panic!("{place}: no {on}"));
    let found = on
        .query_descendants()
        .match_descendants()
        .match_inherits(kind)
        .find_all();
    assert!(
        found.len() >= at_least,
        "{place}: {} of {kind}",
        found.len()
    );
    for (i, e) in found.iter().enumerate() {
        assert!(
            inside(e, 0.0, 0.0, size.width as f32, size.height as f32),
            "{place}: {:?} is cut: {:?} {:?}",
            e.accessible_label(),
            e.absolute_position(),
            e.size()
        );
        let (p, s) = (e.absolute_position(), e.size());
        for other in &found[i + 1..] {
            let (q, r) = (other.absolute_position(), other.size());
            // The same part can be listed twice.
            let same = p == q && s == r;
            let apart = p.x + s.width <= q.x + 0.5
                || q.x + r.width <= p.x + 0.5
                || p.y + s.height <= q.y + 0.5
                || q.y + r.height <= p.y + 0.5;
            assert!(
                same || apart,
                "{place}: {:?} lies on {:?}",
                e.accessible_label(),
                other.accessible_label()
            );
        }
    }
}

/// The content of a sheet keeps room to be read and scrolled.
fn body_in_view(ui: &AppWindow, place: &str) {
    let size = ui.window().size();
    let body = ElementHandle::find_by_element_type_name(ui, "SheetBody")
        .next()
        .unwrap_or_else(|| panic!("{place}: no content"));
    assert!(body.size().height >= 15.0, "{place}: {:?}", body.size());
    assert!(
        inside(&body, 0.0, 0.0, size.width as f32, size.height as f32),
        "{place}: the content is cut"
    );
}

fn form(ui: &AppWindow, fields: &[usize]) {
    let mut shown = vec![false; 40];
    for &f in fields {
        shown[f] = true;
    }
    ui.set_form_title("Viewer Preferences".into());
    ui.set_form_source("A long name of a file.pdf".into());
    ui.set_form_fields(list(shown));
    ui.set_form_has_result(true);
    ui.set_can_show_folder(true);
    ui.set_form_status("Saved as A long name of a file (changed).pdf in Documents.".into());
    ui.set_form_rows(list((0..12).map(|i| FormRow {
        name: format!("Field {i}").into(),
        kind: i % 3,
        value: "x".into(),
        checked: false,
        options: texts(&["x", "y"]),
        read_only: false,
    })));
    ui.set_form_open(true);
}

#[test]
fn tool_forms_keep_their_buttons_in_view() {
    everywhere(
        "form",
        |ui| {
            form(ui, &(0..40).collect::<Vec<_>>());
            ui.global::<OcrBridge>().set_can_check(true);
        },
        |ui, place| {
            body_in_view(ui, place);
            let row = ElementHandle::find_by_element_type_name(ui, "ButtonRow").next();
            let row = row.expect("the buttons");
            let size = ui.window().size();
            assert!(
                inside(&row, 0.0, 0.0, size.width as f32, size.height as f32),
                "{place}: the buttons are cut"
            );
        },
    );
}

#[test]
fn page_pictures_fit_and_can_be_moved() {
    everywhere(
        "organize",
        |ui| {
            form(ui, &[0, 28]);
            ui.global::<PagesBridge>()
                .set_tiles(list((1..=40).map(|page| PageTile {
                    page,
                    picture: picture(200, 283),
                    ready: page < 20,
                })));
        },
        |ui, place| {
            all_in_view(ui, place, "PageGrid", "IconButton", 6);
            body_in_view(ui, place);
        },
    );
    everywhere(
        "crop-box",
        |ui| {
            form(ui, &[1, 6, 30]);
            let b = ui.global::<PagesBridge>();
            b.set_crop_picture(picture(700, 990));
            b.set_crop_ready(true);
            b.set_crop_count(3);
            b.set_cut_left(0.1);
        },
        |ui, place| {
            all_in_view(ui, place, "CropBox", "IconButton", 2);
            body_in_view(ui, place);
        },
    );
}

#[test]
fn the_number_check_can_be_used() {
    everywhere(
        "numbers",
        |ui| {
            let b = ui.global::<OcrBridge>();
            b.set_crop(picture(600, 120));
            b.set_read("2.5".into());
            b.set_value("2.5".into());
            b.set_context("Give 2.5 mg twice a day".into());
            b.set_page_label("Page 1".into());
            b.set_flags("The decimal point is not clear".into());
            b.set_place("1 of 24".into());
            b.set_counts("24 numbers, 3 flagged, 0 checked".into());
            b.set_status("Saved.".into());
            b.set_check_open(true);
        },
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 4);
            all_in_view(ui, place, "Sheet", "LineEdit", 1);
            body_in_view(ui, place);
        },
    );
}

#[test]
fn the_numbers_of_a_scan_can_be_checked() {
    everywhere(
        "scan numbers",
        |ui| {
            let b = ui.global::<OcrBridge>();
            b.set_crop(picture(600, 120));
            b.set_read("2.5".into());
            b.set_value("2.5".into());
            b.set_context("Give 2.5 mg twice a day".into());
            b.set_page_label("Page 1".into());
            b.set_flags("The decimal point is not clear".into());
            b.set_place("1 of 24".into());
            b.set_counts("24 numbers, 3 flagged, 0 checked".into());
            b.set_status("A line with a flagged number stays as the picture until you confirm or fix the number.".into());
            b.set_scan(true);
            b.set_check_open(true);
        },
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 4);
            all_in_view(ui, place, "Sheet", "LineEdit", 1);
            body_in_view(ui, place);
        },
    );
}

#[test]
fn settings_and_licences_fit() {
    everywhere(
        "settings",
        |ui| {
            ui.set_app_version("0.3.0".into());
            ui.set_settings_open(true);
        },
        |ui, place| all_in_view(ui, place, "SettingsSheet", "IconButton", 1),
    );
    everywhere(
        "licences",
        |ui| {
            ui.set_settings_open(true);
            ui.global::<LicencesBridge>().set_open(true);
        },
        |ui, place| {
            all_in_view(ui, place, "LicencesSheet", "IconButton", 2);
            for part in 0..hc_core::licences::ALL.len() as i32 {
                let words = crate::licences::lines(part);
                assert!(slint::Model::row_count(&words) > 50, "{place}: part {part}");
            }
        },
    );
    everywhere(
        "one licence",
        |ui| {
            ui.set_settings_open(true);
            let licences = ui.global::<LicencesBridge>();
            licences.set_open(true);
            licences.set_lines(crate::licences::lines(1));
            licences.set_part(1);
        },
        |ui, place| all_in_view(ui, place, "LicencesSheet", "IconButton", 2),
    );
}

#[test]
fn the_question_for_a_name_fits() {
    everywhere(
        "name",
        |ui| ui.global::<ChoicesBridge>().set_ask_name(true),
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 2);
            all_in_view(ui, place, "Sheet", "NameField", 1);
        },
    );
}

#[test]
fn the_sheets_for_links_and_headers_fit() {
    for id in [
        "links",
        "header",
        "bates",
        "background",
        "field-text",
        "field-choice",
        "field-radio",
    ] {
        everywhere(
            &format!("placed {id}"),
            |ui| crate::pdf_edit::placed::sheet_example(ui, id),
            |ui, place| {
                let sheet = ElementHandle::find_by_element_type_name(ui, "PlacedSheet").next();
                let all = (sheet.unwrap().query_descendants().match_descendants())
                    .match_inherits("TextButton")
                    .find_all();
                // The last ones are under the content, which may scroll.
                assert!(all.len() >= 3, "{place}: {}", all.len());
                let size = ui.window().size();
                let (w, h) = (size.width as f32, size.height as f32);
                for e in &all[all.len() - 3..] {
                    assert!(inside(e, 0.0, 0.0, w, h), "{place}: a button is cut");
                }
                body_in_view(ui, place);
            },
        );
    }
}

#[test]
fn the_look_follows_the_system_until_one_is_chosen() {
    prepare();
    let ui = AppWindow::new().unwrap();
    let theme = ui.global::<Theme>();
    theme.set_chosen_dark(true);
    ui.invoke_take_look();
    assert!(theme.get_dark());
    // The testing system is light.
    theme.set_follow(true);
    ui.invoke_take_look();
    assert!(!theme.get_dark());
    theme.set_follow(false);
    ui.invoke_take_look();
    assert!(theme.get_dark());
}

/// How well `a` stands out from `b`, as WCAG counts it: 1 to 21.
fn contrast(a: slint::Color, b: slint::Color) -> f32 {
    let light = |c: slint::Color| {
        let part = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top`, which may be see-through, laid over `under`.
fn over(top: slint::Color, under: slint::Color) -> slint::Color {
    let part = f32::from(top.alpha()) / 255.0;
    let mix = |t: u8, u: u8| (f32::from(t) * part + f32::from(u) * (1.0 - part)).round() as u8;
    slint::Color::from_rgb_u8(
        mix(top.red(), under.red()),
        mix(top.green(), under.green()),
        mix(top.blue(), under.blue()),
    )
}

#[test]
fn the_apps_colour_can_be_read_in_light_and_dark() {
    prepare();
    let ui = AppWindow::new().unwrap();
    let t = ui.global::<Theme>();
    t.set_follow(false);
    for dark in [false, true] {
        t.set_dark(dark);
        let grounds = [t.get_bg(), t.get_surface(), t.get_sheet()];
        let words = contrast(t.get_on_accent(), t.get_accent());
        assert!(words >= 4.5, "words on a button, dark {dark}: {words}");
        for g in grounds {
            for (what, c) in [("a link", t.get_link()), ("the accent", t.get_accent())] {
                let seen = contrast(c, g);
                assert!(seen >= 4.5, "{what} on {g:?}, dark {dark}: {seen}");
            }
            let on = contrast(t.get_link(), over(t.get_accent_tint(), g));
            assert!(on >= 4.5, "a picked icon on {g:?}, dark {dark}: {on}");
        }
        let mark = t.get_mark();
        assert_eq!([mark.red(), mark.green(), mark.blue()], crate::MARK);
        assert!(contrast(mark, t.get_paper()) >= 4.5, "a frame on a page");
    }
}

#[test]
fn fields_keep_the_apps_colour_over_the_systems() {
    prepare();
    let ui = AppWindow::new().unwrap();
    crate::colour_fields(&ui);
    ui.show().unwrap();
    let t = ui.global::<Theme>();
    let settle =
        || i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    for dark in [false, true] {
        t.set_chosen_dark(dark);
        t.set_follow(false);
        ui.invoke_take_look();
        settle();
        // Windows says its colour is pink, as it does when that changes.
        let pink = slint::Color::from_rgb_u8(0xe3, 0x00, 0x8c);
        i_slint_backend_testing::set_system_accent_color(pink);
        settle();
        let line = ui.get_field_colour().color();
        let (is, want) = (line.to_oklch(), t.get_accent().to_oklch());
        assert!(
            (is.hue - want.hue).abs() < 12.0,
            "the line under a field is {line:?}, dark {dark}"
        );
        let chosen: Vec<_> = slint::Model::iter(&ui.get_field_chosen())
            .map(|b| b.color())
            .collect();
        let words = contrast(chosen[0], chosen[1]);
        assert!(words >= 4.0, "chosen text in a field, dark {dark}: {words}");
        println!("dark {dark}: {line:?} {words} {:?}", chosen[1]);
    }
}

#[test]
fn the_signature_sheet_fits() {
    everywhere(
        "sign",
        |ui| ui.set_sign_open(true),
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 3);
            body_in_view(ui, place);
        },
    );
}

#[test]
fn the_kept_signatures_fit() {
    everywhere(
        "sign kept",
        |ui| {
            let kept = |path: &str, text: &str| crate::ui::KeptSign {
                path: path.into(),
                ratio: 3.0,
                text: text.into(),
                picture: picture(60, 30),
            };
            let all = vec![
                kept("M100 200 L300 50 L500 280 L900 100", ""),
                kept("", "Mona Ali with a rather long name to be signed with"),
                kept("", ""),
            ];
            ui.set_sign_kept(slint::ModelRc::new(slint::VecModel::from(all)));
            ui.set_sign_tab(3);
            ui.set_sign_open(true);
        },
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 2);
            body_in_view(ui, place);
        },
    );
}

#[test]
fn the_certificate_sheets_fit() {
    for (id, buttons) in [("sign", 2), ("sign new", 2), ("make", 2), ("list", 1)] {
        everywhere(
            &format!("certificate {id}"),
            |ui| crate::pdf_edit::certificate_example(ui, id),
            |ui, place| {
                all_in_view(ui, place, "Sheet", "TextButton", buttons);
                body_in_view(ui, place);
            },
        );
    }
}

#[test]
fn screenshots_fit() {
    everywhere(
        "screenshot",
        |ui| {
            let b = ui.global::<CaptureBridge>();
            b.set_windows(texts(&["A rather long name of a window - Program"; 20]));
            b.set_step("choose".into());
        },
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 1);
            body_in_view(ui, place);
        },
    );
    everywhere(
        "screenshot part",
        |ui| {
            let b = ui.global::<CaptureBridge>();
            b.set_picture(picture(320, 180));
            b.set_ratio(320.0 / 180.0);
            b.set_left(0.2);
            b.set_right(0.6);
            b.set_top(0.3);
            b.set_bottom(0.8);
            b.set_step("part".into());
        },
        |ui, place| all_in_view(ui, place, "ScreenPart", "TextButton", 2),
    );
}

#[test]
fn questions_fit() {
    everywhere(
        "ask",
        |ui| {
            let b = ui.global::<AskBridge>();
            b.set_title("Parts of this file could not be read".into());
            b.set_text("Saving can lose them. ".repeat(12).into());
            b.set_answers(texts(&[
                "Do not save",
                "Save as another file",
                "Save anyway",
            ]));
        },
        |ui, place| {
            all_in_view(ui, place, "Sheet", "TextButton", 3);
            body_in_view(ui, place);
        },
    );
    everywhere(
        "password",
        |ui| {
            let b = ui.global::<PasswordBridge>();
            b.set_name("A rather long name of a locked file.pdf".into());
            b.set_wrong(true);
        },
        |ui, place| all_in_view(ui, place, "Sheet", "LineEdit", 1),
    );
    everywhere(
        "close",
        |ui| {
            ui.set_ask_close_name("A rather long name of a file.docx".into());
            ui.set_ask_close(0);
        },
        |ui, place| {
            let row = ElementHandle::find_by_element_type_name(ui, "ButtonRow").next();
            assert!(row.is_some(), "{place}");
            body_in_view(ui, place);
        },
    );
}

#[test]
fn everything_that_finds_marks_can_be_pressed() {
    everywhere(
        "marks",
        |ui| {
            ui.set_mark_finds(true);
            ui.set_mark_words("Mona".into());
            ui.set_mark_title("Drag a box where the field goes.".into());
            ui.set_viewing(true);
            ui.set_mark_mode(true);
        },
        |ui, place| {
            all_in_view(ui, place, "MarkBar", "TextButton", 7);
        },
    );
}

fn scan(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    let page = picture(300, 400);
    b.set_thumbs(list((0..2).map(|_| ScanThumb {
        picture: page.clone(),
        ready: true,
    })));
    b.set_looks(list((0..8).map(|i| ScanLook {
        picture: page.clone(),
        label: format!("Look {i}").into(),
    })));
    b.set_photo(page.clone());
    b.set_result(page);
    b.set_place("1 / 2".into());
    b.set_can_handwriting(true);
    b.set_open(true);
}

/// The tools of the scan screen in view, by their labels.
fn tools_in_view(ui: &AppWindow) -> Vec<String> {
    let size = ui.window().size();
    ElementHandle::find_by_element_type_name(ui, "ScanTool")
        .filter(|e| inside(e, 0.0, 0.0, size.width as f32, size.height as f32))
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .collect()
}

#[test]
fn the_scan_tools_can_be_reached() {
    everywhere("scan", scan, |ui, place| {
        let tools = tools_in_view(ui);
        assert!(tools.len() >= 2, "{place}: {tools:?}");
        let first = if place.ends_with("Arabic") {
            "اقتصاص"
        } else {
            "Crop"
        };
        assert!(
            tools.iter().any(|t| t.starts_with(first)),
            "{place}: {tools:?}"
        );
    });
    everywhere(
        "crop",
        |ui| {
            scan(ui);
            ui.global::<ScanBridge>().set_cropping(true);
        },
        |ui, place| {
            all_in_view(ui, place, "ScanView", "TextButton", 3);
            let tools = tools_in_view(ui);
            let done = if place.ends_with("Arabic") {
                "تم"
            } else {
                "Done"
            };
            assert!(tools.iter().any(|t| t == done), "{place}: {tools:?}");
        },
    );
    everywhere(
        "save scan",
        |ui| {
            scan(ui);
            ui.global::<ScanBridge>().set_save_open(true);
        },
        |ui, place| {
            let row = ElementHandle::find_by_element_type_name(ui, "ButtonRow").next();
            let row = row.unwrap_or_else(|| panic!("{place}: no buttons"));
            let size = ui.window().size();
            assert!(
                inside(&row, 0.0, 0.0, size.width as f32, size.height as f32),
                "{place}: the buttons are cut"
            );
            body_in_view(ui, place);
        },
    );
}

#[test]
fn home_shows_its_name_and_scrolls_to_the_rest() {
    everywhere(
        "home",
        |ui| {
            ui.set_tabs(list((0..5).map(|i| TabItem {
                name: format!("File {i}.docx").into(),
                unsaved: i == 1,
            })));
            ui.set_recent(list((0..8).map(|i| RecentItem {
                name: format!("Recent {i}.pdf").into(),
                folder: "Documents".into(),
                gone: i == 1,
            })));
        },
        |ui, place| {
            let name = ElementHandle::find_by_accessible_label(ui, "Hypercube").next();
            let name = name.unwrap_or_else(|| panic!("{place}: no name"));
            assert!(
                name.absolute_position().y >= 0.0,
                "{place}: the name is cut"
            );
        },
    );
}

#[test]
fn a_picture_page_asks_in_full() {
    everywhere(
        "picture page",
        |ui| {
            ui.set_viewing(true);
            ui.global::<OcrBridge>().set_picture_page(true);
        },
        |ui, place| {
            let row = ElementHandle::find_by_element_type_name(ui, "WrapRow").next();
            let row = row.unwrap_or_else(|| panic!("{place}: no question"));
            let size = ui.window().size();
            assert!(
                inside(&row, 0.0, 0.0, size.width as f32, size.height as f32),
                "{place}: the question is cut"
            );
        },
    );
}

/// A PDF with its toolbar, the search bar and picked text.
fn reader(ui: &AppWindow) {
    ui.set_viewing(true);
    ui.set_top_visible(true);
    ui.set_top_pinned(true);
    ui.set_can_print(true);
    ui.set_page_label("Page 118 of 1240".into());
    ui.set_zoom_label("100 %".into());
    ui.set_file_name("Discharge letters of December".into());
    ui.set_pages(list([PageItem {
        w: 330.0,
        h: 460.0,
        image: picture(330, 460),
        loaded: true,
    }]));
    let b = ui.global::<ReadBridge>();
    b.set_on(true);
    b.set_bar(1);
    b.set_count("128 of 1240+".into());
    b.set_picked(true);
    b.set_contents(list([ContentsItem {
        title: "Chapter 1".into(),
        level: 1,
        page: 0,
    }]));
}

#[test]
fn a_pdf_can_be_searched_and_copied_from() {
    everywhere("reader", reader, |ui, place| {
        all_in_view(ui, place, "ReadBar", "IconButton", 3);
        all_in_view(ui, place, "ReadBar", "LineEdit", 1);
        all_in_view(ui, place, "PickedBar", "TextButton", 2);
        let field = ElementHandle::find_by_element_type_name(ui, "LineEdit")
            .next()
            .unwrap();
        assert!(field.size().width >= 80.0, "{place}: {:?}", field.size());
    });
}

/// A slide show with ink on its slide.
fn slide_show(ui: &AppWindow) {
    let touch = ui.get_touch();
    ui.global::<Theme>().set_touch(touch);
    let b = ui.global::<ShowBridge>();
    b.set_image(picture(960, 540));
    b.set_next_image(picture(960, 540));
    b.set_has_next(true);
    b.set_current(2);
    b.set_step(1);
    b.set_steps(3);
    b.set_elapsed("1:02:05".into());
    b.set_clock("10:45".into());
    b.set_notes(
        "Say hello, and that the numbers are from December. "
            .repeat(20)
            .into(),
    );
    b.set_slides(list((0..14).map(|i| DeckThumb {
        image: picture(128, 72),
        title: "Findings".into(),
        hidden: i == 4,
    })));
    b.set_ink(list([ShowInk {
        path: "M100 100 L500 300".into(),
        color: slint::Color::from_rgb_u8(224, 32, 32),
        width: 6.0,
    }]));
    b.set_tool("pen".into());
    ui.global::<DeckBridge>().set_showing(true);
}

#[test]
fn the_tools_of_a_slide_show_fit() {
    everywhere("show", slide_show, |ui, place| {
        all_in_view(ui, place, "SlideShow", "ShowButton", 11);
        all_in_view(ui, place, "SlideShow", "Swatch", 6);
    });
    everywhere(
        "show slides",
        |ui| {
            slide_show(ui);
            ui.global::<ShowBridge>().set_slides_open(true);
        },
        |ui, place| {
            let goes = ElementHandle::find_by_accessible_label(ui, "3 Findings").next();
            assert!(goes.is_some(), "{place}");
            let close = ElementHandle::find_by_accessible_label(ui, "Close");
            let close = close.chain(ElementHandle::find_by_accessible_label(ui, "إغلاق"));
            let size = ui.window().size();
            let (w, h) = (size.width as f32, size.height as f32);
            assert!(
                close.into_iter().any(|e| inside(&e, 0.0, 0.0, w, h)),
                "{place}"
            );
        },
    );
}

#[test]
fn the_presenters_screen_fits() {
    everywhere(
        "presenter",
        |ui| {
            slide_show(ui);
            let b = ui.global::<ShowBridge>();
            b.set_tool("".into());
            b.set_two(true);
            b.set_screen(1);
            b.set_presenter(true);
        },
        |ui, place| {
            // Time, notes, the screens to swap, and the bar.
            all_in_view(ui, place, "PresenterScreen", "ShowButton", 15);
            let size = ui.window().size();
            let screen = ElementQuery::from_root(ui)
                .match_descendants()
                .match_inherits("PresenterScreen")
                .find_first()
                .unwrap();
            for part in ["ShowStage", "Flickable"] {
                let e = screen
                    .query_descendants()
                    .match_descendants()
                    .match_inherits(part)
                    .find_first()
                    .unwrap_or_else(|| panic!("{place}: no {part}"));
                assert!(
                    inside(&e, 0.0, 0.0, size.width as f32, size.height as f32),
                    "{place}: {part}"
                );
                // The notes keep room for some lines.
                assert!(e.size().height >= 60.0, "{place}: {part} {:?}", e.size());
            }
        },
    );
}

fn word_with(ui: &AppWindow, tab: &str, group: &str) {
    let lang = if ui.global::<Theme>().get_rtl() {
        hc_ui::Language::Arabic
    } else {
        hc_ui::Language::English
    };
    ui.set_viewing(true);
    ui.global::<crate::ui::WordBridge>().set_open(true);
    crate::ribbon::example(ui, tab, group, lang);
}

#[test]
fn the_tabs_of_office_files_can_be_used() {
    everywhere(
        "ribbon",
        |ui| word_with(ui, "Insert", ""),
        |ui, place| {
            let width = ui.window().size().width as f32;
            let ribbon = ElementHandle::find_by_element_type_name(ui, "Ribbon")
                .next()
                .unwrap_or_else(|| panic!("{place}: no tabs"));
            // The first tabs and buttons are in view, the page has most of the
            // height, and nothing but the ends of the rows is cut.
            for kind in ["RibbonTab", "RibbonButton"] {
                let seen = ribbon
                    .query_descendants()
                    .match_descendants()
                    .match_inherits(kind)
                    .find_all()
                    .into_iter()
                    .filter(|e| {
                        let (p, s) = (e.absolute_position(), e.size());
                        s.width > 0.0 && p.x >= -0.5 && p.x + s.width <= width + 0.5
                    })
                    .count();
                assert!(seen >= 3, "{place}: {seen} of {kind}");
            }
            assert!(ribbon.size().height <= 90.0, "{place}: {:?}", ribbon.size());
        },
    );
    everywhere(
        "ribbon menu",
        |ui| word_with(ui, "Insert", "Text"),
        |ui, place| {
            let size = ui.window().size();
            let menu = ElementQuery::from_root(ui)
                .match_descendants()
                .match_id("GroupMenu::sheet")
                .find_first()
                .unwrap_or_else(|| panic!("{place}: no menu"));
            assert!(
                inside(&menu, 0.0, 0.0, size.width as f32, size.height as f32),
                "{place}: {:?} {:?}",
                menu.absolute_position(),
                menu.size()
            );
            assert!(menu.size().height >= 100.0, "{place}: {:?}", menu.size());
        },
    );
}

/// A PDF in view with its tabs, and a block of its text open.
fn pdf_with(ui: &AppWindow, tab: &str) {
    reader(ui);
    let lang = if ui.global::<crate::ui::Theme>().get_rtl() {
        hc_ui::Language::Arabic
    } else {
        hc_ui::Language::English
    };
    let b = ui.global::<crate::ui::PdfBridge>();
    b.set_open(true);
    b.set_on(true);
    b.set_typing(true);
    b.set_font("Times New Roman".into());
    b.set_size("12".into());
    b.set_page_w(300.0);
    b.set_page_h(424.0);
    b.set_frame_x(0.1);
    b.set_frame_y(0.1);
    b.set_frame_w(0.8);
    b.set_frame_h(0.2);
    crate::ribbon::pdf_example(ui, tab, lang);
}

/// A picture of the PDF is picked.
fn pdf_holding(ui: &AppWindow, tab: &str) {
    pdf_with(ui, tab);
    let b = ui.global::<crate::ui::PdfBridge>();
    b.set_typing(false);
    b.set_held(1);
    b.set_held_kind(1);
    let grip = |x: f32, y: f32, round: bool| crate::ui::PdfGrip { x, y, round };
    b.set_grips(list([
        grip(0.1, 0.1, false),
        grip(0.9, 0.3, false),
        grip(0.5, 0.05, true),
    ]));
    b.set_hold_lines("M100 141 L900 141 L900 424 L100 424 Z".into());
}

#[test]
fn the_tabs_of_a_pdf_can_be_used() {
    type Open = fn(&AppWindow);
    let tabs: [(&str, Open); 5] = [
        ("Picture", |ui| pdf_holding(ui, "Picture")),
        ("Shape", |ui| pdf_holding(ui, "Shape")),
        ("Home", |ui| pdf_with(ui, "Home")),
        ("Comment", |ui| pdf_with(ui, "Comment")),
        ("Convert", |ui| pdf_with(ui, "Convert")),
    ];
    for (tab, open) in tabs {
        everywhere(&format!("pdf-{tab}"), open, |ui, place| {
            let (width, height) = {
                let s = ui.window().size();
                (s.width as f32, s.height as f32)
            };
            let ribbon = ElementHandle::find_by_element_type_name(ui, "Ribbon")
                .find(|e| e.size().height > 0.0)
                .unwrap_or_else(|| panic!("{place}: no tabs"));
            for (kind, least) in [("RibbonTab", 3), ("RibbonButton", 2)] {
                let seen = ribbon
                    .query_descendants()
                    .match_descendants()
                    .match_inherits(kind)
                    .find_all()
                    .into_iter()
                    .filter(|e| {
                        let (p, s) = (e.absolute_position(), e.size());
                        s.width > 0.0 && p.x >= -0.5 && p.x + s.width <= width + 0.5
                    })
                    .count();
                assert!(seen >= least, "{place}: {seen} {kind}");
            }
            let end = ribbon.absolute_position().y + ribbon.size().height;
            assert!(end < height * 0.5, "{place}: the tabs end at {end}");
        });
    }
}

/// The viewer on a touch screen, tablets too.
fn touch_view(ui: &AppWindow) -> &AppWindow {
    ui.set_touch(true);
    ui.set_viewing(true);
    ui
}

/// Phones and tablets: the tabs that open the menus lie on no part of a
/// file that is worked on, whichever menu is open.
#[test]
fn menu_handles_cover_nothing_of_an_open_file() {
    type Open = fn(&AppWindow);
    let kinds: [(&str, Open); 4] = [
        ("SheetView", |ui| {
            touch_view(ui).global::<SheetBridge>().set_open(true)
        }),
        ("WordView", |ui| {
            touch_view(ui).global::<WordBridge>().set_open(true)
        }),
        ("DeckView", |ui| {
            touch_view(ui).global::<DeckBridge>().set_open(true)
        }),
        ("MdEditor", |ui| touch_view(ui).set_md_editing(true)),
    ];
    for (view, open) in kinds {
        everywhere(view, open, |ui, place| {
            // Nothing open, the toolbar, the menu at each side, and both.
            for (top, start, end) in [
                (false, false, false),
                (true, false, false),
                (false, true, false),
                (false, false, true),
                (true, false, true),
            ] {
                // Only text has a list of pages.
                if start && view != "MdEditor" {
                    continue;
                }
                ui.set_top_visible(top);
                ui.set_top_pinned(top);
                ui.set_start_visible(start);
                ui.set_end_visible(end);
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
                let place = format!("{place}, toolbar {top}, pages {start}, tools {end}");
                let size = ui.window().size();
                let file = ElementHandle::find_by_element_type_name(ui, view)
                    .next()
                    .unwrap_or_else(|| panic!("{place}: no file"));
                let file = file.absolute_position().y;
                let handles: Vec<_> =
                    ElementHandle::find_by_element_type_name(ui, "EdgeHandle").collect();
                assert!(!handles.is_empty(), "{place}: no handle");
                for (i, handle) in handles.iter().enumerate() {
                    let (p, s) = (handle.absolute_position(), handle.size());
                    let label = handle.accessible_label();
                    assert!(
                        inside(handle, 0.0, 0.0, size.width as f32, file),
                        "{place}: {label:?} is cut or covers the file: {p:?} {s:?}"
                    );
                    for other in &handles[i + 1..] {
                        let (q, r) = (other.absolute_position(), other.size());
                        assert!(
                            p.x + s.width <= q.x + 0.5 || q.x + r.width <= p.x + 0.5,
                            "{place}: {label:?} lies on {:?}",
                            other.accessible_label()
                        );
                    }
                }
                // The tab of an open menu closes it; else that of the tools shows.
                let label = match (start, end) {
                    (true, _) => "Hide pages",
                    (_, true) => "Hide tools",
                    _ => "Show tools",
                };
                if !place.contains("Arabic") {
                    assert!(
                        ElementHandle::find_by_accessible_label(ui, label)
                            .next()
                            .is_some(),
                        "{place}: no {label}"
                    );
                }
            }
        });
    }
}

/// The toolbar of an open file, with every button that kind of file can have
/// and more files open beside it.
fn toolbar(ui: &AppWindow, kind: &str) {
    ui.set_viewing(true);
    ui.set_top_visible(true);
    ui.set_top_pinned(true);
    ui.set_can_print(true);
    ui.set_can_share(ui.get_touch());
    ui.set_md_unsaved(kind != "PDF");
    ui.set_zoom_label("100 %".into());
    ui.set_page_label("Page 118 of 1240".into());
    ui.set_file_name("Discharge letters of December".into());
    ui.set_active_tab(0);
    ui.set_tabs(list((0..3).map(|i| TabItem {
        name: format!("Discharge letters of December {i}").into(),
        unsaved: i == 1,
    })));
    match kind {
        "Word" => ui.global::<WordBridge>().set_open(true),
        "Excel" => ui.global::<SheetBridge>().set_open(true),
        "PowerPoint" => ui.global::<DeckBridge>().set_open(true),
        "PDF" => ui.global::<ReadBridge>().set_on(true),
        "new Markdown" => {
            ui.set_md_open(true);
            ui.set_md_editing(true);
            ui.set_fresh(true);
        }
        _ => {
            ui.set_md_open(true);
            ui.global::<ReadBridge>().set_on(true);
        }
    }
}

/// Also the widths at which the toolbar changes.
const BAR_SIZES: [(u32, u32); 11] = [
    (360, 640),
    (390, 844),
    (559, 800),
    (560, 800),
    (640, 360),
    (719, 900),
    (720, 900),
    (800, 1280),
    (844, 390),
    (959, 700),
    (960, 700),
];

/// No button of the toolbar lies on another, and the name of the file can be
/// read, whatever is open.
#[test]
fn the_toolbar_of_an_open_file_fits() {
    type Open = fn(&AppWindow);
    let kinds: [(&str, Open); 6] = [
        ("Word", |ui| toolbar(ui, "Word")),
        ("Excel", |ui| toolbar(ui, "Excel")),
        ("PowerPoint", |ui| toolbar(ui, "PowerPoint")),
        ("PDF", |ui| toolbar(ui, "PDF")),
        ("Markdown", |ui| toolbar(ui, "Markdown")),
        ("new Markdown", |ui| toolbar(ui, "new Markdown")),
    ];
    let wrong = std::cell::RefCell::new(Vec::new());
    for (kind, open) in kinds {
        at_sizes(&BAR_SIZES, &format!("bar {kind}"), open, |ui, place| {
            let width = ui.window().size().width as f32;
            let bar = ElementQuery::from_root(ui)
                .match_descendants()
                .match_id("Viewer::bar")
                .find_first()
                .unwrap_or_else(|| panic!("{place}: no toolbar"));
            let (top, height) = (bar.absolute_position().y, bar.size().height);
            let mut parts: Vec<(String, f32, f32)> = Vec::new();
            bar.visit_descendants(|e| {
                let (p, s) = (e.absolute_position(), e.size());
                let label = e.accessible_label().unwrap_or_default().to_string();
                if e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
                    || e.id().as_deref() == Some("Viewer::name")
                {
                    parts.push((label, p.x, p.x + s.width));
                    if !inside(&e, 0.0, top, width, top + height) {
                        wrong
                            .borrow_mut()
                            .push(format!("{place}: {:?} is cut", parts.last()));
                    }
                    if e.id().as_deref() == Some("Viewer::name") && s.width < 64.0 {
                        wrong
                            .borrow_mut()
                            .push(format!("{place}: the name has {} px", s.width));
                    }
                }
                std::ops::ControlFlow::<()>::Continue(())
            });
            assert!(parts.len() >= 5, "{place}: {parts:?}");
            parts.dedup();
            for (i, a) in parts.iter().enumerate() {
                for b in &parts[i + 1..] {
                    if a.1 + 0.5 < b.2 && b.1 + 0.5 < a.2 {
                        wrong
                            .borrow_mut()
                            .push(format!("{place}: {a:?} lies on {b:?}"));
                    }
                }
            }
        });
    }
    let wrong = wrong.into_inner();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What found no room in the toolbar is in its "More" menu, and works there.
#[test]
fn the_more_menu_has_the_rest_of_the_toolbar() {
    type Open = fn(&AppWindow);
    let kinds: [(&str, Open, &[&str]); 4] = [
        (
            "Word",
            |ui| toolbar(ui, "Word"),
            &["Share", "Print", "Export"],
        ),
        (
            "PowerPoint",
            |ui| toolbar(ui, "PowerPoint"),
            &["Slide show", "Share", "Print", "Export"],
        ),
        ("PDF", |ui| toolbar(ui, "PDF"), &["Share", "Print"]),
        (
            "Markdown",
            |ui| toolbar(ui, "Markdown"),
            &["Find", "Share", "Export", "All Tools"],
        ),
    ];
    for (kind, open, wanted) in kinds {
        at_sizes(
            &[(360, 640), (640, 360)],
            &format!("more {kind}"),
            open,
            |ui, place| {
                let arabic = place.ends_with("Arabic");
                let more = if arabic { "المزيد" } else { "More" };
                let button = ElementHandle::find_by_accessible_label(ui, more).next();
                if place.contains("640x360") {
                    assert!(button.is_none(), "{place}: there is room for all");
                    return;
                }
                let button = button.unwrap_or_else(|| panic!("{place}: no menu"));
                button.invoke_accessible_default_action();
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(300));
                shot(ui, &format!("{place} open"));
                all_in_view(ui, place, "BarMenu", "BarMenuLine", wanted.len());
                let lines: Vec<_> =
                    ElementHandle::find_by_element_type_name(ui, "BarMenuLine").collect();
                assert_eq!(lines.len(), wanted.len(), "{place}");
                if !arabic {
                    for (line, want) in lines.iter().zip(wanted) {
                        assert_eq!(line.accessible_label().as_deref(), Some(*want), "{place}");
                    }
                }
                // Esc closes it; choosing a line does too, and does its work.
                ui.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                        text: slint::platform::Key::Escape.into(),
                    });
                assert!(!ui.get_bar_menu_open(), "{place}: Esc");
                assert!(ui.get_viewing(), "{place}: Esc left the file");
                ui.set_bar_menu_open(true);
                let shared = std::rc::Rc::new(std::cell::Cell::new(false));
                let told = shared.clone();
                ui.on_share_file(move || told.set(true));
                let share = if arabic { "مشاركة" } else { "Share" };
                ElementHandle::find_by_accessible_label(ui, share)
                    .next()
                    .unwrap_or_else(|| panic!("{place}: no Share"))
                    .invoke_accessible_default_action();
                assert!(shared.get(), "{place}: nothing was shared");
                assert!(!ui.get_bar_menu_open(), "{place}: still open");
                if kind == "Word" {
                    ui.set_bar_menu_open(true);
                    let told = shared.clone();
                    ui.global::<WordBridge>().on_export(move || told.set(false));
                    let label = if arabic { "تصدير" } else { "Export" };
                    ElementHandle::find_by_accessible_label(ui, label)
                        .next()
                        .unwrap_or_else(|| panic!("{place}: no Export"))
                        .invoke_accessible_default_action();
                    assert!(!shared.get(), "{place}: nothing was exported");
                }
                // A show takes the keys, so the slide must not ask for them.
                if kind == "PowerPoint" {
                    ui.set_bar_menu_open(true);
                    let deck = ui.global::<DeckBridge>();
                    let before = deck.get_focus();
                    let label = if arabic {
                        "عرض الشرائح"
                    } else {
                        "Slide show"
                    };
                    ElementHandle::find_by_accessible_label(ui, label)
                        .next()
                        .unwrap_or_else(|| panic!("{place}: no show"))
                        .invoke_accessible_default_action();
                    assert_eq!(deck.get_focus(), before, "{place}");
                }
            },
        );
    }
}

/// The list of comments of a PDF, beside the pages or over their lower half.
#[test]
fn the_list_of_comments_fits() {
    use crate::ui::{PdfBridge, PdfChip, PdfNote};
    everywhere(
        "pdf-comments",
        |ui| {
            pdf_with(ui, "Comment");
            let b = ui.global::<PdfBridge>();
            b.set_on(false);
            b.set_typing(false);
            b.set_list_open(true);
            b.set_list_count("3".into());
            let chip = |id: &str, label: &str, on| PdfChip {
                id: id.into(),
                label: label.into(),
                on,
            };
            b.set_chips(list([
                chip("all", "All", true),
                chip("group:notes", "Notes and text", false),
                chip("group:drawings", "Drawings", false),
                chip("by:a", "A reviewer with a long name", false),
            ]));
            let note = |kind: i32, text: &str, picked| PdfNote {
                kind,
                page: 1,
                at: kind,
                deep: kind.max(1) - 1,
                name: "Highlight".into(),
                by: "A reviewer with a long name · 29/12/2026 21:11".into(),
                state: if kind == 1 { "Accepted" } else { "" }.into(),
                text: text.into(),
                picked,
                ..PdfNote::default()
            };
            b.set_list(list([
                note(0, "", false),
                note(1, "Words that need more than one line in the list", true),
                note(2, "An answer to it", false),
            ]));
        },
        |ui, place| {
            let size = ui.window().size();
            let (w, h) = (size.width as f32, size.height as f32);
            let list = ElementHandle::find_by_element_type_name(ui, "NoteList").next();
            let list = list.unwrap_or_else(|| panic!("{place}: no list"));
            assert!(inside(&list, 0.0, 0.0, w, h), "{place}: the list");
            let (p, s) = (list.absolute_position(), list.size());
            let mut buttons: Vec<_> = list
                .query_descendants()
                .match_descendants()
                .match_type_name("NoteButton")
                .find_all()
                .into_iter()
                .filter(|e| e.size().width > 0.0 && e.accessible_label().is_some())
                .collect();
            // One can be named more than once.
            let mut seen = std::collections::HashSet::new();
            buttons.retain(|b| seen.insert(b.accessible_label()));
            assert_eq!(buttons.len(), 3, "{place}: {seen:?}");
            for b in buttons {
                // Across: the rows can be scrolled.
                let end = p.y + s.height.max(2000.0);
                assert!(
                    inside(&b, p.x, p.y, p.x + s.width, end),
                    "{place}: a button"
                );
            }
        },
    );
}
