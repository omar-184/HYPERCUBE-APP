//! The Phase 0 spike's 21 test pages, with its pass marks, so a change
//! cannot make OCR worse without failing.
//!
//! Needs the model files: set `HC_OCR_MODELS` (and `HC_ORT_LIB` if ONNX
//! Runtime is not in `HC_OCR_MODELS/runtime`). Without them this test only
//! says so, unless `HC_OCR_REQUIRE` is set (CI sets it).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use hc_ocr::{Models, Ocria, Page};

const DOCS: [&str; 3] = ["lab-en", "lab-ar", "mixed"];
const CONDITIONS: [&str; 7] = [
    "clean", "200dpi", "noisy", "tilt1", "tilt2", "upside", "photo",
];

const LAB_NUMBERS: [&str; 16] = [
    "13.8", "5.3", "0.6", "104", "250", "13.0", "17.0", "3.5", "5.1", "0.7", "1.3", "70", "99",
    "150", "400", "HC-0042",
];
const MIXED_NUMBERS: [&str; 5] = ["3.14", "2026-12-16", "1,250.75", "12", "AB-17/x"];

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn page_file(doc: &str, cond: &str) -> PathBuf {
    let ext = if matches!(cond, "noisy" | "photo") {
        "jpg"
    } else {
        "png"
    };
    data().join(format!("pages/{doc}__{cond}.{ext}"))
}

/// Number-like tokens, the way the spike's score script counts them.
fn number_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| c.is_whitespace() || c == '|') {
        let t = raw
            .trim_matches(|c: char| ",;:()·.،".contains(c))
            .trim_start_matches(['-', '–']);
        if !t.chars().any(|c| c.is_ascii_digit()) {
            continue;
        }
        let parts: Vec<&str> = t.split('-').collect();
        let numeric = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit() || c == '.');
        if parts.len() == 2 && parts.iter().all(|p| numeric(p)) {
            out.extend(parts.iter().map(|p| p.to_string()));
        } else {
            out.push(t.to_string());
        }
    }
    out
}

fn found(expected: &[&str], text: &str) -> usize {
    let mut pool = number_tokens(text);
    expected
        .iter()
        .filter(|e| {
            pool.iter()
                .position(|t| t == *e)
                .map(|i| pool.remove(i))
                .is_some()
        })
        .count()
}

/// Words of two or more letters, Arabic marks removed.
fn words(text: &str) -> Vec<String> {
    let norm: String = text
        .chars()
        .filter(|c| !matches!(*c as u32, 0x064B..=0x0652 | 0x0640))
        .map(|c| match c {
            'ی' => 'ي',
            'ک' => 'ك',
            c => c,
        })
        .collect();
    norm.split(|c: char| !(c.is_ascii_alphabetic() || ('\u{0600}'..='\u{06FF}').contains(&c)))
        .filter(|w| w.chars().count() >= 2)
        .map(str::to_string)
        .collect()
}

fn recall(truth: &str, text: &str) -> f64 {
    let got: HashSet<String> = words(text).into_iter().collect();
    let want = words(truth);
    want.iter().filter(|w| got.contains(*w)).count() as f64 / want.len() as f64
}

/// The signs the Arabic reader has no letters for: half a tablet must not
/// become a tablet, and what cannot be read has to say so.
fn signs_in_arabic_lines(engine: &Ocria) {
    let img = image::open(data().join("pages/arabic-signs.png"))
        .unwrap()
        .to_rgb8();
    let page = hc_ocr::read_picture(engine, img.as_raw(), img.width(), img.height()).unwrap();
    let text = page.text();
    let half = text.contains("1/2 قرص") || text.contains("½ قرص");
    assert!(half, "{text}");
    for part in ["≤ 5", "≥ 10", "120/80", "± ", "× 10⁹/L"] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
    // Arrows are not read, and say so; the numbers beside them are flagged.
    // One processor made "† 5.6" and "4 128" of them.
    for part in ["[?] 5.6", "[?] 128"] {
        assert!(text.contains(part), "{part} is not in {text}");
    }
    for n in hc_ocr::numbers(&page) {
        if ["5.6", "128"].contains(&n.text.as_str()) {
            assert!(!n.flags.is_empty(), "{n:?}");
        }
    }
}

