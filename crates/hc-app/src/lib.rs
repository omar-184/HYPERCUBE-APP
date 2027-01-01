//! Hypercube, the app: a minimal home, and a viewer where the open file fills
//! the window and the bars appear only at the screen edges.
//!
//! Interface state that can be tested without a window lives in `hc-ui`;
//! this file wires it to the Slint interface in `ui/app.slint`. PDF pages are
//! drawn on a worker thread that owns the document, so the window never waits
//! for PDFium.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

#[cfg(not(target_os = "android"))]
use hc_platform::single;
use hc_ui::bars::{Bars, Edge};
use hc_ui::counted::FILES;
use hc_ui::settings::Settings;
use hc_ui::tool_words::about;
use hc_ui::{Language, Theme as UiTheme, tools, zoom};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

/// Code generated from `ui/app.slint`.
mod ask;
mod ui {
    #![allow(missing_docs, clippy::all)]
    slint::include_modules!();
}
mod all_tools;
#[cfg(target_os = "android")]
pub mod android;
mod capture;
mod choices;
mod clip;
mod colours;
mod deck;
mod dialog;
mod errors;
mod files;
#[cfg(test)]
mod fits;
mod kept_signs;
mod keys;
mod languages;
mod licences;
mod links;
mod markdown;
mod marking;
mod ocr;
mod outside;
mod pages;
mod password;
mod pdf_edit;
mod reach;
mod reader;
mod recovery;
mod ribbon;
mod run_tool;
mod scan;
#[cfg(not(target_os = "android"))]
mod scan_devices;
mod scratch;
mod sheet;
mod sound;
mod tabs;
mod updates;
mod window;
mod word;
mod zotero;
use ui::{AppWindow, FormRow, PageItem, RecentItem, Theme, ToolItem};

/// The colour of frames and selections on a page, where Rust draws them: the
/// same as `Theme.mark` in `ui/theme.slint`.
const MARK: [u8; 3] = [0x04, 0x79, 0x8b];

/// Keeps Slint's own fields in the app's colour; see `colour-fields` in
/// `ui/app.slint`.
fn colour_fields(ui: &AppWindow) {
    let set = |colour| {
        // Without it the fields show the system's colour, which also works.
        let _ = i_slint_core::context::with_existing_context(|c| c.set_accent_color(colour));
    };
    ui.on_colour_fields(set);
    set(ui.global::<Theme>().get_accent());
}

/// Widest a page is drawn at 100 % zoom, in logical pixels, so lines of text
/// stay readable on wide screens.
const MAX_FIT: f32 = 900.0;
/// Space between pages, in logical pixels (matches `app.slint`).
const GAP: f32 = 16.0;
/// Pages kept drawn on each side of the current page; others are dropped.
const KEEP: usize = 12;
/// Pages drawn ahead of and behind the visible ones.
const AHEAD: usize = 2;

/// Work for the PDF thread.
enum Job {
    Open {
        generation: u64,
        path: PathBuf,
        password: Option<String>,
        /// The same file again after a change: keep the place.
        refresh: bool,
    },
    /// Changing text on a page.
    Edit {
        generation: u64,
        ask: pdf_edit::draw::Ask,
    },
    /// Answers when all before it is done.
    Wait(Sender<()>),
    Render {
        generation: u64,
        page: usize,
        width: u32,
    },
    /// Read a page's letters and links.
    Read { generation: u64, page: usize },
    /// Find `what` on every page (nothing: stop finding).
    Find {
        generation: u64,
        search: u64,
        what: String,
    },
    /// The text between two letters, for the clipboard.
    Copy {
        generation: u64,
        from: (usize, usize),
        to: (usize, usize),
    },
    /// Lay Markdown text out as pages (pictures found from `base`).
    Typeset {
        generation: u64,
        text: String,
        base: Option<PathBuf>,
        /// The width of a narrow screen's page, in points; None for A4.
        narrow: Option<f32>,
        /// The same file again after an edit: keep the place.
        refresh: bool,
    },
}

/// What the PDF thread found when it opened a file.
struct Opened {
    sizes: Vec<(f32, f32)>,
    refresh: bool,
    /// The headings of a Markdown file.
    headings: Vec<hc_pdf::typeset::PlacedHeading>,
}

/// State of the open window, owned by the interface thread.
struct State {
    settings: Settings,
    /// What the computer or phone speaks.
    system_language: Language,
    settings_path: Option<PathBuf>,
    /// Programs outside may come in while this is here.
    outside: Option<outside::Listening>,
    /// What one of them copied in a workbook.
    outside_copy: outside::Copy,
    bars: Bars,
    /// The bars from before the window filled the screen.
    bars_before: Option<Bars>,
    /// The window's size and place.
    place: hc_ui::place::Place,
    zoom: f32,
    generation: u64,
    file: Option<PathBuf>,
    sizes: Vec<(f32, f32)>,
    /// Width in device pixels each page was asked for (0 = not asked).
    asked: Vec<u32>,
    current: usize,
    scroll: f32,
    pages: Rc<VecModel<PageItem>>,
    jobs: Sender<Job>,
    /// The tool whose sheet is open, its file, the files to merge and the
    /// files it wrote last.
    form_tool: &'static str,
    form_source: Option<PathBuf>,
    form_files: Vec<PathBuf>,
    form_results: Vec<PathBuf>,
    /// Stops the tool that is running.
    form_job: hc_core::CancelToken,
    form_other: Option<PathBuf>,
    /// Fill In a Form: each field's name, kind and (value now, value read).
    form_rows: Vec<(String, hc_pdf::forms::FieldKind, String, String)>,
    /// The open Markdown file, if any.
    md: markdown::MdState,
    /// The open Word file, if any.
    word: Option<word::WordState>,
    /// The open spreadsheet, if any.
    sheet: Option<sheet::SheetState>,
    /// The open presentation, if any.
    deck: Option<deck::DeckState>,
    /// The open PDF and its changes, if any.
    pdf: Option<pdf_edit::PdfState>,
    /// Which pages of the open PDF are scans, as far as they were drawn.
    picture: Vec<bool>,
    /// Finding, picking and copying text.
    reading: reader::Reading,
    /// The open files, one tab each.
    tabs: tabs::AppTabs,
    /// The page and zoom to come back to once the file in view is drawn.
    restore: Option<(usize, f32)>,
    /// A marking tool to start once the file in view is drawn (a new PDF
    /// starts with Add text).
    after_open: Option<&'static str>,
}

impl State {
    /// The app's language: the one chosen, or the system's.
    fn language(&self) -> Language {
        self.settings.language.unwrap_or(self.system_language)
    }

    /// Puts a file at the top of the recent list, unless it is a new file
    /// not saved anywhere yet.
    fn note_opened(&mut self, path: &Path) {
        if !self.tabs.is_fresh(path) {
            self.settings.opened(path);
        }
    }
}

