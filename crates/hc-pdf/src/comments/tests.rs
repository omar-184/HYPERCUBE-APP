use super::*;
use crate::{Document, PageSize};

fn sheet(turn: i64) -> Vec<u8> {
    let size = PageSize {
        width: if turn % 180 == 0 { 400.0 } else { 600.0 },
        height: if turn % 180 == 0 { 600.0 } else { 500.0 },
    };
    let made = Document::blank(&[size; 2]).unwrap().to_bytes().unwrap();
    let mut doc = load(&made).unwrap();
    for (_, id) in doc.get_pages() {
        doc.get_dictionary_mut(id).unwrap().set("Rotate", turn);
    }
    write(&mut doc).unwrap()
}

fn quad(l: f32, t: f32, r: f32, b: f32) -> Vec<[f32; 2]> {
    vec![[l, t], [r, t], [r, b], [l, b]]
}

/// One of each kind, spread over the page.
fn one_of_each() -> Vec<New> {
    use Kind::*;
    let mut out = Vec::new();
    for (kind, lines, text) in [
        (Highlight, vec![quad(40., 40., 200., 55.)], "seen"),
        (Underline, vec![quad(40., 70., 200., 85.)], ""),
        (StrikeOut, vec![quad(40., 100., 200., 115.)], ""),
        (Squiggly, vec![quad(40., 130., 200., 145.)], ""),
        (Note, vec![vec![[250., 40.]]], "Check this"),
        (
            Text,
            vec![vec![[220., 80.], [380., 140.]]],
            "Two words\nمرحبا بكم",
        ),
        (Pen, vec![vec![[40., 170.], [80., 200.], [120., 170.]]], ""),
        (Marker, vec![vec![[160., 180.], [220., 180.]]], ""),
        (Line, vec![vec![[40., 230.], [120., 260.]]], ""),
        (Arrow, vec![vec![[160., 230.], [240., 260.]]], ""),
        (Box, vec![vec![[40., 290.], [120., 340.]]], ""),
        (Ellipse, vec![vec![[160., 290.], [240., 340.]]], ""),
        (
            Polygon,
            vec![vec![[40., 370.], [120., 380.], [80., 420.]]],
            "",
        ),
        (
            Polyline,
            vec![vec![[160., 370.], [240., 380.], [200., 420.]]],
            "",
        ),
        (Stamp, vec![vec![[40., 450.], [200., 500.]]], "APPROVED"),
        (Stamp, vec![vec![[220., 450.], [380., 500.]]], "معتمد"),
    ] {
        let mut new = New::new(kind, lines);
        new.text = text.into();
        new.author = "عمر".into();
        out.push(new);
    }
    out
}

/// The pages drawn, and whether something that is not white is in a box.
fn inked(bytes: &[u8], b: [f32; 4]) -> bool {
    let doc = Document::from_bytes(bytes.to_vec()).unwrap();
    let wide = Comments::open(bytes).unwrap().page_size(1).unwrap().0;
    let shot = doc.render(1, 800).unwrap();
    let k = 800.0 / wide;
    let [l, t, r, b] = b.map(|v| (v * k) as u32);
    (t..b.min(shot.height)).any(|y| {
        (l..r.min(shot.width)).any(|x| {
            let i = ((y * shot.width + x) * 4) as usize;
            shot.rgba[i..i + 3] != [255, 255, 255]
        })
    })
}

