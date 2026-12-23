//! Tests that need PDFium for the [`structure`](crate::structure) and
//! [`extract`](crate::extract) tools.

use crate::edit::{Numbering, PictureMark, Watermark};
use crate::extract::repair;
use crate::structure::*;
use crate::{Document, PageSize};

fn a4(pages: usize) -> Document {
    let size = PageSize {
        width: 595.0,
        height: 842.0,
    };
    Document::blank(&vec![size; pages]).unwrap()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hc-pdf-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A picture PDF of one noisy photo-like picture, saved without loss.
fn picture_pdf(dir: &std::path::Path) -> Vec<u8> {
    let path = dir.join("photo.png");
    let img = image::RgbImage::from_fn(1600, 1200, |x, y| {
        let n = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 23;
        image::Rgb([(x / 7 + n) as u8, (y / 5 + n) as u8, ((x + y) / 11) as u8])
    });
    img.save(&path).unwrap();
    Document::from_images(&[&path], None, 0.0)
        .unwrap()
        .to_bytes()
        .unwrap()
}

#[test]
fn bookmarks_round_trip_and_can_be_removed() {
    let bytes = a4(4).to_bytes().unwrap();
    assert!(bookmarks(&bytes).unwrap().is_empty());
    let list = parse_bookmarks("1 Introduction\n  2 الطرق\n  3 Data\n4 Results\n").unwrap();
    let marked = set_bookmarks(&bytes, &list).unwrap();
    assert_eq!(bookmarks(&marked).unwrap(), list);
    assert_eq!(
        Document::from_bytes(marked.clone()).unwrap().page_count(),
        4
    );
    // Replacing keeps only the new list; there is no page past the end.
    let past = set_bookmarks(&marked, &parse_bookmarks("9 End").unwrap()).unwrap_err();
    assert!(past.to_string().contains("page 9"), "{past}");
    let again = set_bookmarks(&marked, &parse_bookmarks("4 End").unwrap()).unwrap();
    let read = bookmarks(&again).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].page, 4);
    assert!(
        bookmarks(&set_bookmarks(&again, &[]).unwrap())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn bookmarks_that_go_elsewhere_stay_as_they_were() {
    use lopdf::{Object, dictionary};
    let list = parse_bookmarks("1 Here\n0 Web\n3 Place\n2\n").unwrap();
    let made = set_bookmarks(&a4(4).to_bytes().unwrap(), &list).unwrap();
    // One goes to a web page, one to the middle of its page.
    let mut doc = lopdf::Document::load_mem(&made).unwrap();
    let page = doc.get_pages()[&3];
    let named = |doc: &lopdf::Document, name: &[u8]| {
        let found = doc.objects.iter().find(|(_, o)| {
            o.as_dict().is_ok_and(|d| {
                d.get(b"Title")
                    .is_ok_and(|t| t.as_str().is_ok_and(|t| t == name))
            })
        });
        *found.unwrap().0
    };
    let web = named(&doc, b"Web");
    let item = doc.get_dictionary_mut(web).unwrap();
    item.set(
        "A",
        dictionary! { "S" => "URI", "URI" => Object::string_literal("https://example.org") },
    );
    let place = named(&doc, b"Place");
    let item = doc.get_dictionary_mut(place).unwrap();
    item.set(
        "Dest",
        vec![page.into(), "XYZ".into(), 0.into(), 400.into(), 0.into()],
    );
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let text = format_bookmarks(&bookmarks(&bytes).unwrap());
    assert_eq!(text, "1 Here\n0 Web\n3 Place\n2 \n");
    // A new one comes first, and the web one gets another name.
    let list = parse_bookmarks(&format!("4 New\n{}", text.replace("Web", "Site"))).unwrap();
    let out = set_bookmarks(&bytes, &list).unwrap();
    assert_eq!(bookmarks(&out).unwrap(), list);
    let doc = lopdf::Document::load_mem(&out).unwrap();
    let site = doc.get_dictionary(named(&doc, b"Site")).unwrap();
    assert!(site.get(b"Dest").is_err());
    let action = site.get(b"A").unwrap().as_dict().unwrap();
    assert!(action.get(b"URI").is_ok());
    let place = doc.get_dictionary(named(&doc, b"Place")).unwrap();
    let dest = place.get(b"Dest").unwrap().as_array().unwrap();
    assert_eq!(dest[3], Object::Integer(400));
}

#[test]
fn viewer_preferences_round_trip() {
    let bytes = a4(3).to_bytes().unwrap();
    assert_eq!(viewer_prefs(&bytes).unwrap(), ViewerPrefs::default());
    let prefs = ViewerPrefs {
        open_page: Some(2),
        layout: Some(Layout::Facing),
        panel: Some(Panel::Thumbnails),
        fit_window: true,
        hide_toolbar: true,
        right_to_left: true,
        ..ViewerPrefs::default()
    };
    let set = set_viewer_prefs(&bytes, &prefs).unwrap();
    assert_eq!(viewer_prefs(&set).unwrap(), prefs);
    assert_eq!(Document::from_bytes(set.clone()).unwrap().page_count(), 3);
    let cleared = set_viewer_prefs(&set, &ViewerPrefs::default()).unwrap();
    let back = viewer_prefs(&cleared).unwrap();
    assert_eq!(back.layout, None);
    assert!(!back.fit_window && !back.right_to_left);
}

#[test]
fn compress_shrinks_pictures_and_never_grows() {
    let dir = temp("compress");
    let bytes = picture_pdf(&dir);
    let (out, report) = compress(&bytes, Strength::Balanced).unwrap();
    assert_eq!(report.before, bytes.len());
    assert!(report.pictures >= 1, "{report:?}");
    assert!(out.len() * 2 < bytes.len(), "{report:?}");
    let doc = Document::from_bytes(out).unwrap();
    assert_eq!(doc.page_count(), 1);
    let px = doc.render(1, 200).unwrap();
    assert!(px.rgba.chunks(4).any(|p| p[0] > 100), "picture still drawn");
    // A file with nothing to gain comes back as it was or smaller.
    let plain = a4(1).to_bytes().unwrap();
    let (same, r) = compress(&plain, Strength::Lossless).unwrap();
    assert!(same.len() <= plain.len() && r.after <= r.before);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn pictures_come_out() {
    let dir = temp("images");
    let bytes = picture_pdf(&dir);
    let doc = Document::from_bytes(bytes).unwrap();
    let out = dir.join("out");
    let files = doc.save_images(&[1], &out, "photo").unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    let back = image::open(&files[0]).unwrap();
    assert_eq!((back.width(), back.height()), (1600, 1200));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn text_and_markdown_come_out() {
    let mut d = a4(2);
    d.number_pages(&[1, 2], Numbering::default()).unwrap();
    let mark = Watermark {
        text: "DRAFT".into(),
        angle: 0.0,
        ..Watermark::default()
    };
    d.watermark(&[1], &mark).unwrap();
    let d = Document::from_bytes(d.to_bytes().unwrap()).unwrap();
    let text = d.text(&[1, 2]).unwrap();
    assert!(text.contains("DRAFT") && text.contains('2'), "{text:?}");
    let md = d.to_markdown(&[1, 2]).unwrap();
    assert!(md.contains("# DRAFT"), "{md:?}");
}

#[test]
fn repair_rebuilds_a_broken_cross_reference_table() {
    let good = a4(3).to_bytes().unwrap();
    let mut broken = good.clone();
    // Point "startxref" at the wrong place.
    let at = broken.windows(9).rposition(|w| w == b"startxref").unwrap();
    for b in &mut broken[at + 10..] {
        if b.is_ascii_digit() {
            *b = b'1';
        }
    }
    let fixed = repair(&broken).unwrap();
    assert_eq!(Document::from_bytes(fixed).unwrap().page_count(), 3);
    assert!(repair(b"not a pdf at all").is_err());
}

// ------------------------------------------------------------- markup

use crate::markup::{Area, Comment, compare, draw_strokes};

/// Fraction of dark pixels in a box (fractions of the drawn page).
fn ink(doc: &Document, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) -> usize {
    let b = doc.render(page, 300).unwrap();
    let mut n = 0;
    for y in (y0 * b.height as f32) as u32..(y1 * b.height as f32) as u32 {
        for x in (x0 * b.width as f32) as u32..(x1 * b.width as f32) as u32 {
            let i = ((y * b.width + x) * 4) as usize;
            if b.rgba[i] < 200 || b.rgba[i + 1] < 200 || b.rgba[i + 2] < 200 {
                n += 1;
            }
        }
    }
    n
}

fn reopen(d: &Document) -> Document {
    Document::from_bytes(d.to_bytes().unwrap()).unwrap()
}

#[test]
fn overlay_puts_a_page_on_top_or_underneath() {
    let mut stamp = a4(1);
    stamp
        .watermark(
            &[1],
            &Watermark {
                text: "PAID".into(),
                ..Watermark::default()
            },
        )
        .unwrap();
    let stamp = reopen(&stamp);
    let mut d = a4(2);
    d.rotate(&[2], 90).unwrap();
    d.overlay(&stamp, 1, &[1, 2], false).unwrap();
    let d = reopen(&d);
    for page in 1..=2 {
        assert!(ink(&d, page, 0.3, 0.3, 0.7, 0.7) > 0, "page {page}");
    }
    let mut under = a4(1);
    under.overlay(&stamp, 1, &[1], true).unwrap();
    assert!(ink(&reopen(&under), 1, 0.3, 0.3, 0.7, 0.7) > 0);
}

#[test]
fn a_picture_watermark_is_in_the_middle_of_every_page() {
    let file = std::env::temp_dir().join(format!("hc-mark-{}.png", std::process::id()));
    let noise = image::RgbaImage::from_fn(300, 150, |x, y| {
        let v = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) as u8;
        image::Rgba([v / 2, v / 3, 40, 255])
    });
    noise.save(&file).unwrap();
    let marked = |count: usize| {
        let mut d = a4(count);
        if count > 1 {
            d.rotate(&[2], 90).unwrap();
        }
        let pages: Vec<usize> = (1..=count).collect();
        d.watermark_picture(&pages, &file, PictureMark::default())
            .unwrap();
        d.to_bytes().unwrap()
    };
    let d = Document::from_bytes(marked(2)).unwrap();
    for page in 1..=2 {
        assert!(ink(&d, page, 0.4, 0.45, 0.6, 0.55) > 0, "page {page}");
        assert_eq!(ink(&d, page, 0.0, 0.0, 0.15, 0.15), 0, "page {page}");
    }
    // The picture is kept once, not once a page.
    let (two, forty) = (marked(2).len(), marked(40).len());
    assert!(forty < two * 2, "{two} bytes, then {forty}");
    assert!(
        a4(1)
            .watermark_picture(
                &[1],
                std::path::Path::new("none.png"),
                PictureMark::default()
            )
            .is_err()
    );
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn one_page_twice_can_be_turned_once() {
    let mut d = a4(3);
    d.rotate(&[3], 90).unwrap();
    let out = reopen(&d.arrange(&[(3, 90), (1, 0), (1, 270), (3, 0)]).unwrap());
    let turns: Vec<i32> = (1..=4).map(|p| out.rotation(p).unwrap()).collect();
    assert_eq!(turns, [180, 0, 270, 90]);
}

#[test]
fn signatures_land_in_their_area() {
    let mut d = a4(2);
    d.rotate(&[2], 270).unwrap();
    let strokes = vec![vec![(0.05, 0.6), (0.3, 0.2), (0.6, 0.8), (0.95, 0.3)]];
    let pic = image::DynamicImage::ImageRgba8(draw_strokes(&strokes, 600, 3.0));
    let box1 = Area::parse("1:0.6,0.8,0.3,0.1").unwrap();
    d.place_image(&pic, box1).unwrap();
    d.place_typed_signature("Omar F.", Area::parse("2:0.1,0.1,0.4,0.1").unwrap())
        .unwrap();
    d.place_typed_signature("عمر فرغل", Area::parse("1:0.1,0.4,0.4,0.1").unwrap())
        .unwrap();
    let d = reopen(&d);
    assert!(ink(&d, 1, 0.1, 0.4, 0.5, 0.5) > 0, "Arabic typed signature");
    assert!(crate::letters(&d.page_text(1).unwrap()).contains("عمرفرغل"));
    assert!(ink(&d, 1, 0.6, 0.8, 0.9, 0.9) > 0);
    assert_eq!(ink(&d, 1, 0.0, 0.0, 1.0, 0.35), 0);
    assert_eq!(ink(&d, 1, 0.0, 0.55, 1.0, 0.75), 0);
    assert!(
        ink(&d, 2, 0.1, 0.1, 0.5, 0.2) > 0,
        "typed, on a turned page"
    );
    assert_eq!(ink(&d, 2, 0.0, 0.3, 1.0, 1.0), 0);
}

#[test]
fn redaction_removes_the_text_under_the_box() {
    let mut d = a4(2);
    d.number_pages(&[1, 2], Numbering::default()).unwrap();
    let mut d = reopen(&d);
    assert!(d.page_text(1).unwrap().contains('1'));
    // Page numbers sit at the bottom middle.
    let n = d
        .redact(&[Area::parse("1:0.3,0.85,0.4,0.15").unwrap()], 100)
        .unwrap();
    assert_eq!(n, 1);
    let d = reopen(&d);
    assert_eq!(d.page_count(), 2);
    assert!(
        d.page_text(1).unwrap().trim().is_empty(),
        "no text survives"
    );
    assert!(
        d.page_text(2).unwrap().contains('2'),
        "other pages untouched"
    );
    assert!(ink(&d, 1, 0.35, 0.9, 0.65, 0.98) > 1000, "black box drawn");
}

#[test]
fn redaction_leaves_no_word_anywhere_in_the_file() {
    use crate::forms::{NewKind, add_field, fields, fill};
    use crate::structure::{Bookmark, bookmarks, set_bookmarks};
    let area = |page, y| Area {
        page,
        x: 0.2,
        y,
        w: 0.5,
        h: 0.05,
    };
    let bytes = a4(2).to_bytes().unwrap();
    let bytes = add_field(&bytes, "patient", &NewKind::Text(false), area(1, 0.1)).unwrap();
    let bytes = add_field(&bytes, "ward", &NewKind::Text(false), area(2, 0.1)).unwrap();
    let bytes = fill(
        &bytes,
        &[
            ("patient".into(), "Zahraqan".into()),
            ("ward".into(), "Seven".into()),
        ],
    )
    .unwrap();
    let mark = |title: &str, page| Bookmark {
        level: 1,
        title: title.into(),
        page,
    };
    let bytes = set_bookmarks(
        &bytes,
        &[mark("Patient Zahraqan", 1), mark("Ward notes", 2)],
    )
    .unwrap();
    let bytes = crate::secure::set_metadata(
        &bytes,
        &[("Title", "Report of Zahraqan"), ("Author", "Dr Zahraqan")],
    )
    .unwrap();

    let mut d = Document::from_bytes(bytes).unwrap();
    d.redact(&[Area::parse("1:0,0,1,1").unwrap()], 100).unwrap();
    let out = d.to_bytes().unwrap();
    // every object, unpacked, as plain and as two-byte text
    let mut raw = lopdf::Document::load_mem(&out).unwrap();
    raw.decompress();
    let mut all = Vec::new();
    raw.save_to(&mut all).unwrap();
    let wide: Vec<u8> = "Zahraqan"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    for word in [b"Zahraqan".as_slice(), &wide] {
        assert!(
            !all.windows(word.len()).any(|w| w == word),
            "the name is still in the file"
        );
    }
    assert!(d.title().is_none());
    let left = fields(&out).unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].name, "ward");
    // the list of bookmarks still leads to the same pages
    let marks = bookmarks(&out).unwrap();
    assert_eq!(marks, [mark("1", 1), mark("Ward notes", 2)]);
}

#[test]
fn comments_are_added_and_listed() {
    let mut d = a4(1);
    let area = Area::parse("1:0.1,0.1,0.3,0.05").unwrap();
    d.comment(area, &Comment::Highlight, [255, 220, 0]).unwrap();
    d.comment(area, &Comment::Rectangle, [220, 0, 0]).unwrap();
    d.comment(area, &Comment::Note("راجع هذا".into()), [255, 200, 0])
        .unwrap();
    d.comment(area, &Comment::Text("Check".into()), [0, 0, 200])
        .unwrap();
    // An Arabic text box is drawn here, joined, and stays a text box.
    let low = Area::parse("1:0.1,0.5,0.4,0.08").unwrap();
    d.comment(
        low,
        &Comment::Text("ملاحظة مهمة: الجرعة 5 mg".into()),
        [0, 0, 0],
    )
    .unwrap();
    let d = reopen(&d);
    let found = d.comments(&[1]).unwrap();
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found.iter().any(|f| f.text == "راجع هذا"));
    let boxed: Vec<_> = found.iter().filter(|f| f.kind == "FreeText").collect();
    assert_eq!(boxed.len(), 2, "{found:?}");
    assert!(boxed.iter().any(|f| f.text == "ملاحظة مهمة: الجرعة 5 mg"));
    assert!(ink(&d, 1, 0.1, 0.1, 0.4, 0.15) > 0, "drawn");
    assert!(ink(&d, 1, 0.1, 0.5, 0.5, 0.58) > 50, "Arabic box drawn");
    if std::env::var_os("HC_KEEP").is_some() {
        d.render(1, 900)
            .unwrap()
            .save_png(&std::env::temp_dir().join("hc-arabic-box.png"))
            .ok();
    }
}