impl State {
    /// The app with nothing open.
    fn new(
        settings: Settings,
        system_language: Language,
        settings_path: Option<PathBuf>,
        pages: Rc<VecModel<PageItem>>,
        jobs: Sender<Job>,
    ) -> Self {
        Self {
            settings,
            system_language,
            settings_path,
            outside: None,
            outside_copy: None,
            bars: Bars::default(),
            bars_before: None,
            place: hc_ui::place::Place::default(),
            zoom: 1.0,
            generation: 0,
            file: None,
            sizes: Vec::new(),
            asked: Vec::new(),
            current: 0,
            scroll: 0.0,
            pages,
            jobs,
            form_tool: "",
            form_source: None,
            form_files: Vec::new(),
            form_results: Vec::new(),
            form_job: hc_core::CancelToken::new(),
            form_other: None,
            form_rows: Vec::new(),
            md: markdown::MdState::default(),
            word: None,
            sheet: None,
            deck: None,
            pdf: None,
            picture: Vec::new(),
            reading: reader::Reading::default(),
            tabs: tabs::AppTabs::default(),
            restore: None,
            after_open: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| {
        f(s.borrow_mut()
            .as_mut()
            .expect("state is set before the window opens"))
    })
}

fn language() -> Language {
    with_state(|s| s.language())
}

/// The state of an app with nothing open, for tests of a window.
#[cfg(test)]
pub(crate) fn state_for_tests() {
    let (jobs, _) = channel();
    STATE.set(Some(State::new(
        Settings::default(),
        Language::English,
        None,
        Rc::default(),
        jobs,
    )));
}

/// Writes where the app went wrong to `path`, so that a stop on Windows
/// (where the app has no console) leaves a trace. The message itself can
/// quote the open file, so it is left out.
#[cfg(not(target_os = "android"))]
fn crash_log(path: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!(
            "Hypercube {} went wrong at {}\n{}\n",
            env!("CARGO_PKG_VERSION"),
            info.location().map(ToString::to_string).unwrap_or_default(),
            std::backtrace::Backtrace::force_capture()
        );
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, text);
        before(info);
    }));
}

/// Opens the window and runs until it closes. `args` are the program's
/// arguments (files to open, or `--scan PHOTO...`); settings are kept in
/// `config_dir/Hypercube/settings.txt`. Call [`hc_ocr::offline`] first,
/// before any thread starts.
pub fn run(args: Vec<PathBuf>, config_dir: Option<PathBuf>) -> Result<(), slint::PlatformError> {
    // Files go to the window that is open already.
    #[cfg(not(target_os = "android"))]
    let door = match (config_dir.as_deref()).map(|d| single::start(&d.join("Hypercube"), &args)) {
        Some(single::Start::Handed) => return Ok(()),
        Some(single::Start::First(door)) => Some(door),
        Some(single::Start::Alone) | None => None,
    };
    let ui = AppWindow::new()?;
    scratch::start();
    #[cfg(target_os = "android")]
    android::note("window made");
    // The Scan screen's handwriting remover uses the OCR's runtime.
    // (On a phone's first start the models are still being unpacked.)
    if cfg!(target_os = "android") || hc_ocr::Models::find().is_ok() {
        hc_imaging::marks::set_handwriting_finder(hc_ocr::handwriting::find_bundled);
    }
    #[cfg(not(target_os = "android"))]
    if let Some(dir) = &config_dir {
        crash_log(dir.join("Hypercube").join("crash.txt"));
    }
    let settings_path = config_dir.map(|d| hc_ui::settings::file_in(&d));
    if let Some(app) = settings_path.as_deref().and_then(Path::parent) {
        hc_core::raw::keep_in(app.join("errors.log"));
        hc_office::languages::use_folder(&hc_ui::settings::languages_folder(app));
        hc_office::fonts::use_folder(&hc_ui::settings::fonts_folder(app));
    }
    let settings = settings_path
        .as_deref()
        .map(Settings::load)
        .unwrap_or_default();
    let system_language = match hc_platform::region::arabic() {
        true => Language::Arabic,
        false => Language::English,
    };

    let place = window::load(settings_path.as_deref());
    let (jobs, inbox) = channel();
    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("pdf".into())
        .spawn(move || pdf_thread(inbox, weak))
        .expect("start the PDF thread");

    let pages = Rc::new(VecModel::<PageItem>::default());
    ui.set_pages(ModelRc::from(pages.clone()));
    STATE.set(Some(State {
        place,
        ..State::new(settings, system_language, settings_path, pages, jobs)
    }));

    #[cfg(target_os = "android")]
    android::window_ready(&ui);
    #[cfg(not(target_os = "android"))]
    dialog::set_parent(&ui);
    apply_look(&ui);
    choices::apply();
    show_recent(&ui);
    show_tools(&ui, "");
    sync_bars(&ui);
    ui.set_zoom_label(zoom::label(1.0).into());
    ui.set_app_version(hc_core::VERSION.into());
    licences::wire(&ui);
    wire(&ui);

    match args.split_first() {
        // `hypercube --scan PHOTO...` opens the Scan screen with the photos.
        Some((first, photos)) if first.as_os_str() == "--scan" => {
            scan::open_with(&ui, photos.to_vec());
        }
        // also those sent to the app on a phone ("Open with", Share)
        Some(_) => files::open_files(&ui, &args),
        None => {}
    }
    #[cfg(not(target_os = "android"))]
    if let Some(door) = door {
        files::let_in(&ui, door);
    }
    #[cfg(not(target_os = "android"))]
    window::place(&ui);
    recovery::start(&ui);
    #[cfg(target_os = "android")]
    android::note("window set up, running");
    let ended = ui.run();
    recovery::end(&ui);
    #[cfg(not(target_os = "android"))]
    window::save();
    // Programs outside find the door closed.
    with_state(|s| s.outside = None);
    scratch::end();
    ended
}

