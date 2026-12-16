//! Phase 0 PDF spike: render every page of one PDF with one engine and report
//! speed, failures, peak memory and (PDFium only) whether text can be extracted.
//!
//! Usage: spike-pdf-engines <pdfium|hayro> <file.pdf> <out-dir> [dpi]
//!
//! One engine and one file per process, so peak memory (VmHWM) belongs to that
//! run alone. Prints one JSON line. Page 1 is saved as PNG for visual comparison.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::Instant;

struct Report {
    pages: usize,
    rendered: usize,
    failed: usize,
    first_page_ms: f64,
    total_ms: f64,
    text_chars: Option<usize>,
    note: String,
}

fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

fn run_pdfium(file: &Path, png: &Path, scale: f32) -> Report {
    use pdfium_render::prelude::*;
    let lib = std::env::var("PDFIUM_DIR").unwrap_or_else(|_| "./".into());
    let pdfium = Pdfium::new(
        Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&lib))
            .expect("load libpdfium"),
    );
    let bytes = std::fs::read(file).expect("read pdf");
    let start = Instant::now();
    let doc = match pdfium.load_pdf_from_byte_slice(&bytes, None) {
        Ok(d) => d,
        Err(e) => {
            return Report {
                pages: 0,
                rendered: 0,
                failed: 1,
                first_page_ms: 0.0,
                total_ms: 0.0,
                text_chars: None,
                note: format!("open failed: {e}"),
            };
        }
    };
    let config = PdfRenderConfig::new().scale_page_by_factor(scale);
    let pages = doc.pages().len() as usize;
    let (mut rendered, mut failed, mut first_ms, mut text_chars) = (0, 0, 0.0, None);
    for (i, page) in doc.pages().iter().enumerate() {
        let t = Instant::now();
        match page.render_with_config(&config) {
            Ok(bitmap) => {
                rendered += 1;
                if i == 0 {
                    first_ms = t.elapsed().as_secs_f64() * 1e3;
                    let _ = bitmap.as_image().map(|img| img.save(png));
                    text_chars = page.text().ok().map(|t| t.all().chars().count());
                }
            }
            Err(_) => failed += 1,
        }
    }
    Report {
        pages,
        rendered,
        failed,
        first_page_ms: first_ms,
        total_ms: start.elapsed().as_secs_f64() * 1e3,
        text_chars,
        note: String::new(),
    }
}

fn run_hayro(file: &Path, png: &Path, scale: f32) -> Report {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

    let bytes = std::fs::read(file).expect("read pdf");
    let start = Instant::now();
    let pdf = match Pdf::new(bytes) {
        Ok(p) => p,
        Err(e) => {
            return Report {
                pages: 0,
                rendered: 0,
                failed: 1,
                first_page_ms: 0.0,
                total_ms: 0.0,
                text_chars: None,
                note: format!("open failed: {e:?}"),
            };
        }
    };
    let cache = RenderCache::new();
    let interp = InterpreterSettings::default();
    let settings = RenderSettings::default();
    let pix = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pages = pdf.pages().len();
    let (mut rendered, mut failed, mut first_ms) = (0, 0, 0.0);
    for (i, page) in pdf.pages().iter().enumerate() {
        let t = Instant::now();
        let out = catch_unwind(AssertUnwindSafe(|| render(page, &cache, &interp, &settings, &pix)));
        match out {
            Ok(pixmap) => {
                rendered += 1;
                if i == 0 {
                    first_ms = t.elapsed().as_secs_f64() * 1e3;
                    if let Ok(data) = pixmap.into_png() {
                        let _ = std::fs::write(png, data);
                    }
                }
            }
            Err(_) => failed += 1,
        }
    }
    Report {
        pages,
        rendered,
        failed,
        first_page_ms: first_ms,
        total_ms: start.elapsed().as_secs_f64() * 1e3,
        text_chars: None,
        note: String::new(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: spike-pdf-engines <pdfium|hayro> <file.pdf> <out-dir> [dpi]");
        std::process::exit(2);
    }
    let (engine, file, out) = (args[1].as_str(), Path::new(&args[2]), Path::new(&args[3]));
    let dpi: f32 = args.get(4).and_then(|d| d.parse().ok()).unwrap_or(150.0);
    let scale = dpi / 72.0;
    std::fs::create_dir_all(out).expect("out dir");
    let stem = file.file_stem().unwrap().to_string_lossy();
    let png = out.join(format!("{stem}.{engine}.png"));
    std::panic::set_hook(Box::new(|_| {}));
    let r = match engine {
        "pdfium" => run_pdfium(file, &png, scale),
        "hayro" => run_hayro(file, &png, scale),
        other => panic!("unknown engine {other}"),
    };
    let per_page = if r.rendered > 0 { r.total_ms / r.rendered as f64 } else { 0.0 };
    println!(
        "{{\"engine\":\"{engine}\",\"file\":\"{stem}\",\"pages\":{},\"rendered\":{},\"failed\":{},\"first_page_ms\":{:.1},\"ms_per_page\":{:.1},\"total_ms\":{:.1},\"peak_rss_mb\":{:.1},\"text_chars\":{},\"note\":{:?}}}",
        r.pages,
        r.rendered,
        r.failed,
        r.first_page_ms,
        per_page,
        r.total_ms,
        peak_rss_kb() as f64 / 1024.0,
        r.text_chars.map_or("null".into(), |c| c.to_string()),
        r.note
    );
}
