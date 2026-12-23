//! Runs a page tool from its sheet's values, off the interface thread.
//! The work itself is in `hc-pdf`; this only reads the sheet and names the
//! output (always a new file next to the original).

use std::path::{Path, PathBuf};

use hc_pdf::Document;
use hc_pdf::edit::{NumberFormat, Numbering, Position, Watermark};
use hc_pdf::extract::repair;
use hc_pdf::markup::compare;
use hc_pdf::pages::{Margins, Paper};
use hc_pdf::ranges::{self, Sort};
use hc_pdf::secure;
use hc_pdf::structure::{
    Layout, Panel, Strength, ViewerPrefs, compress, parse_bookmarks, set_bookmarks,
    set_viewer_prefs,
};
use hc_ui::Language;
use hc_ui::form::{copy_path, copy_path_as, suffix};

/// The values on a tool's sheet.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The page list typed in.
    pub pages: String,
    /// 0: 90° clockwise, 1: 180°, 2: 90° counterclockwise.
    pub degrees: usize,
    /// 0: reverse, 1: odd then even, 2: interleave.
    pub sort: usize,
    /// Index into 2, 4, 6, 9, 16.
    pub per_sheet: usize,
    /// Index into A4, A3, A5, Letter, Legal.
    pub paper: usize,
    /// "top, right, bottom, left" in mm.
    pub margins: String,
    /// 0: every page, 1: every N pages, 2: page lists.
    pub split_mode: usize,
    /// N, or the page lists separated by ";".
    pub split_text: String,
    /// Watermark text.
    pub text: String,
    /// Open password (protect) or the file's password (unlock).
    pub password: String,
    /// Owner password (protect), may be empty.
    pub owner_password: String,
    /// Allow printing (protect).
    pub allow_print: bool,
    /// Allow copying (protect).
    pub allow_copy: bool,
    /// Index into the page number places (bottom middle, bottom right,
    /// bottom left, top middle, top right, top left).
    pub position: usize,
    /// 0: "3", 1: "3 / 12", 2: "- 3 -".
    pub number_style: usize,
    /// Title, author, subject, keywords.
    pub meta: [String; 4],
    /// 0: picture's own size, 1: A4, 2: Letter.
    pub picture_paper: usize,
    /// 0: 72, 1: 150, 2: 300 dots per inch.
    pub dpi: usize,
    /// 0: PNG, 1: JPEG.
    pub image_format: usize,
    /// The bookmark list as text (see `hc_pdf::structure::parse_bookmarks`).
    pub bookmarks: String,
    /// Page to open on; empty for the viewer's default.
    pub open_page: String,
    /// 0: viewer default, then `Layout::ALL` in order.
    pub layout: usize,
    /// 0: viewer default, then `Panel::ALL` in order.
    pub panel: usize,
    /// Size the window to the page.
    pub fit_window: bool,
    /// Hide the viewer's toolbar and menu bar.
    pub hide_bars: bool,
    /// Show the document title in the title bar.
    pub show_title: bool,
    /// Pages read right to left.
    pub right_to_left: bool,
    /// Index into `Strength::ALL`.
    pub strength: usize,
    /// 0: plain text, 1: Markdown.
    pub text_format: usize,
    /// The stamp (overlay) or the second file (compare).
    pub other: Option<PathBuf>,
    /// Overlay underneath the pages instead of on top.
    pub under: bool,
    /// Form fields to fill: (full name, value), changed ones only.
    pub values: Vec<(String, String)>,
}

/// Fills the viewer-preference values of `o` from what a file has stored.
pub fn read_prefs(p: &ViewerPrefs, o: &mut Options) {
    o.open_page = p.open_page.map(|n| n.to_string()).unwrap_or_default();
    o.layout = p
        .layout
        .and_then(|l| Layout::ALL.iter().position(|&x| x == l))
        .map_or(0, |i| i + 1);
    o.panel = p
        .panel
        .and_then(|m| Panel::ALL.iter().position(|&x| x == m))
        .map_or(0, |i| i + 1);
    o.fit_window = p.fit_window;
    o.hide_bars = p.hide_toolbar || p.hide_menubar;
    o.show_title = p.show_title;
    o.right_to_left = p.right_to_left;
}

