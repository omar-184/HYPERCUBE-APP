use super::*;
use crate::package::Package;

fn told(text: &str) -> Vec<(String, String)> {
    text.split("; ")
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Sales of four regions in two years, chosen whole.
fn book() -> Book {
    let mut b = Book::blank(false);
    let rows = [
        ["Region", "2025", "2026"],
        ["الشمال", "50", "30"],
        ["East", "30", "20"],
        ["West", "10", "40"],
        ["South", "5", "15"],
        ["Center", "5", "25"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            b.pick(r as u32, c as u32);
            // The years are names here, not numbers.
            let text = if r == 0 {
                format!("'{text}")
            } else {
                text.to_string()
            };
            b.enter(&text).unwrap();
        }
    }
    b.pick_named("A1:C6").unwrap();
    b
}

fn with(kind: &str) -> Book {
    let mut b = book();
    if kind.contains("ie") {
        b.pick_named("A1:B6").unwrap();
    }
    b.use_tool(ADD, &told(&format!("kind={kind}"))).unwrap();
    b
}

fn part(file: &[u8]) -> String {
    let package = Package::read(file).unwrap();
    package.text("xl/charts/chart1.xml").unwrap()
}

fn saved(b: &Book) -> (Book, String) {
    let file = b.to_bytes("a.xlsx").unwrap();
    let xml = part(&file);
    let mut b = Book::open("a.xlsx", &file, None).unwrap();
    let id = b.objects()[0].id;
    b.choose(Some(id));
    (b, xml)
}

fn picture(b: &Book) -> Vec<u8> {
    let (c, _) = b.plot(None).unwrap();
    b.draw_chart(c, 1.0).unwrap().rgba
}

#[test]
fn each_kind_is_drawn_kept_and_made_flat_again() {
    for (kind, plain, sub) in KINDS {
        let mut b = with(kind);
        assert_eq!(b.now(CHANGE, "kind"), kind);
        let drawn = picture(&b);

        // The file holds it, and nothing changes on the way.
        let (mut again, xml) = saved(&b);
        let group = match kind {
            "pieOfPie" | "barOfPie" => "ofPieChart",
            "pie3D" => "pie3DChart",
            _ => "bar3DChart",
        };
        assert!(xml.contains(&format!("<c:{group}>")), "{kind}: {xml}");
        assert_eq!(xml.contains("<c:view3D>"), group.contains("3D"), "{kind}");
        assert_eq!(again.now(CHANGE, "kind"), kind);
        assert_eq!(again.plot(None).unwrap().1, b.plot(None).unwrap().1);
        assert_eq!(picture(&again), drawn, "{kind}");

        // Something else of it is changed, and it stays what it is.
        let legend = told("element=legend; on=yes; position=left");
        again.use_tool("chart.addElement", &legend).unwrap();
        let (mut third, xml) = saved(&again);
        assert!(xml.contains("legendPos val=\"l\"") && xml.contains(&format!("<c:{group}>")));
        assert_eq!(third.now(CHANGE, "kind"), kind);

        // Flat it is what the engine makes of the plain kind.
        third.use_tool(CHANGE, &told("kind=flat")).unwrap();
        let (flat, xml) = saved(&third);
        assert!(flat.plot(None).unwrap().1.is_none(), "{kind}");
        assert!(!xml.contains("3D") && !xml.contains("ofPie"), "{xml}");
        assert_ne!(picture(&flat), drawn, "{kind}");
        let mut usual = book();
        if plain == "pie" {
            usual.pick_named("A1:B6").unwrap();
        }
        let asked = told(&format!("type={plain}; subtype={sub}"));
        usual.use_tool("insert.chart", &asked).unwrap();
        usual.use_tool("chart.addElement", &legend).unwrap();
        assert_eq!(picture(&flat), picture(&usual), "{kind}");

        // One step back, and one more.
        b.act("undo").unwrap();
        assert!(b.objects().is_empty(), "{kind}");
    }
}

#[test]
fn a_chart_changes_kind_and_back() {
    let mut b = book();
    b.use_tool("insert.chart", &told("type=line")).unwrap();
    assert_eq!(b.now(CHANGE, "kind"), FLAT);
    b.use_tool(CHANGE, &told("kind=barStacked3D")).unwrap();
    assert_eq!(b.plot(None).unwrap().0.kind, ChartKind::BarStacked);
    b.act("undo").unwrap();
    assert_eq!(b.plot(None).unwrap().0.kind, ChartKind::Line);
    b.act("redo").unwrap();
    b.use_tool(CHANGE, &told("kind=pieOfPie")).unwrap();
    assert!(b.plot(None).unwrap().1.unwrap().depth.is_none());
    // A plain kind that is asked for is a plain one.
    b.use_tool("chart.changeType", &told("type=pie")).unwrap();
    assert_eq!(b.now(CHANGE, "kind"), FLAT);
    b.use_tool(CHANGE, &told("kind=pie3D")).unwrap();
    b.use_tool("chart.changeType", &told("type=line")).unwrap();
    assert!(b.plot(None).unwrap().1.is_none());
}

#[test]
fn it_is_turned_and_the_file_says_so() {
    let mut b = with("column3D");
    assert!(b.tool_off(SECOND).is_some());
    let before = picture(&b);
    let turned = told("turn=40; tilt=35; depth=200");
    b.use_tool(TURN, &turned).unwrap();
    assert_ne!(picture(&b), before);
    let (again, xml) = saved(&b);
    for has in [
        "rotX val=\"35\"",
        "rotY val=\"40\"",
        "depthPercent val=\"200\"",
    ] {
        assert!(xml.contains(has), "{xml}");
    }
    assert_eq!(again.now(TURN, "turn"), "40");
    assert_eq!(again.now(TURN, "tilt"), "35");
    assert_eq!(again.now(TURN, "depth"), "200");
    let wrong = b.use_tool(TURN, &told("tilt=91")).unwrap_err().0;
    assert_eq!(wrong, "Give a number from 0 to 90");
    b.act("undo").unwrap();
    assert_eq!(picture(&b), before);
}

#[test]
fn the_second_plot_takes_what_it_is_told() {
    let mut b = with("pieOfPie");
    assert!(b.tool_off(TURN).is_some());
    for (split, amount, says) in [
        (
            "last",
            "3",
            "<c:splitType val=\"pos\"/><c:splitPos val=\"3\"/>",
        ),
        (
            "lessThan",
            "9.5",
            "<c:splitType val=\"val\"/><c:splitPos val=\"9.5\"/>",
        ),
        (
            "lessThanPercent",
            "12",
            "<c:splitType val=\"percent\"/><c:splitPos val=\"12\"/>",
        ),
    ] {
        let how = format!("plot=bar; split={split}; amount={amount}; size=50; gap=200");
        b.use_tool(SECOND, &told(&how)).unwrap();
        let (again, xml) = saved(&b);
        assert!(xml.contains(says), "{xml}");
        assert!(xml.contains("ofPieType val=\"bar\""), "{xml}");
        assert_eq!(again.now(SECOND, "split"), split);
        assert_eq!(again.now(SECOND, "amount"), amount);
        assert_eq!(again.now(SECOND, "size"), "50");
        assert_eq!(again.now(SECOND, "gap"), "200");
    }
    b.use_tool(SECOND, &told("split=automatic")).unwrap();
    assert_eq!(b.now(SECOND, "amount"), "");
    assert!(b.use_tool(SECOND, &told("split=last")).is_err());
}

#[test]
fn a_locked_sheet_keeps_its_charts() {
    let mut b = with("pie3D");
    b.use_tool("review.protectSheet", &[]).unwrap();
    for (id, how) in [(ADD, "kind=pie3D"), (CHANGE, "kind=flat"), (TURN, "turn=9")] {
        assert_eq!(b.use_tool(id, &told(how)).unwrap_err().0, LOCKED);
    }
}

/// A chart of this file with its part replaced, as another program wrote it.
fn from_elsewhere(change: impl Fn(&str) -> String) -> (Book, Vec<u8>) {
    let file = with("column3D").to_bytes("a.xlsx").unwrap();
    let mut package = Package::read(&file).unwrap();
    let xml = change(&part(&file));
    package.set("xl/charts/chart1.xml", xml.into_bytes());
    let file = package.write().unwrap();
    let mut b = Book::open("a.xlsx", &file, None).unwrap();
    let id = b.objects()[0].id;
    b.choose(Some(id));
    (b, file)
}

#[test]
fn what_other_programs_wrote_is_kept() {
    // Cylinders are drawn as boxes, and stay cylinders in the file; walls
    // keep their looks.
    let wall = "<c:sideWall><c:thickness val=\"7\"/></c:sideWall><c:plotArea>";
    let (mut b, file) = from_elsewhere(|xml| {
        xml.replace("shape val=\"box\"", "shape val=\"cylinder\"")
            .replace("<c:plotArea>", wall)
    });
    assert_eq!(part(&b.to_bytes("a.xlsx").unwrap()), part(&file));
    b.use_tool(TURN, &told("turn=60")).unwrap();
    let (_, xml) = saved(&b);
    for has in ["cylinder", "thickness val=\"7\"", "rotY val=\"60\""] {
        assert!(xml.contains(has), "{has}: {xml}");
    }
    let view = xml.find("<c:view3D>").unwrap();
    assert!(view < xml.find("<c:sideWall>").unwrap());

    // Columns in rows behind each other are not known here, and not lost.
    let (b, file) = from_elsewhere(|xml| {
        xml.replace("grouping val=\"clustered\"", "grouping val=\"standard\"")
    });
    assert!(b.plot(None).unwrap().1.is_none());
    assert_eq!(part(&b.to_bytes("a.xlsx").unwrap()), part(&file));
}
