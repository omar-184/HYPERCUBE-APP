use gridcraft_core::CellRef;

use super::*;

fn told(text: &str) -> Vec<(String, String)> {
    text.split("; ")
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A sheet with these rows, chosen whole.
fn book(rows: &[&[&str]]) -> Book {
    let mut b = Book::blank(false);
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            b.pick(r as u32, c as u32);
            b.enter(text).unwrap();
        }
    }
    b.pick(0, 0);
    let to = CellRef::new(rows.len() as u32 - 1, rows[0].len() as u32 - 1);
    b.pick_named(&format!("A1:{to}")).unwrap();
    b
}

const SALES: &[&[&str]] = &[
    &["Country", "Sales"],
    &["Iraq", "10"],
    &["الأردن", "40"],
    &["KSA", "90"],
];

fn add(b: &mut Book, with: &str) -> Result<String> {
    b.use_tool(ADD, &told(with))
}

fn map(b: &Book) -> (Chart, MapOptions) {
    let (c, o) = b.map().expect("a map");
    (c.clone(), o.clone())
}

fn saved(b: &Book) -> Book {
    Book::open("a.xlsx", &b.to_bytes("a.xlsx").unwrap(), None).unwrap()
}

fn part(b: &Book, name: &str) -> String {
    let file = b.to_bytes("a.xlsx").unwrap();
    Package::read(&file).unwrap().text(name).unwrap()
}

/// How many dots of a color the chart's picture has.
fn dots(b: &Book, color: [u8; 3]) -> usize {
    let (c, _) = map(b);
    let picture = b.draw_chart(&c, 1.0).unwrap();
    (picture.rgba.chunks(4)).filter(|p| p[..3] == color).count()
}

#[test]
fn a_map_is_put_in_and_drawn() {
    let mut b = book(SALES);
    assert_eq!(add(&mut b, "title=المبيعات").unwrap(), "");
    let (c, o) = map(&b);
    assert_eq!(c.title.as_deref(), Some("المبيعات"));
    assert!(!o.words);
    b.use_tool(LOOK, &told("low=00FF00; high=FF0000; area=onlyData"))
        .unwrap();
    // The least is green, the most red, and what lies between is mixed.
    let (green, red) = (dots(&b, [0, 255, 0]), dots(&b, [255, 0, 0]));
    assert!(green > 500 && red > green * 3, "{green} {red}");
    assert!(dots(&b, [96, 159, 0]) > 50);
    let land = [0xE7; 3];
    assert!(dots(&b, land) < 20, "only where shades mix");
    b.use_tool(LOOK, &told("area=automatic")).unwrap();
    assert!(dots(&b, land) > 500);
    // In the whole world they are small.
    let near = dots(&b, [255, 0, 0]);
    b.use_tool(LOOK, &told("area=world")).unwrap();
    assert!(dots(&b, [255, 0, 0]) * 10 < near);
    assert_eq!(b.now(LOOK, "area"), "world");
    assert_eq!(b.now(LOOK, "high"), "FF0000");
    b.act("undo").unwrap();
    assert_eq!(b.now(LOOK, "area"), "automatic");
}

#[test]
fn what_is_not_on_the_map_is_told() {
    let mut b = book(&[&["Atlantis", "1"], &["Egypt", "2"], &["Lemuria", "3"]]);
    assert_eq!(
        add(&mut b, "").unwrap(),
        "Not on the map: Atlantis, Lemuria"
    );
    let mut b = book(&[&["Atlantis", "1"], &["Lemuria", "3"]]);
    assert_eq!(add(&mut b, "").unwrap_err().0, NOT_FOUND);
    assert!(b.objects().is_empty(), "nothing is left behind");
    let mut b = book(&[&["1", "2"], &["3", "4"]]);
    assert_eq!(add(&mut b, "").unwrap_err().0, NO_DATA);
    assert!(b.objects().is_empty());
}

#[test]
fn it_is_a_map_in_the_file() {
    let mut b = book(SALES);
    add(&mut b, "names=yes; area=world").unwrap();
    b.use_tool(LOOK, &told("middle=FFFF00; values=yes"))
        .unwrap();
    let xml = part(&b, "xl/charts/chartEx1.xml");
    for has in [
        "layoutId=\"regionMap\"",
        "<cx:numDim type=\"colorVal\">",
        "<cx:midColor><a:srgbClr val=\"FFFF00\"/></cx:midColor>",
        "viewedRegionType=\"world\" cultureLanguage=\"ar-SA\"",
    ] {
        assert!(xml.contains(has), "{has}: {xml}");
    }
    assert!(!xml.contains("treemap") && !xml.contains("dataPt"), "{xml}");
    let drawing = part(&b, "xl/drawings/drawing1.xml");
    assert!(drawing.contains("Requires=\"cx4\"") && drawing.contains(NEEDS));
    let again = saved(&b);
    let ((c, o), (d, p)) = (map(&b), map(&again));
    assert_eq!((c.series, c.data_labels), (d.series, d.data_labels));
    // The colors it had of itself are written out.
    assert_eq!(
        (p.names, p.area, p.middle),
        (true, MapArea::World, o.middle)
    );
    assert!(p.low.is_some() && p.high.is_some() && p.kept.is_some());
    // And from then on nothing changes.
    let more = saved(&again);
    assert_eq!(map(&more).1, p);
    assert_eq!(
        part(&more, "xl/charts/chartEx1.xml"),
        part(&again, "xl/charts/chartEx1.xml")
    );
}

