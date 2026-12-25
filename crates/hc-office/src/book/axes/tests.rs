use super::*;
use serde_json::json;

fn told(text: &str) -> Vec<(String, String)> {
    text.split("; ")
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.into(), v.into()))
        .collect()
}

/// Two series in C and D, their amounts in E, and a column chart of them.
fn book() -> Book {
    let mut b = Book::blank(false);
    for (r, row) in [
        ["Region", "Sales", "Cost", "Off"],
        ["East", "10", "4", "1"],
        ["West", "20", "9", "2"],
        ["North", "30", "11", "3"],
    ]
    .iter()
    .enumerate()
    {
        for (c, text) in row.iter().enumerate() {
            b.pick(r as u32, c as u32);
            b.enter(text).unwrap();
        }
    }
    b.pick_named("A1:C4").unwrap();
    b.use_tool("insert.chart", &told("type=column; at=G2"))
        .unwrap();
    let id = b.objects().first().map(|o| o.id);
    b.choose(id);
    b
}

#[track_caller]
fn use_it(b: &mut Book, id: &str, with: &str) {
    b.use_tool(id, &told(with)).unwrap();
}

fn options(b: &Book) -> ChartOptions {
    let all = &b.sheet().chart_options;
    all.values().next().cloned().unwrap_or_default()
}

fn saved(b: &Book) -> Book {
    Book::open("a.xlsx", &b.to_bytes("a.xlsx").unwrap(), None).unwrap()
}

fn part(b: &Book, name: &str) -> String {
    let file = Package::read(&b.to_bytes("a.xlsx").unwrap()).unwrap();
    file.text(name).unwrap()
}

#[test]
fn an_axis_is_set_and_automatic_again() {
    let mut b = book();
    assert_eq!(b.tool_off(VALUE), None);
    use_it(&mut b, VALUE, "min=٥; max=40; major=5; format=0.0");
    assert_eq!(
        options(&b).value,
        AxisOptions {
            min: Some(5.0),
            max: Some(40.0),
            major: Some(5.0),
            format: Some("0.0".into())
        }
    );
    assert_eq!(b.now(VALUE, "max"), "40");
    // What is not given stays; what is given empty is automatic.
    use_it(&mut b, VALUE, "min=");
    assert_eq!(
        (b.now(VALUE, "min"), b.now(VALUE, "max")),
        ("".into(), "40".into())
    );
    use_it(&mut b, VALUE, "max=auto; major=تلقائي; format=");
    assert!(options(&b).is_empty());
    b.act("undo").unwrap();
    assert_eq!(options(&b).value.max, Some(40.0));
    b.act("redo").unwrap();
    assert!(options(&b).is_empty());

    let refused = |b: &mut Book, id: &str, with: &str| b.use_tool(id, &told(with)).unwrap_err().0;
    assert!(refused(&mut b, VALUE, "min=9; max=3").contains("largest"));
    assert!(refused(&mut b, VALUE, "major=0").contains("more than 0"));
    assert!(refused(&mut b, VALUE, "min=ten").contains("not a number"));
    assert_eq!(refused(&mut b, SECONDARY, "min=1"), NO_AXIS);
    assert_eq!(refused(&mut b, ACROSS, "min=1"), NO_AXIS);
    assert!(refused(&mut b, BARS, "type=custom").contains("cells"));
    assert!(refused(&mut b, BARS, "type=fixed; series=9").contains("series"));
    assert!(options(&b).is_empty());
    b.use_tool("chart.changeType", &told("type=pie")).unwrap();
    assert_eq!(refused(&mut b, VALUE, "min=1"), NO_AXIS);
    assert_eq!(refused(&mut b, BARS, "type=fixed"), NO_BARS);
    b.choose(None);
    b.pick(0, 0);
    b.use_tool("chart.delete", &[]).unwrap();
    assert_eq!(b.tool_off(VALUE), Some(NO_CHART.into()));
}