fn prefs(o: &Options) -> Result<ViewerPrefs, String> {
    let open_page = match o.open_page.trim() {
        "" => None,
        t => {
            let western: String = t
                .chars()
                .map(|c| match c {
                    '\u{0660}'..='\u{0669}' => char::from(b'0' + (c as u32 - 0x0660) as u8),
                    '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (c as u32 - 0x06F0) as u8),
                    _ => c,
                })
                .collect();
            Some(
                western
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("the page to open on should be a number")?,
            )
        }
    };
    Ok(ViewerPrefs {
        open_page,
        layout: o
            .layout
            .checked_sub(1)
            .and_then(|i| Layout::ALL.get(i).copied()),
        panel: o
            .panel
            .checked_sub(1)
            .and_then(|i| Panel::ALL.get(i).copied()),
        fit_window: o.fit_window,
        center_window: o.fit_window,
        hide_toolbar: o.hide_bars,
        hide_menubar: o.hide_bars,
        show_title: o.show_title,
        right_to_left: o.right_to_left,
    })
}

const PAPERS: [Paper; 5] = [Paper::A4, Paper::A3, Paper::A5, Paper::Letter, Paper::Legal];
const PER_SHEET: [u8; 5] = [2, 4, 6, 9, 16];

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn page_list(text: &str, count: usize, empty_means_all: bool) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() && empty_means_all {
        return Ok((1..=count).collect());
    }
    ranges::parse(text, count)
}

fn margins(text: &str) -> Result<Margins, String> {
    let v: Vec<f32> = text
        .split([',', '،', ' '])
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| "margins should be four numbers in mm".to_string())?;
    let pt = |mm: f32| mm * 72.0 / 25.4;
    match v[..] {
        [t, r, b, l] => Ok(Margins {
            top: pt(t),
            right: pt(r),
            bottom: pt(b),
            left: pt(l),
        }),
        [all] => Ok(Margins {
            top: pt(all),
            right: pt(all),
            bottom: pt(all),
            left: pt(all),
        }),
        _ => Err("margins should be four numbers in mm".into()),
    }
}

fn save(doc: &Document, source: &Path, tool: &str, lang: Language) -> Result<PathBuf, String> {
    let out = copy_path(source, suffix(tool, lang));
    doc.save(&out).map_err(err)?;
    Ok(out)
}

/// Runs `tool` on `source` (or on `files`, for merge) and returns the files
/// written.
#[cfg(test)]
pub fn run(
    tool: &str,
    source: Option<&Path>,
    files: &[PathBuf],
    o: &Options,
    lang: Language,
) -> Result<Vec<PathBuf>, String> {
    run_with_note(tool, source, files, o, lang).map(|(files, _)| files)
}

/// Like [`run`], also returning a line to show under the result (what
/// Compare found).
pub fn run_with_note(
    tool: &str,
    source: Option<&Path>,
    files: &[PathBuf],
    o: &Options,
    lang: Language,
) -> Result<(Vec<PathBuf>, Option<String>), String> {
    if tool == "compare" {
        let source = source.ok_or("open a PDF first")?;
        let other = o.other.as_deref().ok_or(match lang {
            Language::English => "choose the file to compare with",
            Language::Arabic => "اختر الملف الذي تريد المقارنة به",
        })?;
        let a = Document::open(source).map_err(err)?;
        let b = Document::open(other).map_err(|e| format!("{}: {e}", other.display()))?;
        let (sheets, found) = compare(&a, &b).map_err(err)?;
        let out = save(&sheets, source, tool, lang)?;
        let note = compare_note(&found, lang);
        return Ok((vec![out], Some(note)));
    }
    run_files(tool, source, files, o, lang).map(|f| (f, None))
}

