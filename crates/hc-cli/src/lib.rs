//! The commands of `hc`, the Hypercube command line.
//!
//! Every tool in the app is also a command here (`hc pdf merge`, `hc ocr`,
//! ...), so each feature can be tested and run in batches without the
//! interface.
//!
//! They are a library because two programs run them. `hc`, built here, holds
//! everything itself and is for development. In a download the engines would
//! then be there twice, in the app and in `hc`; so the app runs these
//! commands too, and the `hc` beside it (`hc-start`) only passes them on.

use std::path::Path;
use std::process::ExitCode;

use hc_core::ComponentInfo;

mod all_tools;
mod clean_tools;
mod comment_tools;
mod edit_tools;
mod excel_tools;
mod font_tools;
mod form_tools;
mod language_tools;
mod legacy_tools;
mod licence_tools;
mod markup_tools;
mod mcp_tools;
mod md_tools;
mod new_tools;
mod ocr_tools;
mod office_tools;
mod page_tools;
mod pdf_edit_tools;
mod placed_tools;
mod recover_tools;
mod scan_tools;
mod settings_tools;
mod sheet_tools;
mod sign_tools;
mod slide_tools;
mod structure_tools;
mod word_tools;

const HELP: &str = "\
hc - Hypercube command line

Usage:
  hc doctor      Show this build and the state of each component
  hc pdf info FILE
                 Pages, page sizes and title of a PDF
  hc pdf render FILE PAGE OUT.png [--width N]
                 Draw one page (counted from 1) to a PNG, N pixels wide (default 1200)
  hc pdf print FILE
                 Print through the system's print dialog (Windows for now)
  hc update      Ask GitHub for the latest release and say if it is newer
                 (the app does this each time it opens, unless switched off
                 in its Settings menu)
  hc update download [FOLDER]
                 Download the latest release's file for this system and check it
  hc update install [FILE.msi]
                 Download a newer version, or take one already downloaded, and
                 install it (Windows, where the installer put Hypercube)
  hc recover     Files that were not saved when the app stopped:
                 hc recover [save N OUT | delete N|all]
  hc settings    Show the app's settings: look, language, update check
                 and what may reach outside the app
  hc settings NAME [VALUE]
                 Show or change one: theme system|light|dark, language
                 system|en|ar, dates system|day-first|month-first (what 3/4
                 means), name YOUR-NAME (on comments and changes in Office
                 files), updates on|off, zotero on|off, languages on|off
                 (dictionaries, fonts), outside on|off (other programs
                 may change the open file); close the app first
  hc clean recent
                 Empty the list of recent files; the files stay
  hc clean temporary
                 Delete what the app left in temporary folders: scans, copies
                 for printing, downloaded updates
  hc licences [NAME]
                 The licences of everything inside Hypercube, and the limits
                 on using the OCR models at work
  hc --version   Print the version
  hc --help      Print this help
";

/// `hc pdf print FILE`: the system's print dialog, then the pages.
fn print(file: &str) -> Result<String, String> {
    use hc_platform::print::{Printed, available};
    if !available() {
        return Err(
            "Hypercube cannot print on this system yet; save as PDF and print it elsewhere\n"
                .into(),
        );
    }
    let doc = hc_pdf::Document::open(Path::new(file)).map_err(|e| format!("{file}: {e}\n"))?;
    let mut draw = |page: usize, width: u32| {
        let bmp = doc.render(page + 1, width).ok()?;
        image::RgbaImage::from_raw(bmp.width, bmp.height, bmp.rgba.clone())
            .map(|img| image::DynamicImage::ImageRgba8(img).to_rgb8())
    };
    match hc_platform::print::print(file, doc.page_count(), None, &mut draw) {
        Ok(Printed::Pages(n)) => Ok(format!(
            "sent {} to the printer\n",
            hc_ui::counted::english(n, "page", "pages")
        )),
        Ok(Printed::Cancelled) => Ok("not printed\n".into()),
        Err(e) => Err(format!("{e}\n")),
    }
}

