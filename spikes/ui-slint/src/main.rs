//! Interface spike: does Slint scroll a 200-page PDF smoothly and draw Arabic correctly?
//!
//! Usage: `spike-ui-slint <file.pdf>`; `AUTOSCROLL=1` scrolls to the end, prints a JSON
//! report and exits. Pages are rendered only when the list asks for them (lazy model).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pdfium_render::prelude::*;
use slint::{Image, Model, ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer, SharedString};

slint::include_modules!();

const RENDER_WIDTH: i32 = 660;
const CACHE_PAGES: usize = 12;

/// A model that renders a page the first time the list shows it, and keeps a small cache.
struct LazyPages {
    doc: PdfDocument<'static>,
    cache: RefCell<HashMap<usize, Image>>,
    order: RefCell<Vec<usize>>,
    stats: Rc<RefCell<Stats>>,
}

#[derive(Default)]
struct Stats {
    rendered: usize,
    render_ms: Vec<f64>,
}

impl Model for LazyPages {
    type Data = PageRow;

    fn row_count(&self) -> usize {
        self.doc.pages().len() as usize
    }

    fn row_data(&self, row: usize) -> Option<PageRow> {
        let label = SharedString::from(format!("{} / {}", row + 1, self.row_count()));
        if let Some(img) = self.cache.borrow().get(&row) {
            return Some(PageRow {
                image: img.clone(),
                label,
            });
        }
        let t = Instant::now();
        let page = self.doc.pages().get(row as i32).ok()?;
        let bmp = page
            .render_with_config(&PdfRenderConfig::new().set_target_width(RENDER_WIDTH))
            .ok()?;
        let rgba = bmp.as_image().ok()?.to_rgba8();
        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
        );
        let img = Image::from_rgba8(buf);
        {
            let mut s = self.stats.borrow_mut();
            s.rendered += 1;
            s.render_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mut cache = self.cache.borrow_mut();
        let mut order = self.order.borrow_mut();
        cache.insert(row, img.clone());
        order.push(row);
        if order.len() > CACHE_PAGES {
            let old = order.remove(0);
            cache.remove(&old);
        }
        Some(PageRow { image: img, label })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }
}

fn peak_rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

fn main() -> Result<(), slint::PlatformError> {
    let start = Instant::now();
    let path = std::env::args()
        .nth(1)
        .expect("usage: spike-ui-slint <file.pdf>");
    let lib = std::env::var("PDFIUM_DIR").unwrap_or_else(|_| "./".into());
    let pdfium: &'static Pdfium = Box::leak(Box::new(Pdfium::new(
        Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&lib))
            .expect("load libpdfium"),
    )));
    let doc = pdfium.load_pdf_from_file(&path, None).expect("open pdf");
    let stats = Rc::new(RefCell::new(Stats::default()));
    let model = Rc::new(LazyPages {
        doc,
        cache: RefCell::default(),
        order: RefCell::default(),
        stats: stats.clone(),
    });

    let ui = AppWindow::new()?;
    ui.set_pages(ModelRc::from(model.clone()));
    let auto = std::env::var("AUTOSCROLL").is_ok();
    ui.set_autoscroll(auto);

    // Autoscroll: 60 px per 16 ms tick (about 3,700 px/s), like a fast fling.
    let ticks = Rc::new(RefCell::new((0u32, Instant::now(), Duration::ZERO)));
    let weak = ui.as_weak();
    ui.on_tick(move || {
        let ui = weak.unwrap();
        let mut t = ticks.borrow_mut();
        let gap = t.1.elapsed();
        if t.0 > 0 && gap > t.2 {
            t.2 = gap;
        }
        t.0 += 1;
        t.1 = Instant::now();
        let y = ui.get_scroll_y() - 60.0;
        let max = ui.get_scroll_max();
        if -y >= max && max > 0.0 {
            let s = stats.borrow();
            let mut ms = s.render_ms.clone();
            ms.sort_by(f64::total_cmp);
            println!(
                "{{\"pages\":{},\"rendered\":{},\"render_ms_median\":{:.1},\"render_ms_max\":{:.1},\"ticks\":{},\"longest_gap_ms\":{:.1},\"seconds\":{:.2},\"peak_rss_mb\":{:.1}}}",
                model.row_count(),
                s.rendered,
                ms.get(ms.len() / 2).copied().unwrap_or(0.0),
                ms.last().copied().unwrap_or(0.0),
                t.0,
                t.2.as_secs_f64() * 1000.0,
                start.elapsed().as_secs_f64(),
                peak_rss_mb()
            );
            let _ = slint::quit_event_loop();
        }
        ui.set_scroll_y(y);
    });
    if !auto {
        eprintln!("startup {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    }
    ui.run()
}
