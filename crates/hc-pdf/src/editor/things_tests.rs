//! Pictures and shapes, moved and changed.

use super::tests::drawn;
use super::*;
use crate::Document;

fn open(data: Vec<u8>) -> Document {
    assert!(crate::available(), "PDFium not found; set HC_PDFIUM_DIR");
    Document::from_bytes(data).unwrap()
}

fn page(drawing: &str) -> Document {
    open(drawn(drawing))
}

/// The colour at a point of the page of 300 by 200 points, from its top left.
fn color(doc: &Document, x: f32, y: f32) -> [u8; 3] {
    let b = doc.render(1, 600).unwrap();
    let i = ((y * 2.0) as usize * b.width as usize + (x * 2.0) as usize) * 4;
    [b.rgba[i], b.rgba[i + 1], b.rgba[i + 2]]
}

/// The same drawing, seen.
fn same(a: &Document, b: &Document) {
    let (a, b) = (a.render(1, 600).unwrap(), b.render(1, 600).unwrap());
    let far = (a.rgba.iter().zip(&b.rgba))
        .filter(|(a, b)| a.abs_diff(**b) > 40)
        .count();
    assert!(far < 60, "{far} differ");
}

fn go(doc: &mut Document, n: usize, change: Change) -> Vec<usize> {
    doc.change_things(1, &[(n, change)]).unwrap()
}