/// `hc update`: the update check, as the app does it.
fn update() -> Result<String, String> {
    use hc_platform::update;
    let this = update::current();
    match update::latest() {
        Ok(Some(r)) if update::is_newer(&r.version, this) => Ok(format!(
            "version {} is out (this is {this}): {}\n",
            r.version, r.page
        )),
        Ok(Some(r)) => Ok(format!(
            "this is {this}, the latest release is {}: up to date\n",
            r.version
        )),
        Ok(None) => Ok(format!(
            "this is {this}; {} has no release yet\n",
            update::repository()
        )),
        Err(e) => Err(format!("{e}\n")),
    }
}

/// Downloads a release's file for this system, saying how far it is.
fn fetch_update(
    release: &hc_platform::update::Release,
    folder: &Path,
) -> Result<std::path::PathBuf, String> {
    let file = release.file_for_this_system().ok_or_else(|| {
        format!(
            "version {} has no file for this system yet: {}\n",
            release.version, release.page
        )
    })?;
    let mut tenth = 0;
    hc_platform::update::download(file, folder, &mut |done| {
        let now = done * 10 / file.size.max(1);
        if now > tenth {
            tenth = now;
            eprintln!("{}: {}%", file.name, now * 10);
        }
        true
    })
    .map_err(|e| format!("{e}\n"))
}

/// `hc update download`: the latest release's file, newer or not.
fn update_download(folder: &Path) -> Result<String, String> {
    let release = hc_platform::update::latest()
        .map_err(|e| format!("{e}\n"))?
        .ok_or("there is no release yet\n")?;
    let path = fetch_update(&release, folder)?;
    Ok(format!("downloaded and checked: {}\n", path.display()))
}

/// `hc update install`: what the app's Update button does.
fn update_install(file: Option<&Path>) -> Result<String, String> {
    use hc_platform::update;
    let folder = std::env::temp_dir().join("Hypercube").join("updates");
    if let Some(file) = file {
        if !file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("msi"))
            || !file.is_file()
        {
            return Err(format!("{} is not an .msi file\n", file.display()));
        }
        if !update::can_install() {
            return Err("this copy was not put here by the installer\n".into());
        }
        let sum = update::checksum(file).map_err(|e| format!("{e}\n"))?;
        update::start_install(file, &sum, &folder, None).map_err(|e| format!("{e}\n"))?;
        return Ok("installing: Windows asks you to allow it\n".into());
    }
    let Some(release) = update::newer().map_err(|e| format!("{e}\n"))? else {
        return Ok(format!("this is {}: up to date\n", update::current()));
    };
    if !update::can_install() {
        return Err(format!(
            "this copy was not put here by the installer; version {} is at {}\n",
            release.version, release.page
        ));
    }
    let path = fetch_update(&release, &folder)?;
    // checked against GitHub's list while it was downloaded
    let sum = release
        .file_for_this_system()
        .map(|f| f.sha256.clone())
        .unwrap_or_default();
    update::start_install(&path, &sum, &folder, None).map_err(|e| format!("{e}\n"))?;
    Ok(format!(
        "installing version {}: Windows asks you to allow it\n",
        release.version
    ))
}

fn components() -> Vec<ComponentInfo> {
    vec![
        hc_core::info(),
        hc_pdf::info(),
        hc_ocr::info(),
        hc_imaging::info(),
        hc_office::info(),
        hc_ui::info(),
        hc_platform::info(),
    ]
}

/// "1 page", "3 pages".
pub(crate) fn many(n: usize, one: &str) -> String {
    hc_ui::counted::english(n, one, &format!("{one}s"))
}

