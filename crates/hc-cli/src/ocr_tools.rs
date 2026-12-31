//! `hc ocr`: read text from scanned PDFs and pictures, English and Arabic,
//! on the CPU, offline. The models ship with the program (or are named by
//! `HC_OCR_MODELS`); nothing is downloaded.

use std::path::Path;

use hc_ocr::source::{self, PageResult, Picture};
use hc_ocr::{Models, Ocria, Page};
use hc_pdf::Document;

use crate::edit_tools::{guard, write_bytes};

pub const HELP: &str = "\
OCR, English and Arabic (models ship with Hypercube; nothing is downloaded):
  hc ocr info                                Where the models are and whether they load
  hc ocr pdf IN.pdf OUT.pdf [--pages R]      Make a scanned PDF searchable (invisible text layer)
  hc ocr edit IN.pdf OUT.pdf [--pages R]     Put real text in place of the ink of a scan, to
                                             be edited; check its numbers with `hc ocr numbers`
  hc ocr image IN.jpg|.png|.tif|.webp OUT.txt|OUT.md|OUT.docx
                                             Read a picture
  hc ocr text IN.pdf OUT.txt|OUT.md|OUT.docx [--pages R] [--all]
                                             Read a scanned PDF (--all: pages with text too)
  hc ocr tables IN OUT.xlsx [--pages R]      Each table found becomes a sheet
  hc ocr area IN PAGE X,Y,W,H                Text inside a box: picture pixels, or PDF points
                                             from the page's top-left corner
  hc ocr numbers IN [--pages R] [--flagged]  Every number with its flags, flagged first
";

use hc_ocr::export::NOT_CHECKED_KEY;

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn engine() -> Result<Ocria, String> {
    hc_ocr::offline();
    let models = Models::find().map_err(|e| format!("{e}\n"))?;
    Ocria::load(&models, 0).map_err(|e| format!("{e}\n"))
}

/// Options after the positional arguments.
struct Opts {
    pages: Option<String>,
    all: bool,
    flagged: bool,
}

fn opts(rest: &[&str]) -> Result<Opts, String> {
    let mut o = Opts {
        pages: None,
        all: false,
        flagged: false,
    };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match *a {
            "--pages" => {
                o.pages = Some(
                    it.next()
                        .ok_or("--pages needs a page list like 1-3,5\n")?
                        .to_string(),
                )
            }
            "--all" => o.all = true,
            "--flagged" => o.flagged = true,
            other => return Err(format!("unexpected argument `{other}`\n\n{HELP}")),
        }
    }
    Ok(o)
}

fn open_pdf(path: &str) -> Result<Document, String> {
    Document::open(Path::new(path)).map_err(|e| format!("{path}: {e}\n"))
}

fn page_list(doc: &Document, pages: &Option<String>) -> Result<Vec<usize>, String> {
    match pages {
        Some(r) => hc_pdf::ranges::parse(r, doc.page_count()).map_err(|e| format!("{e}\n")),
        None => Ok((1..=doc.page_count()).collect()),
    }
}

/// Progress on standard error, so the output stays clean.
fn progress(page: usize, done: usize, total: usize) -> bool {
    if total > 1 {
        eprint!("\rreading page {page} ({} of {total})   ", done + 1);
    }
    true
}

/// Read a PDF or a picture into pages.
fn read_input(rec: &Ocria, input: &str, o: &Opts) -> Result<Vec<(usize, PageResult)>, String> {
    if ext(input) == "pdf" {
        let doc = open_pdf(input)?;
        let pages = page_list(&doc, &o.pages)?;
        let out = source::read_pdf(rec, &doc, &pages, o.all, &mut progress)
            .map_err(|e| format!("{input}: {e}\n"))?;
        if pages.len() > 1 {
            eprintln!();
        }
        Ok(out)
    } else {
        let pic = Picture::open(Path::new(input)).map_err(|e| format!("{e}\n"))?;
        let page = pic.read(rec).map_err(|e| format!("{input}: {e}\n"))?;
        Ok(vec![(1, PageResult::Read(page))])
    }
}