/// Connects every callback of the window.
fn wire(ui: &AppWindow) {
    marking::wire(ui);
    ocr::wire(ui);
    scan::wire(ui);
    files::wire_drop(ui);
    ui.set_can_print(hc_platform::print::available() || cfg!(target_os = "android"));
    ui.set_can_share(cfg!(target_os = "android"));
    ui.on_share_file(|| {
        #[cfg(target_os = "android")]
        if let Some(file) = with_state(|s| s.file.clone()) {
            android::share(&file);
        }
    });
    let w = ui.as_weak();
    ui.on_print_doc(move || {
        let ui = w.unwrap();
        if word::is_open() {
            word::print(&ui);
            return;
        }
        if deck::is_open() {
            deck::print(&ui);
            return;
        }
        if sheet::is_open() {
            sheet::print(&ui);
            return;
        }
        if ui.get_md_open() {
            markdown::print(&ui);
            return;
        }
        let file = with_state(|s| s.file.clone());
        files::print(&ui, file);
    });
    markdown::wire(ui);
    tabs::wire(ui);
    word::wire(ui);
    sheet::wire(ui);
    deck::wire(ui);
    all_tools::wire(ui);
    ribbon::wire(ui);
    ask::wire(ui);
    capture::wire(ui);
    reader::wire(ui);
    outside::wire(ui);
    pages::wire(ui);
    pdf_edit::wire(ui);
    password::wire(ui);
    updates::wire(ui);
    reach::wire(ui);
    choices::wire(ui);
    let w = ui.as_weak();
    ui.on_open_file(move || {
        use hc_office::kinds::{MARKDOWN, SHEET, SLIDES, WORD};
        let ui = w.unwrap();
        let w = ui.as_weak();
        crate::dialog::FileDialog::new()
            .add_filter(
                match language() {
                    Language::English => "PDF, Word, Excel, PowerPoint and Markdown",
                    Language::Arabic => "PDF و Word و Excel و PowerPoint و Markdown",
                },
                &[&["pdf"], MARKDOWN, WORD, SHEET, SLIDES].concat(),
            )
            .add_filter("PDF", &["pdf"])
            .add_filter("Markdown", MARKDOWN)
            .add_filter(
                match language() {
                    Language::English => "Word and text",
                    Language::Arabic => "Word والنصوص",
                },
                WORD,
            )
            .add_filter("Excel, CSV", SHEET)
            .add_filter("PowerPoint", SLIDES)
            .add_filter(
                match language() {
                    Language::English => "Pictures (to scan)",
                    Language::Arabic => "صور (للمسح)",
                },
                hc_ui::scan::PICTURE_EXTENSIONS,
            )
            .pick_files(move |files| {
                if let Some(ui) = w.upgrade() {
                    files::open_files(&ui, &files);
                }
            });
    });

    let w = ui.as_weak();
    ui.on_open_recent(move |i| {
        let ui = w.unwrap();
        let path = with_state(|s| s.settings.recent.get(i as usize).cloned());
        let Some(path) = path else { return };
        if matches!(path.try_exists(), Ok(false)) {
            let name = file_name(&path);
            ui.set_message(
                match language() {
                    Language::English => {
                        format!("{name} is not there any more. It was moved, renamed or deleted.")
                    }
                    Language::Arabic => {
                        format!("لم يعد {name} في مكانه. نُقل أو أُعيدت تسميته أو حُذف.")
                    }
                }
                .into(),
            );
            mark_gone(&ui);
            return;
        }
        open(&ui, path);
    });

    let w = ui.as_weak();
    ui.on_remove_recent(move |i| {
        with_state(|s| {
            if (i as usize) < s.settings.recent.len() {
                s.settings.recent.remove(i as usize);
            }
        });
        save_settings();
        show_recent(&w.unwrap());
    });

    let w = ui.as_weak();
    ui.on_clear_recent(move || {
        with_state(|s| s.settings.recent.clear());
        save_settings();
        show_recent(&w.unwrap());
    });

    let w = ui.as_weak();
    ui.on_toggle_theme(move || choices::other_look(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_toggle_language(move || choices::other_language(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_go_home(move || {
        let ui = w.unwrap();
        tabs::home(&ui);
        show_home(&ui);
    });

    let w = ui.as_weak();
    ui.on_zoom_in(move || set_zoom(&w.unwrap(), zoom::zoom_in));
    let w = ui.as_weak();
    ui.on_zoom_out(move || set_zoom(&w.unwrap(), zoom::zoom_out));
    let w = ui.as_weak();
    ui.on_zoom_fit(move || {
        let ui = w.unwrap();
        if word::is_open() {
            word::fit(&ui);
        } else if deck::is_open() {
            deck::fit(&ui);
        } else if sheet::is_open() {
            sheet::set_zoom(&ui, |_| 1.0);
        } else {
            set_zoom(&ui, |_| 1.0);
        }
    });
    colour_fields(ui);
    // HYPERCUBE_TOUCH=1 shows the phone and tablet layout on a computer.
    let touch = cfg!(target_os = "android")
        || std::env::var_os("HYPERCUBE_TOUCH").is_some_and(|v| v == "1");
    ui.set_touch(touch);
    ui.global::<Theme>().set_touch(touch);
    let w = ui.as_weak();
    ui.on_pinched(move |scale, x, y| {
        if scale.is_finite() && (scale - 1.0).abs() > 0.05 {
            zoom_at(&w.unwrap(), x, y, |z| z * scale);
        }
    });
    let w = ui.as_weak();
    ui.on_tapped(move || {
        let ui = w.unwrap();
        with_state(|s| s.bars.tap_outside());
        sync_bars(&ui);
    });
    let w = ui.as_weak();
    ui.on_handle_tapped(move |edge| {
        let ui = w.unwrap();
        with_state(|s| s.bars.tap_handle(edge_of(edge)));
        sync_bars(&ui);
    });

    let w = ui.as_weak();
    ui.on_hover(move |edge, inside| {
        let ui = w.unwrap();
        // A finger "hovers" only while it presses: bars would flash open and
        // shut under it.
        if ui.get_touch() {
            return;
        }
        with_state(|s| s.bars.hover(edge_of(edge), inside));
        sync_bars(&ui);
    });

    let w = ui.as_weak();
    ui.on_pin(move |edge| {
        let ui = w.unwrap();
        with_state(|s| {
            s.bars.toggle_pin(edge_of(edge));
            // The next PDF opens the same way.
            if edge_of(edge) == Edge::Top {
                s.place.toolbar = s.bars.pinned(Edge::Top);
            }
        });
        sync_bars(&ui);
    });

    let w = ui.as_weak();
    ui.on_escape(move || {
        let ui = w.unwrap();
        // Esc is pressed a lot while writing: Save stays where it is.
        let editor = word::is_open() || deck::is_open();
        if !editor && with_state(|s| s.bars.escape()) {
            sync_bars(&ui);
        } else if ui.window().is_fullscreen() {
            fill_screen(&ui, false);
        }
    });

    let w = ui.as_weak();
    ui.on_toggle_fullscreen(move || {
        let ui = w.unwrap();
        fill_screen(&ui, !ui.window().is_fullscreen());
    });

    let w = ui.as_weak();
    ui.on_go_to(move |i| go_to(&w.unwrap(), i.max(0) as usize));

    let w = ui.as_weak();
    ui.on_page_step(move |step| {
        let ui = w.unwrap();
        let (current, count) = with_state(|s| (s.current, s.sizes.len()));
        if count == 0 {
            return;
        }
        let target = (current as i64 + i64::from(step)).clamp(0, count as i64 - 1);
        go_to(&ui, target as usize);
    });

    let w = ui.as_weak();
    ui.on_scrolled(move |y| {
        let ui = w.unwrap();
        with_state(|s| s.scroll = y.max(0.0));
        refresh_view(&ui);
    });

    let w = ui.as_weak();
    ui.on_view_resized(move |_| {
        let ui = w.unwrap();
        if word::is_open() || deck::is_open() || sheet::is_open() {
            relayout(&ui);
        } else {
            // The lines being read stay in view.
            let (x, y) = (ui.get_view_width() / 2.0, ui.get_view_height() / 3.0);
            let top = ui.get_scroll_y() > -1.0;
            reader::hold_place(&ui, x, y, relayout);
            if top {
                ui.set_scroll_y(0.0);
            }
        }
    });

    let w = ui.as_weak();
    ui.on_search_tools(move |query| show_tools(&w.unwrap(), &query));

    let w = ui.as_weak();
    ui.on_pick_tool(move |id| {
        let ui = w.unwrap();
        ui.set_tools_open(false);
        // The next search starts empty.
        ui.set_tool_query(SharedString::new());
        show_tools(&ui, "");
        if id == "read" {
            ui.invoke_open_file();
        } else if id == "office" {
            files::open_office(&ui);
        } else if id == "to-pdf" {
            files::convert_to_pdf(&ui);
        } else if id == "edit" {
            if pdf_edit::is_open() {
                pdf_edit::start(&ui);
            } else {
                open_for(&ui, "edit");
            }
        } else if id == "annotate" {
            if pdf_edit::is_open() {
                pdf_edit::notes::start(&ui);
            } else {
                open_for(&ui, "annotate");
            }
        } else if let Some(id) = pdf_edit::placed::tool(&id) {
            if pdf_edit::is_open() {
                pdf_edit::placed::start(&ui, id);
            } else {
                open_for(&ui, id);
            }
        } else if let Some(tool) = tools::TOOLS
            .iter()
            .find(|t| t.id == id.as_str() && marking::is_marking_tool(t.id))
        {
            marking::start(&ui, tool.id);
        } else {
            open_form(&ui, &id);
        }
    });

    let w = ui.as_weak();
    ui.on_pick_first_tool(move || {
        let ui = w.unwrap();
        let first = ui.get_tools().iter().find(|t| t.available).map(|t| t.id);
        if let Some(id) = first {
            ui.invoke_pick_tool(id);
        }
    });

    let w = ui.as_weak();
    ui.on_form_add_file(move || {
        let ui = w.unwrap();
        let pictures = with_state(|s| s.form_tool == "images-to-pdf");
        let dialog = if pictures {
            crate::dialog::FileDialog::new().add_filter(
                "Pictures",
                &[
                    "jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "gif", "JPG", "JPEG", "PNG",
                ],
            )
        } else {
            crate::dialog::FileDialog::new().add_filter("PDF", &["pdf", "PDF"])
        };
        let w = ui.as_weak();
        dialog.pick_files(move |picked| {
            let Some(ui) = w.upgrade() else { return };
            with_state(|s| s.form_files.extend(picked));
            show_form_files(&ui);
        });
    });

    let w = ui.as_weak();
    ui.on_form_pick_other(move || {
        let w = w.clone();
        let dialog = crate::dialog::FileDialog::new();
        if with_state(|s| s.form_tool) == "watermark" {
            dialog.add_filter("Pictures", &ocr::PICTURES)
        } else {
            dialog.add_filter("PDF", &["pdf", "PDF"])
        }
        .pick_file(move |picked| {
            let Some(ui) = w.upgrade() else { return };
            ui.set_form_other_name(file_name(&picked).into());
            with_state(|s| s.form_other = Some(picked));
        });
    });

    ui.on_form_row_text(move |i, text| {
        with_state(|s| {
            if let Some(row) = s.form_rows.get_mut(i as usize) {
                row.2 = text.into();
            }
        });
    });
    ui.on_form_row_check(move |i, on| {
        with_state(|s| {
            if let Some(row) = s.form_rows.get_mut(i as usize) {
                row.2 = if on { "yes" } else { "no" }.into();
            }
        });
    });

    let w = ui.as_weak();
    ui.on_form_remove_file(move |i| {
        let ui = w.unwrap();
        with_state(|s| {
            if (i as usize) < s.form_files.len() {
                s.form_files.remove(i as usize);
            }
        });
        show_form_files(&ui);
    });

    let w = ui.as_weak();
    ui.on_form_move_file(move |from, to| {
        let ui = w.unwrap();
        with_state(|s| {
            let n = s.form_files.len() as i32;
            if (0..n).contains(&from) && (0..n).contains(&to) {
                s.form_files.swap(from as usize, to as usize);
            }
        });
        show_form_files(&ui);
    });

    let w = ui.as_weak();
    ui.on_form_run(move || run_form(&w.unwrap()));

    ui.on_form_stop(|| {
        with_state(|s| s.form_job.cancel());
        ocr::stop();
    });
    ui.set_can_show_folder(!cfg!(target_os = "android"));
    let w = ui.as_weak();
    ui.on_form_show_result(move || {
        let ui = w.unwrap();
        let first = with_state(|s| s.form_results.first().cloned());
        if let Some(path) = first
            && let Err(e) = hc_platform::folder::show(&path)
        {
            ui.set_form_status(crate::errors::told(e.to_string()));
        }
    });

    let w = ui.as_weak();
    ui.on_form_open_result(move || {
        let ui = w.unwrap();
        let first = with_state(|s| s.form_results.first().cloned());
        if let Some(path) = first {
            ui.set_form_open(false);
            open(&ui, path);
        }
    });
}

/// Shows a tool's sheet for the open file (or asks for one).
pub(crate) fn open_form(ui: &AppWindow, id: &str) {
    let Some(tool) = tools::TOOLS.iter().find(|t| t.id == id) else {
        return;
    };
    let mut source = with_state(|s| {
        s.file
            .clone()
            .filter(|p| !s.sizes.is_empty() && !markdown::is_markdown(p))
    });
    let takes_files = matches!(tool.id, "merge" | "images-to-pdf");
    if tool.id == "images-to-pdf" {
        source = None;
    }
    if source.is_none() && !takes_files {
        let mut dialog = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf", "PDF"]);
        if tool.id == "ocr" {
            let mut all = vec!["pdf"];
            all.extend(ocr::PICTURES);
            dialog = crate::dialog::FileDialog::new()
                .add_filter("PDF / pictures", &all)
                .add_filter("Pictures", &ocr::PICTURES);
        }
        let w = ui.as_weak();
        dialog.pick_file(move |picked| {
            if let Some(ui) = w.upgrade() {
                show_form(&ui, tool, Some(picked));
            }
        });
        return;
    }
    show_form(ui, tool, source);
}

/// Asks for a PDF and opens it to change its text or to comment on it.
fn open_for(ui: &AppWindow, what: &'static str) {
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .add_filter("PDF", &["pdf", "PDF"])
        .pick_file(move |path| {
            let Some(ui) = w.upgrade() else { return };
            with_state(|s| s.after_open = Some(what));
            open(&ui, path);
        });
}

/// Shows `tool`'s sheet, for `source` when it has one.
fn show_form(ui: &AppWindow, tool: &'static tools::Tool, source: Option<PathBuf>) {
    let lang = language();
    with_state(|s| {
        s.form_tool = tool.id;
        s.form_files = source.iter().cloned().collect();
        s.form_source = source.clone();
        s.form_results.clear();
        s.form_other = None;
    });
    ui.set_form_other_name(SharedString::new());
    ui.set_form_under(false);
    let fields = hc_ui::form::fields(tool.id);
    let flags: Vec<bool> = hc_ui::form::Field::ALL
        .iter()
        .map(|f| fields.contains(f))
        .collect();
    ui.set_form_fields(ModelRc::new(VecModel::from(flags)));
    ui.set_form_title(tool.name(lang).into());
    ui.set_form_about(about(tool.id).map_or("", |a| a.text(lang)).into());
    ui.set_form_tool_id(tool.id.into());
    ui.set_form_source(source.as_deref().map(file_name).unwrap_or_default().into());
    ui.set_form_from_right(lang.is_rtl());
    // Never carry a password from one sheet to the next.
    ui.set_form_password(SharedString::new());
    ui.set_form_owner_password(SharedString::new());
    ui.set_form_status(SharedString::new());
    ui.set_form_failed(false);
    ui.set_form_has_result(false);
    ui.set_form_busy(false);
    // A page list belongs to one file and one tool.
    ui.set_form_pages(SharedString::new());
    show_form_files(ui);
    pages::open(ui, tool.id, source.clone());
    ui.set_form_open(true);
    read_for_form(ui, tool.id, source);
}

/// What a tool's sheet shows of its file.
enum Shown {
    Metadata(Vec<(String, String)>),
    Bookmarks(String),
    Prefs(Box<run_tool::Options>),
    Fields(Vec<hc_pdf::forms::Field>),
}

/// Reads what the sheet shows of the file, away from the screen's thread:
/// a big file takes a moment.
fn read_for_form(ui: &AppWindow, tool: &'static str, source: Option<PathBuf>) {
    if !["metadata", "bookmarks", "viewer-prefs", "fill-form"].contains(&tool) {
        return;
    }
    // Nothing of the last file, also when this one cannot be read.
    show_in_form(ui, blank_for(tool));
    let Some(source) = source else { return };
    ui.set_form_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let read = std::fs::read(pdf_edit::now(&source)).map_err(|e| e.to_string());
        let found = read.and_then(|b| read_for(tool, &b));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let same =
                with_state(|s| s.form_tool == tool && s.form_source.as_ref() == Some(&source));
            if !same || !ui.get_form_open() {
                return;
            }
            ui.set_form_busy(false);
            match found {
                Ok(found) => show_in_form(&ui, found),
                Err(e) => {
                    ui.set_form_failed(true);
                    ui.set_form_status(crate::errors::told(e));
                }
            }
        });
    });
}