#[test]
fn compare_finds_the_changed_page() {
    let mut a = a4(3);
    a.number_pages(&[1, 2, 3], Numbering::default()).unwrap();
    let a = reopen(&a);
    let mut b = a4(3);
    b.number_pages(&[1, 2, 3], Numbering::default()).unwrap();
    b.watermark(
        &[2],
        &Watermark {
            text: "NEW".into(),
            ..Watermark::default()
        },
    )
    .unwrap();
    let b = reopen(&b);
    let (sheets, found) = compare(&a, &b).unwrap();
    assert_eq!(found.changed, vec![2]);
    assert_eq!(found.text.len(), 1);
    assert_eq!(found.text[0].0, 2);
    assert_eq!(sheets.page_count(), 3);
    let fewer = reopen(&a4(2));
    let (_, found) = compare(&a, &fewer).unwrap();
    assert!(found.changed.contains(&3));
}

#[test]
fn compare_reports_small_changes_to_doses_and_results() {
    let page = |text: &str| {
        let mut d = a4(1);
        d.add_text(Area::parse("1:0.1,0.1,0.8,0.017").unwrap(), text, [0, 0, 0])
            .unwrap();
        reopen(&d)
    };
    for (a, b) in [
        ("Warfarin 6 mg", "Warfarin 9 mg"),
        ("INR <3", "INR >3"),
        ("Glucose 169", "Glucose 196"),
        ("Platelets 10.000", "Platelets 10,000"),
        ("Hb 5.0", "Hb 5,0"),
        ("Allergies none", "Allergies none."),
    ] {
        let (_, found) = compare(&page(a), &page(b)).unwrap();
        assert_eq!(found.changed, [1], "{a} / {b}");
        assert!(!found.text.is_empty(), "{a} / {b}");
        // and seen without the text, as in two scans
        let picture = |t: &str| {
            let b = page(t).render(1, 1800).unwrap();
            let pic = image::RgbaImage::from_raw(b.width, b.height, b.rgba).unwrap();
            let mut d = a4(1);
            d.place_image(&pic.into(), Area::parse("1:0,0,1,1").unwrap())
                .unwrap();
            reopen(&d)
        };
        let (_, found) = compare(&picture(a), &picture(b)).unwrap();
        assert!(found.text.is_empty());
        assert_eq!(found.changed, [1], "{a} / {b}, scanned");
        let (_, same) = compare(&picture(a), &page(a)).unwrap();
        assert!(same.text.len() == 1, "only the text differs: {same:?}");
    }
}

