use super::*;

fn no_cells(_: &str) -> Option<Vec<Point>> {
    None
}

#[test]
fn steps_are_tidy() {
    assert_eq!(nice_step(100.0, 5.0), 20.0);
    assert_eq!(nice_step(7.0, 5.0), 2.0);
    assert!((nice_step(0.9, 5.0) - 0.2).abs() < 1e-9);
    assert_eq!(value_axis(3.0, 97.0, (None, None), 5.0), (0.0, 100.0, 20.0));
    assert_eq!(
        value_axis(-12.0, 30.0, (None, None), 5.0),
        (-20.0, 30.0, 10.0)
    );
    assert_eq!(tick_text(25000.0, 5000.0, false), "25,000");
    assert_eq!(tick_text(0.5, 0.25, true), "50%");
}

const CHARTS: &[u8] = include_bytes!("../../tests/data/charts.xlsx");
const LAB: &[u8] = include_bytes!("../../tests/data/lab.xlsx");

use crate::sheet::Workbook;

#[test]
fn every_kind_in_the_workbook_is_read() {
    let wb = Workbook::open(CHARTS, "charts.xlsx").unwrap();
    let charts = wb.charts(0);
    let kinds: Vec<(Kind, Grouping, usize)> = charts
        .iter()
        .map(|(c, _)| (c.series[0].kind, c.series[0].grouping, c.series.len()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (Kind::Column, Grouping::Clustered, 2),
            (Kind::Bar, Grouping::Stacked, 2),
            (Kind::Line, Grouping::Clustered, 2),
            (Kind::Area, Grouping::Percent, 2),
            (Kind::Pie, Grouping::Clustered, 1),
            (Kind::Doughnut, Grouping::Clustered, 1),
            (Kind::Scatter, Grouping::Clustered, 1),
        ]
    );
    let (column, place) = &charts[0];
    assert_eq!(column.title.as_deref(), Some("Column clustered"));
    assert_eq!(column.series[0].name, "Glucose");
    assert_eq!(column.series[1].cats, ["Jan", "Feb", "Mar", "Apr", "May"]);
    assert_eq!(column.series[1].vals[1], Some(5.0));
    assert_eq!(place.from.0, 5, "anchored at column F");
    let pie = &charts[4].0;
    assert_eq!(pie.title.as_deref(), Some("توزيع الجلوكوز"));
    assert!(pie.show_percent);
    let scatter = &charts[6].0.series[0];
    assert_eq!(scatter.xs[0], Some(5.1));
    assert!(!scatter.line && scatter.markers);
    // Each is drawn inside its box.
    for (c, place) in &charts {
        let r = wb.chart_rect(0, place);
        let items = c.draw(r);
        assert!(items.len() > 10, "{c:?}");
        for i in &items {
            if let Item::Shape { points, .. } = i {
                for p in points {
                    assert!(
                        p[0] >= r[0] - 0.5 && p[0] <= r[0] + r[2] + 0.5,
                        "{p:?} {r:?}"
                    );
                    assert!(
                        p[1] >= r[1] - 0.5 && p[1] <= r[1] + r[3] + 0.5,
                        "{p:?} {r:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn charts_follow_the_cells() {
    let mut wb = Workbook::open(LAB, "lab.xlsx").unwrap();
    let before = wb.charts(0)[0].0.series[0].vals.clone();
    assert_eq!(before.len(), 4);
    wb.set(0, 1, 1, "99").unwrap();
    let after = &wb.charts(0)[0].0;
    assert_eq!(after.series[0].vals[0], Some(99.0));
    // Inserting a row above moves the chart's references with the cells.
    wb.insert_rows(0, 0, 1).unwrap();
    let moved = &wb.charts(0)[0].0;
    assert_eq!(moved.series[0].vals[0], Some(99.0));
    assert_eq!(moved.series[0].vals[1..], before[1..]);
}

#[test]
fn cached_values_are_used_without_cells() {
    let xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Na</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:lineChart><c:grouping val="standard"/><c:ser><c:tx><c:v>mmol</c:v></c:tx><c:spPr><a:ln><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></c:spPr><c:cat><c:strRef><c:f>X!$A$1:$A$3</c:f><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>a</c:v></c:pt><c:pt idx="2"><c:v>c</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>X!$B$1:$B$3</c:f><c:numCache><c:ptCount val="3"/><c:pt idx="0"><c:v>1.5</c:v></c:pt><c:pt idx="2"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:marker val="1"/></c:lineChart><c:radarChart/></c:plotArea><c:legend><c:legendPos val="b"/></c:legend></c:chart></c:chartSpace>"#;
    let c = parse(xml, &no_cells).unwrap();
    assert_eq!(c.title.as_deref(), Some("Na"));
    assert_eq!(c.legend, Some(Legend::Bottom));
    let s = &c.series[0];
    assert_eq!(s.name, "mmol");
    assert_eq!(s.cats, ["a", "", "c"]);
    assert_eq!(s.vals, [Some(1.5), None, Some(3.0)]);
    assert_eq!(s.color, Some([255, 0, 0]));
    assert!(s.markers && s.line);
    // A kind not drawn here is named, and the rest still drawn.
    assert_eq!(c.unsupported.as_deref(), Some("Radar chart"));
    assert!(c.draw([0.0, 0.0, 300.0, 200.0]).len() > 5);
    let radar_only = parse(
        r#"<chartSpace xmlns="http://schemas.openxmlformats.org/drawingml/2006/chart"><chart><plotArea><radarChart/></plotArea></chart></chartSpace>"#,
        &no_cells,
    )
    .unwrap();
    assert!(
        radar_only
            .draw([0.0, 0.0, 300.0, 200.0])
            .iter()
            .any(|i| matches!(i, Item::Placeholder { label, .. } if label == "Radar chart"))
    );
}

#[test]
fn workbook_pdfs_carry_their_charts() {
    let wb = Workbook::open(CHARTS, "charts.xlsx").unwrap();
    let doc = crate::convert::workbook_to_pdf(&wb).unwrap();
    // The cells on one page, then seven charts.
    assert_eq!(doc.page_count(), 8);
    let text = doc.page_text(5).unwrap();
    assert!(text.contains("Glucose"), "{text}");
}