fn blank_for(tool: &str) -> Shown {
    match tool {
        "metadata" => Shown::Metadata(Vec::new()),
        "bookmarks" => Shown::Bookmarks(String::new()),
        "fill-form" => Shown::Fields(Vec::new()),
        _ => Shown::Prefs(Box::default()),
    }
}

fn read_for(tool: &str, bytes: &[u8]) -> Result<Shown, String> {
    use hc_pdf::structure;
    match tool {
        "metadata" => hc_pdf::secure::metadata(bytes).map(Shown::Metadata),
        "bookmarks" => structure::bookmarks(bytes)
            .map(|list| Shown::Bookmarks(structure::format_bookmarks(&list))),
        "fill-form" => hc_pdf::forms::fields(bytes).map(Shown::Fields),
        _ => structure::viewer_prefs(bytes).map(|p| {
            let mut o = run_tool::Options::default();
            run_tool::read_prefs(&p, &mut o);
            Shown::Prefs(Box::new(o))
        }),
    }
    .map_err(|e| e.to_string())
}

fn show_in_form(ui: &AppWindow, shown: Shown) {
    match shown {
        Shown::Metadata(fields) => {
            let get = |k: &str| -> SharedString {
                fields
                    .iter()
                    .find(|(f, _)| f == k)
                    .map(|(_, v)| v.as_str().into())
                    .unwrap_or_default()
            };
            ui.set_form_meta_title(get("Title"));
            ui.set_form_meta_author(get("Author"));
            ui.set_form_meta_subject(get("Subject"));
            ui.set_form_meta_keywords(get("Keywords"));
        }
        Shown::Bookmarks(text) => ui.set_form_bookmarks(text.into()),
        Shown::Prefs(o) => {
            ui.set_form_open_page(o.open_page.into());
            ui.set_form_layout(o.layout as i32);
            ui.set_form_panel(o.panel as i32);
            ui.set_form_fit_window(o.fit_window);
            ui.set_form_hide_bars(o.hide_bars);
            ui.set_form_show_title(o.show_title);
            ui.set_form_right_to_left(o.right_to_left);
        }
        Shown::Fields(found) => show_form_rows(ui, &found),
    }
}

