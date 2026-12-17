//! Runs a page tool from its sheet's values, off the interface thread.
//! The work itself is in `hc-pdf`; this only reads the sheet and names the
//! output (always a new file next to the original).

use std::path::{Path, PathBuf};

use hc_pdf::Document;
use hc_pdf::edit::{NumberFormat, Numbering, Position, Watermark};
use hc_pdf::pages::{Margins, Paper};
use hc_pdf::ranges::{self, Sort};
use hc_pdf::secure;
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
pub fn run(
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
        std::fs::write(&out, bytes).map_err(err)?;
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
