//! Pass marks for finding and flattening pages (spec v0.0.4, section 7),
//! on generated photos and on one real-looking test photo.

use hc_imaging::warp::homography;
use hc_imaging::{Filter, Page, Quad, Settings, find_page, scan};
use image::{Rgb, RgbImage};

/// A small deterministic random source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / (1u64 << 31) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
}

/// A page (lines of "text") photographed on a surface, with a soft
/// shadow across part of the photo. The whole page is in the frame, as
/// when someone takes a picture of it.
fn photo(rng: &mut Lcg) -> (RgbImage, Quad) {
    loop {
        let (img, q) = try_photo(rng);
        let inside = q.0.iter().all(|p| {
            p[0] > 15.0
                && p[1] > 15.0
                && p[0] < img.width() as f32 - 15.0
                && p[1] < img.height() as f32 - 15.0
        });
        if inside {
            return (img, q);
        }
    }
}

fn try_photo(rng: &mut Lcg) -> (RgbImage, Quad) {
    let (w, h) = (900u32, 1200u32);
    let (cx, cy) = (
        w as f32 * rng.range(0.45, 0.55),
        h as f32 * rng.range(0.45, 0.55),
    );
    let (pw, ph) = (rng.range(0.5, 0.75) * w as f32, 0.0);
    let ph = if ph == 0.0 { pw * 1.414 } else { ph };
    let ph = ph.min(h as f32 * 0.85);
    let angle = rng.range(-25.0f32, 25.0).to_radians();
    let (s, c) = angle.sin_cos();
    let mut corners = [
        [-pw / 2.0, -ph / 2.0],
        [pw / 2.0, -ph / 2.0],
        [pw / 2.0, ph / 2.0],
        [-pw / 2.0, ph / 2.0],
    ];
    for p in &mut corners {
        let (x, y) = (p[0], p[1]);
        // Rotate, then a little perspective: corners pulled in or out.
        *p = [
            cx + c * x - s * y + rng.range(-0.06, 0.06) * pw,
            cy + s * x + c * y + rng.range(-0.06, 0.06) * ph,
        ];
    }
    let page_size = [[0.0, 0.0], [1000.0, 0.0], [1000.0, 1414.0], [0.0, 1414.0]];
    let to_page = homography(corners, page_size).expect("page map");
    let surface = [
        Rgb([110u8, 85, 60]),
        Rgb([60, 60, 66]),
        Rgb([150, 40, 40]),
        Rgb([40, 90, 70]),
        Rgb([170, 160, 150]),
    ][(rng.next() * 5.0) as usize % 5];
    let paper = [
        rng.range(225.0, 250.0),
        rng.range(220.0, 245.0),
        rng.range(205.0, 240.0),
    ];
    let shadow_x = rng.range(0.3, 1.0) * w as f32;
    let mut noise = Lcg(rng.0);
    let img = RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
        let d = to_page[6] * fx + to_page[7] * fy + to_page[8];
        let u = (to_page[0] * fx + to_page[1] * fy + to_page[2]) / d;
        let v = (to_page[3] * fx + to_page[4] * fy + to_page[5]) / d;
        let t = ((x as f32 - shadow_x) / 120.0).clamp(0.0, 1.0);
        let shade = 1.0 - 0.3 * t * t * (3.0 - 2.0 * t);
        let grain = noise.range(-6.0, 6.0);
        let px = if (0.0..1000.0).contains(&u) && (0.0..1414.0).contains(&v) {
            let text = v > 120.0 && v < 1300.0 && (v as i32 % 40) < 7 && u > 90.0 && u < 910.0;
            if text { [30.0, 30.0, 35.0] } else { paper }
        } else {
            [surface[0] as f32, surface[1] as f32, surface[2] as f32]
        };
        Rgb(px.map(|p| ((p + grain) * shade).clamp(0.0, 255.0) as u8))
    });
    (img, Quad(corners))
}

fn worst_corner(found: &Quad, truth: &Quad) -> f32 {
    found
        .0
        .iter()
        .zip(truth.0.iter())
        .map(|(a, b)| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt())
        .fold(0.0, f32::max)
}

#[test]
fn pages_are_found_in_generated_photos() {
    let mut rng = Lcg(20261217);
    let runs = 200;
    let mut good = 0;
    let mut bad = 0;
    for i in 0..runs {
        let (img, truth) = photo(&mut rng);
        if let Ok(dir) = std::env::var("HC_DUMP") {
            img.save(format!("{dir}/photo-{i}.png")).unwrap();
        }
        let diag = ((img.width().pow(2) + img.height().pow(2)) as f32).sqrt();
        if let Some(q) = find_page(&img) {
            let err = worst_corner(&q, &truth) / diag;
            if err <= 0.01 {
                good += 1;
            } else if err > 0.05 {
                // A wrong page is worse than none: it must be rare.
                eprintln!("photo {i}: corners {err:.3} away: {q} vs {truth}");
                bad += 1;
            }
        }
    }
    let share = good as f32 / runs as f32;
    eprintln!("pages found within 1%: {good}/{runs}");
    assert!(share >= 0.95, "only {good}/{runs} found within 1%");
    assert!(bad <= runs / 100, "{bad} pages found far off");
}

#[test]
fn the_test_photo_is_flattened_and_cleaned() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/tilted-photo.jpg");
    let img = hc_imaging::open(std::path::Path::new(path)).expect("photo");
    let q = find_page(&img).expect("the page is found");
    // Corners measured by hand on the photo.
    let truth = Quad([
        [262.0, 221.0],
        [1381.0, 300.0],
        [1449.0, 1818.0],
        [180.0, 1748.0],
    ]);
    assert!(worst_corner(&q, &truth) < 25.0, "found {q}");
    let out = scan(&img, &Settings::default());
    assert!(!out.whole);
    let Page::Colour(page) = &out.page else {
        panic!("colour expected")
    };
    // The shadowed bottom-right corner comes out as white paper.
    let (w, h) = page.dimensions();
    let p = page.get_pixel(w - w / 12, h - h / 12);
    assert!(p[0] > 235 && p[1] > 235, "corner paper {p:?}");
    let bw = scan(
        &img,
        &Settings {
            filter: Filter::BlackWhite,
            ..Settings::default()
        },
    );
    assert!(matches!(bw.page, Page::Bits(_)));
}