fn doctor() -> String {
    let mut out = format!(
        "Hypercube {} on {} ({})\n\n",
        hc_core::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    out.push_str(&format!(
        "{:<12} {:<8} {}\n",
        "component", "state", "purpose"
    ));
    for c in components() {
        out.push_str(&format!(
            "{:<12} {:<8} {}\n",
            c.name,
            c.readiness.to_string(),
            c.purpose
        ));
    }
    let works = |ok: Result<(), String>| ok.map_or_else(|e| e, |()| "works".into());
    out.push_str(&format!(
        "\nPDF engine   {}\nOCR models   {}\n",
        works(hc_pdf::check().map_err(|e| e.to_string())),
        works(ocr_tools::check().map_err(|e| e.trim_end().to_string())),
    ));
    out
}

/// What a file's owner asked for and this command goes past, if anything.
fn owner_asked(args: &[String]) -> Option<String> {
    let [cmd, file, rest @ ..] = args else {
        return None;
    };
    let takes = match cmd.as_str() {
        "text" | "images" => "copied",
        "info" | "blocks" | "render" | "print" | "find" | "links" | "to-images" | "unlock"
        | "merge" | "from-images" => return None,
        // with no OUT these only show something
        _ if rest.is_empty() => return None,
        _ => "changed",
    };
    let limits = hc_pdf::secure::limits(&std::fs::read(file).ok()?);
    let asked = if takes == "copied" {
        limits.no_copy
    } else {
        limits.no_edit
    };
    asked.then(|| {
        format!(
            "note: the owner of {file} asks that it not be {takes}; \
             make sure you are allowed to\n"
        )
    })
}

fn pdf(args: &[String]) -> Result<String, String> {
    if let Some(note) = owner_asked(args) {
        eprint!("{note}");
    }
    let open = |file: &String| {
        hc_pdf::Document::open(Path::new(file)).map_err(|e| format!("{file}: {e}\n"))
    };
    match args {
        [cmd, file] if cmd == "info" => {
            let doc = open(file)?;
            let mut out = format!("file   {file}\npages  {}\n", doc.page_count());
            if let Some(title) = doc.title() {
                out.push_str(&format!("title  {title}\n"));
            }
            for page in 1..=doc.page_count() {
                let size = doc.page_size(page).map_err(|e| e.to_string())?;
                out.push_str(&format!(
                    "page {page:<4} {:.0} x {:.0} pt ({:.0} x {:.0} mm)\n",
                    size.width,
                    size.height,
                    size.width * 25.4 / 72.0,
                    size.height * 25.4 / 72.0
                ));
            }
            Ok(out)
        }
        [cmd, file] if cmd == "print" => print(file),
        [cmd, file, page, out, rest @ ..] if cmd == "render" => {
            let page: usize = page
                .parse()
                .map_err(|_| format!("`{page}` is not a page number\n"))?;
            let width = match rest {
                [] => 1200,
                [flag, n] if flag == "--width" => n
                    .parse()
                    .map_err(|_| format!("`{n}` is not a width in pixels\n"))?,
                _ => {
                    return Err(format!(
                        "unexpected arguments: {}\n\n{HELP}",
                        rest.join(" ")
                    ));
                }
            };
            let doc = open(file)?;
            let bmp = doc.render(page, width).map_err(|e| format!("{e}\n"))?;
            bmp.save_png(Path::new(out)).map_err(|e| format!("{e}\n"))?;
            Ok(format!("wrote {out} ({} x {} px)\n", bmp.width, bmp.height))
        }
        _ => page_tools::run(args)
            .or_else(|| edit_tools::run(args))
            .or_else(|| structure_tools::run(args))
            // Before the drawn signature, which has the same name.
            .or_else(|| sign_tools::run(args))
            .or_else(|| markup_tools::run(args))
            .or_else(|| form_tools::run(args))

            .unwrap_or_else(|| {
                Err(format!(
                    "usage: hc pdf info FILE | hc pdf render FILE PAGE OUT.png [--width N]\n\n{HELP}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
                    page_tools::HELP,
                    edit_tools::HELP,
                    structure_tools::HELP,
                    markup_tools::HELP,
                    form_tools::HELP,
            sign_tools::HELP,
                    sign_tools::HELP
                ))
            }),
    }
}

fn run(args: &[String]) -> Result<String, String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => Ok(format!(
            "{HELP}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            new_tools::HELP,
            page_tools::HELP,
            edit_tools::HELP,
            pdf_edit_tools::HELP,
            comment_tools::HELP,
            placed_tools::HELP,
            structure_tools::HELP,
            markup_tools::HELP,
            form_tools::HELP,
            sign_tools::HELP,
            md_tools::HELP,
            office_tools::HELP,
            word_tools::HELP,
            excel_tools::HELP,
            sheet_tools::HELP,
            slide_tools::HELP,
            all_tools::HELP,
            legacy_tools::HELP,
            ocr_tools::HELP,
            scan_tools::HELP,
            language_tools::HELP,
            font_tools::HELP,
            mcp_tools::HELP
        )),
        Some("-V" | "--version") => Ok(format!("hc {}\n", hc_core::VERSION)),
        Some("doctor") => Ok(doctor()),
        Some("update") => match &args[1..] {
            [] => update(),
            [what] if what == "download" => update_download(Path::new(".")),
            [what, folder] if what == "download" => update_download(Path::new(folder)),
            [what] if what == "install" => update_install(None),
            [what, file] if what == "install" => update_install(Some(Path::new(file))),
            _ => Err("usage: hc update [download [FOLDER] | install [FILE.msi]]\n".into()),
        },
        Some("licences" | "licenses") => licence_tools::run(&args[1..]),
        Some("recover") => recover_tools::run(&args[1..]),
        Some("settings") => settings_tools::run(&args[1..]),
        Some("clean") => clean_tools::run(&args[1..]),
        Some("pdf") => pdf(&args[1..]),
        Some("edit") => {
            if let Some(note) = owner_asked(&args[1..]) {
                eprint!("{note}");
            }
            pdf_edit_tools::run(&args[1..])
        }
        Some("comment") => {
            if let Some(note) = owner_asked(&args[1..]) {
                eprint!("{note}");
            }
            comment_tools::run(&args[1..])
        }
        Some(what @ ("link" | "header" | "bates" | "background")) => {
            if let Some(note) = owner_asked(&args[1..]) {
                eprint!("{note}");
            }
            match hc_pdf::furniture::Kind::from_name(what) {
                Some(kind) => placed_tools::standing(kind, &args[1..]),
                None => placed_tools::link(&args[1..]),
            }
        }
        Some("md") => md_tools::run(&args[1..]),
        Some("new") => new_tools::run(&args[1..]),
        Some("ocr") => ocr_tools::run(&args[1..]),
        Some("mcp") => mcp_tools::run(&args[1..]),
        Some("languages") => language_tools::run(&args[1..]),
        Some("fonts") => font_tools::run(&args[1..]),
        Some("scan") => scan_tools::run(&args[1..]),
        Some("office") => office_tools::run(&args[1..]),
        Some("convert") => office_tools::convert(&args[1..])
            .or_else(|| md_tools::convert(&args[1..]))
            .or_else(|| structure_tools::convert(&args[1..]))
            .unwrap_or_else(|| {
                Err(format!(
                    "usage: hc convert IN.pdf OUT.txt|OUT.md|OUT.docx|OUT.xlsx, IN.md OUT.html|OUT.pdf|OUT.docx, IN.docx OUT.pdf|OUT.txt|OUT.md, IN.xlsx|IN.csv OUT.pdf|OUT.txt|OUT.csv|OUT.xlsx, IN.pptx OUT.pdf|OUT.txt, or IN.doc|IN.rtf|IN.odt|IN.txt|IN.xls|IN.ods|IN.ppt (see hc office)\n\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
                    structure_tools::HELP,
                    md_tools::HELP,
                    office_tools::HELP,
            word_tools::HELP,
            excel_tools::HELP,
                    sheet_tools::HELP,
                    slide_tools::HELP
                ))
            }),
        Some(other) => Err(format!("unknown command `{other}`\n\n{HELP}")),
    }
}