#[test]
fn they_are_kept_in_the_file() {
    let mut b = book();
    use_it(
        &mut b,
        VALUE,
        "min=2.5; max=45; major=2.5; format=0.0 \"<kg>\"",
    );
    use_it(&mut b, BARS, "type=custom; plus=D2:D4; series=1; cap=no");
    use_it(
        &mut b,
        BARS,
        "type=standardDeviation; amount=2; direction=plus; series=2",
    );
    let want = options(&b);
    let mut again = saved(&b);
    assert_eq!(options(&again), want);
    // Unchanged, the part stays as it was, to the letter.
    let name = "xl/charts/chart1.xml";
    assert_eq!(part(&b, name), part(&again, name));
    // A change the engine makes writes the chart anew: they are still there.
    let id = again.objects().first().map(|o| o.id);
    again.choose(id);
    use_it(&mut again, "chart.set", "title=Sales");
    assert_eq!(options(&saved(&again)), want);
    // Taken off again.
    use_it(&mut again, VALUE, "min=; max=; major=; format=");
    use_it(&mut again, BARS, "type=none");
    let xml = part(&again, name);
    assert!(
        !xml.contains("errBars") && !xml.contains("majorUnit"),
        "{xml}"
    );
    assert!(options(&saved(&again)).is_empty());
    // With a password too.
    b.set_password(Some("x"));
    let locked = b.to_bytes("a.xlsx").unwrap();
    assert_eq!(
        options(&Book::open("a.xlsx", &locked, Some("x")).unwrap()),
        want
    );
}

#[test]
fn a_scatter_and_a_second_axis_have_their_own() {
    let mut b = book();
    use_it(&mut b, "chart.changeType", "type=scatter");
    use_it(&mut b, VALUE, "max=50");
    use_it(&mut b, ACROSS, "min=1; format=0.00");
    use_it(&mut b, BARS, "type=fixed; amount=2");
    let want = options(&b);
    assert_eq!((want.value.max, want.across.min), (Some(50.0), Some(1.0)));
    assert_eq!(options(&saved(&b)), want);

    let mut b = book();
    assert!(b.use_tool(SECONDARY, &told("max=9")).is_err());
    use_it(&mut b, PUT_ON, "series=2; on=yes");
    assert!(b.use_tool(PUT_ON, &told("series=1; on=yes")).is_err());
    use_it(&mut b, VALUE, "max=50");
    use_it(&mut b, SECONDARY, "max=99");
    let want = options(&b);
    assert_eq!(
        (want.value.max, want.secondary.max),
        (Some(50.0), Some(99.0))
    );
    assert_eq!(options(&saved(&b)), want);
}