#[test]
fn form_fields_are_added_filled_and_drawn() {
    use crate::forms::{FieldKind, NewKind, add_field, fields, fill};
    use crate::markup::Area;
    let mut d = a4(2);
    d.rotate(&[2], 90).unwrap();
    let bytes = d.to_bytes().unwrap();
    assert!(fields(&bytes).unwrap().is_empty());
    let area = |page, y| Area {
        page,
        x: 0.2,
        y,
        w: 0.5,
        h: 0.05,
    };
    let bytes = add_field(&bytes, "name", &NewKind::Text(false), area(1, 0.1)).unwrap();
    let bytes = add_field(
        &bytes,
        "agree",
        &NewKind::Check,
        Area {
            w: 0.05,
            ..area(1, 0.3)
        },
    )
    .unwrap();
    let options = vec!["Cairo".to_string(), "الإسكندرية".to_string()];
    let bytes = add_field(
        &bytes,
        "city",
        &NewKind::Choice(options.clone()),
        area(2, 0.5),
    )
    .unwrap();
    assert!(add_field(&bytes, "name", &NewKind::Check, area(1, 0.6)).is_err());

    let list = fields(&bytes).unwrap();
    let kinds: Vec<_> = list
        .iter()
        .map(|f| (f.name.as_str(), f.kind, f.page))
        .collect();
    assert_eq!(
        kinds,
        [
            ("name", FieldKind::Text, 1),
            ("agree", FieldKind::Check, 1),
            ("city", FieldKind::Choice, 2)
        ]
    );
    assert_eq!(list[2].options, options);

    let empty = Document::from_bytes(bytes.clone()).unwrap();
    let before_text = ink(&empty, 1, 0.2, 0.1, 0.7, 0.15);
    let before_check = ink(&empty, 1, 0.2, 0.3, 0.25, 0.35);
    let values = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    let filled = fill(
        &bytes,
        &values(&[
            ("name", "Omar Hassan"),
            ("agree", "نعم"),
            ("city", "الإسكندرية"),
        ]),
    )
    .unwrap();
    if std::env::var_os("HC_KEEP").is_some() {
        std::fs::write(std::env::temp_dir().join("hc-form.pdf"), &filled).ok();
    }
    let list = fields(&filled).unwrap();
    assert_eq!(list[0].value, "Omar Hassan");
    assert_eq!(list[1].value, "yes");
    assert_eq!(list[2].value, "الإسكندرية");
    let shown = Document::from_bytes(filled.clone()).unwrap();
    assert!(
        ink(&shown, 1, 0.2, 0.1, 0.7, 0.15) > before_text + 50,
        "typed text drawn"
    );
    assert!(
        ink(&shown, 1, 0.2, 0.3, 0.25, 0.35) > before_check + 10,
        "check drawn"
    );

    // Arabic is drawn joined here, as the boxes' own look.
    let arabic = fill(&bytes, &values(&[("name", "عمر حسن")])).unwrap();
    if std::env::var_os("HC_KEEP").is_some() {
        std::fs::write(std::env::temp_dir().join("hc-form-ar.pdf"), &arabic).ok();
    }
    assert_eq!(fields(&arabic).unwrap()[0].value, "عمر حسن");
    let shown = Document::from_bytes(arabic.clone()).unwrap();
    assert!(ink(&shown, 1, 0.2, 0.1, 0.7, 0.15) > before_text + 10);
    assert!(shown.comments(&[1]).unwrap().is_empty(), "no stamp left");
    if std::env::var_os("HC_KEEP").is_some() {
        for p in [1, 2] {
            Document::from_bytes(filled.clone())
                .unwrap()
                .render(p, 900)
                .unwrap()
                .save_png(&std::env::temp_dir().join(format!("hc-form-{p}.png")))
                .ok();
        }
        shown
            .render(1, 900)
            .unwrap()
            .save_png(&std::env::temp_dir().join("hc-form-ar.png"))
            .ok();
    }

    // Wrong names and values are refused with a reason.
    assert!(fill(&bytes, &values(&[("nope", "x")])).is_err());
    assert!(fill(&bytes, &values(&[("agree", "maybe")])).is_err());
    assert!(fill(&bytes, &values(&[("city", "Giza")])).is_err());
    // Unchecking works.
    let off = fill(&filled, &values(&[("agree", "no")])).unwrap();
    assert_eq!(fields(&off).unwrap()[1].value, "no");
}