/// Lists a file's fields on the Fill In a Form sheet.
fn show_form_rows(ui: &AppWindow, found: &[hc_pdf::forms::Field]) {
    use hc_pdf::forms::FieldKind;
    let shown: Vec<&hc_pdf::forms::Field> = found
        .iter()
        .filter(|f| f.kind != FieldKind::Other)
        .collect();
    let rows: Vec<FormRow> = shown
        .iter()
        .map(|f| {
            let mut options: Vec<SharedString> = f.options.iter().map(|o| o.into()).collect();
            if f.kind == FieldKind::Radio {
                // Round buttons can also be left unchosen.
                options.insert(0, SharedString::new());
            }
            FormRow {
                name: f.name.as_str().into(),
                kind: match f.kind {
                    FieldKind::Text => 0,
                    FieldKind::Check => 1,
                    _ => 2,
                },
                value: f.value.as_str().into(),
                checked: f.value == "yes",
                options: ModelRc::new(VecModel::from(options)),
                read_only: f.read_only,
            }
        })
        .collect();
    with_state(|s| {
        s.form_rows = shown
            .iter()
            .map(|f| (f.name.clone(), f.kind, f.value.clone(), f.value.clone()))
            .collect();
    });
    ui.set_form_rows(ModelRc::new(VecModel::from(rows)));
}

/// A file size for people: "840 KB", "2.4 MB".
fn file_size(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

fn show_form_files(ui: &AppWindow) {
    let names: Vec<SharedString> =
        with_state(|s| s.form_files.iter().map(|p| file_name(p).into()).collect());
    ui.set_form_files(ModelRc::new(VecModel::from(names)));
}

/// Runs the open sheet's tool on its own thread.
fn run_form(ui: &AppWindow) {
    let anchor = with_state(|s| {
        s.form_source
            .clone()
            .or_else(|| s.form_files.first().cloned())
    });
    let folder = match anchor.as_deref().map(files::results_folder) {
        Some(Err(())) => return,
        Some(Ok(folder)) => folder,
        None => None,
    };
    let options = run_tool::Options {
        pages: ui.get_form_pages().into(),
        degrees: ui.get_form_degrees().max(0) as usize,
        sort: ui.get_form_sort().max(0) as usize,
        per_sheet: ui.get_form_per_sheet().max(0) as usize,
        from_right: ui.get_form_from_right(),
        paper: ui.get_form_paper().max(0) as usize,
        margins: ui.get_form_margins().into(),
        split_mode: ui.get_form_split_mode().max(0) as usize,
        split_text: ui.get_form_split_text().into(),
        text: ui.get_form_text().into(),
        password: ui.get_form_password().into(),
        owner_password: ui.get_form_owner_password().into(),
        allow_print: ui.get_form_allow_print(),
        allow_copy: ui.get_form_allow_copy(),
        position: ui.get_form_position().max(0) as usize,
        number_style: ui.get_form_number_style().max(0) as usize,
        meta: [
            ui.get_form_meta_title().into(),
            ui.get_form_meta_author().into(),
            ui.get_form_meta_subject().into(),
            ui.get_form_meta_keywords().into(),
        ],
        picture_paper: ui.get_form_picture_paper().max(0) as usize,
        dpi: ui.get_form_dpi().max(0) as usize,
        image_format: ui.get_form_image_format().max(0) as usize,
        bookmarks: ui.get_form_bookmarks().into(),
        open_page: ui.get_form_open_page().into(),
        layout: ui.get_form_layout().max(0) as usize,
        panel: ui.get_form_panel().max(0) as usize,
        fit_window: ui.get_form_fit_window(),
        hide_bars: ui.get_form_hide_bars(),
        show_title: ui.get_form_show_title(),
        right_to_left: ui.get_form_right_to_left(),
        strength: ui.get_form_strength().max(0) as usize,
        text_format: ui.get_form_text_format().max(0) as usize,
        other: with_state(|s| s.form_other.clone()),
        mark_picture: ui.get_form_mark_kind() == 1,
        under: ui.get_form_under(),
        values: with_state(|s| {
            s.form_rows
                .iter()
                .filter(|(_, _, now, read)| now != read)
                .map(|(name, _, now, _)| (name.clone(), now.clone()))
                .collect()
        }),
        folder,
    };
    let (tool, source, files) =
        with_state(|s| (s.form_tool, s.form_source.clone(), s.form_files.clone()));
    if tool == "ocr" {
        ocr::start(
            ui,
            source,
            ui.get_form_ocr_output().max(0) as usize,
            options.pages,
            options.folder,
        );
        return;
    }
    let lang = language();
    ui.set_form_busy(true);
    ui.set_form_failed(false);
    ui.set_form_has_result(false);
    ui.set_form_status(SharedString::new());
    ui.set_form_progress(0.0);
    let weak = ui.as_weak();
    let token = hc_core::CancelToken::new();
    with_state(|s| s.form_job = token.clone());
    std::thread::spawn(move || {
        let watch = progress_watch(weak.clone(), token.clone(), lang);
        let result = hc_core::job::watched(watch, || {
            run_tool::run_with_note(tool, source.as_deref(), &files, &options, lang)
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_form_busy(false);
            ui.set_form_progress(0.0);
            match result {
                Ok((written, note)) => {
                    let names: Vec<String> = written.iter().map(|p| file_name(p)).collect();
                    let mut text = match (lang, names.len()) {
                        (Language::English, 1) => format!("Saved as {}", names[0]),
                        (Language::English, n) => format!("Saved {n} files: {}", names.join(", ")),
                        (Language::Arabic, 1) => format!("حُفظ باسم {}", names[0]),
                        (Language::Arabic, n) => {
                            format!("حُفظ {}: {}", FILES.say(n), names.join("، "))
                        }
                    };
                    if tool == "compress"
                        && let (Some(before), Some(after)) = (
                            source.as_deref().and_then(|p| std::fs::metadata(p).ok()),
                            written.first().and_then(|p| std::fs::metadata(p).ok()),
                        )
                    {
                        text.push_str(&format!(
                            " ({} → {})",
                            file_size(before.len()),
                            file_size(after.len())
                        ));
                    }
                    if let Some(note) = note {
                        text.push('\n');
                        text.push_str(&note);
                    }
                    ui.set_form_status(text.into());
                    ui.set_form_has_result(true);
                    with_state(|s| s.form_results = written);
                }
                Err(_) if token.is_cancelled() => ui.set_form_status(
                    match lang {
                        Language::English => "Stopped. Nothing was saved.",
                        Language::Arabic => "توقف. لم يُحفظ شيء.",
                    }
                    .into(),
                ),
                Err(e) => {
                    ui.set_form_failed(true);
                    ui.set_form_status(crate::errors::told(e));
                }
            }
        });
    });
}

/// Shows a job's progress on the tool's sheet, and stops the job with
/// `token`.
fn progress_watch(
    ui: slint::Weak<AppWindow>,
    token: hc_core::CancelToken,
    lang: Language,
) -> impl Fn(hc_core::Progress) -> bool {
    // Quick jobs show nothing; slow ones a few times a second.
    let told = std::cell::Cell::new(std::time::Instant::now());
    move |p| {
        if let (Some(total @ 2..), true) = (p.total, told.get().elapsed().as_millis() > 200) {
            told.set(std::time::Instant::now());
            let (at, part) = (p.done + 1, p.done as f32 / total as f32);
            let text = match lang {
                Language::English => format!("{at} of {total}…"),
                Language::Arabic => format!("{at} من {total}…"),
            };
            let _ = ui.upgrade_in_event_loop(move |ui| {
                ui.set_form_progress(part);
                ui.set_form_status(text.into());
            });
        }
        !token.is_cancelled()
    }
}

fn edge_of(index: i32) -> Edge {
    match index {
        0 => Edge::Top,
        1 => Edge::Start,
        _ => Edge::End,
    }
}

fn save_settings() {
    with_state(|s| {
        if let Some(path) = &s.settings_path
            && let Err(e) = s.settings.save(path)
        {
            eprintln!("could not save settings to {}: {e}", path.display());
        }
    });
}

/// Applies the theme and the language (text and mirroring).
fn apply_look(ui: &AppWindow) {
    let (theme, lang) = with_state(|s| (s.settings.theme, s.language()));
    let look = ui.global::<Theme>();
    look.set_follow(theme.is_none());
    look.set_chosen_dark(theme == Some(UiTheme::Dark));
    ui.invoke_take_look();
    look.set_rtl(lang.is_rtl());
    let code = match lang {
        Language::English => "",
        Language::Arabic => "ar",
    };
    if let Err(e) = slint::select_bundled_translation(code) {
        eprintln!("translation {code:?} not loaded: {e}");
    }
    ribbon::refresh(ui);
}

fn show_recent(ui: &AppWindow) {
    let items: Vec<RecentItem> = with_state(|s| {
        s.settings
            .recent
            .iter()
            .map(|p| RecentItem {
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .into(),
                // Paths read left to right even in Arabic.
                folder: p
                    .parent()
                    .map(|d| format!("\u{2066}{}\u{2069}", d.display()))
                    .unwrap_or_default()
                    .into(),
                gone: false,
            })
            .collect()
    });
    ui.set_recent(ModelRc::new(VecModel::from(items)));
    mark_gone(ui);
}

/// Marks the recent files that are not there any more. A folder on the
/// network can take long to answer, so this waits for none of them.
fn mark_gone(ui: &AppWindow) {
    let files = with_state(|s| s.settings.recent.clone());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for (i, file) in files.iter().enumerate() {
            if matches!(file.try_exists(), Ok(false)) {
                let file = file.clone();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if with_state(|s| s.settings.recent.get(i) != Some(&file)) {
                        return;
                    }
                    let rows = ui.get_recent();
                    if let Some(mut row) = rows.row_data(i) {
                        row.gone = true;
                        rows.set_row_data(i, row);
                    }
                });
            }
        }
    });
}