#[test]
fn they_follow_their_chart() {
    let mut b = book();
    use_it(&mut b, VALUE, "max=50");
    use_it(
        &mut b,
        BARS,
        "type=custom; plus=D2:D4; minus=D2:D4; series=2",
    );
    let cells = |b: &Book, i: usize| match options(b).error_bars.get(&i).map(|e| &e.amount) {
        Some(ErrorAmount::Cells { plus, .. }) => plus.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(cells(&b, 1), "Sheet1!$D$2:$D$4");
    // Rows and columns put in before the amounts, and the sheet's name.
    b.pick(0, 0);
    use_it(&mut b, "home.insertRows", "rows=1:2");
    use_it(&mut b, "home.insertColumns", "cols=A:A");
    assert_eq!(cells(&b, 1), "Sheet1!$E$4:$E$6");
    b.act("sheet-name:My sales").unwrap();
    assert_eq!(cells(&b, 1), "'My sales'!$E$4:$E$6");
    b.act("undo").unwrap();
    assert_eq!(cells(&b, 1), "Sheet1!$E$4:$E$6");
    // A copy of the sheet looks at its own cells.
    use_it(&mut b, "sheet.move", "to=1; copy=yes");
    assert_eq!(cells(&b, 1), "'Sheet1 (2)'!$E$4:$E$6");
    assert_eq!(options(&b).value.max, Some(50.0));
    let find = |b: &Book, name: &str| b.tabs().iter().position(|t| t.name == name).unwrap();
    let first = find(&b, "Sheet1");
    b.go_to(first);
    assert_eq!(cells(&b, 1), "Sheet1!$E$4:$E$6");
    // The first series goes; the second is now the first.
    use_it(&mut b, "chart.selectData", "removeSeries=1");
    assert_eq!(cells(&b, 0), "Sheet1!$E$4:$E$6");
    use_it(&mut b, "home.insertSheet", "name=Two");
    let first = find(&b, "Sheet1");
    b.go_to(first);
    use_it(&mut b, "chart.move", "sheet=Two");
    assert!(b.sheet().chart_options.is_empty());
    let two = find(&b, "Two");
    b.go_to(two);
    assert_eq!(cells(&b, 0), "Sheet1!$E$4:$E$6");
    use_it(&mut b, "chart.delete", "");
    assert!(b.sheet().chart_options.is_empty());
}

#[test]
fn a_protected_sheet_keeps_them() {
    let mut b = book();
    b.use_tool("review.protectSheet", &[]).unwrap();
    assert_eq!(b.tool_off(BARS), Some(LOCKED.into()));
    assert!(b.use_tool(VALUE, &told("min=1")).is_err());
}

/// A part as Excel writes it, with what we do not know in it.
#[test]
fn only_what_changed_is_touched_in_an_excel_part() {
    let xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:ser><c:idx val="0"/><c:order val="0"/><c:errBars><c:errBarType val="both"/><c:errValType val="cust"/><c:noEndCap val="0"/><c:plus><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2.5</c:v></c:pt></c:numLit></c:plus><c:minus><c:numRef><c:f>'A b'!$D$1</c:f></c:numRef></c:minus></c:errBars><c:val/></c:ser><c:axId val="7"/><c:axId val="8"/></c:barChart><c:catAx><c:axId val="7"/></c:catAx><c:valAx><c:axId val="8"/><c:scaling><c:logBase val="10"/><c:orientation val="maxMin"/><c:max val="100"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="7"/><c:crossBetween val="between"/><c:minorUnit val="3"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
    let mut o = read_options(xml);
    assert_eq!(o.value.max, Some(100.0));
    let amount = &o.error_bars[&0].amount;
    let want = ErrorAmount::Cells {
        plus: "{1,2.5}".into(),
        minus: "'A b'!$D$1".into(),
    };
    assert_eq!(*amount, want);
    assert_eq!(with_options(xml, &o), None);
    o.value = AxisOptions {
        min: Some(-2.0),
        max: None,
        major: Some(9.0),
        format: Some("0%".into()),
    };
    let made = with_options(xml, &o).unwrap();
    assert!(made.contains(r#"<c:scaling><c:logBase val="10"/><c:orientation val="maxMin"/><c:min val="-2"/></c:scaling>"#), "{made}");
    assert!(
        made.contains(
            r#"<c:majorGridlines/><c:numFmt formatCode="0%" sourceLinked="0"/><c:crossAx"#
        ),
        "{made}"
    );
    assert!(
        made.contains(
            r#"<c:crossBetween val="between"/><c:majorUnit val="9"/><c:minorUnit val="3"/>"#
        ),
        "{made}"
    );
    assert_eq!(read_options(&made), o);
    // The same through every kind of amount.
    for amount in [
        json!({"Fixed": 0.5}),
        json!({"Percent": 5.0}),
        json!("StandardError"),
        json!({"Cells": {"plus": "{1,2}", "minus": ""}}),
    ] {
        let amount: ErrorAmount = serde_json::from_value(amount).unwrap();
        let bars = ErrorBars {
            side: ErrorSide::Minus,
            amount,
            cap: false,
        };
        o.error_bars.insert(0, bars);
        let made = with_options(xml, &o).unwrap();
        assert_eq!(made.matches("<c:errBars>").count(), 1);
        let back = read_options(&made).error_bars[&0].clone();
        assert_eq!(back.amount, o.error_bars[&0].amount);
    }
}

/// How many dots of a colour the chart's picture has.
fn dots(b: &mut Book, color: [u8; 3]) -> usize {
    let id = b.objects().first().unwrap().id;
    let p = b.draw_object(id, 2.0).unwrap();
    let is = |c: &&[u8]| (0..3).all(|i| c[i].abs_diff(color[i]) < 12);
    p.rgba.chunks_exact(4).filter(is).count()
}

#[test]
fn they_are_drawn() {
    let mut b = book();
    use_it(&mut b, "chart.formatSelection", "series=1; color=FF0000");
    let (red, ink) = (dots(&mut b, [255, 0, 0]), dots(&mut b, [0x59; 3]));
    // Twice the room above: the columns are half as tall, or cut at the top.
    use_it(&mut b, VALUE, "max=70");
    let low = dots(&mut b, [255, 0, 0]);
    assert!(low * 10 < red * 6 && low * 10 > red * 4, "{low} of {red}");
    use_it(&mut b, VALUE, "max=10");
    let cut = dots(&mut b, [255, 0, 0]);
    assert!(cut > red, "{cut} of {red}");
    use_it(&mut b, VALUE, "max=");
    use_it(&mut b, BARS, "type=fixed; amount=5");
    assert!(dots(&mut b, [0x59; 3]) > ink + 200);
}
