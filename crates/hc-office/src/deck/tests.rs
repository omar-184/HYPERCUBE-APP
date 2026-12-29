use super::*;

const DECK: &[u8] = include_bytes!("../../tests/data/deck.pptx");
const DECK_LO: &[u8] = include_bytes!("../../tests/data/deck-libreoffice.pptx");
const DECK_PANDOC: &[u8] = include_bytes!("../../tests/data/deck-pandoc.pptx");
const OLD: &[u8] = include_bytes!("../../tests/data/old-deck.ppt");
const PLAIN: Held = Held {
    shift: false,
    ctrl: false,
    alt: false,
};

fn open(bytes: &[u8]) -> Deck {
    Deck::open("deck.pptx", bytes).unwrap()
}

fn again(d: &Deck) -> Deck {
    open(&d.to_pptx().unwrap())
}

fn thing(d: &Deck, slide: usize, kind: &str) -> Thing {
    d.things(slide)
        .into_iter()
        .find(|t| t.kind == kind)
        .unwrap_or_else(|| panic!("no {kind} in {:?}", d.things(slide)))
}

fn middle(t: &Thing) -> Spot {
    (t.rect[0] + t.rect[2] / 2.0, t.rect[1] + t.rect[3] / 2.0)
}

fn click(d: &mut Deck, at: Spot) {
    d.pointer(Press::Down, at, 4.0, PLAIN);
    d.pointer(Press::Up, at, 4.0, PLAIN);
}

fn drag(d: &mut Deck, from: Spot, to: Spot) {
    d.pointer(Press::Down, from, 4.0, PLAIN);
    for i in 1..=4 {
        let t = i as f32 / 4.0;
        let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        d.pointer(Press::Drag, at, 4.0, PLAIN);
    }
    d.pointer(Press::Up, to, 4.0, PLAIN);
}

#[test]
fn slides_open_with_text_notes_and_size() {
    for bytes in [DECK, DECK_LO] {
        let d = open(bytes);
        assert_eq!(d.count(), 4);
        assert_eq!(d.size(), (720.0, 540.0));
        assert_eq!(d.title(0), "Lab results");
        assert_eq!(d.title(2), "Picture and Arabic");
        assert_eq!(
            thing(&d, 1, "text").text,
            "Haemoglobin 12.5 g/dL\nBelow range\nGlucose normal"
        );
        assert_eq!(d.notes(1), "Speaker note here");
        let all = d.text();
        assert!(all.contains("--- 4 ---\nChart and table\n"), "{all}");
        assert!(all.contains("Na\t140"), "{all}");
        assert!(all.contains("النتيجة طبيعية"), "{all}");
        assert!(!d.changed());
    }
    assert!(open(DECK_PANDOC).text().contains("Hello world"));
    assert!(Deck::open("x.pptx", b"not a presentation").is_err());
}

#[test]
fn old_files_open_and_become_new_ones() {
    let d = Deck::open("old-deck.ppt", OLD).unwrap();
    let back = again(&d);
    assert_eq!(back.count(), d.count());
    assert_eq!(back.title(0), d.title(0));
    assert!(!d.title(0).is_empty());
}

#[test]
fn a_blank_one_says_where_to_type() {
    let mut d = Deck::blank(false).unwrap();
    assert_eq!((d.count(), d.size()), (1, (960.0, 540.0)));
    assert!(!d.changed());
    let asked = std::cell::RefCell::new(Vec::new());
    d.draw_editing(0, 0.5, &|p| {
        asked.borrow_mut().push(p.to_string());
        "انقر".into()
    })
    .unwrap();
    assert!(
        asked.borrow().contains(&"Click to add title".to_string()),
        "{asked:?}"
    );
    let title = thing(&d, 0, "title");
    click(&mut d, middle(&title));
    assert!(d.marks().caret.is_some());
    assert!(d.type_text("Case report"));
    assert_eq!(d.title(0), "Case report");
    assert!(d.changed() && d.can_undo());
    let back = again(&d);
    assert_eq!(back.title(0), "Case report");
    assert!(back.layouts().len() >= 9, "{:?}", back.layouts());
    d.mark_saved();
    assert!(!d.changed());
    while d.undo() {}
    assert_eq!(d.title(0), "");
    assert!(d.changed());
}

#[test]
fn a_new_slide_has_boxes_to_fill_in() {
    let mut d = Deck::blank(false).unwrap();
    d.act("add").unwrap();
    assert_eq!((d.count(), d.current()), (2, 1));
    let kinds: Vec<&str> = d.things(1).iter().map(|t| t.kind).collect();
    assert_eq!(kinds, ["title", "text"]);
    d.act("layout:Two Content").unwrap();
    assert_eq!(d.layout(), "Two Content");
    assert_eq!(d.things(1).len(), 3);
    let name = d.layouts()[5].clone();
    d.act(&format!("add:{name}")).unwrap();
    assert_eq!(d.layout(), name);
}

#[test]
fn arabic_typed_in_an_empty_box_reads_from_the_right() {
    let mut d = Deck::blank(false).unwrap();
    d.act("add").unwrap();
    let body = thing(&d, 1, "text");
    click(&mut d, middle(&body));
    assert!(!d.looks().rtl);
    for c in "تقرير".chars() {
        assert!(d.type_text(&c.to_string()));
    }
    let looks = d.looks();
    assert!(looks.rtl);
    assert_eq!(looks.align, Align::Right);
    assert_eq!(thing(&d, 1, "text").text, "تقرير");
    // Left on the key is left on the slide: onward in Arabic.
    d.key("Home", PLAIN);
    d.key("ArrowLeft", PLAIN);
    d.type_text("ـ");
    assert_eq!(thing(&d, 1, "text").text, "تـقرير");

    let mut d = Deck::blank(true).unwrap();
    d.act("add").unwrap();
    let body = thing(&d, 1, "text");
    d.pick(body.id);
    assert!(d.looks().rtl);
    let mut d = again(&d);
    d.go_to(1);
    let body = thing(&d, 1, "text");
    d.pick(body.id);
    assert!(d.looks().rtl);
}

#[test]
fn things_are_dragged_sized_and_turned() {
    let mut d = Deck::blank(false).unwrap();
    d.act("layout:Blank").unwrap();
    d.act("shape:rect").unwrap();
    let id = d.picked()[0];
    let rect = |d: &Deck| d.things(0).iter().find(|t| t.id == id).unwrap().rect;
    d.place(id, [100.0, 100.0, 120.0, 60.0]).unwrap();
    d.pick_nothing();
    assert_eq!(d.marks(), Marks::default());
    drag(&mut d, (160.0, 130.0), (260.0, 230.0));
    let [x, y, w, h] = rect(&d);
    assert!(
        (x - 200.0).abs() < 7.0 && (y - 200.0).abs() < 7.0,
        "{x} {y}"
    );
    assert_eq!((w, h), (120.0, 60.0));
    let marks = d.marks();
    assert_eq!((marks.frames.len(), marks.handles.len()), (1, 8));
    // The corner at the bottom right.
    let corner = marks.handles[4];
    assert_eq!(d.grip(corner, 4.0), Grip::Size(4));
    drag(&mut d, corner, (corner.0 + 60.0, corner.1 + 30.0));
    let [x2, y2, w2, h2] = rect(&d);
    assert_eq!((x2, y2), (x, y));
    assert!((w2 - 180.0).abs() < 7.0 && (h2 - 90.0).abs() < 7.0);
    let turn = d.marks().turn.unwrap();
    assert_eq!(d.grip(turn, 4.0), Grip::Turn);
    let centre = (x2 + w2 / 2.0, y2 + h2 / 2.0);
    drag(&mut d, turn, (centre.0 + 100.0, centre.1));
    let top = d.marks().frames[0];
    // Turned a quarter: its top left corner went to the top right.
    assert!(top[0].0 > centre.0 && top[0].1 < centre.1, "{top:?}");
    // A drag that is let go of leaves no trace.
    let before = rect(&d);
    d.pointer(Press::Down, centre, 4.0, PLAIN);
    d.pointer(Press::Drag, (500.0, 400.0), 4.0, PLAIN);
    d.cancel();
    assert_eq!(rect(&d), before);
    let steps = std::iter::from_fn(|| d.undo().then_some(())).count();
    assert!(steps >= 5, "{steps}");
}

