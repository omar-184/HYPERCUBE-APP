//! Reads pictures and writes each page's Markdown next to OUT:
//! `ocr_smoke MODELS OUT_DIR PICTURE...` (a development aid).
use std::path::Path;

fn main() {
    hc_ocr::offline();
    let a: Vec<String> = std::env::args().collect();
    let models = hc_ocr::Models::in_dir(&a[1]);
    let t = std::time::Instant::now();
    let e = hc_ocr::Ocria::load(&models, 0).expect("models");
    eprintln!("load {:?}", t.elapsed());
    for p in &a[3..] {
        let img = image::open(p).expect("picture").to_rgb8();
        let t = std::time::Instant::now();
        let page = hc_ocr::read_picture(&e, img.as_raw(), img.width(), img.height()).expect("ocr");
        let secs = t.elapsed().as_secs_f32();
        let stem = Path::new(p)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("page");
        let out = Path::new(&a[2]).join(format!("{stem}.hc.md"));
        std::fs::write(&out, page.markdown()).expect("write");
        std::fs::write(
            Path::new(&a[2]).join(format!("{stem}.hc.time")),
            format!("{secs} 0"),
        )
        .expect("write");
        let flagged = hc_ocr::numbers(&page)
            .iter()
            .filter(|n| !n.flags.is_empty())
            .count();
        eprintln!(
            "{stem}: {} lines, turn {:.1}, {flagged} flagged, {secs:.2}s",
            page.lines.len(),
            page.turn
        );
    }
}
