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