fn read_pages(results: &[(usize, PageResult)]) -> Vec<(usize, &Page)> {
    results
        .iter()
        .filter_map(|(n, r)| match r {
            PageResult::Read(p) => Some((*n, p)),
            PageResult::HadText => None,
        })
        .collect()
}

/// Write read pages as text, Markdown, Word or Excel, with the "numbers
/// not checked" note on top of text.
fn write_out(pages: &[(usize, &Page)], out: &str, input: &str) -> Result<String, String> {
    use hc_ocr::export::{self, Format};
    let format = Format::from_ext(&ext(out)).ok_or_else(|| {
        format!(
            "{out}: cannot write .{}; use .txt, .md, .docx or .xlsx\n",
            ext(out)
        )
    })?;
    if pages.is_empty() {
        return Err(format!(
            "{input}: every page already has its own text; use --all to read them anyway\n"
        ));
    }
    if pages.iter().all(|(_, p)| p.is_empty()) {
        return Err(format!("{input}: no text was found\n"));
    }
    let bytes = export::bytes(pages, format, false).map_err(|e| format!("{input}: {e}\n"))?;
    let msg = write_bytes(&bytes, out, &[input])?;
    if format == Format::Excel {
        let n: usize = pages.iter().map(|(_, p)| p.tables().count()).sum();
        return Ok(format!(
            "{} ({})\n",
            msg.trim_end(),
            crate::many(n, "table")
        ));
    }
    Ok(msg)
}

fn rect(text: &str) -> Result<[f32; 4], String> {
    let v: Vec<f32> = text
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("`{text}` is not X,Y,W,H\n"))?;
    match v.as_slice() {
        [x, y, w, h] if *w > 0.0 && *h > 0.0 => Ok([*x, *y, *w, *h]),
        _ => Err(format!("`{text}` is not X,Y,W,H with a width and height\n")),
    }
}

fn area(input: &str, page: &str, r: &str) -> Result<String, String> {
    let page: usize = page
        .parse()
        .map_err(|_| format!("`{page}` is not a page number\n"))?;
    let mut r = rect(r)?;
    let read = if ext(input) == "pdf" {
        let doc = open_pdf(input)?;
        let size = doc.page_size(page).map_err(|e| format!("{e}\n"))?;
        // The page's own letters are exact; only scans need reading.
        if !source::is_picture_page(&doc, page) {
            let part = [
                r[0] / size.width,
                r[1] / size.height,
                r[2] / size.width,
                r[3] / size.height,
            ];
            let own = doc.text_inside(page, part).map_err(|e| format!("{e}\n"))?;
            if !own.trim().is_empty() {
                return Ok(own + "\n");
            }
        }
        let rec = engine()?;
        let pic = Picture::from_pdf(&doc, page).map_err(|e| format!("{e}\n"))?;
        // points to pixels
        let k = pic.width as f32 / size.width;
        r = r.map(|v| v * k);
        pic.read(&rec)
    } else {
        if page != 1 {
            return Err(format!("{input}: a picture has one page\n"));
        }
        let rec = engine()?;
        Picture::open(Path::new(input)).and_then(|p| p.read(&rec))
    }
    .map_err(|e| format!("{input}: {e}\n"))?;
    let text = read.area(r).text();
    if text.is_empty() {
        return Err("no text inside that box\n".into());
    }
    Ok(text + "\n")
}