fn show_tools(ui: &AppWindow, query: &str) {
    let lang = language();
    let items: Vec<ToolItem> = tools::search(query)
        .into_iter()
        .map(|t| ToolItem {
            id: t.id.into(),
            name: t.name(lang).into(),
            group: match t.group {
                tools::Group::Pages => 0,
                tools::Group::Text => 1,
                tools::Group::Edit => 2,
                tools::Group::Convert => 3,
            },
            available: t.available(),
            note: about(t.id).map_or("", |a| a.text(lang)).into(),
            icon: about(t.id).map_or("", |a| a.icon).into(),
        })
        .collect();
    ui.set_tools(ModelRc::new(VecModel::from(items)));
}

/// F11: the page alone on the whole screen, and back with the bars there were.
fn fill_screen(ui: &AppWindow, on: bool) {
    ui.window().set_fullscreen(on);
    with_state(|s| {
        if on {
            s.bars_before = Some(std::mem::take(&mut s.bars));
        } else if let Some(bars) = s.bars_before.take() {
            s.bars = bars;
        }
    });
    sync_bars(ui);
}

fn sync_bars(ui: &AppWindow) {
    let bars = with_state(|s| s.bars);
    ui.set_top_visible(bars.visible(Edge::Top));
    ui.set_start_visible(bars.visible(Edge::Start));
    ui.set_end_visible(bars.visible(Edge::End));
    ui.set_top_pinned(bars.pinned(Edge::Top));
    ui.set_start_pinned(bars.pinned(Edge::Start));
    ui.set_end_pinned(bars.pinned(Edge::End));
    if bars.visible(Edge::Start) {
        refresh_view(ui);
    }
}

/// Opens a file: the PDF thread reads it and answers through `opened`.
/// Home: no file in view (open files wait in their tabs).
pub(crate) fn show_home(ui: &AppWindow) {
    with_state(|s| {
        s.generation += 1;
        s.file = None;
        s.sizes.clear();
        s.asked.clear();
        s.pages.set_vec(Vec::new());
        s.bars = Bars::default();
        s.sheet = None;
        s.deck = None;
    });
    markdown::close(ui);
    word::close(ui);
    sheet::close(ui);
    deck::close(ui);
    pdf_edit::close(ui);
    reader::reset(ui, false);
    ui.set_viewing(false);
    ui.set_message(SharedString::new());
    sync_bars(ui);
    show_recent(ui);
}

/// Opens a file in its own tab (or the tab already showing it).
pub(crate) fn open(ui: &AppWindow, path: PathBuf) {
    ui.set_message(SharedString::new());
    let path = hc_core::files::real(path);
    // Pictures go to the Scan screen.
    if hc_ui::scan::is_picture(&path) {
        scan::open_with(ui, vec![path]);
        return;
    }
    if !files::can_open(&path) {
        ui.set_message(files::cannot_open(&path).into());
        return;
    }
    if tabs::take(ui, &path) {
        open_in_view(ui, path);
    }
}

/// Shows `path` in the tab in view, read from the file.
pub(crate) fn open_in_view(ui: &AppWindow, path: PathBuf) {
    ui.set_message(SharedString::new());
    // Another file may come into view before this one is read.
    ui.set_file_name(file_name(&path).into());
    reader::reset(ui, false);
    sheet::close(ui);
    deck::close(ui);
    word::close(ui);
    let office = word::is_word(&path) || deck::is_slides(&path) || sheet::is_sheet(&path);
    if office || markdown::is_markdown(&path) {
        pdf_edit::close(ui);
    }
    if word::is_word(&path) {
        markdown::close(ui);
        word::open(ui, path);
        return;
    }
    if deck::is_slides(&path) {
        markdown::close(ui);
        deck::open(ui, path);
        return;
    }
    if sheet::is_sheet(&path) {
        markdown::close(ui);
        sheet::open(ui, path);
        return;
    }
    if markdown::is_markdown(&path) {
        markdown::open(ui, path);
        return;
    }
    markdown::close(ui);
    let password = password::of_pdf(&path);
    let shown = pdf_edit::open(ui, &path);
    with_state(|s| {
        // Until it is read, it is at its start.
        s.current = 0;
        s.generation += 1;
        let _ = s.jobs.send(Job::Open {
            generation: s.generation,
            path: shown,
            password,
            refresh: false,
        });
        s.file = Some(path);
    });
}