#[test]
fn shapes_are_drawn_with_a_drag_or_a_click() {
    let mut d = Deck::blank(false).unwrap();
    d.act("layout:Blank").unwrap();
    d.draw_next(Some("ellipse"));
    assert_eq!(d.grip((50.0, 50.0), 4.0), Grip::Draw);
    drag(&mut d, (60.0, 60.0), (180.0, 120.0));
    assert!(!d.drawing());
    let t = d.things(0).pop().unwrap();
    assert_eq!(t.kind, "shape");
    assert!((t.rect[2] - 120.0).abs() < 7.0, "{t:?}");
    d.draw_next(Some("text-box"));
    click(&mut d, (300.0, 300.0));
    assert!(d.type_text("beside it"));
    assert_eq!(thing(&d, 0, "text").text, "beside it");
    d.draw_next(Some("star5"));
    assert!(d.key("Escape", PLAIN) && !d.drawing());
    for (name, _) in SHAPES {
        d.pick_nothing();
        d.act(&format!("shape:{name}"))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let back = again(&d);
    assert_eq!(back.things(0).len(), 2 + SHAPES.len());
}

#[test]
fn every_action_works_and_undoes() {
    let value = |a: &str| match a {
        "font:" => "Arial",
        "size:" => "24",
        "color:" => "accent2",
        "highlight:" => "FFFF00",
        "spacing:" => "1.5",
        "type:" => "words",
        "link:" => "https://example.org",
        "shape:" => "rect",
        "table:" => "3x4",
        "fill:" | "line:" | "background:" => "00B050",
        "line-width:" => "3",
        "line-up:" => "left",
        "spread:" => "across",
        "add:" | "layout:" => "Two Content",
        "theme:" => "",
        other => panic!("{other} has no test value"),
    };
    for action in ACTIONS {
        let mut d = Deck::blank(false).unwrap();
        d.act("add").unwrap();
        d.act("add").unwrap();
        d.go_to(1);
        if action.contains("row") || action.contains("column") {
            d.act("table:2x2").unwrap();
        } else if matches!(*action, "group" | "ungroup" | "spread:" | "line-up:") {
            for _ in 0..3 {
                d.act("shape:rect").unwrap();
            }
            d.act("select-all").unwrap();
            if *action == "ungroup" {
                d.act("group").unwrap();
            }
        } else {
            let body = thing(&d, 1, "text");
            d.pick(body.id);
            d.type_text("one\ntwo");
            if !matches!(*action, "type:" | "indent" | "outdent") {
                d.pick(body.id);
            }
        }
        let mut name = action.to_string();
        if name == "theme:" {
            name.push_str(&d.themes()[1]);
        } else if name.ends_with(':') {
            name.push_str(value(action));
        }
        d.act(&name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(d.undo(), "{name}");
        assert!(again(&d).count() == 3, "{name}");
    }
    let mut d = Deck::blank(false).unwrap();
    for bad in [
        "nothing",
        "size:big",
        "table:3",
        "table:0x2",
        "zoom:2",
        "type:x",
    ] {
        assert!(d.act(bad).is_err(), "{bad}");
    }
    assert!(d.act("delete-slide").is_err());
    assert!(!d.changed());
}

#[test]
fn looks_follow_the_selection_and_are_saved() {
    let mut d = Deck::blank(false).unwrap();
    let title = thing(&d, 0, "title");
    d.pick(title.id);
    d.type_text("Results");
    d.pick(title.id);
    for a in [
        "bold",
        "italic",
        "size:30",
        "font:Arial",
        "right",
        "color:FF0000",
    ] {
        d.act(a).unwrap();
    }
    let mut back = again(&d);
    for d in [&mut d, &mut back] {
        let id = thing(d, 0, "title").id;
        assert!(d.pick(id));
        let looks = d.full_looks();
        assert!(looks.bold && looks.italic && !looks.underline, "{looks:?}");
        assert_eq!(looks.size, Some(30.0));
        assert_eq!(looks.font.as_deref(), Some("Arial"));
        assert_eq!(looks.align, Align::Right);
        assert_eq!((looks.picked, looks.typing), (1, false));
    }
}

#[test]
fn tables_are_typed_in_cell_by_cell() {
    let mut d = Deck::blank(false).unwrap();
    d.act("layout:Blank").unwrap();
    d.act("table:2x2").unwrap();
    // The caret waits in the first cell.
    assert!(d.type_text("Na"));
    assert!(d.key("Tab", PLAIN));
    assert!(d.type_text("140"));
    assert!(d.looks().table);
    d.act("row-below").unwrap();
    assert_eq!(thing(&d, 0, "table").text, "Na\t140\n\t\n\t");
    assert_eq!(thing(&again(&d), 0, "table").text, "Na\t140\n\t\n\t");
}

#[test]
fn text_and_things_are_copied_and_pasted() {
    let mut d = open(DECK);
    d.go_to(1);
    let title = thing(&d, 1, "title");
    assert!(d.pick(title.id));
    let things = d.things(1).len();
    let copied = d.copy(false).unwrap();
    d.paste(&copied).unwrap();
    assert_eq!(d.things(1).len(), things + 1);
    // Text from another program goes in a box of its own, or at the caret.
    let from = Copied {
        text: "from outside".into(),
        html: String::new(),
    };
    d.pick_nothing();
    d.paste(&from).unwrap();
    assert!(d.text().contains("from outside"));
    d.pick(title.id);
    d.key("Enter", PLAIN);
    d.key(
        "a",
        Held {
            ctrl: true,
            ..PLAIN
        },
    );
    assert_eq!(d.selected_text(), "Findings");
    assert!(!d.marks().text.is_empty());
    assert_eq!(d.copy(true).unwrap().text, "Findings");
    assert_eq!(thing(&d, 1, "title").text, "");
    d.pick_nothing();
    assert!(d.copy(false).is_none());
    assert!(d.paste(&Copied::default()).is_err());
    // A picture has no text; it goes by its name.
    d.go_to(2);
    let picture = thing(&d, 2, "picture");
    d.pick(picture.id);
    let copied = d.copy(false).unwrap();
    assert!(!copied.text.is_empty());
    d.go_to(0);
    d.paste(&copied).unwrap();
    assert_eq!(thing(&d, 0, "picture").rect[2], picture.rect[2]);
}

#[test]
fn slides_are_copied_moved_hidden_and_deleted() {
    let mut d = open(DECK);
    d.go_to(1);
    d.act("copy-slide").unwrap();
    assert_eq!((d.count(), d.current()), (5, 2));
    d.move_slide(2, 0).unwrap();
    assert_eq!((d.title(0).as_str(), d.current()), ("Findings", 0));
    d.act("hide").unwrap();
    assert!(d.hidden(0) && !d.hidden(1));
    d.go_to(4);
    d.act("delete-slide").unwrap();
    assert_eq!(d.count(), 4);
    let back = again(&d);
    assert!(back.hidden(0));
    assert_eq!(back.title(1), "Lab results");
    assert_eq!(back.notes(0), "Speaker note here");
    assert!(d.move_slide(0, 9).is_err());
}

#[test]
fn notes_are_typed_as_one_step() {
    let mut d = open(DECK);
    for text in ["a", "ab", "abc"] {
        d.set_notes(0, text).unwrap();
    }
    assert_eq!(again(&d).notes(0), "abc");
    d.undo();
    assert_eq!(d.notes(0), "");
}

#[test]
fn finds_and_replaces_across_slides() {
    let mut d = open(DECK);
    let (first, count) = d.find("normal", false).unwrap();
    assert_eq!(first, 1);
    assert_eq!(d.current(), 1);
    assert_eq!(d.selected_text(), "normal");
    for n in 2..=count {
        assert_eq!(d.find("normal", false), Some((n, count)));
    }
    assert_eq!(d.find("normal", false), Some((1, count)));
    assert_eq!(d.find("normal", true), Some((count, count)));
    assert_eq!(d.find("not there", false), None);
    d.find("Glucose", false).unwrap();
    d.replace("glucose", "Sugar").unwrap();
    assert!(d.text().contains("Sugar normal"));
    assert!(d.replace_all("Sugar", "Glucose").unwrap() >= 1);
    assert!(d.text().contains("Glucose normal"));
}

#[test]
fn a_picture_is_added_and_the_rest_is_kept() {
    let mut png = Vec::new();
    image::RgbImage::from_pixel(60, 30, image::Rgb([0, 113, 227]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut d = open(DECK);
    let id = d.add_picture(&png, "logo").unwrap();
    d.place(id, [36.0, 72.0, 120.0, 60.0]).unwrap();
    assert!(d.add_picture(b"no picture", "x").is_err());
    assert!(d.place(id, [0.0, 0.0, 0.0, 9.0]).is_err());
    let back = again(&d);
    assert_eq!(thing(&back, 0, "picture").rect, [36.0, 72.0, 120.0, 60.0]);
    // What was there before is still there.
    for i in 1..4 {
        let kinds = |d: &Deck| d.things(i).iter().map(|t| t.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&back), kinds(&open(DECK)));
    }
    thing(&back, 3, "chart");
}

#[test]
fn slides_are_drawn_and_made_into_a_pdf() {
    let d = open(DECK);
    let p = d.draw(0, 1.0).unwrap();
    assert_eq!((p.width, p.height), (720, 540));
    assert!(p.rgba.chunks(4).any(|c| c != [255, 255, 255, 255]));
    assert!(d.draw(9, 1.0).is_none());
    assert!(d.to_pdf().unwrap().starts_with(b"%PDF"));
}

#[test]
fn only_changed_slides_need_drawing_again() {
    let mut d = Deck::blank(false).unwrap();
    d.act("add").unwrap();
    let all = |d: &Deck| [d.seen(0).unwrap(), d.seen(1).unwrap()];
    let before = all(&d);
    assert!(before == all(&d));
    d.act("shape:rect").unwrap();
    let after = all(&d);
    assert!(before[0] == after[0] && before[1] != after[1]);
    // Picking something changes nothing.
    d.pick_nothing();
    assert!(after == all(&d));
    let theme = d.themes()[1].clone();
    d.act(&format!("theme:{theme}")).unwrap();
    assert!(after[0] != all(&d)[0]);
    assert!(d.seen(2).is_none());
}

#[test]
fn words_in_a_drawn_shape_stand_in_its_middle() {
    let mut d = Deck::blank(false).unwrap();
    d.act("shape:ellipse").unwrap();
    assert!(d.type_text("Urgent"));
    assert_eq!(d.looks().align, Align::Center);
    // One step back takes the words and nothing else.
    assert!(d.undo());
    assert_eq!(thing(&d, 0, "shape").text, "");
    // A text box starts at the side.
    d.act("text-box").unwrap();
    assert!(d.type_text("Note"));
    assert_eq!(d.looks().align, Align::Left);
}

#[test]
fn unknown_themes_and_layouts_name_the_known_ones() {
    let mut d = Deck::blank(false).unwrap();
    let e = d.act("theme:Nothing").unwrap_err().0;
    assert!(e.contains(&d.themes()[0]), "{e}");
    let e = d.act("layout:Nothing").unwrap_err().0;
    assert!(e.contains("Two Content"), "{e}");
}

#[test]
fn new_presentations_use_fonts_powerpoint_has() {
    for rtl in [false, true] {
        let mut d = again(&Deck::blank(rtl).unwrap());
        let title = thing(&d, 0, "title").id;
        assert!(d.pick(title));
        assert_eq!(d.full_looks().font.as_deref(), Some("Calibri"));
    }
}

#[test]
fn patterns_theme_colors_and_corrections_take_their_answers() {
    let bytes = crate::new::blank(crate::new::Kind::PowerPoint, false).unwrap();
    let mut d = Deck::open("a.pptx", &bytes).unwrap();
    let mut using = |id: &str, given: &[(&str, &str)]| {
        let given: Vec<(String, String)> = given
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        d.use_tool(id, &given)
            .unwrap_or_else(|e| panic!("{id} {given:?}: {}", e.0))
    };
    using("shape.insert", &[("preset", "ellipse")]);
    let pattern = [
        ("pattern.preset", "wave"),
        ("pattern.fg", "C00000"),
        ("pattern.bg", "FFFFFF"),
    ];
    using("shape.fill", &pattern);
    using("shape.fill", &[("transparency", "0.5")]);
    using("shape.fill", &[("none", "yes")]);
    using("design.background", &pattern);
    using("design.background", &[("reset", "yes")]);
    using(
        "design.colors",
        &[("colors.accent1", "00695C"), ("colors.dk1", "111111")],
    );
    using(
        "text.autocorrect",
        &[("add.from", "pt"), ("add.to", "patient")],
    );
    using("transition.sound", &[("builtin", "chime")]);
    using("insert.smartArt", &[("kind", "process"), ("items", "A\nB")]);
    using("smartArt.addNode", &[("index", "1"), ("text", "Between")]);
    using("smartArt.setNodes", &[("index", "2"), ("text", "Changed")]);
    using("smartArt.removeNode", &[("index", "1")]);
}

fn given(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn blank() -> Deck {
    let mut d = open(DECK);
    d.use_tool("slide.new", &given(&[("layout", "Blank")]))
        .unwrap();
    d
}

fn strokes(d: &Deck) -> usize {
    let all = d.state().shapes().iter();
    all.map(|s| match &s.kind {
        ShapeKind::Ink { strokes } => strokes.len(),
        _ => 0,
    })
    .sum()
}

#[test]
fn ink_is_drawn_rubbed_out_and_undone() {
    let mut d = blank();
    d.pick_up("draw.pen", &given(&[("color", "C00000"), ("width", "3")]))
        .unwrap();
    assert_eq!(d.hand(), Some(Hand::Pen));
    d.pointer(Press::Down, (100.0, 100.0), 4.0, PLAIN);
    d.pointer(Press::Drag, (200.0, 100.0), 4.0, PLAIN);
    let t = d.trace().unwrap();
    assert_eq!((t.color, t.width, t.clear), (Some([192, 0, 0]), 3.0, false));
    d.pointer(Press::Up, (200.0, 100.0), 4.0, PLAIN);
    drag(&mut d, (100.0, 200.0), (200.0, 200.0));
    drag(&mut d, (100.0, 300.0), (200.0, 300.0));
    assert_eq!(strokes(&d), 3);
    assert!(d.trace().is_none());

    // One wipe through two of them is one step, also between their points.
    d.pick_up("draw.eraser", &[]).unwrap();
    d.pointer(Press::Down, (150.0, 60.0), 4.0, PLAIN);
    for y in [99.0, 150.0, 199.0, 230.0] {
        d.pointer(Press::Drag, (160.0, y), 4.0, PLAIN);
    }
    d.pointer(Press::Up, (160.0, 230.0), 4.0, PLAIN);
    assert_eq!(strokes(&d), 1);
    // Saved and opened it is still ink, in the same place and colour.
    let kept = again(&d);
    let ink = kept.state().doc.slides.iter().flat_map(|s| &s.shapes);
    let left: Vec<_> = ink
        .filter_map(|s| match &s.kind {
            ShapeKind::Ink { strokes } => Some(strokes.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].color.r, left[0].highlighter), (192, false));
    let (x, y, _) = left[0].points[0];
    assert!(
        (x - 100.0).abs() < 0.1 && (y - 300.0).abs() < 0.1,
        "{x} {y}"
    );
    d.undo();
    assert_eq!(strokes(&d), 3);
    // A wipe over nothing is no step.
    let before = d.revision();
    click(&mut d, (400.0, 400.0));
    assert_eq!(d.revision(), before);
    assert!(d.key("Escape", PLAIN));
    assert_eq!(d.hand(), None);
    d.use_tool("draw.eraser", &given(&[("points", "150,60 150,320")]))
        .unwrap();
    assert!(!d.state().shapes().iter().any(|s| s.kind_name() == "ink"));
}

#[test]
fn rough_ink_becomes_shapes() {
    let mut d = blank();
    d.use_tool(
        "draw.pen",
        &given(&[("points", "100,100 200,100 300,101 400,100")]),
    )
    .unwrap();
    assert!(
        d.use_tool("draw.pen", &given(&[("points", "1,1")]))
            .is_err()
    );
    d.use_tool("draw.inkToShape", &[]).unwrap();
    assert_eq!(strokes(&d), 0);
    assert_eq!(d.state().shapes().len(), 1);
}

#[test]
fn a_shape_is_drawn_point_by_point_and_changed_by_its_points() {
    let mut d = blank();
    d.pick_up("shape.freeform", &given(&[("mode", "freeform")]))
        .unwrap();
    for at in [(100.0, 100.0), (300.0, 100.0), (300.0, 250.0)] {
        click(&mut d, at);
    }
    d.hover((200.0, 200.0), 4.0);
    assert!(d.trace().unwrap().lines[0].len() >= 3);
    click(&mut d, (100.0, 100.0));
    assert_eq!(d.hand(), None);
    assert_eq!(d.state().shapes().len(), 1);

    assert!(d.tool_off("shape.deletePoint").is_some());
    d.pick_up("shape.editPoints", &[]).unwrap();
    assert_eq!(d.hand(), Some(Hand::Points));
    assert_eq!(d.marks().points.unwrap().all.len(), 3);
    assert!(d.marks().handles.is_empty());
    drag(&mut d, (300.0, 250.0), (320.0, 280.0));
    let all = d.marks().points.unwrap().all;
    assert!(
        all.iter()
            .any(|(p, on)| *on && (p.0 - 320.0).abs() < 1.0 && (p.1 - 280.0).abs() < 1.0),
        "{all:?}"
    );
    // A side takes a new point where it was pressed.
    assert!(d.tool_off("shape.addPoint").is_some());
    click(&mut d, (200.0, 100.0));
    assert!(d.marks().points.unwrap().side.is_some());
    assert_eq!(d.tool_off("shape.addPoint"), None);
    d.use_tool("shape.addPoint", &[]).unwrap();
    let all = d.marks().points.unwrap().all;
    assert_eq!(all.len(), 4);
    assert!(all.iter().any(|(p, _)| (p.0 - 200.0).abs() < 1.0));
    click(&mut d, (200.0, 100.0));
    d.use_tool("shape.pointType", &given(&[("type", "smooth")]))
        .unwrap();
    assert_eq!(d.marks().points.unwrap().arms.len(), 2);
    d.use_tool("shape.deletePoint", &[]).unwrap();
    assert_eq!(d.marks().points.unwrap().all.len(), 3);
    assert!(d.key("Escape", PLAIN));
    assert_eq!(d.hand(), None);
}

#[test]
fn a_table_is_drawn_ruled_rubbed_and_its_cells_joined() {
    let cells = |d: &Deck| {
        let shapes = d.state().shapes();
        let t = shapes.iter().find_map(|s| match &s.kind {
            ShapeKind::Table(t) => Some(t),
            _ => None,
        });
        let t = t.unwrap();
        let cells = t.rows.iter().flat_map(|r| &r.cells);
        cells.filter(|c| !c.h_merge && !c.v_merge).count()
    };
    let mut d = blank();
    d.pick_up("table.drawLine", &[]).unwrap();
    drag(&mut d, (100.0, 100.0), (500.0, 300.0));
    assert_eq!(cells(&d), 1);
    assert_eq!(d.hand(), Some(Hand::TablePen));
    d.pointer(Press::Down, (300.0, 101.0), 4.0, PLAIN);
    d.pointer(Press::Drag, (300.0, 200.0), 4.0, PLAIN);
    assert_eq!(d.trace().unwrap().lines[0].len(), 2);
    d.pointer(Press::Up, (300.0, 299.0), 4.0, PLAIN);
    assert!(d.trace().is_none());
    assert_eq!(cells(&d), 2);
    d.pick_up("table.eraseLine", &[]).unwrap();
    click(&mut d, (300.0, 200.0));
    assert_eq!(cells(&d), 1);
    d.undo();
    d.put_down();

    assert!(d.use_tool("table.merge", &[]).is_err());
    click(&mut d, (200.0, 200.0));
    click(&mut d, (200.0, 200.0));
    drag(&mut d, (200.0, 200.0), (400.0, 200.0));
    assert_eq!(d.marks().text.len(), 2);
    d.use_tool("table.merge", &[]).unwrap();
    assert_eq!(cells(&d), 1);
}

#[test]
fn a_colour_is_taken_from_the_slide() {
    let mut d = blank();
    d.use_tool("draw.pen", &given(&[("points", "10,10 20,20")]))
        .unwrap();
    d.draw_next(Some("rect"));
    drag(&mut d, (100.0, 100.0), (200.0, 200.0));
    d.act("fill:FF0000").unwrap();
    d.draw_next(Some("ellipse"));
    drag(&mut d, (300.0, 100.0), (400.0, 200.0));
    d.pick_up("draw.eyedropper", &given(&[("use", "fill")]))
        .unwrap();
    assert!(d.drawing());
    click(&mut d, (150.0, 150.0));
    assert_eq!(d.hand(), None);
    let seen = d
        .run("slide.colorAt", json!({ "x": 350, "y": 150 }))
        .unwrap();
    assert_eq!(seen["color"], "FF0000");
}

#[test]
fn things_are_picked_by_name_and_put_in_order() {
    let mut d = blank();
    for x in [100.0, 300.0] {
        d.draw_next(Some("rect"));
        drag(&mut d, (x, 100.0), (x + 100.0, 200.0));
    }
    let names = d.choices("selection.select", "id");
    assert_eq!(names.len(), 2, "{names:?}");
    d.use_tool("selection.select", &given(&[("id", &names[0])]))
        .unwrap();
    assert!((d.marks().frames[0][0].0 - 100.0).abs() < 1.0);
    d.use_tool(
        "arrange.reorder",
        &given(&[("id", &names[0]), ("index", "2")]),
    )
    .unwrap();
    assert_eq!(d.choices("selection.select", "id")[1], names[0]);
    d.use_tool(
        "shape.connect",
        &given(&[("from", &names[0]), ("to", &names[1])]),
    )
    .unwrap();
    assert_eq!(d.state().shapes().len(), 3);
    d.use_tool("guide.add", &given(&[("vertical", "yes"), ("pos", "72")]))
        .unwrap();
    // The file has two of its own, shown with the new one.
    assert_eq!(d.marks().rulers.len(), 3);
    d.use_tool("guide.delete", &given(&[("index", "1")]))
        .unwrap();
    assert_eq!(d.marks().rulers.len(), 2);
    d.use_tool("view.guides", &[]).unwrap();
    assert!(d.marks().rulers.is_empty());
}

#[test]
fn a_file_with_a_password_keeps_it() {
    let mut d = Deck::open("a.pptx", include_bytes!("../../tests/data/deck.pptx")).unwrap();
    d.set_password(Some("s3cret"));
    assert!(d.changed() && d.locked());
    let locked = d.to_pptx().unwrap();
    let no = Deck::open("a.pptx", &locked).err().unwrap();
    assert_eq!(crate::asks_password(&no), Some(false), "{no}");
    let no = Deck::open_with("a.pptx", &locked, Some("no"))
        .err()
        .unwrap();
    assert_eq!(crate::asks_password(&no), Some(true), "{no}");
    let mut again = Deck::open_with("a.pptx", &locked, Some("s3cret")).unwrap();
    assert_eq!(again.count(), d.count());
    assert!(!again.changed());
    assert!(Deck::open("a.pptx", &again.to_pptx().unwrap()).is_err());
    again.set_password(None);
    assert!(Deck::open("a.pptx", &again.to_pptx().unwrap()).is_ok());
}

const FILM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/film.mp4");
const MOVING: &[u8] = include_bytes!("../../tests/data/moving.gif");

/// A slide with a film of two seconds: one red, one blue.
fn with_film() -> (Deck, u32) {
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("insert.video", &[("path".into(), FILM.into())])
        .unwrap();
    let id = d.clips(0)[0].id;
    (d, id)
}

/// Lets a film run until it shows something that `like` takes.
fn film_until(d: &mut Deck, like: impl Fn(&[u8]) -> bool) -> Shot {
    for _ in 0..500 {
        d.tick();
        if let Some(s) = d
            .shots()
            .into_iter()
            .find(|s| s.fresh.as_ref().is_some_and(|p| like(&p.rgba)))
        {
            return s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the film never showed it: {:?}", d.clips(0));
}

#[test]
fn a_film_plays_holds_and_goes_to_a_place() {
    let (mut d, id) = with_film();
    let clip = d.clips(0).remove(0);
    assert!(clip.film && !clip.playing && !clip.started);
    assert!((clip.length - 2.0).abs() < 0.2, "{clip:?}");
    let steps = d.revision();
    d.use_tool("media.play", &[]).unwrap();
    assert!(d.tick());
    let shot = film_until(&mut d, |p| p[0] > 180 && p[2] < 80);
    assert_eq!(shot.id, id);
    let p = shot.fresh.unwrap();
    assert_eq!((p.width, p.height), (160, 90));
    // It lies on the box of the film.
    assert!((shot.rect[2] / shot.rect[3] - 16.0 / 9.0).abs() < 0.05);
    d.use_tool("media.pause", &[]).unwrap();
    assert!(!d.tick());
    let held = d.clips(0)[0].position;
    std::thread::sleep(std::time::Duration::from_millis(120));
    d.tick();
    assert_eq!(d.clips(0)[0].position, held);
    d.use_tool("media.seek", &[("ms".into(), "1500".into())])
        .unwrap();
    film_until(&mut d, |p| p[2] > 180 && p[0] < 80);
    assert!((d.clips(0)[0].position - 1.5).abs() < 0.1);
    d.use_tool("media.stop", &[]).unwrap();
    assert!(!d.clips(0)[0].started && d.shots().is_empty());
    // Playing is no change to the file.
    assert_eq!(d.revision(), steps);
}

#[test]
fn playing_stops_when_the_slide_is_left_or_the_clip_goes() {
    let (mut d, id) = with_film();
    d.use_tool("slide.new", &[]).unwrap();
    d.go_to(0);
    d.play("play", id, None);
    assert!(d.clips(0)[0].playing);
    d.go_to(1);
    assert!(!d.tick());
    d.go_to(0);
    assert!(!d.clips(0)[0].started);
    d.play("play", id, None);
    assert!(d.pick(id));
    d.act("delete").unwrap();
    assert!(!d.tick());
    assert!(d.clips(0).is_empty());
}

#[test]
fn the_show_starts_and_hides_clips_as_they_are_set() {
    let (mut d, id) = with_film();
    d.use_tool("slide.new", &[]).unwrap();
    d.show_reaches(0);
    assert!(!d.tick());
    d.silence();
    d.go_to(0);
    d.pick(id);
    let set = |d: &mut Deck, what: &str| {
        d.use_tool("media.options", &[(what.into(), "true".into())])
            .unwrap();
    };
    set(&mut d, "autoplay");
    set(&mut d, "hide");
    assert_eq!(d.hidden_clips(0).len(), 1);
    d.show_reaches(0);
    assert!(d.tick());
    assert!(d.hidden_clips(0).is_empty());
    d.show_reaches(1);
    assert!(!d.tick());
    // One that goes on across slides does.
    d.silence();
    d.go_to(0);
    d.pick(id);
    set(&mut d, "acrossSlides");
    d.show_reaches(0);
    d.show_reaches(1);
    assert!(d.tick());
    d.silence();
    assert!(!d.tick());
}

#[test]
fn moving_pictures_move_and_are_held() {
    let mut d = Deck::blank(false).unwrap();
    let id = d.add_picture(MOVING, "moving.gif").unwrap();
    let at = d.things(0).into_iter().find(|t| t.id == id).unwrap().rect;
    let color = |d: &Deck| {
        let p = d.draw(0, 1.0).unwrap();
        let (x, y) = ((at[0] + at[2] / 2.0) as u32, (at[1] + at[3] / 2.0) as u32);
        let i = ((y * p.width + x) * 4) as usize;
        (p.rgba[i] > 128, p.rgba[i + 2] > 128)
    };
    let (first, next) = d.moving();
    assert!(next.is_some_and(|n| n <= 0.51), "{next:?}");
    assert_eq!(color(&d), (true, false));
    std::thread::sleep(std::time::Duration::from_millis(600));
    let (second, _) = d.moving();
    assert_ne!(first, second);
    assert_eq!(color(&d), (false, true));
    d.use_tool("media.gifPlay", &[]).unwrap();
    let (held, next) = d.moving();
    assert_eq!(next, None);
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(d.moving().0, held);
}

/// Two slides: the first with a red box, the second with a blue one, both
/// boxes in the same place, and nothing else.
fn two_boxes() -> (Deck, u32) {
    let mut d = Deck::blank(false).unwrap();
    d.act("layout:Blank").unwrap();
    let boxed = |d: &mut Deck, color: &str| {
        for t in d.things(d.current()) {
            d.pick(t.id);
            d.act("delete").unwrap();
        }
        d.draw_next(Some("rect"));
        drag(d, (100.0, 100.0), (300.0, 200.0));
        d.act(&format!("fill:{color}")).unwrap();
        d.picked()[0]
    };
    let red = boxed(&mut d, "FF0000");
    d.use_tool("slide.new", &[("layout".into(), "Blank".into())])
        .unwrap();
    boxed(&mut d, "0000FF");
    d.go_to(0);
    d.pick(red);
    (d, red)
}

/// The colour the show has at a place.
fn shown(d: &mut Deck, at: Spot) -> [u8; 3] {
    let p = d.show_picture(0.5).unwrap();
    let i = ((at.1 * 0.5) as u32 * p.width + (at.0 * 0.5) as u32) as usize * 4;
    [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
}

const INSIDE: Spot = (200.0, 150.0);
const OUTSIDE: Spot = (600.0, 400.0);
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

#[test]
fn the_show_plays_animations_click_by_click() {
    let (mut d, red) = two_boxes();
    d.use_tool("animation.add", &[("effect".into(), "fade".into())])
        .unwrap();
    assert!(d.show_start(0));
    let beat = d.show_tick();
    assert!(beat.draw && !beat.moving && beat.next.is_none(), "{beat:?}");
    // The box is still to come.
    assert_eq!(shown(&mut d, INSIDE), WHITE);
    assert_eq!(d.show_go(Go::Next), Went::On);
    assert!(d.show_tick().moving);
    d.show_skip(0.25);
    let half = shown(&mut d, INSIDE);
    assert!(half[0] == 255 && (40..220).contains(&half[1]), "{half:?}");
    d.show_skip(5.0);
    assert!(d.show_tick().draw);
    let beat = d.show_tick();
    assert!(!beat.draw && !beat.moving, "{beat:?}");
    assert_eq!(shown(&mut d, INSIDE), RED);
    // Back takes the step back, then on to the next slide and the end.
    d.show_go(Go::Back);
    assert_eq!(shown(&mut d, INSIDE), WHITE);
    d.show_go(Go::Next);
    d.show_go(Go::Next);
    assert_eq!(shown(&mut d, INSIDE), RED);
    d.show_go(Go::Next);
    assert_eq!(d.show_at(), Some(1));
    assert_eq!(shown(&mut d, INSIDE), BLUE);
    assert_eq!(d.show_go(Go::Next), Went::Over);
    assert_eq!(d.show_at(), None);
    assert!(d.things(0).iter().any(|t| t.id == red));
}

#[test]
fn the_show_goes_from_slide_to_slide_as_it_is_set() {
    let (mut d, _) = two_boxes();
    d.go_to(1);
    d.use_tool(
        "transition.set",
        &[
            ("kind".into(), "fade".into()),
            ("duration".into(), "1000".into()),
        ],
    )
    .unwrap();
    d.use_tool("transition.timing", &[("after".into(), "2000".into())])
        .unwrap();
    d.show_start(0);
    d.show_go(Go::Next);
    assert!(d.show_tick().moving);
    d.show_skip(0.5);
    let mixed = shown(&mut d, INSIDE);
    assert!(mixed[0] > 40 && mixed[2] > 40, "{mixed:?}");
    assert_eq!(shown(&mut d, OUTSIDE), WHITE);
    // A second press does not wait for it.
    d.show_go(Go::Next);
    assert_eq!(d.show_at(), Some(1));
    assert_eq!(shown(&mut d, INSIDE), BLUE);
    // It goes on by itself after two seconds, here to the end.
    let beat = d.show_tick();
    assert!(beat.next.is_some_and(|n| n > 1.0 && n <= 2.0), "{beat:?}");
    d.show_skip(2.1);
    assert!(d.show_tick().over);
    assert_eq!(d.show_at(), None);
}

#[test]
fn clicks_in_the_show_follow_links_and_play_films() {
    let (mut d, _) = two_boxes();
    d.act("link:https://example.org").unwrap();
    d.show_start(0);
    d.show_tick();
    assert_eq!(
        d.show_click(INSIDE),
        Went::Open("https://example.org".into())
    );
    assert_eq!(d.show_click(OUTSIDE), Went::On);
    assert_eq!(d.show_at(), Some(1));
    d.show_end();
    // Saved and opened again, as the file then has a link on the film.
    let mut d = again(&with_film().0);
    let clip = d.clips(0).remove(0);
    let id = clip.id;
    let middle = (
        clip.rect[0] + clip.rect[2] / 2.0,
        clip.rect[1] + clip.rect[3] / 2.0,
    );
    d.show_start(0);
    assert_eq!(d.show_click(middle), Went::On);
    let clip = d.clips(0).remove(0);
    assert!(clip.id == id && clip.playing);
    for _ in 0..200 {
        assert!(d.show_tick().next.is_some());
        if !d.shots().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(d.shots().len(), 1);
    d.show_click(middle);
    assert!(!d.clips(0)[0].playing);
}

#[test]
fn the_show_leaves_hidden_slides_out() {
    let (mut d, _) = two_boxes();
    d.go_to(1);
    d.act("copy-slide").unwrap();
    d.go_to(1);
    d.act("hide").unwrap();
    assert_eq!(d.show_order(), [0, 2]);
    d.show_start(0);
    d.show_go(Go::Next);
    assert_eq!(d.show_at(), Some(2));
    d.show_go(Go::First);
    assert_eq!(d.show_at(), Some(0));
    d.show_go(Go::Back);
    assert_eq!(d.show_at(), Some(0));
    d.show_go(Go::Last);
    assert_eq!(d.show_at(), Some(2));
    assert_eq!(d.show_go(Go::Next), Went::Over);
}

fn line(from: Spot, to: Spot, color: [u8; 3]) -> Stroke {
    Stroke {
        points: vec![from, to],
        color,
        width: 3.0,
        marker: false,
    }
}

#[test]
fn a_presenter_sees_what_comes_and_jumps_to_any_slide() {
    let (mut d, _) = two_boxes();
    d.use_tool("animation.add", &given(&[("effect", "fade")]))
        .unwrap();
    d.act("copy-slide").unwrap();
    d.act("hide").unwrap();
    assert_eq!(d.steps(0), 1);
    assert!(d.standing().is_none());
    d.show_start(0);
    let at = |d: &Deck| d.standing().map(|s| (s.slide, s.next, s.step, s.steps));
    // The hidden slide between them is left out.
    assert_eq!(at(&d), Some((0, Some(2), 0, 1)));
    d.show_go(Go::Next);
    d.show_skip(5.0);
    d.show_tick();
    assert_eq!(at(&d), Some((0, Some(2), 1, 1)));
    // It can still be gone to.
    d.show_go(Go::Slide(1));
    assert_eq!(at(&d).map(|s| s.0), Some(1));
    d.show_go(Go::Slide(2));
    assert_eq!(at(&d), Some((2, None, 0, 0)));
    // No such slide: nothing happens.
    assert_eq!(d.show_go(Go::Slide(9)), Went::On);
    assert_eq!(d.show_at(), Some(2));
}

#[test]
fn a_blank_screen_gives_the_slide_back_before_the_show_goes_on() {
    let (mut d, _) = two_boxes();
    d.show_start(0);
    d.show_blank(Screen::Black);
    assert_eq!(d.show_screen(), Screen::Black);
    d.show_blank(Screen::White);
    assert_eq!(d.show_screen(), Screen::White);
    d.show_blank(Screen::White);
    assert_eq!(d.show_screen(), Screen::Slide);
    d.show_blank(Screen::Black);
    d.show_go(Go::Next);
    assert_eq!((d.show_screen(), d.show_at()), (Screen::Slide, Some(0)));
    d.show_blank(Screen::Black);
    d.show_click(OUTSIDE);
    assert_eq!((d.show_screen(), d.show_at()), (Screen::Slide, Some(0)));
    d.show_go(Go::Next);
    assert_eq!(d.show_at(), Some(1));
}

#[test]
fn ink_of_the_show_stays_with_its_slide_and_is_kept_when_asked() {
    let (mut d, _) = two_boxes();
    d.show_start(0);
    d.show_ink_down(line((100.0, 300.0), (150.0, 300.0), [192, 0, 0]));
    d.show_ink_to((200.0, 300.0));
    d.show_ink_down(line((100.0, 400.0), (200.0, 400.0), [0, 0, 192]));
    assert_eq!(d.show_ink().1.len(), 2);
    assert_eq!(d.show_ink().1[0].points.len(), 3);
    d.show_go(Go::Next);
    assert!(d.show_ink().1.is_empty());
    d.show_ink_down(line((10.0, 10.0), (20.0, 20.0), [0, 0, 0]));
    d.show_ink_clear();
    d.show_ink_down(Stroke {
        points: vec![(50.0, 50.0)],
        marker: true,
        ..line((0.0, 0.0), (0.0, 0.0), [255, 230, 0])
    });
    d.show_go(Go::Back);
    // Rubbed out between its points too, and nothing else.
    let before = d.show_ink().0;
    d.show_ink_rub((400.0, 400.0), 5.0);
    assert_eq!(d.show_ink().0, before);
    d.show_ink_rub((160.0, 402.0), 5.0);
    assert_eq!(d.show_ink().1.len(), 1);
    d.show_end();
    let ink = d.show_left().ink;
    assert_eq!(ink.len(), 2);
    assert!(d.show_left().ink.is_empty());
    // The presentation has not changed until the ink is kept.
    assert_eq!(strokes(&d), 0);
    assert!(d.show_ink().1.is_empty());
    let steps = d.revision();
    d.keep_ink(&ink).unwrap();
    assert!(d.revision() > steps);
    assert_eq!(d.current(), 0);
    let mut d = again(&d);
    assert_eq!(strokes(&d), 1);
    d.go_to(1);
    assert_eq!(strokes(&d), 1);
    // All of it is one step to undo.
    let (mut d, _) = two_boxes();
    d.keep_ink(&ink).unwrap();
    d.undo();
    assert_eq!(strokes(&d), 0);
    d.go_to(1);
    assert_eq!(strokes(&d), 0);
    assert!(d.things(0).iter().any(|t| t.kind == "shape"));
}

#[test]
fn a_rehearsal_measures_each_slide_and_the_show_then_runs_by_itself() {
    let (mut d, _) = two_boxes();
    d.keep_timings(&[(0, 2.0)]).unwrap();
    d.show_start(0);
    d.show_rehearse();
    d.show_skip(7.0);
    // It waits for the person though the slide has a time.
    assert_eq!(d.show_tick().next, None);
    assert_eq!(d.show_at(), Some(0));
    d.show_go(Go::Next);
    d.show_skip(3.0);
    let spent = d.show_spent();
    assert_eq!(spent.len(), 2);
    assert!((7.0..7.5).contains(&spent[0].1), "{spent:?}");
    assert!((3.0..3.5).contains(&spent[1].1), "{spent:?}");
    // Back on a slide its time goes on.
    d.show_go(Go::Back);
    d.show_skip(1.0);
    assert!((8.0..8.5).contains(&d.show_spent()[0].1));
    d.show_end();
    d.keep_timings(&spent).unwrap();
    let mut d = again(&d);
    assert!(d.timing(0).is_some_and(|t| (7.0..7.5).contains(&t)));
    d.show_start(0);
    d.show_skip(8.0);
    d.show_tick();
    assert_eq!(d.show_at(), Some(1));
}

/// Uses a tool with what it is given.
fn used(d: &mut Deck, id: &str, given: &[(&str, &str)]) -> Result<String> {
    let given: Vec<_> = given
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    d.use_tool(id, &given)
}

/// The slide's own part of the saved file.
fn slide_xml(d: &Deck) -> String {
    slide_xml_of(d, 1)
}

fn slide_xml_of(d: &Deck, slide: usize) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(d.to_pptx().unwrap())).unwrap();
    let mut xml = String::new();
    let mut part = zip
        .by_name(&format!("ppt/slides/slide{slide}.xml"))
        .unwrap();
    part.read_to_string(&mut xml).unwrap();
    xml
}

#[test]
fn an_equation_goes_on_the_slide_and_into_the_file() {
    let mut d = Deck::blank(false).unwrap();
    let steps = d.state().history.undo.len();
    used(
        &mut d,
        "insert.equation",
        &[("latex", r"\frac{a}{b}+\sqrt{x}")],
    )
    .unwrap();
    assert_eq!(d.state().history.undo.len(), steps + 1);
    let box_ = d.things(0).pop().unwrap();
    assert_eq!(box_.text, "a/b+√x");
    assert_eq!(d.picked(), [box_.id]);
    // The box grew to hold the fraction, and stands in the middle.
    assert!(box_.rect[3] > 36.0, "{:?}", box_.rect);
    assert!((middle(&box_).0 - 480.0).abs() < 1.0);
    let xml = slide_xml(&d);
    for part in [
        "mc:AlternateContent",
        "<a14:m",
        "<m:oMathPara",
        "<m:f>",
        "<m:rad>",
        "i=\"1\"",
    ] {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    assert!(!xml.contains('\u{FFFC}'));
    // It comes back the same, and is written the same again.
    let back = again(&d);
    assert_eq!(back.things(0).pop().unwrap().text, "a/b+√x");
    let maths = |xml: &str| {
        let from = xml.find("<m:oMathParaPr>").unwrap();
        xml[from..xml.find("</a14:m>").unwrap()].to_string()
    };
    assert_eq!(maths(&slide_xml(&back)), maths(&xml));
    d.undo();
    assert!(!d.text().contains('√'));
    d.redo();
    assert!(d.text().contains("a/b+√x"));
}

#[test]
fn an_equation_is_drawn_built_up() {
    let mut d = Deck::blank(false).unwrap();
    let empty = d.draw(0, 1.0).unwrap();
    used(&mut d, "insert.equation", &[("latex", r"\frac{a}{b}")]).unwrap();
    let with = d.draw(0, 1.0).unwrap();
    // Rows of the picture that changed: letters over a line over letters.
    let row = with.width as usize * 4;
    let inked = |y: usize| {
        let at = y * row..(y + 1) * row;
        let pairs = with.rgba[at.clone()].iter().zip(&empty.rgba[at]);
        pairs.filter(|(a, b)| a != b).count()
    };
    let rows: Vec<usize> = (0..with.height as usize)
        .filter(|y| inked(*y) > 0)
        .collect();
    let tall = rows.last().unwrap() - rows.first().unwrap();
    assert!((20..60).contains(&tall), "{tall}");
    // In a PDF file it can be found and copied in plain letters.
    let pdf = d.to_pdf().unwrap();
    let file = std::env::temp_dir().join(format!("hc-equation-{}.pdf", std::process::id()));
    std::fs::write(&file, pdf).unwrap();
    let words = hc_pdf::Document::open(&file).unwrap().page_text(1).unwrap();
    std::fs::remove_file(&file).ok();
    assert!(words.contains("a/b"), "{words}");
}

#[test]
fn an_equation_stands_in_a_line_and_goes_as_one_letter() {
    let mut d = Deck::blank(false).unwrap();
    let title = thing(&d, 0, "title");
    d.run("text.edit", json!({ "id": title.id })).unwrap();
    d.type_text("Area ");
    used(&mut d, "insert.equation", &[("builtin", "area")]).unwrap();
    d.type_text(" of a circle");
    assert_eq!(d.title(0), "Area A=πr^2 of a circle");
    assert!(slide_xml(&d).contains("<m:oMath "), "not in the line");
    assert!(!slide_xml(&d).contains("<m:oMathPara"));
    // Selected and copied it is words; taken out it is gone as a whole.
    d.run("text.select", json!({ "anchor": [0, 5], "caret": [0, 6] }))
        .unwrap();
    assert_eq!(d.selected_text(), "A=πr^2");
    assert_eq!(d.copy(false).unwrap().text, "A=πr^2");
    d.key("Backspace", PLAIN);
    assert_eq!(d.title(0), "Area  of a circle");
    let copied = Copied {
        text: "A=πr^2".into(),
        html: String::new(),
    };
    d.paste(&copied).unwrap();
    assert_eq!(d.title(0), "Area A=πr^2 of a circle");
    assert!(slide_xml(&d).contains("<m:sSup>"), "pasted as words");
}

#[test]
fn an_equation_is_changed_and_coloured() {
    let mut d = Deck::blank(false).unwrap();
    assert!(d.tool_off("equation.edit").is_some());
    used(&mut d, "insert.equation", &[("linear", "x^2")]).unwrap();
    assert_eq!(d.tool_off("equation.edit"), None);
    assert_eq!(d.now("equation.edit", "latex"), "{x}^{2}");
    d.act("size:40").unwrap();
    d.act("color:C00000").unwrap();
    d.act("right").unwrap();
    used(&mut d, "equation.edit", &[("latex", "y^2")]).unwrap();
    let xml = slide_xml(&d);
    assert!(
        xml.contains("sz=\"4000\"") && xml.contains("C00000"),
        "{xml}"
    );
    assert!(xml.contains("<m:jc m:val=\"right\"/>"), "{xml}");
    let mut back = again(&d);
    let id = back.things(0).pop().unwrap().id;
    back.pick(id);
    assert_eq!(back.now("equation.edit", "latex"), "{y}^{2}");
    assert_eq!(back.full_looks().size, Some(40.0));
    // A ready one goes before the LaTeX the form started with.
    let given = [("latex", "{y}^{2}"), ("builtin", "area")];
    used(&mut back, "equation.edit", &given).unwrap();
    assert!(back.things(0).pop().unwrap().text.starts_with("A="));
    used(&mut back, "equation.edit", &[("latex", "y^2")]).unwrap();
    // What is not LaTeX changes nothing.
    let e = used(&mut back, "equation.edit", &[("latex", r"\nonsense{x}")]).unwrap_err();
    assert!(e.to_string().starts_with("LaTeX: "), "{e}");
    assert!(used(&mut back, "insert.equation", &[]).is_err());
    assert_eq!(back.now("equation.edit", "latex"), "{y}^{2}");
}

#[test]
fn a_second_equation_stands_under_the_first() {
    let mut d = Deck::blank(false).unwrap();
    for latex in [r"\frac{a}{b}", "c^2"] {
        used(&mut d, "insert.equation", &[("latex", latex)]).unwrap();
        // Out of the text, and then the box is let go.
        d.key("Escape", PLAIN);
        d.key("Escape", PLAIN);
    }
    let boxes: Vec<_> = d
        .things(0)
        .into_iter()
        .filter(|t| t.kind == "text")
        .collect();
    let [.., first, second] = &boxes[..] else {
        panic!("{boxes:?}");
    };
    assert_eq!((&*first.text, &*second.text), ("a/b", "c^2"));
    assert!(second.rect[1] >= first.rect[1] + first.rect[3]);
}

/// The SVG files in the saved presentation.
fn svgs(d: &Deck) -> Vec<Vec<u8>> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(d.to_pptx().unwrap())).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    let mut found = Vec::new();
    for name in names.iter().filter(|n| n.ends_with(".svg")) {
        let mut data = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
        found.push(data);
    }
    found
}

#[test]
fn an_svg_picture_is_shown_and_stays_in_the_file() {
    use crate::svg::tests::RED;
    let mut d = Deck::blank(false).unwrap();
    d.act("add").unwrap();
    d.key("Escape", PLAIN);
    let id = d.add_picture(RED, "flag").unwrap();
    let [x, y, w, h] = thing(&d, 1, "picture").rect;
    assert_eq!((w, h), (72.0, 36.0));
    let p = d.draw(1, 1.0).unwrap();
    let dot = |x: f32, y: f32| {
        let i = (y as usize * p.width as usize + x as usize) * 4;
        p.rgba[i..i + 3].to_vec()
    };
    assert_eq!(dot(x + 18.0, y + 18.0), [0xC0, 0, 0]);
    assert_eq!(dot(x + 54.0, y + 18.0), [255, 255, 255]);
    assert_eq!(svgs(&d), [RED]);
    assert!(slide_xml_of(&d, 2).contains("svgBlip"));
    // Opened, changed and saved again, it is still there, once.
    let mut back = again(&again(&d));
    back.go_to(1);
    back.place(id, [36.0, 72.0, 144.0, 72.0]).unwrap();
    assert_eq!(svgs(&back), [RED]);
    // It goes with its picture.
    back.pick(thing(&back, 1, "picture").id);
    back.act("delete").unwrap();
    assert!(svgs(&back).is_empty());
    assert!(d.add_picture(b"<svg", "broken").is_err());
}

#[test]
fn a_recorded_voice_and_its_times_stay_on_the_slides() {
    let voice = |seconds: usize, rate: u32| Voice {
        rate,
        samples: (0..rate as usize * seconds)
            .map(|i| if i % 100 < 50 { 6000 } else { -6000 })
            .collect(),
    };
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    d.go_to(1);
    let silent = Voice {
        rate: 48_000,
        samples: vec![3; 48_000],
    };
    let heard = [(0, voice(2, 48_000)), (1, silent), (2, voice(1, 16_000))];
    d.keep_recording(&[(0, 2.5), (1, 1.0), (2, 1.2)], &heard)
        .unwrap();
    assert_eq!(d.current(), 1);
    assert_eq!(d.narrated(), [0, 2], "silence is not kept");
    assert_eq!(d.timing(0), Some(2.5));
    assert_eq!(d.timing(2), Some(1.2));
    let bytes = d.to_pptx().unwrap();
    let mut again = Deck::open("a.pptx", &bytes).unwrap();
    assert_eq!(again.narrated(), [0, 2]);
    let length = again.clips(0)[0].length;
    assert!((length - 2.0).abs() < 0.05, "{length}");
    // In the show it starts by itself and is not seen; while another one
    // is recorded it is not heard.
    assert!(again.show_start(0));
    assert!(again.tick());
    again.show_end();
    again.will_record(true);
    assert!(again.show_start(0));
    assert!(!again.tick());
    again.show_end();
    assert!(again.show_start(0) && again.tick());
    again.show_end();
    // Another take is in place of the first.
    again
        .keep_recording(&[(0, 1.0)], &[(0, voice(1, 48_000))])
        .unwrap();
    assert_eq!(again.clips(0).len(), 1);
    assert_eq!(again.narrated(), [0, 2]);
    again.use_tool("show.clearNarration", &[]).unwrap();
    assert!(again.narrated().is_empty());
    assert!(again.use_tool("show.clearNarration", &[]).is_err());
    again.undo();
    assert_eq!(again.narrated(), [0, 2]);
    d.undo();
    assert!(d.narrated().is_empty() && d.timing(0).is_none());
}

#[test]
fn a_sound_file_becomes_the_voice_of_a_slide() {
    let dir = std::env::temp_dir().join(format!("hc-voice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mine.wav");
    let samples = (0..44_100).map(|i| (i % 200 * 50) as i16).collect();
    std::fs::write(
        &path,
        Voice {
            rate: 44_100,
            samples,
        }
        .to_wav(),
    )
    .unwrap();
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    let told = |k: &str, v: &str| (k.to_string(), v.to_string());
    let path = path.to_string_lossy();
    let id = "show.narrationFromFile";
    d.use_tool(id, &[told("path", &path), told("slide", "2")])
        .unwrap();
    assert_eq!(d.narrated(), [1]);
    assert!((d.timing(1).unwrap() - 1.0).abs() < 0.05);
    assert!(
        d.use_tool(id, &[told("path", &path), told("slide", "9")])
            .is_err()
    );
    assert!(d.use_tool(id, &[told("path", "/no/such.wav")]).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A film made of a show, and what comes back when it is read.
fn filmed(d: &Deck, how: Film) -> Arc<Vec<u8>> {
    let out = std::io::Cursor::new(Vec::new());
    let made = d.film(how, out, &mut |_| true).unwrap();
    Arc::new(made.unwrap().into_inner())
}

fn length(film: &Arc<Vec<u8>>) -> f64 {
    let info = deckcraft_engine::media::probe(film).unwrap();
    info.duration()
}

const SMALL: Film = Film {
    height: 120,
    seconds: 0.5,
};

#[test]
fn a_show_becomes_a_film_with_its_voice() {
    use deckcraft_engine::media::{audio, poster_frame};
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("design.background", &[("color".into(), "C00000".into())])
        .unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    let silent = filmed(&d, SMALL);
    assert!((length(&silent) - 1.0).abs() < 0.1, "{}", length(&silent));
    assert!(audio::decode(&silent).is_err(), "nothing to hear");
    // Colours come through: red, then white.
    let near = |at: f64, rgb: [i32; 3]| {
        let f = poster_frame(&silent, at).unwrap();
        assert_eq!((f.width % 2, f.height), (0, 120));
        for (c, wanted) in rgb.iter().enumerate() {
            let got = i32::from(f.rgba[c]);
            assert!((got - wanted).abs() < 8, "{at}: {got} for {wanted}");
        }
    };
    near(0.2, [0xC0, 0, 0]);
    near(0.8, [255, 255, 255]);
    // A slide stays until its voice is over.
    let voice = Voice {
        rate: 16_000,
        samples: (0..16_000)
            .map(|i| if i % 40 < 20 { 9000 } else { -9000 })
            .collect(),
    };
    d.keep_recording(&[(1, 0.2)], &[(1, voice)]).unwrap();
    let film = filmed(&d, SMALL);
    assert!((length(&film) - 1.5).abs() < 0.15, "{}", length(&film));
    let heard = audio::decode(&film).unwrap();
    let loud = |from: f64, to: f64| {
        let at = |t: f64| (t * f64::from(heard.rate)) as usize;
        let sum: f32 = (at(from)..at(to)).map(|i| heard.at(i, 0).powi(2)).sum();
        (sum / (at(to) - at(from)) as f32).sqrt()
    };
    assert!(loud(0.1, 0.4) < 0.01, "{}", loud(0.1, 0.4));
    assert!(loud(0.7, 1.3) > 0.1, "{}", loud(0.7, 1.3));
    // The presentation itself is as it was.
    assert_eq!(d.show_at(), None);
}

#[test]
fn a_film_of_a_show_has_its_films_and_its_order() {
    use deckcraft_engine::media::poster_frame;
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("insert.video", &[("path".into(), FILM.into())])
        .unwrap();
    d.use_tool("media.options", &[("autoplay".into(), "true".into())])
        .unwrap();
    let long = f64::from(d.clips(0)[0].length);
    let film = filmed(&d, SMALL);
    assert!(
        (length(&film) - long.max(0.5)).abs() < 0.15,
        "{long} {}",
        length(&film)
    );
    // It moves.
    let first = poster_frame(&film, 0.1).unwrap().rgba;
    let later = poster_frame(&film, long * 0.8).unwrap().rgba;
    assert_ne!(first, later);
    // A hidden slide is left out.
    let mut d = Deck::blank(false).unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    d.use_tool("slide.new", &[]).unwrap();
    d.use_tool("slide.hide", &[]).unwrap();
    let film = filmed(&d, SMALL);
    assert!((length(&film) - 1.0).abs() < 0.1, "{}", length(&film));
}

#[test]
fn a_film_can_be_stopped_and_leaves_no_half_file() {
    let d = Deck::blank(false).unwrap();
    let path = std::env::temp_dir().join(format!("hc-film-{}.mp4", std::process::id()));
    assert!(!d.film_to(SMALL, &path, &mut |_| false).unwrap());
    assert!(!path.exists() && !path.with_extension("mp4.part").exists());
    assert!(d.film_to(SMALL, &path, &mut |_| true).unwrap());
    let begins = std::fs::read(&path).unwrap();
    assert_eq!(&begins[4..8], b"ftyp");
    std::fs::remove_file(&path).unwrap();
    assert!(
        d.film_to(SMALL, &path.join("no/such.mp4"), &mut |_| true)
            .is_err()
    );
}

/// Three slides of one color each, with a zoom of the third on the first.
fn with_a_zoom(step: &[(&str, &str)]) -> (Deck, u32) {
    let mut d = Deck::blank(false).unwrap();
    for color in ["FF0000", "00FF00", "0000FF"] {
        if color != "FF0000" {
            d.act("add").unwrap();
        }
        d.act(&format!("background:{color}")).unwrap();
    }
    d.go_to(0);
    let step: Vec<(String, String)> = step
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    d.use_tool("insert.zoom", &step).unwrap();
    let id = thing(&d, d.current(), "picture").id;
    (d, id)
}

/// The color of a place on a slide of the show or of the editor, given as
/// parts of its width and height.
fn color_at(p: &crate::word::Picture, x: f64, y: f64) -> [u8; 3] {
    let at = |v: f64, side: u32| ((v * f64::from(side)) as usize).min(side as usize - 1);
    let i = (at(y, p.height) * p.width as usize + at(x, p.width)) * 4;
    [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
}

const GREEN: [u8; 3] = [0, 255, 0];

#[test]
fn a_show_moves_into_a_zoom_and_back() {
    let (mut d, id) = with_a_zoom(&[("kind", "slide"), ("slides", "3")]);
    d.pick(id);
    d.use_tool(
        "zoom.options",
        &[
            ("return".into(), "yes".into()),
            ("seconds".into(), "2".into()),
        ],
    )
    .unwrap();
    assert_eq!(d.now("zoom.options", "return"), "yes");
    assert_eq!(d.now("zoom.options", "seconds"), "2");
    d.place(id, [480.0, 270.0, 240.0, 135.0]).unwrap();
    // In a file it is a zoom of PowerPoint's, and stays one.
    for mut d in [again(&d), again(&again(&d))] {
        assert!(d.show_start(0));
        // Only `show_skip` moves the time on, however slow the computer is.
        d.show.as_mut().unwrap().film = Some(0.0);
        d.show_tick();
        let still = d.show_picture(0.5).unwrap();
        assert_eq!(color_at(&still, 0.6, 0.6), BLUE);
        assert_eq!(color_at(&still, 0.9, 0.9), RED);
        d.show_click((600.0, 337.0));
        assert_eq!(d.show_at(), Some(2));
        // Half way the picture has grown, and the slide around it too.
        d.show_picture(0.5);
        d.show_skip(1.0);
        assert!(d.show_tick().moving);
        let half = d.show_picture(0.5).unwrap();
        assert_eq!(color_at(&half, 0.05, 0.05), RED);
        assert_eq!(color_at(&half, 0.8, 0.8), BLUE);
        d.show_skip(1.5);
        d.show_tick();
        let there = d.show_picture(0.5).unwrap();
        assert_eq!(color_at(&there, 0.05, 0.05), BLUE);
        // And back out of it, to where it was.
        d.show_go(Go::Next);
        assert_eq!(d.show_at(), Some(0));
        d.show_picture(0.5);
        d.show_skip(1.0);
        assert!(d.show_tick().moving);
        let half = d.show_picture(0.5).unwrap();
        assert_eq!(color_at(&half, 0.05, 0.05), RED);
        assert_eq!(color_at(&half, 0.8, 0.8), BLUE);
        d.show_skip(1.5);
        d.show_tick();
        let home = d.show_picture(0.5).unwrap();
        assert_eq!(home.rgba, still.rgba);
        // The show goes on from there.
        d.show_go(Go::Next);
        assert_eq!(d.show_at(), Some(1));
    }
}

#[test]
fn a_zoom_shows_its_slide_as_it_is_now() {
    let (mut d, id) = with_a_zoom(&[("kind", "slide"), ("slides", "3")]);
    d.place(id, [480.0, 270.0, 240.0, 135.0]).unwrap();
    d.mark_saved();
    d.go_to(2);
    d.go_to(0);
    assert!(!d.changed());
    let zoomed = |d: &Deck| color_at(&d.draw(0, 0.5).unwrap(), 0.6, 0.6);
    d.go_to(2);
    d.act("background:00FF00").unwrap();
    // Saved from the other slide it is right too.
    assert_eq!(zoomed(&again(&d)), GREEN);
    d.go_to(0);
    assert_eq!(zoomed(&d), GREEN);
    assert!(d.undo());
    d.go_to(0);
    assert_eq!(zoomed(&d), BLUE);
    // A picture of one's own stays, and it is still a zoom.
    d.pick(id);
    let own = std::env::temp_dir().join(format!("hc-cover-{}.png", std::process::id()));
    let dot = d.draw(1, 0.1).unwrap().to_png();
    std::fs::write(&own, dot).unwrap();
    d.use_tool(
        "picture.change",
        &[("path".into(), own.display().to_string())],
    )
    .unwrap();
    std::fs::remove_file(&own).unwrap();
    d.go_to(2);
    d.act("background:FF0000").unwrap();
    d.go_to(0);
    assert_eq!(zoomed(&d), GREEN);
    let mut d = again(&d);
    d.pick(id);
    assert_eq!(d.tool_off("zoom.options"), None);
    d.pick_nothing();
    assert!(d.tool_off("zoom.options").is_some());
}

#[test]
fn a_zoom_of_a_section_comes_back_at_its_end() {
    let mut d = Deck::blank(false).unwrap();
    for _ in 0..4 {
        d.act("add").unwrap();
    }
    d.go_to(1);
    let name = |n: &str| vec![("name".to_string(), n.to_string())];
    d.use_tool("section.add", &name("One")).unwrap();
    d.go_to(3);
    d.use_tool("section.add", &name("Two")).unwrap();
    d.go_to(0);
    let kind = |k: &str| ("kind".to_string(), k.to_string());
    d.use_tool(
        "insert.zoom",
        &[kind("section"), ("sections".into(), "2".into())],
    )
    .unwrap();
    // The section gets one more slide.
    d.go_to(2);
    d.act("add").unwrap();
    d.go_to(0);
    let file = d.to_pptx().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&file)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("ppt/slides/slide1.xml").unwrap(), &mut xml)
        .unwrap();
    assert!(xml.contains("<psez:sectionZmObj sectionId=\"{"), "{xml}");
    let mut d = open(&file);
    let at = middle(&thing(&d, 0, "picture"));
    d.show_start(0);
    d.show_click(at);
    let mut seen = Vec::new();
    for _ in 0..5 {
        seen.push(d.show_at().unwrap());
        d.show_skip(600.0);
        d.show_tick();
        d.show_go(Go::Next);
    }
    assert_eq!(seen, [1, 2, 3, 0, 1]);
}

#[test]
fn a_film_moves_with_its_slide_while_slides_change() {
    let (mut d, _) = with_film();
    d.use_tool("media.options", &[("autoplay".into(), "true".into())])
        .unwrap();
    d.use_tool(
        "transition.set",
        &[
            ("kind".into(), "push".into()),
            ("duration".into(), "60".into()),
        ],
    )
    .unwrap();
    d.show_start(0);
    // Its first picture is there, but not laid over the slides that move.
    for _ in 0..500 {
        d.show_tick();
        if d.clips(0)[0].started && d.shots().is_empty() {
            break;
        }
    }
    assert!(d.show_tick().moving && d.shots().is_empty());
    d.show_go(Go::Next);
    d.show_tick();
    film_until(&mut d, |_| true);
}