/// Puts real text in place of the ink of the scanned pages.
fn editable(input: &str, out: &str, o: &Opts) -> Result<String, String> {
    use hc_ocr::retype;
    guard(out, &[input])?;
    let doc = open_pdf(input)?;
    let mut pages = page_list(&doc, &o.pages)?;
    pages.retain(|&p| doc.is_scan_or_read(p).unwrap_or(false));
    if pages.is_empty() {
        return Err(format!("{input}: no page is a scan\n"));
    }
    drop(doc);
    let rec = engine()?;
    let mut bytes = std::fs::read(input).map_err(|e| format!("{input}: {e}\n"))?;
    let (mut told, mut read) = (String::new(), Vec::new());
    let mut typed = 0;
    for &p in &pages {
        let (straight, r) =
            retype::read(&rec, bytes, p).map_err(|e| format!("{input}: page {p}: {e}\n"))?;
        let (new, done) = retype::write(
            &straight,
            p,
            &r.picture,
            &r.page,
            &retype::doubtful(&r.page),
        )
        .map_err(|e| format!("{input}: page {p}: {e}\n"))?;
        bytes = new;
        typed += done.typed;
        told += &format!(
            "page {p}: {} lines are text now, {} stayed as they were\n",
            done.typed, done.left
        );
        read.push(r.page);
    }
    if typed == 0 {
        return Err(format!(
            "{told}{input}: no line could be made into text, so nothing was written\n"
        ));
    }
    if let Some(note) = source::not_checked_note(&read.iter().collect::<Vec<_>>()) {
        bytes = hc_pdf::secure::set_metadata(&bytes, &[(NOT_CHECKED_KEY, &note)])
            .map_err(|e| format!("{e}\n"))?;
        told += &format!("{note}\n");
    }
    Ok(told + &write_bytes(&bytes, out, &[input])?)
}

fn list_numbers(results: &[(usize, PageResult)], flagged_only: bool) -> String {
    let mut out = String::from("page\tnumber\tvalue\tflags\tline\n");
    let (mut total, mut flagged) = (0, 0);
    for (n, p) in read_pages(results) {
        let nums = hc_ocr::numbers(p);
        for i in hc_ocr::numbers::check_order(&nums) {
            let x = &nums[i];
            total += 1;
            if !x.flags.is_empty() {
                flagged += 1;
            } else if flagged_only {
                continue;
            }
            out.push_str(&format!(
                "{n}\t{}\t{}\t{}\t{}\n",
                x.text,
                x.value.map(|v| v.to_string()).unwrap_or_default(),
                x.flags
                    .iter()
                    .map(|f| f.code())
                    .collect::<Vec<_>>()
                    .join(","),
                x.context
            ));
        }
    }
    out.push_str(&format!(
        "{}, {flagged} flagged\n",
        crate::many(total, "number")
    ));
    out
}

fn searchable(input: &str, out: &str, o: &Opts) -> Result<String, String> {
    guard(out, &[input])?;
    let rec = engine()?;
    let mut doc = open_pdf(input)?;
    let pages = page_list(&doc, &o.pages)?;
    let results = source::make_searchable(&rec, &mut doc, &pages, &mut progress)
        .map_err(|e| format!("{input}: {e}\n"))?;
    if pages.len() > 1 {
        eprintln!();
    }
    let read = read_pages(&results);
    let mut bytes = doc.to_bytes().map_err(|e| format!("{out}: {e}\n"))?;
    let only: Vec<&Page> = read.iter().map(|(_, p)| *p).collect();
    if let Some(note) = source::not_checked_note(&only) {
        bytes = hc_pdf::secure::set_metadata(&bytes, &[(NOT_CHECKED_KEY, &note)])
            .map_err(|e| format!("{out}: {e}\n"))?;
    }
    hc_core::files::write(out, &bytes).map_err(|e| format!("{out}: {e}\n"))?;
    let skipped = results.len() - read.len();
    Ok(format!(
        "wrote {out}: {} read{}\n",
        crate::many(read.len(), "page"),
        if skipped > 0 {
            format!(", {skipped} already had text")
        } else {
            String::new()
        }
    ))
}

/// Makes a whole PDF searchable in memory; gives the new file and how many
/// pages were read.
pub(crate) fn searchable_bytes(bytes: Vec<u8>) -> Result<(Vec<u8>, usize), String> {
    let rec = engine()?;
    let mut doc = Document::from_bytes(bytes).map_err(|e| format!("{e}\n"))?;
    let pages: Vec<usize> = (1..=doc.page_count()).collect();
    let results = source::make_searchable(&rec, &mut doc, &pages, &mut progress)
        .map_err(|e| format!("{e}\n"))?;
    if pages.len() > 1 {
        eprintln!();
    }
    let read = read_pages(&results);
    let mut out = doc.to_bytes().map_err(|e| format!("{e}\n"))?;
    let only: Vec<&Page> = read.iter().map(|(_, p)| *p).collect();
    if let Some(note) = source::not_checked_note(&only) {
        out = hc_pdf::secure::set_metadata(&out, &[(NOT_CHECKED_KEY, &note)])
            .map_err(|e| format!("{e}\n"))?;
    }
    Ok((out, read.len()))
}