/// Called on the interface thread when the PDF thread has opened a file.
fn opened(ui: &AppWindow, generation: u64, result: Result<Opened, String>) {
    if generation != with_state(|s| s.generation) {
        return;
    }
    let path = with_state(|s| s.file.clone()).unwrap_or_default();
    #[cfg(target_os = "android")]
    android::note(&match &result {
        Ok(found) => format!("opened {} ({} pages)", path.display(), found.sizes.len()),
        Err(e) => format!("could not open {}: {e}", path.display()),
    });
    match result {
        Err(e) if markdown::is_markdown(&path) => {
            ui.set_message(markdown::failed(&path, &e));
            with_state(|s| s.file = None);
            markdown::close(ui);
            tabs::failed(ui);
            ui.set_viewing(false);
        }
        Ok(found) if found.refresh => {
            with_state(|s| {
                s.sizes = found.sizes;
                s.asked = vec![0; s.sizes.len()];
                s.current = s.current.min(s.sizes.len().saturating_sub(1));
            });
            reader::refreshed(ui);
            if pdf_edit::is_open() {
                reader::read_contents(ui, generation, pdf_edit::now(&path));
            } else {
                markdown::show_headings(ui, found.headings);
            }
            relayout(ui);
        }
        Err(e) => {
            let locked = std::fs::read(&path).is_ok_and(|b| hc_pdf::secure::is_protected(&b));
            with_state(|s| s.file = None);
            pdf_edit::close(ui);
            tabs::failed(ui);
            ui.set_viewing(false);
            if locked {
                let wrong = password::forget(&path);
                password::ask(ui, &path, wrong);
                return;
            }
            let text = match language() {
                Language::English => format!("Could not open {}: {e}", file_name(&path)),
                Language::Arabic => format!("تعذّر فتح {}: {e}", file_name(&path)),
            };
            ui.set_message(crate::errors::told(text));
        }
        Ok(found) => {
            // The title inside a file is often another file's, or "untitled".
            ui.set_file_name(file_name(&path).into());
            let bars = window::bars();
            with_state(|s| {
                s.note_opened(&path);
                s.sizes = found.sizes;
                s.picture.clear();
                s.asked = vec![0; s.sizes.len()];
                s.current = 0;
                s.scroll = 0.0;
                s.bars = bars;
            });
            save_settings();
            sync_bars(ui);
            reader::reset(ui, true);
            if markdown::is_markdown(&path) {
                markdown::show_headings(ui, found.headings);
            } else {
                reader::read_contents(ui, generation, pdf_edit::now(&path));
                pdf_edit::opened(ui);
            }
            ui.set_scroll_y(0.0);
            ui.set_viewing(true);
            // Back in a tab: its zoom and page.
            let restore = with_state(|s| {
                let r = s.restore.take();
                if let Some((_, zoom)) = r {
                    s.zoom = zoom;
                }
                r
            });
            relayout(ui);
            if let Some((page, _)) = restore {
                go_to(ui, page);
            }
            marking::resume(ui);
            match with_state(|s| s.after_open.take()) {
                Some("new") => pdf_edit::start_new(ui),
                Some("annotate") => pdf_edit::notes::start(ui),
                Some(id) if pdf_edit::placed::tool(id).is_some() => {
                    pdf_edit::placed::start(ui, id);
                }
                Some(_) => pdf_edit::start(ui),
                None => {}
            }
        }
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Called on the interface thread when a page has been drawn.
fn rendered(generation: u64, page: usize, width: u32, pixels: SharedPixelBuffer<Rgba8Pixel>) {
    with_state(|s| {
        if generation != s.generation || s.asked.get(page) != Some(&width) {
            return;
        }
        if let Some(mut item) = s.pages.row_data(page) {
            item.image = Image::from_rgba8(pixels);
            item.loaded = true;
            s.pages.set_row_data(page, item);
        }
    });
}

/// Logical width every page is shown at, for the current window and zoom.
fn page_width(ui: &AppWindow, zoom_level: f32) -> f32 {
    let view = ui.get_view_width();
    let view = if view > 1.0 {
        view
    } else {
        ui.window().size().width as f32 / ui.window().scale_factor()
    };
    zoom::page_pixels(view - 2.0 * GAP, MAX_FIT, zoom_level) as f32
}

/// Sizes every page for the window width and zoom, then draws what shows.
fn relayout(ui: &AppWindow) {
    // A Word file or presentation lays its own pages out.
    if deck::is_open() {
        deck::show_again(ui);
        return;
    }
    if word::is_open() {
        return;
    }
    markdown::fit(ui);
    let zoom_level = with_state(|s| s.zoom);
    let width = page_width(ui, zoom_level);
    with_state(|s| {
        let items: Vec<PageItem> = s
            .sizes
            .iter()
            .enumerate()
            .map(|(i, &(pw, ph))| {
                let old = s.pages.row_data(i);
                PageItem {
                    w: width,
                    h: width * ph / pw.max(1.0),
                    // Keep the old drawing until the sharper one arrives.
                    image: old.as_ref().map(|o| o.image.clone()).unwrap_or_default(),
                    loaded: old.is_some_and(|o| o.loaded),
                }
            })
            .collect();
        if s.pages.row_count() == items.len() {
            for (i, item) in items.into_iter().enumerate() {
                s.pages.set_row_data(i, item);
            }
        } else {
            s.pages.set_vec(items);
        }
        s.asked.iter_mut().for_each(|a| *a = 0);
    });
    ui.set_zoom_label(zoom::label(zoom_level).into());
    refresh_view(ui);
}

/// Top of each page, in logical pixels from the top of the list.
fn page_tops(pages: &VecModel<PageItem>) -> Vec<f32> {
    let mut y = 0.0;
    pages
        .iter()
        .map(|p| {
            let top = y;
            y += p.h + GAP;
            top
        })
        .collect()
}

/// Works out the current page, asks for the pages that show and drops far
/// ones to keep memory low.
fn refresh_view(ui: &AppWindow) {
    let scale = ui.window().scale_factor();
    let view_height = ui.window().size().height as f32 / scale;
    with_state(|s| {
        let count = s.pages.row_count();
        if count == 0 {
            return;
        }
        let tops = page_tops(&s.pages);
        let first = tops.partition_point(|&t| t <= s.scroll).saturating_sub(1);
        let last = tops
            .partition_point(|&t| t < s.scroll + view_height)
            .saturating_sub(1)
            .max(first);
        // The current page is the one under the middle of the window.
        let middle = s.scroll + view_height / 2.0;
        s.current = tops.partition_point(|&t| t <= middle).saturating_sub(1);

        // With the thumbnails showing, draw the pages around them too.
        let ahead = if s.bars.visible(Edge::Start) {
            KEEP
        } else {
            AHEAD
        };
        let from = first.saturating_sub(ahead);
        let to = (last + ahead).min(count - 1);
        // Ask for the nearest pages last: the PDF thread draws newest first.
        let mut wanted: Vec<usize> = (from..=to).collect();
        wanted.sort_by_key(|&p| std::cmp::Reverse(p.abs_diff(s.current)));
        // Letters are read after the drawing, nearest page first.
        let mut near = wanted.clone();
        near.reverse();
        for page in s.reading.missing(&near) {
            let _ = s.jobs.send(Job::Read {
                generation: s.generation,
                page,
            });
        }
        s.reading.keep_near(s.current);
        for page in wanted {
            let item = s.pages.row_data(page).expect("page in range");
            let px = (item.w * scale).round() as u32;
            if s.asked[page] != px {
                s.asked[page] = px;
                let _ = s.jobs.send(Job::Render {
                    generation: s.generation,
                    page,
                    width: px,
                });
            }
        }
        for page in 0..count {
            if page.abs_diff(s.current) > KEEP && s.asked[page] != 0 {
                s.asked[page] = 0;
                if let Some(mut item) = s.pages.row_data(page) {
                    item.image = Image::default();
                    item.loaded = false;
                    s.pages.set_row_data(page, item);
                }
            }
        }
    });
    update_page_label(ui);
    pdf_edit::moved(ui);
}

fn update_page_label(ui: &AppWindow) {
    let (current, count, picture) = with_state(|s| {
        (
            s.current,
            s.sizes.len(),
            s.picture.get(s.current).copied().unwrap_or(false),
        )
    });
    ui.global::<ui::OcrBridge>().set_picture_page(picture);
    if count == 0 {
        ui.set_page_label(SharedString::new());
        return;
    }
    let text = match language() {
        Language::English => format!("Page {} of {}", current + 1, count),
        Language::Arabic => format!("صفحة {} من {}", current + 1, count),
    };
    ui.set_page_label(text.into());
    ui.set_current_page(current as i32);
}

fn go_to(ui: &AppWindow, page: usize) {
    let top = with_state(|s| page_tops(&s.pages).get(page).copied());
    if let Some(top) = top {
        ui.set_scroll_y(-top);
        with_state(|s| s.scroll = top);
        refresh_view(ui);
    }
}

fn set_zoom(ui: &AppWindow, step: impl Fn(f32) -> f32) {
    if word::is_open() {
        word::set_zoom(ui, step);
        return;
    }
    if deck::is_open() {
        deck::set_zoom(ui, step);
        return;
    }
    if sheet::is_open() {
        sheet::set_zoom(ui, step);
        return;
    }
    // What is in the middle of the view stays there.
    let (x, y) = (ui.get_view_width() / 2.0, ui.get_view_height() / 2.0);
    zoom_at(ui, x, y, step);
}

/// Zooms the pages in view and keeps the point `(x, y)` of the view, under
/// the mouse or between two fingers, where it is.
fn zoom_at(ui: &AppWindow, x: f32, y: f32, step: impl Fn(f32) -> f32) {
    reader::hold_place(ui, x, y, |ui| {
        with_state(|s| s.zoom = zoom::clamp(step(s.zoom)));
        relayout(ui);
    });
}

/// The PDF thread: owns the open document, opens files and draws pages,
/// newest request first, dropping requests for files no longer open.
fn pdf_thread(inbox: Receiver<Job>, ui: slint::Weak<AppWindow>) {
    let mut doc: Option<hc_pdf::Document> = None;
    let mut desk = pdf_edit::draw::Desk::default();
    let mut generation = 0;
    let mut queue: Vec<(usize, u32)> = Vec::new();
    // Pages whose letters are wanted, text to copy, and what is being found:
    // the search, its text and the next page (from 1).
    let mut unread = std::collections::VecDeque::new();
    let mut copies = Vec::new();
    let mut finding: Option<(u64, String, usize)> = None;
    loop {
        // Take everything waiting; block only when there is nothing to do.
        let mut jobs = Vec::new();
        if queue.is_empty() && unread.is_empty() && copies.is_empty() && finding.is_none() {
            match inbox.recv() {
                Ok(job) => jobs.push(job),
                Err(_) => return,
            }
        }
        loop {
            match inbox.try_recv() {
                Ok(job) => jobs.push(job),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let mut asks = Vec::new();
        for job in jobs {
            match job {
                Job::Edit { generation: g, ask } => {
                    if g == generation {
                        asks.push(ask);
                    }
                }
                Job::Wait(done) => {
                    let _ = done.send(());
                }
                Job::Open {
                    generation: g,
                    path,
                    password,
                    refresh,
                } => {
                    generation = g;
                    asks.clear();
                    desk.clear();
                    queue.clear();
                    unread.clear();
                    copies.clear();
                    finding = None;
                    doc = None;
                    let file = match &password {
                        Some(p) => hc_pdf::Document::open_with_password(&path, p),
                        None => hc_pdf::Document::open(&path),
                    };
                    let result = file.map_err(|e| e.to_string()).and_then(|d| {
                        let sizes = (1..=d.page_count())
                            .map(|p| d.page_size(p).map(|s| (s.width, s.height)))
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|e| e.to_string())?;
                        doc = Some(d);
                        Ok(Opened {
                            sizes,
                            refresh,
                            headings: Vec::new(),
                        })
                    });
                    let _ = ui.upgrade_in_event_loop(move |ui| opened(&ui, g, result));
                }
                Job::Typeset {
                    generation: g,
                    text,
                    base,
                    narrow,
                    refresh,
                } => {
                    generation = g;
                    queue.clear();
                    unread.clear();
                    copies.clear();
                    finding = None;
                    let laid = match narrow {
                        Some(width) => {
                            hc_office::convert::markdown_to_screen(&text, base.as_deref(), width)
                        }
                        None => hc_office::convert::markdown_to_pdf(&text, base.as_deref()),
                    }
                    .map_err(|e| e.to_string());
                    let result = laid.and_then(|d| {
                        let sizes = (1..=d.page_count())
                            .map(|p| d.page_size(p).map(|s| (s.width, s.height)))
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|e| e.to_string())?;
                        let headings = d.headings().to_vec();
                        doc = Some(d);
                        Ok(Opened {
                            sizes,
                            refresh,
                            headings,
                        })
                    });
                    let _ = ui.upgrade_in_event_loop(move |ui| opened(&ui, g, result));
                }
                Job::Render {
                    generation: g,
                    page,
                    width,
                } => {
                    if g == generation {
                        queue.retain(|&(p, _)| p != page);
                        queue.push((page, width));
                    }
                }
                Job::Read {
                    generation: g,
                    page,
                } => {
                    if g == generation {
                        unread.push_back(page);
                    }
                }
                Job::Copy {
                    generation: g,
                    from,
                    to,
                } => {
                    if g == generation {
                        copies.push((from, to));
                    }
                }
                Job::Find {
                    generation: g,
                    search,
                    what,
                } => {
                    if g == generation {
                        finding = (!what.trim().is_empty()).then_some((search, what, 1));
                    }
                }
            }
        }
        if !asks.is_empty() {
            let g = generation;
            desk.work(asks, doc.as_ref(), |told| {
                let _ = ui.upgrade_in_event_loop(move |ui| pdf_edit::told(&ui, g, told));
            });
        }
        let Some(d) = doc.as_ref() else {
            queue.clear();
            unread.clear();
            copies.clear();
            finding = None;
            continue;
        };
        // Drawing comes first, then what the person waits for, one page at a
        // time, so that scrolling stays quick while a long file is searched.
        let Some((page, width)) = queue.pop() else {
            if let Some((from, to)) = copies.pop() {
                let text = reader::text_between(d, from, to);
                let _ = ui.upgrade_in_event_loop(move |ui| reader::copied(&ui, &text));
            } else if let Some(page) = unread.pop_front() {
                let g = generation;
                let read = reader::PageRead {
                    letters: d.letters(page + 1).unwrap_or_default(),
                    links: d.links(page + 1).unwrap_or_default(),
                    scan: d.is_scan(page + 1).unwrap_or(false),
                };
                let _ = ui.upgrade_in_event_loop(move |ui| reader::page_read(&ui, g, page, read));
            } else if let Some((search, what, mut page)) = finding.take() {
                let began = std::time::Instant::now();
                let mut more = Vec::new();
                while page <= d.page_count() && began.elapsed().as_millis() < 60 {
                    more.extend(d.find(page, &what).unwrap_or_default());
                    page += 1;
                }
                let done = page > d.page_count();
                if !done {
                    finding = Some((search, what, page));
                }
                if done || !more.is_empty() {
                    let _ =
                        ui.upgrade_in_event_loop(move |ui| reader::found(&ui, search, more, done));
                }
            }
            continue;
        };
        let drawn = desk.render(page, width);
        match drawn.unwrap_or_else(|| d.render(page + 1, width)) {
            Ok(bitmap) => {
                let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &bitmap.rgba,
                    bitmap.width,
                    bitmap.height,
                );
                let g = generation;
                let _ = ui.upgrade_in_event_loop(move |_| rendered(g, page, width, pixels));
            }
            Err(e) => eprintln!("page {}: {e}", page + 1),
        }
    }
}