/// A warning line when some letters of a document show as an empty box.
pub(crate) fn missing_note(doc: &hc_pdf::Document) -> String {
    let missing = doc.missing_letters();
    if missing.is_empty() {
        return String::new();
    }
    let letters: Vec<String> = missing
        .iter()
        .map(|&c| format!("{c} (U+{:04X})", c as u32))
        .collect();
    format!(
        "warning: no font here can write {}; each shows as an empty box\n",
        letters.join(", ")
    )
}

/// Says how far a slow command is, to a person at a terminal (Ctrl+C stops
/// it).
fn tell() -> impl Fn(hc_core::Progress) -> bool {
    use std::io::IsTerminal;
    let person = std::io::stderr().is_terminal();
    let began = std::time::Instant::now();
    let told = std::cell::Cell::new(began);
    move |p| {
        if person
            && let Some(total @ 2..) = p.total
            && began.elapsed().as_secs() >= 1
            && told.get().elapsed().as_millis() > 200
        {
            told.set(std::time::Instant::now());
            eprint!("\r{} of {total}   \r", p.done + 1);
        }
        true
    }
}

/// Runs `hc` with `args` (without the program's own name).
pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    // started only to put a downloaded update in place
    if let Some(code) = hc_platform::update::finish_if_asked() {
        return code;
    }
    // before any thread starts: keeps ONNX Runtime from reporting usage
    hc_ocr::offline();
    let settings = dirs::config_dir()
        .map(|dir| hc_ui::settings::Settings::load(&hc_ui::settings::file_in(&dir)))
        .unwrap_or_default();
    hc_office::book::set_month_first(
        (settings.month_first).unwrap_or_else(hc_platform::region::month_first),
    );
    hc_office::author::set(&settings.name);
    if let Some(dir) = language_tools::folder() {
        hc_office::languages::use_folder(&dir);
    }
    if let Some(app) = language_tools::app_folder() {
        hc_office::fonts::use_folder(&hc_ui::settings::fonts_folder(&app));
    }
    let args: Vec<String> = args.collect();
    match hc_core::job::watched(tell(), || run(&args)) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprint!("{text}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    #[cfg(not(windows))]
    fn printing_says_where_it_works() {
        assert_eq!(
            run(&args(&["pdf", "print", "x.pdf"])).unwrap_err(),
            "Hypercube cannot print on this system yet; save as PDF and print it elsewhere\n"
        );
    }

    #[test]
    fn doctor_lists_every_component_once() {
        let report = run(&args(&["doctor"])).unwrap();
        for c in components() {
            assert_eq!(
                report.matches(&format!("{} ", c.name)).count(),
                1,
                "{}",
                c.name
            );
        }
    }

    #[test]
    fn version_matches_workspace() {
        assert_eq!(
            run(&args(&["--version"])).unwrap(),
            format!("hc {}\n", hc_core::VERSION)
        );
    }

    #[test]
    fn pdf_info_and_render_work_on_a_real_file() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("two pages.pdf");
        let a4 = hc_pdf::PageSize {
            width: 595.0,
            height: 842.0,
        };
        let doc = hc_pdf::Document::blank(&[a4, a4]).unwrap();
        std::fs::write(&pdf, doc.to_bytes().unwrap()).unwrap();
        let file = pdf.to_string_lossy().to_string();

        let info = run(&args(&["pdf", "info", &file])).unwrap();
        assert!(info.contains("pages  2"), "{info}");
        assert!(info.contains("595 x 842 pt (210 x 297 mm)"), "{info}");

        let png = dir.join("p2.png").to_string_lossy().to_string();
        let msg = run(&args(&[
            "pdf", "render", &file, "2", &png, "--width", "200",
        ]))
        .unwrap();
        assert!(msg.contains("200 x 283 px"), "{msg}");
        assert!(std::fs::metadata(&png).unwrap().len() > 0);

        assert!(run(&args(&["pdf", "render", &file, "3", &png])).is_err());
        assert!(run(&args(&["pdf", "render", &file, "x", &png])).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pdf_without_arguments_shows_usage() {
        assert!(
            run(&args(&["pdf"]))
                .unwrap_err()
                .starts_with("usage: hc pdf")
        );
    }

    #[test]
    fn unknown_command_is_an_error() {
        assert!(run(&args(&["frobnicate"])).is_err());
    }

    #[test]
    fn update_check_is_offline_off_windows() {
        // Tests never reach the network: off Windows the check says it is
        // not there; on Windows only the help is checked.
        if cfg!(windows) {
            assert!(run(&args(&["--help"])).unwrap().contains("hc update"));
        } else {
            for command in [
                &["update"][..],
                &["update", "download"],
                &["update", "install"],
            ] {
                let e = run(&args(command)).unwrap_err();
                assert!(e.contains("not available on this system"), "{e}");
            }
        }
        assert!(run(&args(&["update", "now"])).is_err());
        let e = run(&args(&["update", "install", "missing.msi"])).unwrap_err();
        assert!(e.contains("not an .msi file"), "{e}");
    }
}