#[test]
fn a_map_under_a_password_is_read() {
    let mut b = book(SALES);
    add(&mut b, "").unwrap();
    b.set_password(Some("s3cret"));
    let file = b.to_bytes("a.xlsx").unwrap();
    let again = Book::open("a.xlsx", &file, Some("s3cret")).unwrap();
    assert_eq!(map(&again).0.series, map(&b).0.series);
    let wrong = Book::open("a.xlsx", &file, Some("x")).err().unwrap();
    assert_eq!(wrong.0, crate::WRONG_PASSWORD);
}

/// A part as Excel writes it, with where Excel found the places.
#[test]
fn a_map_of_excel_keeps_what_excel_knows() {
    let mut b = book(SALES);
    add(&mut b, "").unwrap();
    let file = b.to_bytes("a.xlsx").unwrap();
    let mut package = Package::read(&file).unwrap();
    let name = "xl/charts/chartEx1.xml";
    let xml = package.text(name).unwrap();
    let doc = Document::parse(&xml).unwrap();
    let colors = inside(doc.root_element(), "valueColors").next().unwrap();
    let layout = inside(doc.root_element(), "layoutPr").next().unwrap();
    let geography = "<cx:geography projectionType=\"mercator\" viewedRegionType=\"countryRegionList\" cultureLanguage=\"en-US\" cultureRegion=\"US\" attribution=\"Powered by Bing\"><cx:geoCache provider=\"{E9337A44-BEBE-4D9F-B70C-5C5E7DAFC167}\"><cx:binary>AAAA</cx:binary></cx:geoCache></cx:geography>";
    let xml = edited(&xml, vec![
        (colors.range(), "<cx:valueColors><cx:minColor><a:schemeClr val=\"accent2\"><a:lumMod val=\"20000\"/><a:lumOff val=\"80000\"/></a:schemeClr></cx:minColor><cx:maxColor><a:schemeClr val=\"accent2\"/></cx:maxColor></cx:valueColors>".into()),
        (layout.range(), format!("<cx:layoutPr>{geography}</cx:layoutPr>")),
    ]);
    package.set(name, xml.into_bytes());
    let mut b = Book::open("a.xlsx", &package.write().unwrap(), None).unwrap();
    let (_, o) = map(&b);
    let accent = gridcraft_model::Color::Theme(5, 0).resolve(&b.wb().theme);
    assert_eq!(o.high, accent);
    assert!(o.low.unwrap().iter().all(|v| *v > 200), "{:?}", o.low);
    assert!(part(&b, name).contains(geography));
    // Another view changes that alone.
    b.use_tool(LOOK, &told("area=onlyData")).unwrap();
    let changed = geography.replace("countryRegionList", "dataOnly");
    assert!(part(&b, name).contains(&changed));
    b.use_tool(LOOK, &told("area=automatic")).unwrap();
    assert!(part(&b, name).contains(geography));
}

#[test]
fn words_have_a_color_each() {
    let mut b = book(&[
        &["Country", "Team"],
        &["Egypt", "Red"],
        &["Libya", "Blue"],
        &["Sudan", "Red"],
    ]);
    add(&mut b, "").unwrap();
    assert!(map(&b).1.words);
    assert!(part(&b, "xl/charts/chartEx1.xml").contains("<cx:strDim type=\"colorStr\">"));
    let again = saved(&b);
    assert!(map(&again).1.words);
    let (c, _) = map(&again);
    let data = gridcraft_chart::resolve(again.wb(), 0, &c);
    assert_eq!(data.words, ["Red", "Blue", "Red"]);
    let legend = gridcraft_chart::legend_entries(&c, &data);
    let names: Vec<&str> = legend.iter().map(|l| l.0.as_str()).collect();
    assert_eq!(names, ["Red", "Blue"]);
    let [r, g, u, _] = legend[1].1;
    assert!(dots(&again, [r, g, u]) > 500);
}

#[test]
fn a_country_and_its_states_stand_in_two_columns() {
    let mut b = book(&[
        &["Country", "State", "Sales"],
        &["USA", "Georgia", "10"],
        &["", "Texas", "20"],
        &["Australia", "WA", "5"],
    ]);
    assert_eq!(add(&mut b, "").unwrap(), "");
    let (c, _) = map(&b);
    assert_eq!(c.series.len(), 1);
    let places = c.series[0].categories.as_deref().unwrap();
    assert!(places.ends_with("!$A$2:$B$4"), "{places}");
}

#[test]
fn it_follows_its_sheet_and_ends_with_its_kind() {
    let mut b = book(SALES);
    add(&mut b, "names=yes").unwrap();
    let id = map(&b).0.id;
    b.use_tool("home.insertRows", &told("count=1")).unwrap();
    b.choose(Some(id));
    assert!(map(&b).1.names);
    b.use_tool("chart.changeType", &told("type=pie")).unwrap();
    assert!(b.map().is_none());
    b.act("undo").unwrap();
    b.choose(Some(id));
    assert!(b.map().is_some());
    b.use_tool("chart.changeType", &told("type=treemap"))
        .unwrap();
    assert!(b.map().is_none(), "a treemap was asked for");
}