fn close(a: [f32; 4], b: [f32; 4]) {
    let far = a.iter().zip(&b).any(|(a, b)| (a - b).abs() > 0.1);
    assert!(!far, "{a:?} is not {b:?}");
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

/// Moves by so many points.
fn by(x: f64, y: f64) -> Change {
    Change::Place([1.0, 0.0, 0.0, 1.0, x, y])
}

#[test]
fn the_things_of_a_page_are_listed_from_the_lowest_up() {
    let doc = page(
        "1 1 1 rg 0 0 300 200 re f \
         0.5 0 0 RG 4 w 20 180 m 120 180 l S \
         0 0 1 rg 20 20 40 30 re f \
         q 60 0 0 40 100 20 cm /P1 Do Q \
         BT /F1 12 Tf 40 160 Td (Text) Tj ET \
         q 1 0 0 1 200 20 cm /X1 Do Q",
    );
    let things = doc.things(1).unwrap();
    assert_eq!(things.size, (300.0, 200.0));
    let [line, area, picture, group] = &things.list[..] else {
        panic!("{:#?}", things.list);
    };
    assert_eq!((line.kind, line.fill), (ThingKind::Shape, None));
    assert_eq!(line.stroke, Some(Some([128, 0, 0])));
    assert!((line.width - 4.0).abs() < 0.01);
    close(line.bounds, [18.0, 18.0, 122.0, 22.0]);
    assert_eq!((area.fill, area.stroke), (Some(Some(BLUE)), None));
    close(area.bounds, [20.0, 150.0, 60.0, 180.0]);
    assert_eq!(
        (picture.kind, picture.pixels),
        (ThingKind::Picture, Some((2, 2)))
    );
    close(picture.bounds, [100.0, 140.0, 160.0, 180.0]);
    assert_eq!(group.kind, ThingKind::Group);
    close(group.bounds, [200.0, 140.0, 280.0, 180.0]);
}

#[test]
fn a_picture_is_moved_sized_turned_and_flipped() {
    let start = "q 80 0 0 80 20 100 cm /P1 Do Q";
    let mut doc = page(start);
    assert_eq!(color(&doc, 30.0, 30.0), RED);
    assert_eq!(go(&mut doc, 0, by(100.0, 50.0)), [0]);
    close(
        doc.things(1).unwrap().list[0].bounds,
        [120.0, 70.0, 200.0, 150.0],
    );
    assert_eq!(color(&doc, 130.0, 80.0), RED);
    assert_eq!(color(&doc, 30.0, 30.0), WHITE);
    // Half as wide, from its left edge.
    go(&mut doc, 0, Change::Place([0.5, 0.0, 0.0, 1.0, 60.0, 0.0]));
    close(
        doc.things(1).unwrap().list[0].bounds,
        [120.0, 70.0, 160.0, 150.0],
    );

    // A quarter to the right around its middle: red goes to the right.
    let mut doc = page(start);
    go(
        &mut doc,
        0,
        Change::Place([0.0, 1.0, -1.0, 0.0, 120.0, 0.0]),
    );
    assert_eq!(color(&doc, 90.0, 30.0), RED);
    assert_eq!(color(&doc, 30.0, 30.0), BLUE);
    // Flipped: left is right.
    let mut doc = page(start);
    go(
        &mut doc,
        0,
        Change::Place([-1.0, 0.0, 0.0, 1.0, 120.0, 0.0]),
    );
    assert_eq!(color(&doc, 90.0, 30.0), RED);
    assert_eq!(color(&doc, 30.0, 30.0), GREEN);
    // A small turn: the frame turns with it.
    let (s, c) = 0.2_f64.sin_cos();
    go(&mut doc, 0, Change::Place([c, s, -s, c, 40.0, -5.0]));
    let f = doc.things(1).unwrap().list[0].frame;
    let angle = (f[1][1] - f[0][1]).atan2(f[1][0] - f[0][0]);
    assert!((angle - 0.2).abs() < 0.01, "{angle}");
    let flat = doc.change_things(1, &[(0, Change::Place([0.0; 6]))]);
    assert!(flat.is_err());
}

#[test]
fn what_a_clip_hides_stays_hidden_when_a_thing_moves() {
    // Deep in saved states, under clips, with text drawn after it.
    let drawing = "q 1 0 0 1 10 10 cm 0.5 0 0.5 rg q 0 0 40 80 re W n \
        q 80 0 0 80 0 0 cm /P1 Do Q 0 80 10 10 re f Q 60 0 20 20 re f Q \
        BT /F1 12 Tf 40 160 Td (Text) Tj ET";
    let mut doc = page(drawing);
    let picture = doc.things(1).unwrap().list[0].clone();
    assert!(picture.cut);
    close(picture.bounds, [10.0, 110.0, 50.0, 190.0]);
    go(&mut doc, 0, by(150.0, -100.0));
    let picture = doc.things(1).unwrap().list[0].clone();
    close(picture.bounds, [160.0, 10.0, 200.0, 90.0]);
    assert_eq!(color(&doc, 165.0, 15.0), RED);
    assert_eq!(color(&doc, 210.0, 15.0), WHITE);
    // What was drawn after it is where it was.
    assert_eq!(color(&doc, 80.0, 180.0), [128, 0, 128]);
    assert_eq!(doc.text_blocks(1).unwrap().len(), 1);
    // The hidden half can be shown again.
    go(&mut doc, 0, Change::Whole);
    close(
        doc.things(1).unwrap().list[0].bounds,
        [160.0, 10.0, 240.0, 90.0],
    );
    assert_eq!(color(&doc, 210.0, 15.0), GREEN);
}

#[test]
fn a_picture_is_cropped_and_stays_so() {
    let mut doc = page("q 80 0 0 80 20 100 cm /P1 Do Q BT /F1 12 Tf 40 40 Td (Text) Tj ET");
    go(&mut doc, 0, Change::Crop([0.0, 0.0, 0.5, 0.25]));
    close(
        doc.things(1).unwrap().list[0].bounds,
        [20.0, 20.0, 60.0, 80.0],
    );
    assert_eq!(color(&doc, 70.0, 30.0), WHITE);
    go(&mut doc, 0, by(100.0, 0.0));
    close(
        doc.things(1).unwrap().list[0].bounds,
        [120.0, 20.0, 160.0, 80.0],
    );
    // The engine writes the page anew for text; the crop is kept.
    let block = doc.text_blocks(1).unwrap().remove(0);
    let mut content = block.content;
    content.set_text("Other");
    doc.write_block(1, 0, &content).unwrap();
    close(
        doc.things(1).unwrap().list[0].bounds,
        [120.0, 20.0, 160.0, 80.0],
    );
    assert!(
        doc.change_things(1, &[(0, Change::Crop([0.6, 0.0, 0.5, 0.0]))])
            .is_err()
    );
}

#[test]
fn shapes_keep_their_thickness_and_take_other_colours() {
    let mut doc = page("2 0 0 2 0 0 cm 1 w 10 60 40 30 re S 0 g 60 60 m 90 90 l 90 60 l f");
    let first = doc.things(1).unwrap().list[0].clone();
    close(first.bounds, [19.0, 19.0, 101.0, 81.0]);
    // Three times as wide from its left edge; the line stays two points.
    go(&mut doc, 0, Change::Place([3.0, 0.0, 0.0, 1.0, -40.0, 0.0]));
    let wide = doc.things(1).unwrap().list[0].clone();
    close(wide.bounds, [19.0, 19.0, 261.0, 81.0]);
    assert!((wide.width - 2.0).abs() < 0.01);
    go(&mut doc, 0, Change::Stroke(Some(BLUE)));
    go(&mut doc, 0, Change::Width(6.0));
    go(&mut doc, 0, Change::Fill(Some(GREEN)));
    let now = doc.things(1).unwrap().list[0].clone();
    assert_eq!(
        (now.stroke, now.fill),
        (Some(Some(BLUE)), Some(Some(GREEN)))
    );
    assert!((now.width - 6.0).abs() < 0.01);
    assert_eq!(color(&doc, 21.0, 50.0), BLUE);
    assert_eq!(color(&doc, 60.0, 50.0), GREEN);
    // The other shape is still black.
    assert_eq!(color(&doc, 170.0, 70.0), [0; 3]);
    go(&mut doc, 0, Change::Stroke(None));
    assert_eq!(doc.things(1).unwrap().list[0].stroke, None);
    assert!(doc.change_things(1, &[(0, Change::Fill(None))]).is_err());
    let picture = &mut page("q 80 0 0 80 20 100 cm /P1 Do Q");
    assert!(
        picture
            .change_things(1, &[(0, Change::Fill(Some(RED)))])
            .is_err()
    );
}

/// Not as it should be written, but readers draw it.
#[test]
fn settings_between_a_path_and_its_paint_hold() {
    let mut doc = page("20 100 80 80 re 0 0 1 rg 3 w f 0 0 40 40 re f");
    go(&mut doc, 0, by(100.0, 0.0));
    close(
        doc.things(1).unwrap().list[0].bounds,
        [120.0, 20.0, 200.0, 100.0],
    );
    assert_eq!(color(&doc, 150.0, 50.0), BLUE);
    assert_eq!(color(&doc, 20.0, 180.0), BLUE);
    go(&mut doc, 0, Change::Fill(Some(RED)));
    assert_eq!(color(&doc, 150.0, 50.0), RED);
    go(&mut doc, 0, Change::Delete);
    assert_eq!(color(&doc, 20.0, 180.0), BLUE);
}

#[test]
fn a_shape_that_is_a_clip_too_can_go() {
    let mut doc = page("q 20 100 80 80 re W* f 0 1 0 rg 0 0 60 200 re f Q");
    assert_eq!(color(&doc, 80.0, 50.0), [0; 3]);
    go(&mut doc, 0, Change::Delete);
    // What it cut is still cut.
    assert_eq!(color(&doc, 80.0, 50.0), WHITE);
    assert_eq!(color(&doc, 30.0, 50.0), GREEN);
    assert_eq!(color(&doc, 10.0, 50.0), WHITE);
}

#[test]
fn a_deleted_picture_is_not_in_the_file_any_more() {
    let mut doc = page("q 80 0 0 80 20 100 cm /P1 Do Q");
    let has = |doc: &Document| {
        let file = parse(&doc.to_bytes().unwrap()).unwrap();
        (file.objects.values().filter_map(|o| o.as_stream().ok()))
            .filter(|s| {
                s.dict
                    .get(b"Subtype")
                    .and_then(|n| n.as_name())
                    .is_ok_and(|n| n == b"Image")
            })
            .count()
    };
    assert_eq!(has(&doc), 1);
    go(&mut doc, 0, Change::Delete);
    // The group X1, which the page can name, has it as well.
    assert_eq!(doc.things(1).unwrap().list.len(), 0);
    assert_eq!(has(&doc), 1);
    let mut doc = page("q 80 0 0 80 20 100 cm /P1 Do Q /X1 Do");
    doc.change_things(1, &[(0, Change::Delete), (1, Change::Delete)])
        .unwrap();
    assert_eq!(has(&doc), 0);
}

#[test]
fn over_and_under() {
    // Three boxes that overlap, and one far away.
    let drawing = "1 0 0 rg 20 100 60 60 re f 0 1 0 rg 40 100 60 60 re f \
        0 0 1 rg 60 100 60 60 re f 0 g 200 20 20 20 re f";
    let order = |doc: &Document| -> Vec<[u8; 3]> {
        (doc.things(1).unwrap().list.iter())
            .map(|t| t.fill.unwrap().unwrap())
            .collect()
    };
    let black = [0; 3];
    let mut doc = page(drawing);
    assert_eq!(go(&mut doc, 0, Change::Front), [3]);
    assert_eq!(order(&doc), [GREEN, BLUE, black, RED]);
    assert_eq!(color(&doc, 70.0, 70.0), RED);
    assert_eq!(go(&mut doc, 3, Change::Back), [0]);
    assert_eq!(order(&doc), [RED, GREEN, BLUE, black]);
    assert_eq!(go(&mut doc, 0, Change::Forward), [1]);
    assert_eq!(order(&doc), [GREEN, RED, BLUE, black]);
    assert_eq!(color(&doc, 50.0, 70.0), RED);
    assert_eq!(go(&mut doc, 2, Change::Backward), [1]);
    assert_eq!(order(&doc), [GREEN, BLUE, RED, black]);
    // Nothing lies over the last.
    assert!(doc.change_things(1, &[(3, Change::Forward)]).is_err());
    // Two at once keep their order.
    let two = [(0, Change::Front), (1, Change::Front)];
    assert_eq!(doc.change_things(1, &two).unwrap(), [2, 3]);
    assert_eq!(order(&doc), [RED, black, GREEN, BLUE]);
}

#[test]
fn a_thing_goes_under_text_and_over_it() {
    let mut doc = page(
        "1 1 1 rg 0 0 300 200 re f BT 0 g /F1 40 Tf 40 100 Td (HHHH) Tj ET \
         1 0 0 rg 30 90 100 50 re f",
    );
    let dark = |doc: &Document| {
        let b = doc.render(1, 600).unwrap();
        b.rgba.chunks(4).filter(|p| p[0] < 60 && p[1] < 60).count()
    };
    let none = dark(&doc);
    go(&mut doc, 0, Change::Backward);
    assert!(dark(&doc) > none + 500, "{none} {}", dark(&doc));
    go(&mut doc, 0, Change::Front);
    assert_eq!(dark(&doc), none);
    // The paper stays below everything.
    go(&mut doc, 0, Change::Back);
    assert_eq!(color(&doc, 32.0, 65.0), RED);
}

fn png(color: [u8; 4], w: u32, h: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(w, h, image::Rgba(color));
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn a_picture_is_replaced_in_its_frame() {
    let mut doc = page("q 80 0 0 80 20 100 cm /P1 Do Q");
    let now = go(
        &mut doc,
        0,
        Change::Replace(png([10, 200, 30, 255], 20, 10)),
    );
    assert_eq!(now, [0]);
    let thing = doc.things(1).unwrap().list[0].clone();
    assert_eq!(thing.pixels, Some((20, 10)));
    close(thing.bounds, [20.0, 40.0, 100.0, 80.0]);
    assert_eq!(color(&doc, 60.0, 60.0), [10, 200, 30]);
    let bad = doc.change_things(1, &[(0, Change::Replace(b"no picture".to_vec()))]);
    assert!(bad.is_err());
}

#[test]
fn a_picture_is_added_with_its_see_through_parts() {
    let doc = page("1 0 0 rg 20 100 80 80 re f");
    let bytes = doc.to_bytes().unwrap();
    let place = Some([40.0, 40.0, 20.0, 20.0]);
    let (new, n) = add_picture(&bytes, 1, &png([0, 0, 255, 128], 8, 8), place).unwrap();
    let doc = open(new);
    assert_eq!(n, 1);
    close(
        doc.things(1).unwrap().list[1].bounds,
        [40.0, 40.0, 60.0, 60.0],
    );
    let [r, g, b] = color(&doc, 50.0, 50.0);
    assert!(
        r.abs_diff(127) < 4 && g == 0 && b.abs_diff(128) < 4,
        "{r} {g} {b}"
    );
    // Without a place: its own size in the middle.
    let (new, n) = add_picture(&bytes, 1, &png([0, 0, 255, 255], 75, 75), None).unwrap();
    close(
        open(new).things(1).unwrap().list[n].bounds,
        [132.0, 82.0, 168.0, 118.0],
    );
}

#[test]
fn a_photo_goes_in_as_it_is() {
    let photo = image::RgbImage::from_pixel(32, 16, image::Rgb([200, 40, 40]));
    let mut jpg = std::io::Cursor::new(Vec::new());
    photo.write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
    let jpg = jpg.into_inner();
    let doc = page("");
    let (new, n) = add_picture(&doc.to_bytes().unwrap(), 1, &jpg, None).unwrap();
    let (back, ending) = open(new).picture_file(1, n).unwrap();
    assert_eq!((back == jpg, ending), (true, "jpg"));
}

#[test]
fn a_picture_is_saved_whole_from_a_clip_and_a_group() {
    let doc = page("q 20 100 10 10 re W n 80 0 0 80 20 100 cm /P1 Do Q");
    let (png, ending) = doc.picture_file(1, 0).unwrap();
    assert_eq!(ending, "png");
    let picture = image::load_from_memory(&png).unwrap().to_rgb8();
    assert_eq!(picture.dimensions(), (2, 2));
    assert_eq!(picture.get_pixel(1, 0).0, GREEN);
    let inline = page("q 90 0 0 90 9 9 cm BI /W 1 /H 1 /CS /G /BPC 8 ID \x60 EI Q");
    assert!(inline.picture_file(1, 0).is_ok());
}

#[test]
fn a_group_is_taken_apart() {
    // The page's P1 is the group's P1; its own F1 is not used there.
    let mut doc = page("q 1 0 0 1 100 20 cm /X1 Do Q");
    let was = open(doc.to_bytes().unwrap());
    let things = doc.things(1).unwrap();
    assert_eq!(things.list.len(), 1);
    go(&mut doc, 0, Change::Apart);
    same(&was, &doc);
    let things = doc.things(1).unwrap().list;
    let kinds: Vec<ThingKind> = things.iter().map(|t| t.kind).collect();
    assert_eq!(kinds, [ThingKind::Shape, ThingKind::Picture]);
    go(&mut doc, 1, by(0.0, -60.0));
    assert_eq!(color(&doc, 150.0, 95.0), RED);
    let single = &mut page("0 0 20 20 re f");
    assert!(single.change_things(1, &[(0, Change::Apart)]).is_err());
}

#[test]
fn what_was_put_away_for_the_engine_can_still_be_changed() {
    let mut doc = page(
        "0.2 0.8 0 0.1 k 20 20 80 80 re f q 20 120 200 50 re W n /S1 sh Q \
         BT 0 g /F1 12 Tf 140 60 Td (Text) Tj ET",
    );
    let before = doc.things(1).unwrap().list;
    let mut content = doc.text_blocks(1).unwrap().remove(0).content;
    content.set_text("Other");
    doc.write_block(1, 0, &content).unwrap();
    let after = doc.things(1).unwrap().list;
    assert_eq!(after.len(), before.len());
    for (a, b) in after.iter().zip(&before) {
        assert_eq!((a.kind, a.fill, a.stroke), (b.kind, b.fill, b.stroke));
        close(a.bounds, b.bounds);
    }
    go(&mut doc, 1, by(20.0, 100.0));
    close(
        doc.things(1).unwrap().list[1].bounds,
        [40.0, 130.0, 240.0, 180.0],
    );
    assert_eq!(color(&doc, 100.0, 50.0), WHITE);
    // The colours went along: red to the left, blue to the right.
    let ([r, ..], [_, _, b]) = (color(&doc, 45.0, 140.0), color(&doc, 235.0, 140.0));
    assert!(r > 200 && b > 150, "{r} {b}");
}

#[test]
fn a_thing_is_copied() {
    let mut doc = page("q 20 100 40 80 re W n 80 0 0 80 20 100 cm /P1 Do Q 0 0 9 9 re f");
    assert_eq!(go(&mut doc, 0, Change::Copy(moved(100.0, 10.0))), [2]);
    let list = doc.things(1).unwrap().list;
    close(list[0].bounds, [20.0, 20.0, 60.0, 100.0]);
    close(list[2].bounds, [120.0, 30.0, 160.0, 110.0]);
}

#[test]
fn a_thing_becomes_see_through() {
    let mut doc = page("1 0 0 rg 20 100 80 80 re f");
    go(&mut doc, 0, Change::Cover(0.5));
    assert!((doc.things(1).unwrap().list[0].cover - 0.5).abs() < 0.01);
    let [r, g, _] = color(&doc, 50.0, 50.0);
    assert!(r == 255 && g.abs_diff(127) < 4, "{g}");
    go(&mut doc, 0, Change::Cover(1.0));
    assert_eq!(color(&doc, 50.0, 50.0), RED);
}

#[test]
fn a_turned_page_and_real_files_stay_as_they_are() {
    for data in [
        &include_bytes!("../../samples/browser.pdf")[..],
        include_bytes!("../../samples/office.pdf"),
        include_bytes!("../../samples/arabic-browser.pdf"),
        include_bytes!("../../samples/arabic-office.pdf"),
        include_bytes!("../../samples/made.pdf"),
    ] {
        let was = open(data.to_vec());
        for page in 1..=was.page_count() {
            let things = was.things(page).unwrap();
            let size = was.page_size(page).unwrap();
            assert!(
                (things.size.0 - size.width).abs() < 0.5,
                "{:?}",
                things.size
            );
            for n in 0..things.list.len().min(12) {
                if things.list[n].locked.is_some() {
                    continue;
                }
                // Moved away and back: the page looks as before.
                let mut doc = open(data.to_vec());
                let now = doc.change_things(page, &[(n, by(30.0, 20.0))]).unwrap();
                assert_eq!(now, [n]);
                let there = doc.things(page).unwrap().list[n].bounds;
                let b = things.list[n].bounds;
                close(there, [b[0] + 30.0, b[1] + 20.0, b[2] + 30.0, b[3] + 20.0]);
                doc.change_things(page, &[(n, by(-30.0, -20.0))]).unwrap();
                let (a, b) = (
                    was.render(page, 500).unwrap(),
                    doc.render(page, 500).unwrap(),
                );
                let far = (a.rgba.iter().zip(&b.rgba))
                    .filter(|(a, b)| a.abs_diff(**b) > 60)
                    .count();
                assert!(far < 40, "page {page}, thing {n}: {far} differ");
            }
        }
    }
}

/// What the engine does not know is still there after any tool that adds to
/// a page or changes its text.
#[test]
fn other_tools_leave_the_drawings_as_they_are() {
    let start = "0.2 0.8 0 0.1 k 20 20 80 80 re f q 20 120 200 50 re W n /S1 sh Q \
        BT 0 g /F1 12 Tf 140 60 Td (Text) Tj ET";
    let area = || crate::markup::Area::parse("1:0.5,0.7,0.2,0.1").unwrap();
    let picture = image::DynamicImage::new_rgb8(4, 4);
    type Tool<'a> = (
        &'a str,
        Box<dyn Fn(&mut Document) -> crate::Result<()> + 'a>,
    );
    let tools: [Tool; 4] = [
        ("picture", Box::new(|d| d.place_image(&picture, area()))),
        ("text", Box::new(|d| d.add_text(area(), "New", [0; 3]))),
        (
            "name",
            Box::new(|d| d.place_typed_signature("Name", area())),
        ),
        (
            "replace",
            Box::new(|d| d.replace_text(&[1], "Text", "Next", true).map(|_| ())),
        ),
    ];
    for (name, tool) in tools {
        let mut doc = page(start);
        tool(&mut doc).unwrap();
        let doc = open(doc.to_bytes().unwrap());
        let ([r, ..], [_, _, b]) = (color(&doc, 25.0, 50.0), color(&doc, 215.0, 50.0));
        assert!(r > 200 && b > 150, "{name}: {r} {b}");
        let file = parse(&doc.to_bytes().unwrap()).unwrap();
        let first = read(&file, 1).unwrap().list.remove(0);
        assert_eq!(first.fill, Some(Some([184, 46, 229])), "{name}");
    }
}

#[test]
fn things_are_carried_to_another_file() {
    let from = page(
        "0 0 1 rg 20 20 40 30 re f \
         q 0 0 300 60 re W n q 60 0 0 80 100 20 cm /P1 Do Q Q \
         q 1 0 0 1 200 20 cm /X1 Do Q",
    );
    let mut from = Drawn::open(&from.to_bytes().unwrap()).unwrap();
    let was = from.things(1).unwrap().list;
    let lifted = from.lift(1, &[1, 0, 2]).unwrap();

    // Into an empty file.
    let mut to = Drawn::open(&page("").to_bytes().unwrap()).unwrap();
    assert_eq!(to.put(1, &lifted, (0.0, 0.0)).unwrap(), [0, 1, 2]);
    let other = open(to.to_bytes().unwrap());
    same(&other, &open(from.to_bytes().unwrap()));

    // And beside themselves, in the same file; there they can be changed.
    let new = from.put(1, &lifted, (0.0, -100.0)).unwrap();
    assert_eq!(new, [3, 4, 5]);
    let list = from.things(1).unwrap().list;
    for (n, was) in new.iter().zip(&was) {
        let [l, t, r, b] = was.bounds;
        close(list[*n].bounds, [l, t - 100.0, r, b - 100.0]);
        assert_eq!(list[*n].kind, was.kind);
    }
    from.change(1, &[(3, Change::Fill(Some(RED)))]).unwrap();
    let doc = open(from.to_bytes().unwrap());
    assert_eq!(color(&doc, 40.0, 65.0), RED);
    assert_eq!(color(&doc, 40.0, 165.0), BLUE);
}