#[test]
fn spike_pass_marks() {
    let Some(dir) = std::env::var_os("HC_OCR_MODELS") else {
        assert!(
            std::env::var_os("HC_OCR_REQUIRE").is_none(),
            "HC_OCR_REQUIRE is set but HC_OCR_MODELS is not"
        );
        eprintln!("skipped: set HC_OCR_MODELS to run the OCR pass marks");
        return;
    };
    hc_ocr::offline();
    // Readings can differ a little from one processor to another (CI
    // runners vary), so a failure says which one it ran on.
    if let Ok(info) = std::fs::read_to_string("/proc/cpuinfo")
        && let Some(model) = info.lines().find(|l| l.starts_with("model name"))
    {
        eprintln!("{model}");
    }
    let engine = Ocria::load(&Models::in_dir(dir), 0).expect("models load");
    signs_in_arabic_lines(&engine);
    let mut report = Vec::new();
    for doc in DOCS {
        let truth = std::fs::read_to_string(data().join(format!("truth/{doc}.txt"))).unwrap();
        let expected: &[&str] = if doc == "mixed" {
            &MIXED_NUMBERS
        } else {
            &LAB_NUMBERS
        };
        let (mut nums, mut rec, mut tables, mut wrong, mut caught) = (0, 0.0, 0, 0, 0);
        let truth_nums: HashSet<String> = number_tokens(&truth).into_iter().collect();
        for cond in CONDITIONS {
            let img = image::open(page_file(doc, cond)).unwrap().to_rgb8();
            let page = hc_ocr::read_picture(&engine, img.as_raw(), img.width(), img.height())
                .expect("page reads");
            let md = page.markdown();
            nums += found(expected, &md);
            rec += recall(&truth, &md);
            tables += usize::from(page.tables().next().is_some());
            // how many wrong readings the number check lists first
            for n in hc_ocr::numbers(&page) {
                if !number_tokens(&n.text)
                    .iter()
                    .all(|t| truth_nums.contains(t))
                {
                    wrong += 1;
                    caught += usize::from(!n.flags.is_empty());
                }
            }
            check_page(&page, doc, cond);
        }
        let rec = rec / CONDITIONS.len() as f64;
        eprintln!(
            "{doc}: numbers {nums}/{} words {rec:.3} tables {tables}/7 wrong numbers flagged {caught}/{wrong}",
            expected.len() * 7
        );
        report.push((doc, nums, rec, tables, caught, wrong));
    }
    // pass marks: the spike's results (docs/spikes/ocr.md), never lower
    let get = |d: &str| *report.iter().find(|r| r.0 == d).unwrap();
    let en = get("lab-en");
    let ar = get("lab-ar");
    let mixed = get("mixed");
    assert!(en.1 >= 108, "English numbers {} < 108/112", en.1);
    assert!(en.2 >= 0.99, "English words {:.3}", en.2);
    assert!(ar.1 >= 88, "Arabic numbers {} < 88/112", ar.1);
    // 0.937 with and without VNNI. Those without it read 0.897 before
    // the models ran there with exact sums (see `open` in ocria/pool.rs).
    assert!(ar.2 >= 0.93, "Arabic words {:.3} < 0.93", ar.2);
    assert!(mixed.2 >= 0.88, "mixed words {:.3} < 0.88", mixed.2);
    assert_eq!(en.3 + ar.3, 14, "all 14 lab tables");
}