#[test]
fn every_kind_is_written_seen_and_read_back() {
    for turn in [0, 90, 180, 270] {
        let mut file = Comments::open(&sheet(turn)).unwrap();
        let all = one_of_each();
        for new in &all {
            file.add(1, new).unwrap();
        }
        let bytes = file.to_bytes().unwrap();
        if let Ok(folder) = std::env::var("HC_SHOTS") {
            let doc = Document::from_bytes(bytes.clone()).unwrap();
            let shot = doc.render(1, 1200).unwrap();
            shot.save_png(&std::path::Path::new(&folder).join(format!("comments-{turn}.png")))
                .unwrap();
        }
        let found = Comments::open(&bytes).unwrap().list(1).unwrap();
        assert_eq!(found.len(), all.len());
        for (new, c) in all.iter().zip(&found) {
            assert_eq!((new.kind, &new.text), (c.kind, &c.text));
            assert_eq!(c.author, "عمر");
            assert_eq!(c.style.color, new.style.color, "{:?}", c.kind);
            assert_eq!(c.style.ends, new.style.ends);
            assert!(c.when.is_some() && c.looks && !c.locked && !c.hidden);
            let boxed = matches!(
                new.kind,
                Kind::Box | Kind::Ellipse | Kind::Text | Kind::Stamp
            );
            if boxed {
                let [a, b] = new.lines[0][..] else { panic!() };
                let was = [a[0], a[1], b[0], b[1]];
                let near = was.iter().zip(&c.bounds).all(|(a, b)| (a - b).abs() < 0.1);
                assert!(near, "{:?} {turn}: {was:?} {:?}", c.kind, c.bounds);
            } else if new.kind != Kind::Note {
                for (a, b) in new.lines.iter().flatten().zip(c.lines.iter().flatten()) {
                    let near = (a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1;
                    assert!(near, "{:?} {turn}: {a:?} {b:?}", c.kind);
                }
            }
            assert!(inked(&bytes, c.bounds), "{:?} at {turn}", c.kind);
        }
        assert!(!inked(&bytes, [0., 520., 400., 595.]));
    }
}

#[test]
fn comments_are_moved_sized_and_coloured() {
    let mut file = Comments::open(&sheet(90)).unwrap();
    let mut new = New::new(Kind::Box, vec![vec![[100., 100.], [150., 140.]]]);
    new.style.fill = Some([0, 0, 255]);
    let n = file.add(1, &new).unwrap();
    file.change(1, n, &[Change::Move([200., 50.])]).unwrap();
    let c = file.list(1).unwrap().remove(0);
    assert_eq!(c.bounds.map(f32::round), [300., 150., 350., 190.]);
    let bytes = file.to_bytes().unwrap();
    assert!(inked(&bytes, c.bounds) && !inked(&bytes, [90., 90., 160., 145.]));
    let changes = [
        Change::Size([310., 160., 410., 260.]),
        Change::Color([1, 2, 3]),
        Change::Fill(None),
        Change::Width(5.0),
        Change::Cover(0.5),
        Change::Text("why?".into()),
    ];
    file.change(1, n, &changes).unwrap();
    let c = file.list(1).unwrap().remove(0);
    assert_eq!(c.bounds.map(f32::round), [310., 160., 410., 260.]);
    let s = &c.style;
    assert_eq!((s.color, s.fill, s.width), ([1, 2, 3], None, 5.0));
    assert!((s.cover - 0.5).abs() < 0.01 && c.text == "why?");
    // What lies on words stays there.
    let on = New::new(Kind::Highlight, vec![quad(10., 10., 60., 20.)]);
    let n = file.add(1, &on).unwrap();
    assert!(file.change(1, n, &[Change::Move([1., 1.])]).is_err());
}

#[test]
fn a_text_box_grows_with_its_words() {
    let mut file = Comments::open(&sheet(0)).unwrap();
    let mut new = New::new(Kind::Text, vec![vec![[50., 50.], [130., 70.]]]);
    new.text = "short".into();
    let n = file.add(2, &new).unwrap();
    let long = "A sentence that needs more than one line, ومعه كلمات عربية".to_string();
    file.change(2, n, &[Change::Text(long.clone())]).unwrap();
    let c = file.list(2).unwrap().remove(0);
    assert_eq!(c.text, long);
    assert!(c.bounds[3] > 110.0 && c.bounds[2] < 131.0, "{:?}", c.bounds);
    let error = file.change(2, n, &[Change::Text("漢字".into())]);
    assert!(error.unwrap_err().to_string().contains("漢"));
}

#[test]
fn answers_go_with_what_they_answer() {
    let mut file = Comments::open(&sheet(0)).unwrap();
    let mut new = New::new(Kind::Note, vec![vec![[50., 50.]]]);
    new.text = "A secret question".into();
    let first = file.add(1, &new).unwrap();
    new.text = "Another".into();
    file.add(1, &new).unwrap();
    let answer = file.answer(1, first, "نعم", "Omar").unwrap();
    file.answer(1, answer, "Good", "A").unwrap();
    let list = file.list(1).unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(
        (list[2].answers, list[3].answers),
        (Some(first), Some(answer))
    );
    assert_eq!((&*list[2].text, &*list[2].author), ("نعم", "Omar"));
    assert!(list[2].hidden && !list[0].hidden);
    file.delete(1, &[first]).unwrap();
    let list = file.list(1).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].text, "Another");
    let bytes = file.to_bytes().unwrap();
    assert!(!bytes.windows(8).any(|w| w == b"question"));
    assert!(file.delete(1, &[7]).is_err());
}

