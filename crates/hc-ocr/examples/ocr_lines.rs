//! Prints each line's box and quad: `ocr_lines MODELS PICTURE` (a development aid).
fn main() {
    hc_ocr::offline();
    let a: Vec<String> = std::env::args().collect();
    let e = hc_ocr::Ocria::load(&hc_ocr::Models::in_dir(&a[1]), 0).expect("models");
    let img = image::open(&a[2]).expect("picture").to_rgb8();
    use hc_ocr::Recognizer;
    for l in e
        .read(img.as_raw(), img.width(), img.height())
        .expect("ocr")
    {
        let q = l.quad.map(|p| p.map(|v| v as i32));
        println!(
            "{:.2} {:?} {:?} {}",
            l.score,
            l.bbox.map(|v| v as i32),
            q,
            l.text
        );
    }
}