/// Scanner pass mark (spec v0.0.4, section 7): the photo pages read at
/// least as well after the scanner's Clean look as they were taken.
#[test]
fn clean_scans_read_as_well_as_photos() {
    let Some(dir) = std::env::var_os("HC_OCR_MODELS") else {
        eprintln!("skipped: set HC_OCR_MODELS to run the OCR pass marks");
        return;
    };
    hc_ocr::offline();
    let engine = Ocria::load(&Models::in_dir(dir), 0).expect("models load");
    for doc in DOCS {
        let truth = std::fs::read_to_string(data().join(format!("truth/{doc}.txt"))).unwrap();
        let mut score = Vec::new();
        for cond in ["photo", "noisy"] {
            let photo = hc_imaging::open(&page_file(doc, cond)).unwrap();
            let scanned = hc_imaging::scan(&photo, &hc_imaging::Settings::default());
            let clean = scanned.page.to_dynamic().to_rgb8();
            for img in [&photo, &clean] {
                let page = hc_ocr::read_picture(&engine, img.as_raw(), img.width(), img.height())
                    .expect("page reads");
                score.push(recall(&truth, &page.markdown()));
            }
        }
        let (before, after) = ((score[0] + score[2]) / 2.0, (score[1] + score[3]) / 2.0);
        eprintln!("{doc}: words as taken {before:.3}, after Clean {after:.3}");
        assert!(
            after + 0.005 >= before,
            "{doc}: Clean reads worse ({after:.3} < {before:.3})"
        );
    }
}

/// Shape checks on one page.
fn check_page(page: &Page, doc: &str, cond: &str) {
    if doc == "mixed" {
        return;
    }
    let t = page
        .tables()
        .next()
        .unwrap_or_else(|| panic!("{doc} {cond}: no table"));
    assert_eq!(t.columns(), 4, "{doc} {cond}: columns");
    assert_eq!(t.rows.len(), 7, "{doc} {cond}: rows");
    assert_eq!(t.rtl, doc == "lab-ar", "{doc} {cond}: direction");
    // the first column is the test name, in reading order
    let first = if doc == "lab-ar" {
        "الفحص"
    } else {
        "Test"
    };
    assert!(
        t.rows[0][0].text.contains(first),
        "{doc} {cond}: {:?}",
        t.rows[0][0].text
    );
}

/// "Edit this scan": the numbers of a scan are real text afterwards, what is
/// doubtful stays as the picture, and a page upside down is turned.
#[test]
fn scans_become_text_that_can_be_changed() {
    use hc_ocr::retype;
    let Some(dir) = std::env::var_os("HC_OCR_MODELS") else {
        eprintln!("skipped: set HC_OCR_MODELS to run the OCR pass marks");
        return;
    };
    hc_ocr::offline();
    let engine = Ocria::load(&Models::in_dir(dir), 0).expect("models load");
    for (doc, cond, least) in [("lab-en", "clean", 26), ("lab-ar", "upside", 18)] {
        let file = page_file(doc, cond);
        let pdf = hc_pdf::Document::from_images(&[file.as_path()], None, 0.0).unwrap();
        let (bytes, read) = retype::read(&engine, pdf.to_bytes().unwrap(), 1).unwrap();
        assert!(read.page.turn.abs() < 1.0, "{doc}: {}", read.page.turn);
        let stay = retype::doubtful(&read.page);
        let (bytes, done) = retype::write(&bytes, 1, &read.picture, &read.page, &stay).unwrap();
        assert!(done.typed >= least, "{doc}: {done:?}");
        assert!(done.left >= stay.len(), "{doc}: {done:?}");
        let pdf = hc_pdf::Document::from_bytes(bytes).unwrap();
        let text = pdf.page_text(1).unwrap();
        for word in [
            "0042",
            "13.8",
            "104",
            if doc == "lab-en" {
                "Potassium"
            } else {
                "البوتاسيوم"
            },
        ] {
            assert!(text.contains(word), "{doc}: {word} is not in {text}");
        }
        let blocks = pdf.text_blocks(1).unwrap();
        assert!(blocks.len() > 10, "{doc}: {}", blocks.len());
    }
}