/// What Compare found, in words: the pages, then the lines of text that
/// changed on them.
fn compare_note(found: &hc_pdf::markup::Comparison, lang: Language) -> String {
    const SHOWN: usize = 8;
    if found.changed.is_empty() && found.text.is_empty() {
        return match lang {
            Language::English => "No differences found.".into(),
            Language::Arabic => "لا توجد اختلافات.".into(),
        };
    }
    let pages: Vec<String> = found.changed.iter().map(usize::to_string).collect();
    let mut note = match lang {
        Language::English => format!("Pages that differ: {}", pages.join(", ")),
        Language::Arabic => format!("الصفحات المختلفة: {}", pages.join("، ")),
    };
    let lines: Vec<(usize, &String)> = found
        .text
        .iter()
        .flat_map(|(n, lines)| lines.iter().map(move |l| (*n, l)))
        .collect();
    for (n, line) in lines.iter().take(SHOWN) {
        note.push('\n');
        note.push_str(&match lang {
            Language::English => format!("Page {n}: {line}"),
            Language::Arabic => format!("صفحة {n}: {line}"),
        });
    }
    if lines.len() > SHOWN {
        note.push('\n');
        let more = lines.len() - SHOWN;
        note.push_str(&match lang {
            Language::English => format!("and {more} more changed lines"),
            Language::Arabic => format!("وسطور أخرى تغيّرت، عددها {more}"),
        });
    }
    note
}