/// Whether the models are here and load.
pub(crate) fn check() -> Result<(), String> {
    let models = Models::find().map_err(|e| e.to_string())?;
    Ocria::load(&models, 0)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn info() -> String {
    match Models::find() {
        Ok(m) => {
            let state = match Ocria::load(&m, 0) {
                Ok(_) => "loads".to_string(),
                Err(e) => format!("does not load: {e}"),
            };
            format!(
                "models  {}\nruntime {}\nengine  OCRia-nano-1, {state}\n",
                m.dir.display(),
                m.runtime.display()
            )
        }
        Err(e) => format!("{e}\n"),
    }
}

pub fn run(args: &[String]) -> Result<String, String> {
    let all: Vec<&str> = args.iter().map(String::as_str).collect();
    match all.as_slice() {
        ["info"] => Ok(info()),
        ["pdf", input, out, rest @ ..] => searchable(input, out, &opts(rest)?),
        ["edit", input, out, rest @ ..] => editable(input, out, &opts(rest)?),
        ["image", input, out] => {
            let rec = engine()?;
            let o = opts(&[])?;
            let results = read_input(&rec, input, &o)?;
            write_out(&read_pages(&results), out, input)
        }
        ["text", input, out, rest @ ..] => {
            let o = opts(rest)?;
            let rec = engine()?;
            let results = read_input(&rec, input, &o)?;
            write_out(&read_pages(&results), out, input)
        }
        ["tables", input, out, rest @ ..] => {
            let o = opts(rest)?;
            if ext(out) != "xlsx" {
                return Err(format!("{out}: tables are written to .xlsx\n"));
            }
            let rec = engine()?;
            let results = read_input(&rec, input, &o)?;
            write_out(&read_pages(&results), out, input)
        }
        ["area", input, page, r] => area(input, page, r),
        ["numbers", input, rest @ ..] => {
            let o = opts(rest)?;
            let rec = engine()?;
            let results = read_input(&rec, input, &o)?;
            Ok(list_numbers(&results, o.flagged))
        }
        _ => Err(format!("usage:\n{HELP}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_and_boxes_are_checked() {
        assert!(opts(&["--pages"]).is_err());
        assert!(opts(&["--what"]).is_err());
        let o = opts(&["--pages", "1-2", "--all"]).unwrap();
        assert_eq!(o.pages.as_deref(), Some("1-2"));
        assert!(o.all && !o.flagged);
        assert_eq!(rect("10,20,30,40").unwrap(), [10., 20., 30., 40.]);
        assert!(rect("10,20,0,40").is_err());
        assert!(rect("a,b").is_err());
    }

    #[test]
    fn bad_usage_shows_help() {
        let e = run(&["what".to_string()]).unwrap_err();
        assert!(e.contains("hc ocr pdf"));
    }

    /// The whole path on real pages; needs the models (see hc-ocr's tests).
    #[test]
    fn scanned_pdf_becomes_searchable_and_tables_become_sheets() {
        if std::env::var_os("HC_OCR_MODELS").is_none() || !hc_pdf::available() {
            eprintln!("skipped: set HC_OCR_MODELS to run");
            return;
        }
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hc-ocr/tests/data/pages");
        let dir = std::env::temp_dir().join(format!("hc-ocr-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().to_string();
        // a scanned PDF from two picture pages, English and Arabic
        let en = data.join("lab-en__clean.png");
        let ar = data.join("lab-ar__clean.png");
        let scan = Document::from_images(&[en.as_path(), ar.as_path()], None, 0.0).unwrap();
        scan.save(Path::new(&p("scan.pdf"))).unwrap();
        assert!(source::is_picture_page(&scan, 1));

        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        run(&s(&["pdf", &p("scan.pdf"), &p("scan (searchable).pdf")])).unwrap();
        let done = Document::open(Path::new(&p("scan (searchable).pdf"))).unwrap();
        let en_text = done.page_text(1).unwrap();
        let ar_text = done.page_text(2).unwrap();
        assert!(
            en_text.contains("Potassium") && en_text.contains("13.8"),
            "{en_text}"
        );
        assert!(
            ar_text.contains("البوتاسيوم") && ar_text.contains("13.8"),
            "{ar_text}"
        );
        // it looks the same as before
        assert_eq!(
            scan.render(1, 300).unwrap().rgba,
            done.render(1, 300).unwrap().rgba
        );
        let meta =
            hc_pdf::secure::metadata(&std::fs::read(p("scan (searchable).pdf")).unwrap()).unwrap();
        assert!(meta.iter().any(|(k, _)| k == NOT_CHECKED_KEY), "{meta:?}");
        // page numbers do not stop a scan from being read, and are not
        // found twice
        let mut numbered = Document::open(Path::new(&p("scan.pdf"))).unwrap();
        let number = hc_pdf::edit::Numbering {
            format: hc_pdf::edit::NumberFormat::Dashes,
            start: 7,
            ..Default::default()
        };
        numbered.number_pages(&[1], number).unwrap();
        assert!(source::is_picture_page(&numbered, 1));
        numbered.save(Path::new(&p("numbered.pdf"))).unwrap();
        let said = run(&s(&[
            "pdf",
            &p("numbered.pdf"),
            &p("numbered (searchable).pdf"),
            "--pages",
            "1",
        ]))
        .unwrap();
        assert!(said.contains("1 page read"), "{said}");
        let again = Document::open(Path::new(&p("numbered (searchable).pdf"))).unwrap();
        let text = again.page_text(1).unwrap();
        assert!(text.contains("Potassium"), "{text}");
        assert_eq!(text.matches("- 7 -").count(), 1, "{text}");
        // the exact letters of a page with text, without OCR
        let own = run(&s(&[
            "area",
            &p("numbered (searchable).pdf"),
            "1",
            "0,0,10000,10000",
        ]));
        assert_eq!(own.unwrap().trim_end(), text.trim_end());
        // running it again finds nothing left to read
        let again = run(&s(&["pdf", &p("scan (searchable).pdf"), &p("again.pdf")])).unwrap();
        assert!(
            again.contains("0 pages read, 2 already had text"),
            "{again}"
        );

        run(&s(&["tables", &p("scan.pdf"), &p("tables.xlsx")])).unwrap();
        let bytes = std::fs::read(p("tables.xlsx")).unwrap();
        let mut b = hc_office::book::Book::open("tables.xlsx", &bytes, None).unwrap();
        assert_eq!(b.tabs().len(), 2);
        b.go_to(0);
        assert!(!b.view().rtl);
        // The tables of unchecked pages say so.
        assert!(b.shown(0, 0).starts_with("Numbers not checked"));
        assert_eq!(b.shown(4, 0), "Potassium");
        b.go_to(1);
        assert!(b.view().rtl);
        assert_eq!(b.shown(4, 0), "البوتاسيوم");

        run(&s(&["text", &p("scan.pdf"), &p("scan.md")])).unwrap();
        let md = std::fs::read_to_string(p("scan.md")).unwrap();
        assert!(md.starts_with("> Numbers not checked"), "{md}");
        assert!(
            md.contains("| Potassium | 5.3 | mmol/L | 3.5 - 5.1 |"),
            "{md}"
        );

        let a = run(&s(&[
            "area",
            &en.to_string_lossy(),
            "1",
            "200,780,2100,110",
        ]))
        .unwrap();
        assert!(a.contains("Potassium") && a.contains("5.3"), "{a}");
        assert!(!a.contains("Creatinine"), "{a}");

        let n = run(&s(&["numbers", &ar.to_string_lossy(), "--flagged"])).unwrap();
        assert!(n.contains("range-separator"), "{n}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