/// What other programs write: corners round the box, a comment written into
/// the page's list, a state, a group, a locked one, a popup, a link.
#[test]
fn comments_of_other_programs_are_read() {
    let mut doc = load(&sheet(0)).unwrap();
    let page = doc.get_pages()[&1];
    let quads = [50, 500, 150, 500, 150, 515, 50, 515].map(Object::Integer);
    let main = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Highlight",
        "Rect" => vec![50.into(), 500.into(), 150.into(), 515.into()],
        "QuadPoints" => quads.to_vec(),
        "RC" => Object::string_literal("<body><p>Rich &amp; plain</p></body>"),
        "M" => Object::string_literal("D:20250102030405+02'00'"),
    });
    let state = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![0.into(); 4],
        "IRT" => main, "State" => Object::string_literal("Accepted"),
        "StateModel" => Object::string_literal("Review"),
    });
    let part = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Caret", "Rect" => vec![0.into(); 4],
        "IRT" => main, "RT" => "Group", "F" => 128,
    });
    let popup = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Popup", "Rect" => vec![0.into(); 4], "Parent" => main,
    });
    let inline = dictionary! {
        "Type" => "Annot", "Subtype" => "FreeText",
        "Rect" => vec![50.into(), 400.into(), 150.into(), 440.into()],
        "DA" => Object::string_literal("0 0 1 rg /Arial 9 Tf"),
        "Contents" => Object::string_literal("Inline"),
    };
    let link = dictionary! { "Subtype" => "Link", "Rect" => vec![0.into(); 4] };
    let list: Vec<Object> = vec![
        main.into(),
        link.into(),
        state.into(),
        part.into(),
        popup.into(),
        inline.into(),
    ];
    doc.get_dictionary_mut(page).unwrap().set("Annots", list);
    let mut file = Comments { doc };
    let found = file.list(1).unwrap();
    let places: Vec<usize> = found.iter().map(|c| c.at).collect();
    assert_eq!(places, [0, 3, 5]);
    assert_eq!(found[0].text, "Rich & plain");
    assert_eq!(found[0].state.as_deref(), Some("Accepted"));
    let corner = [[50., 85.], [150., 85.], [150., 100.], [50., 100.]];
    assert_eq!(found[0].lines[0], corner);
    assert!(found[1].part_of == Some(0) && found[1].locked);
    assert_eq!(
        (found[2].style.size, found[2].style.color),
        (9.0, [0, 0, 255])
    );
    assert_eq!(found[2].style.width, 1.0);
    // Changing and answering the one that was written into the list.
    file.change(1, 5, &[Change::Text("Changed".into())])
        .unwrap();
    file.answer(1, 5, "ok", "me").unwrap();
    let found = file.list(1).unwrap();
    assert_eq!(found[2].text, "Changed");
    assert_eq!(found[3].answers, Some(5));
    assert!(file.change(1, 3, &[Change::Move([1., 1.])]).is_err());
    // The state, the part and the popup go with the main one.
    file.delete(1, &[0]).unwrap();
    assert_eq!(file.attached(page).len(), 3);
}