fn run_files(
    tool: &str,
    source: Option<&Path>,
    files: &[PathBuf],
    o: &Options,
    lang: Language,
) -> Result<Vec<PathBuf>, String> {
    if tool == "images-to-pdf" {
        if files.is_empty() {
            return Err("add at least one picture".into());
        }
        let paper = match o.picture_paper {
            1 => Some(Paper::A4.size()),
            2 => Some(Paper::Letter.size()),
            _ => None,
        };
        let paths: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
        let margin = if paper.is_some() { 28.35 } else { 0.0 };
        let doc = Document::from_images(&paths, paper, margin).map_err(err)?;
        let out = copy_path_as(&files[0], suffix(tool, lang), Some("pdf"));
        doc.save(&out).map_err(err)?;
        return Ok(vec![out]);
    }
    if tool == "merge" {
        if files.len() < 2 {
            return Err("add at least two files to merge".into());
        }
        let docs = files
            .iter()
            .map(|f| Document::open(f).map_err(|e| format!("{}: {e}", f.display())))
            .collect::<Result<Vec<_>, _>>()?;
        let refs: Vec<&Document> = docs.iter().collect();
        let merged = Document::merge(&refs).map_err(err)?;
        return Ok(vec![save(&merged, &files[0], tool, lang)?]);
    }
    let source = source.ok_or("open a PDF first")?;
    // Tools that work on the file's bytes (passwords and information).
    let bytes_tool = |bytes: Vec<u8>| -> Result<Vec<PathBuf>, String> {
        let out = copy_path(source, suffix(tool, lang));
        hc_core::files::write(&out, bytes).map_err(err)?;
        Ok(vec![out])
    };
    match tool {
        "protect" => {
            let raw = std::fs::read(source).map_err(err)?;
            let allow = secure::Allow {
                print: o.allow_print,
                copy: o.allow_copy,
                edit: false,
            };
            return bytes_tool(
                secure::protect(&raw, &o.password, &o.owner_password, allow).map_err(err)?,
            );
        }
        "unlock" => {
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(secure::unlock(&raw, &o.password).map_err(err)?);
        }
        "metadata" => {
            let raw = std::fs::read(source).map_err(err)?;
            let fields: Vec<(&str, &str)> = ["Title", "Author", "Subject", "Keywords"]
                .into_iter()
                .zip(o.meta.iter().map(|v| v.trim()))
                .collect();
            return bytes_tool(secure::set_metadata(&raw, &fields).map_err(err)?);
        }
        "remove-metadata" => {
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(secure::clear_metadata(&raw).map_err(err)?);
        }
        "bookmarks" => {
            let raw = std::fs::read(source).map_err(err)?;
            let list = parse_bookmarks(&o.bookmarks)?;
            return bytes_tool(set_bookmarks(&raw, &list).map_err(err)?);
        }
        "fill-form" => {
            if o.values.is_empty() {
                return Err(match lang {
                    Language::English => "Change a field first.".into(),
                    Language::Arabic => "غيّر حقلًا أولًا.".into(),
                });
            }
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(hc_pdf::forms::fill(&raw, &o.values).map_err(err)?);
        }
        "viewer-prefs" => {
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(set_viewer_prefs(&raw, &prefs(o)?).map_err(err)?);
        }
        "compress" => {
            let raw = std::fs::read(source).map_err(err)?;
            let strength = Strength::ALL[o.strength.min(Strength::ALL.len() - 1)];
            let (bytes, report) = compress(&raw, strength).map_err(err)?;
            if report.after >= report.before {
                return Err(match lang {
                    Language::English => "The file is already as small as this level can make it.",
                    Language::Arabic => "الملف صغير بالفعل بقدر ما يسمح به هذا المستوى.",
                }
                .into());
            }
            return bytes_tool(bytes);
        }
        "repair" => {
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(repair(&raw).map_err(err)?);
        }
        "web-optimize" => {
            let raw = std::fs::read(source).map_err(err)?;
            return bytes_tool(hc_pdf::linearize::linearize(&raw).map_err(err)?);
        }
        _ => {}
    }
    let mut doc = Document::open(source).map_err(err)?;
    let count = doc.page_count();
    let result = match tool {
        "rotate" => {
            let pages = page_list(&o.pages, count, true)?;
            let degrees = [90, 180, -90][o.degrees.min(2)];
            doc.rotate(&pages, degrees).map_err(err)?;
            doc
        }
        "remove-pages" => doc
            .remove(&page_list(&o.pages, count, false)?)
            .map_err(err)?,
        "extract-pages" | "organize" => doc
            .select(&page_list(&o.pages, count, false)?)
            .map_err(err)?,
        "sort" => {
            let sort = [Sort::Reverse, Sort::OddThenEven, Sort::Interleave][o.sort.min(2)];
            doc.select(&sort.order(count)).map_err(err)?
        }
        "crop" => {
            let pages = page_list(&o.pages, count, true)?;
            doc.crop(&pages, margins(&o.margins)?).map_err(err)?;
            doc
        }
        "n-up" => doc
            .pages_per_sheet(PER_SHEET[o.per_sheet.min(4)], PAPERS[o.paper.min(4)].size())
            .map_err(err)?,
        "page-size" => doc.resize(PAPERS[o.paper.min(4)].size()).map_err(err)?,
        "page-numbers" => {
            let pages = page_list(&o.pages, count, true)?;
            let position = [
                Position::BottomCenter,
                Position::BottomRight,
                Position::BottomLeft,
                Position::TopCenter,
                Position::TopRight,
                Position::TopLeft,
            ][o.position.min(5)];
            let format = [
                NumberFormat::Plain,
                NumberFormat::OfTotal,
                NumberFormat::Dashes,
            ][o.number_style.min(2)];
            let n = Numbering {
                position,
                format,
                ..Numbering::default()
            };
            doc.number_pages(&pages, n).map_err(err)?;
            doc
        }
        "watermark" => {
            let pages = page_list(&o.pages, count, true)?;
            let mark = Watermark {
                text: o.text.trim().to_string(),
                ..Watermark::default()
            };
            doc.watermark(&pages, &mark).map_err(err)?;
            doc
        }
        "flatten" => {
            doc.flatten(&(1..=count).collect::<Vec<_>>()).map_err(err)?;
            doc
        }
        "pdf-to-images" => {
            let pages = page_list(&o.pages, count, true)?;
            let dpi = [72, 150, 300][o.dpi.min(2)];
            let ext = if o.image_format == 1 { "jpg" } else { "png" };
            let folder = copy_path_as(source, suffix(tool, lang), Some(""));
            std::fs::create_dir_all(&folder).map_err(err)?;
            let stem = source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            for page in pages {
                let out = folder.join(format!("{stem} ({page}).{ext}"));
                doc.page_to_image(page, dpi, &out).map_err(err)?;
            }
            return Ok(vec![folder]);
        }
        "overlay" => {
            let pages = page_list(&o.pages, count, true)?;
            let other = o.other.as_deref().ok_or(match lang {
                Language::English => "choose the PDF to lay over the pages",
                Language::Arabic => "اختر ملف PDF الذي سيوضع على الصفحات",
            })?;
            let stamp = Document::open(other).map_err(|e| format!("{}: {e}", other.display()))?;
            doc.overlay(&stamp, 1, &pages, o.under).map_err(err)?;
            doc
        }
        "extract-images" => {
            let pages = page_list(&o.pages, count, true)?;
            let folder = copy_path_as(source, suffix(tool, lang), Some(""));
            let stem = source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let written = doc.save_images(&pages, &folder, &stem).map_err(err)?;
            if written.is_empty() {
                std::fs::remove_dir(&folder).ok();
                return Err(match lang {
                    Language::English => "No pictures were found on these pages.",
                    Language::Arabic => "لم توجد صور في هذه الصفحات.",
                }
                .into());
            }
            return Ok(vec![folder]);
        }
        "from-pdf" => {
            let pages = page_list(&o.pages, count, true)?;
            let page_word = if lang == Language::Arabic {
                "صفحة"
            } else {
                "Page"
            };
            let (bytes, ext) = match o.text_format {
                1 => (doc.to_markdown(&pages).map_err(err)?.into_bytes(), "md"),
                2 => (
                    hc_office::convert::pdf_to_docx(&doc, &pages).map_err(err)?,
                    "docx",
                ),
                3 => (
                    hc_office::convert::pdf_to_xlsx(&doc, &pages, &|n| format!("{page_word} {n}"))
                        .map_err(err)?,
                    "xlsx",
                ),
                _ => (doc.text(&pages).map_err(err)?.into_bytes(), "txt"),
            };
            let out = copy_path_as(source, suffix(tool, lang), Some(ext));
            hc_core::files::write(&out, bytes).map_err(err)?;
            return Ok(vec![out]);
        }
        "split" => {
            let parts = match o.split_mode {
                0 => ranges::chunks(count, 1),
                1 => {
                    let n: usize =
                        o.split_text.trim().parse().map_err(|_| {
                            format!("\"{}\" is not a number of pages", o.split_text)
                        })?;
                    ranges::chunks(count, n)
                }
                _ => o
                    .split_text
                    .split(';')
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| ranges::parse(p, count))
                    .collect::<Result<_, _>>()?,
            };
            let mut written = Vec::new();
            for part in doc.split(&parts).map_err(err)? {
                written.push(save(&part, source, tool, lang)?);
            }
            return Ok(written);
        }
        other => return Err(format!("\"{other}\" is not in this build yet")),
    };
    Ok(vec![save(&result, source, tool, lang)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_pdf::PageSize;

    #[test]
    fn tools_write_copies_next_to_the_original() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-app-tools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("scan.pdf");
        let sizes = [100.0, 200.0, 300.0].map(|w| PageSize {
            width: w,
            height: 400.0,
        });
        Document::blank(&sizes).unwrap().save(&src).unwrap();
        let o = Options {
            pages: "3, 1".into(),
            ..Options::default()
        };
        let out = run("extract-pages", Some(&src), &[], &o, Language::English).unwrap();
        assert_eq!(out, vec![dir.join("scan (extract).pdf")]);
        assert_eq!(Document::open(&out[0]).unwrap().page_count(), 2);

        let parts = run(
            "split",
            Some(&src),
            &[],
            &Options {
                split_mode: 1,
                split_text: "2".into(),
                ..Options::default()
            },
            Language::Arabic,
        )
        .unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1], dir.join("scan (جزء 2).pdf"));

        let merged = run(
            "merge",
            None,
            &[src.clone(), src.clone()],
            &o,
            Language::English,
        )
        .unwrap();
        assert_eq!(Document::open(&merged[0]).unwrap().page_count(), 6);
        assert!(
            run(
                "merge",
                None,
                std::slice::from_ref(&src),
                &o,
                Language::English
            )
            .is_err()
        );

        let bad = Options {
            pages: "9".into(),
            ..Options::default()
        };
        assert!(run("remove-pages", Some(&src), &[], &bad, Language::English).is_err());
        // The original is untouched.
        assert_eq!(Document::open(&src).unwrap().page_count(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn structure_tools_write_copies() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-app-structure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("book.pdf");
        let a4 = PageSize {
            width: 595.0,
            height: 842.0,
        };
        let mut doc = Document::blank(&[a4, a4, a4]).unwrap();
        doc.number_pages(&[1, 2, 3], Numbering::default()).unwrap();
        doc.save(&src).unwrap();
        let en = Language::English;
        let o = Options {
            bookmarks: "1 مقدمة\n  2 Part\n".into(),
            open_page: "٢".into(),
            layout: 3,
            right_to_left: true,
            text_format: 1,
            ..Options::default()
        };
        let b = run("bookmarks", Some(&src), &[], &o, en).unwrap();
        let read = hc_pdf::structure::bookmarks(&std::fs::read(&b[0]).unwrap()).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].title, "مقدمة");

        let v = run("viewer-prefs", Some(&src), &[], &o, en).unwrap();
        let p = hc_pdf::structure::viewer_prefs(&std::fs::read(&v[0]).unwrap()).unwrap();
        let mut back = Options::default();
        read_prefs(&p, &mut back);
        assert_eq!((back.open_page.as_str(), back.layout), ("2", 3));
        assert!(back.right_to_left);

        run("repair", Some(&src), &[], &o, en).unwrap();
        let web = run("web-optimize", Some(&src), &[], &o, en).unwrap();
        assert!(hc_pdf::linearize::is_linearized(
            &std::fs::read(&web[0]).unwrap()
        ));
        // Packing alone makes PDFium's output smaller; never larger.
        let c = run("compress", Some(&src), &[], &o, en).unwrap();
        assert!(std::fs::metadata(&c[0]).unwrap().len() < std::fs::metadata(&src).unwrap().len());
        // Once packed, there is nothing left to gain: that is said, not saved.
        assert!(run("compress", Some(&c[0]), &[], &o, en).is_err());
        assert!(run("extract-images", Some(&src), &[], &o, en).is_err());
        let md = run("from-pdf", Some(&src), &[], &o, en).unwrap();
        assert_eq!(md, vec![dir.join("book (text).md")]);
        assert!(std::fs::read_to_string(&md[0]).unwrap().contains('3'));
        for (format, name) in [(2, "book (text).docx"), (3, "book (text).xlsx")] {
            let o = Options {
                text_format: format,
                ..o.clone()
            };
            assert_eq!(
                run("from-pdf", Some(&src), &[], &o, en).unwrap(),
                vec![dir.join(name)]
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn overlay_and_compare_use_the_other_file() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-app-overlay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a4 = PageSize {
            width: 595.0,
            height: 842.0,
        };
        let src = dir.join("letter.pdf");
        Document::blank(&[a4, a4]).unwrap().save(&src).unwrap();
        let head = dir.join("head.pdf");
        let mut h = Document::blank(&[a4]).unwrap();
        h.number_pages(&[1], Numbering::default()).unwrap();
        h.save(&head).unwrap();
        let en = Language::English;
        assert!(run("overlay", Some(&src), &[], &Options::default(), en).is_err());
        let o = Options {
            other: Some(head.clone()),
            under: true,
            ..Options::default()
        };
        let out = run("overlay", Some(&src), &[], &o, en).unwrap();
        assert_eq!(out, vec![dir.join("letter (overlaid).pdf")]);
        let (files, note) = run_with_note("compare", Some(&src), &[], &o, en).unwrap();
        assert_eq!(files, vec![dir.join("letter (compared).pdf")]);
        assert_eq!(
            note.as_deref(),
            Some("Pages that differ: 1, 2\nPage 1: + 1")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fill_form_writes_the_changed_values() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-app-fill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a4 = PageSize {
            width: 595.0,
            height: 842.0,
        };
        let blank = Document::blank(&[a4]).unwrap().to_bytes().unwrap();
        let area = hc_pdf::markup::Area {
            page: 1,
            x: 0.1,
            y: 0.1,
            w: 0.4,
            h: 0.04,
        };
        let form =
            hc_pdf::forms::add_field(&blank, "الاسم", &hc_pdf::forms::NewKind::Text(false), area)
                .unwrap();
        let src = dir.join("form.pdf");
        std::fs::write(&src, form).unwrap();
        let ar = Language::Arabic;
        assert!(run("fill-form", Some(&src), &[], &Options::default(), ar).is_err());
        let o = Options {
            values: vec![("الاسم".into(), "عمر".into())],
            ..Options::default()
        };
        let out = run("fill-form", Some(&src), &[], &o, ar).unwrap();
        assert_eq!(out, vec![dir.join("form (معبأ).pdf")]);
        let filled = hc_pdf::forms::fields(&std::fs::read(&out[0]).unwrap()).unwrap();
        assert_eq!(filled[0].value, "عمر");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn edit_tools_write_copies() {
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let dir = std::env::temp_dir().join(format!("hc-app-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("lab.pdf");
        let a4 = PageSize {
            width: 595.0,
            height: 842.0,
        };
        Document::blank(&[a4, a4]).unwrap().save(&src).unwrap();
        let en = Language::English;
        let o = |f: fn(&mut Options)| {
            let mut o = Options {
                allow_print: true,
                allow_copy: true,
                ..Options::default()
            };
            f(&mut o);
            o
        };
        let n = run("page-numbers", Some(&src), &[], &o(|_| {}), en).unwrap();
        assert_eq!(n, vec![dir.join("lab (numbered).pdf")]);
        assert!(
            run(
                "watermark",
                Some(&src),
                &[],
                &o(|o| o.text = " ".into()),
                en
            )
            .is_err()
        );
        run(
            "watermark",
            Some(&src),
            &[],
            &o(|o| o.text = "COPY".into()),
            en,
        )
        .unwrap();
        run("flatten", Some(&src), &[], &o(|_| {}), en).unwrap();

        let locked = run(
            "protect",
            Some(&src),
            &[],
            &o(|o| o.password = "pw".into()),
            en,
        )
        .unwrap();
        assert!(Document::open(&locked[0]).is_err());
        let open = run(
            "unlock",
            Some(&locked[0]),
            &[],
            &o(|o| o.password = "pw".into()),
            en,
        )
        .unwrap();
        assert_eq!(Document::open(&open[0]).unwrap().page_count(), 2);

        let meta = run(
            "metadata",
            Some(&src),
            &[],
            &o(|o| o.meta[0] = "نتائج".into()),
            en,
        )
        .unwrap();
        assert_eq!(
            Document::open(&meta[0]).unwrap().title().as_deref(),
            Some("نتائج")
        );
        run("remove-metadata", Some(&meta[0]), &[], &o(|_| {}), en).unwrap();

        let folder = run(
            "pdf-to-images",
            Some(&src),
            &[],
            &o(|o| o.image_format = 1),
            en,
        )
        .unwrap();
        assert!(folder[0].join("lab (2).jpg").exists());
        let pics = vec![folder[0].join("lab (1).jpg"), folder[0].join("lab (2).jpg")];
        let pdf = run(
            "images-to-pdf",
            None,
            &pics,
            &o(|o| o.picture_paper = 1),
            en,
        )
        .unwrap();
        assert_eq!(pdf, vec![folder[0].join("lab (1) (pictures).pdf")]);
        assert_eq!(Document::open(&pdf[0]).unwrap().page_count(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn margins_accept_one_or_four_numbers() {
        assert!(margins("10").is_ok());
        assert!(margins("10, 5, 10, 5").is_ok());
        assert!(margins("10, 5").is_err());
    }
}