#[test]
fn new_text_made_of_letters_already_there_is_saved() {
    let area = Area::parse("1:0.1,0.1,0.4,0.03").unwrap();
    let with = |text: &str| {
        let mut d = a4(1);
        d.add_text(area, text, [0, 0, 0]).unwrap();
        reopen(&d)
    };
    let read = |d: &Document| reopen(d).page_text(1).unwrap().trim().to_string();
    for (line, old, new, want) in [
        ("Hb 13.5 g/dL", "13.5", "15.3", "Hb 15.3 g/dL"),
        ("Dose 250 mg", "250", "205", "Dose 205 mg"),
        ("Page 1", "Page 1", "Page 11", "Page 11"),
        ("high fever", "fever", "high fever", "high high fever"),
    ] {
        let mut d = with(line);
        assert_eq!(d.replace_text(&[1], old, new, true).unwrap(), 1, "{line}");
        assert_eq!(read(&d), want);
        let mut d = with(line);
        d.retype(Area::parse("1:0.05,0.05,0.9,0.12").unwrap(), want)
            .unwrap();
        assert_eq!(read(&d), want, "retyped");
    }
}

/// Right-to-left lines keep their spaces, their numbers and the side they
/// begin at.
#[test]
fn arabic_lines_are_changed_in_place() {
    let area = Area::parse("1:0.1,0.1,0.8,0.02").unwrap();
    let with = |text: &str| {
        let mut d = a4(1);
        d.add_text(area, text, [0, 0, 0]).unwrap();
        reopen(&d)
    };
    let read = |d: &Document| reopen(d).page_text(1).unwrap().trim().to_string();
    // How far the ink reaches: left and right, in parts of the page.
    let ink = |d: &Document| {
        let page = reopen(d).render(1, 600).unwrap();
        let dark: Vec<u32> = (page.rgba.chunks(4).enumerate())
            .filter(|(_, p)| p[0] < 128)
            .map(|(i, _)| i as u32 % page.width)
            .collect();
        let part = |x: Option<&u32>| *x.unwrap() as f32 / page.width as f32;
        (part(dark.iter().min()), part(dark.iter().max()))
    };
    for (line, old, new) in [
        ("تقرير المريضة سارة", "المريضة", "المريض"),
        ("تم الفحص يوم 3/4/2026 في الجناح", "الفحص", "الاختبار"),
        ("المعدل الطبيعي 12-16 للنساء", "للنساء", "للرجال"),
        ("نتيجة Vitamin D طبيعية", "Vitamin D", "Vitamin B12"),
        ("النتيجة 9.8 أقل", "9.8", "10.8"),
    ] {
        let want = line.replace(old, new);
        let mut d = with(line);
        assert_eq!(read(&d), line, "as written");
        let before = ink(&d);
        assert_eq!(d.replace_text(&[1], old, new, true).unwrap(), 1, "{line}");
        assert_eq!(read(&d), want);
        let after = ink(&d);
        assert!((before.1 - after.1).abs() < 0.01, "{before:?} {after:?}");
        assert!(after.0 > 0.0, "off the page: {after:?}");

        // A second change finds what the first one wrote.
        assert_eq!(d.replace_text(&[1], new, old, true).unwrap(), 1);
        assert_eq!(read(&d), line);

        let mut d = with(line);
        d.retype(Area::parse("1:0.02,0.05,0.96,0.12").unwrap(), &want)
            .unwrap();
        assert_eq!(read(&d), want, "retyped");
    }
}

#[test]
fn replacing_leaves_other_numbers_and_words_alone() {
    let mut d = a4(1);
    let at = |y| Area {
        page: 1,
        x: 0.1,
        y,
        w: 0.5,
        h: 0.03,
    };
    d.add_text(at(0.1), "Hb 13.5, record 00123, dose 1 mg", [0, 0, 0])
        .unwrap();
    d.add_text(at(0.2), "K 1.1 and 1,000", [0, 0, 0]).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.replace_text(&[1], "1", "7", true).unwrap(), 1);
    let text = reopen(&d).page_text(1).unwrap();
    assert!(text.contains("Hb 13.5, record 00123, dose 7 mg"), "{text}");
    assert!(text.contains("K 1.1 and 1,000"), "{text}");
    // inside words too, when asked
    assert_eq!(d.replace_text(&[1], "00123", "00124", false).unwrap(), 1);
    assert_eq!(d.replace_text(&[1], "012", "x", true).unwrap(), 0);
    assert_eq!(d.replace_text(&[1], "012", "9", false).unwrap(), 1);
}

#[test]
fn text_is_replaced_retyped_and_added() {
    use crate::markup::Area;
    let mut d = a4(2);
    d.rotate(&[2], 90).unwrap();
    let at = |page, x, y, w| Area {
        page,
        x,
        y,
        w,
        h: 0.03,
    };
    d.add_text(at(1, 0.1, 0.1, 0.35), "Haemoglobin 12.0 g/dL", [0, 0, 0])
        .unwrap();
    d.add_text(at(1, 0.6, 0.1, 0.2), "ref 13.0-17.0", [0, 0, 0])
        .unwrap();
    d.add_text(at(2, 0.1, 0.1, 0.4), "Page two", [0, 0, 0])
        .unwrap();
    d.add_text(at(1, 0.1, 0.5, 0.3), "النتيجة 11.5 g/dL", [0, 0, 0])
        .unwrap();
    let mut d = reopen(&d);

    assert_eq!(d.replace_text(&[1, 2], "12.0", "11.5", true).unwrap(), 1);
    let mut d = reopen(&d);
    let text = d.page_text(1).unwrap();
    assert!(text.contains("Haemoglobin 11.5 g/dL"), "{text}");
    assert!(text.contains("ref 13.0-17.0"), "{text}");
    assert!(!text.contains("12.0"), "{text}");

    // Retype the reference cell only.
    d.retype(at(1, 0.58, 0.09, 0.3), "ref 12.0-16.0").unwrap();
    // On the turned page too.
    d.retype(
        Area {
            h: 0.08,
            ..at(2, 0.05, 0.07, 0.5)
        },
        "Second page",
    )
    .unwrap();
    assert!(
        d.retype(at(1, 0.1, 0.6, 0.3), "x").is_err(),
        "nothing there"
    );
    let mut d = reopen(&d);
    let one = d.page_text(1).unwrap();
    assert!(
        one.contains("ref 12.0-16.0") && one.contains("Haemoglobin 11.5"),
        "{one}"
    );
    assert!(!one.contains("13.0"), "{one}");
    assert!(d.page_text(2).unwrap().contains("Second page"));
    assert!(crate::letters(&one).contains("النتيجة"), "{one}");
    assert_eq!(
        d.replace_text(&[1], "nothing like this", "x", true)
            .unwrap(),
        0
    );
}

#[test]
fn web_optimized_files_open_with_the_same_pages() {
    let mut doc = a4(5);
    doc.number_pages(&[1, 2, 3, 4, 5], Numbering::default())
        .unwrap();
    // Pages that share a font, a picture page and bookmarks.
    let dir = temp("linearize");
    let pic = Document::from_bytes(picture_pdf(&dir)).unwrap();
    let mut bytes = Document::merge(&[&doc, &pic]).unwrap().to_bytes().unwrap();
    let list = vec![Bookmark {
        title: "Two".into(),
        page: 2,
        level: 1,
    }];
    bytes = set_bookmarks(&bytes, &list).unwrap();
    assert!(!crate::linearize::is_linearized(&bytes));

    let web = crate::linearize::linearize(&bytes).unwrap();
    std::fs::write(dir.join("web.pdf"), &web).unwrap();
    assert!(crate::linearize::is_linearized(&web));
    let back = Document::from_bytes(web.clone()).unwrap();
    assert_eq!(back.page_count(), 6);
    for p in 1..=6 {
        assert_eq!(
            back.page_text(p).unwrap(),
            Document::from_bytes(bytes.clone())
                .unwrap()
                .page_text(p)
                .unwrap()
        );
    }
    assert_eq!(bookmarks(&web).unwrap(), list);
    // lopdf reads it too, through either cross-reference table.
    assert_eq!(
        lopdf::Document::load_mem(&web).unwrap().get_pages().len(),
        6
    );
    if std::env::var_os("HC_KEEP").is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
}
