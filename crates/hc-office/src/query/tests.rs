use super::mashup::Mashup;
use super::run::{Cell, Holds, Table, Ways, run};
use super::steps;

const DATA: &str = "City,Date,Amount,Note\r\nالقاهرة,03/04/2026,10.5,a-b\r\nCairo,25/12/2025,\"1,200\",c\r\nالقاهرة,01/01/2026,4,\r\nCairo,25/12/2025,\"1,200\",c\r\n";

const HEAD: &str = "let\r\n    Source = Csv.Document(File.Contents(\"C:\\a.csv\"),[Delimiter=\",\", Columns=4, Encoding=65001, QuoteStyle=QuoteStyle.Csv]),\r\n    #\"Promoted Headers\" = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),\r\n    #\"Changed Type\" = Table.TransformColumnTypes(#\"Promoted Headers\",{{\"City\", type text}, {\"Date\", type date}, {\"Amount\", type number}, {\"Note\", type text}}, \"en-GB\")\r\nin\r\n    #\"Changed Type\"";

fn given(body: &str) -> Table {
    let read = |path: &str| {
        assert_eq!(path, "C:\\a.csv");
        Ok(DATA.as_bytes().to_vec())
    };
    run(body, None, Ways::British, &read).unwrap()
}

fn shown(t: &Table) -> Vec<String> {
    let cell = |c: &Cell| match c {
        Cell::Null => "-".to_string(),
        Cell::Bool(b) => b.to_string(),
        Cell::Number(n) => n.to_string(),
        Cell::Text(t) => t.to_string(),
        Cell::Date(n) | Cell::DateTime(n) | Cell::Time(n) => format!("@{n}"),
        Cell::Error => "!".into(),
    };
    let mut out = vec![t.names.join("|")];
    out.extend((t.rows.iter()).map(|r| r.iter().map(cell).collect::<Vec<_>>().join("|")));
    out
}

fn after(step: &steps::New) -> Vec<String> {
    shown(&given(&steps::add(HEAD, step).unwrap()))
}

#[test]
fn a_csv_file_is_read_with_its_types() {
    let t = given(HEAD);
    assert_eq!(
        t.holds,
        [Holds::Text, Holds::Date, Holds::Number, Holds::Text]
    );
    assert_eq!(
        shown(&t),
        [
            "City|Date|Amount|Note",
            "القاهرة|@46115|10.5|a-b",
            "Cairo|@46016|1200|c",
            "القاهرة|@46023|4|",
            "Cairo|@46016|1200|c",
        ]
    );
}

#[test]
fn every_step_does_what_it_does_in_excel() {
    let text = |t: &str| Cell::Text(t.into());
    let city = "City".to_string();
    assert_eq!(
        after(&steps::filter("City", "equals", &text("القاهرة")))[1..],
        ["القاهرة|@46115|10.5|a-b", "القاهرة|@46023|4|"]
    );
    assert_eq!(
        after(&steps::filter("Date", "atLeast", &Cell::Date(46023.0))).len(),
        3
    );
    assert_eq!(
        after(&steps::filter("Note", "isEmpty", &Cell::Null))[1..],
        ["القاهرة|@46023|4|"]
    );
    assert_eq!(
        after(&steps::filter("Note", "contains", &text("-"))).len(),
        2
    );
    let sorted = after(&steps::sort("Amount", false));
    assert!(
        sorted[1].contains("|4|") && sorted[2].contains("|10.5|"),
        "{sorted:?}"
    );
    assert!(after(&steps::sort("Amount", true))[1].contains("|1200|"));
    let distinct = ("Removed Duplicates", "Table.Distinct({})".to_string());
    assert_eq!(after(&distinct).len(), 4);
    let one = (
        "Removed Duplicates",
        "Table.Distinct({}, {\"City\"})".to_string(),
    );
    assert_eq!(after(&one).len(), 3);
    let gone = (
        "Removed Columns",
        "Table.RemoveColumns({},{\"Date\", \"Note\"})".to_string(),
    );
    assert_eq!(after(&gone)[..2], ["City|Amount", "القاهرة|10.5"]);
    let named = (
        "Renamed Columns",
        "Table.RenameColumns({},{{\"City\", \"المدينة\"}})".to_string(),
    );
    assert_eq!(after(&named)[0], "المدينة|Date|Amount|Note");
    let part = steps::replace(
        std::slice::from_ref(&city),
        &text("air"),
        &text("AIR"),
        false,
    );
    assert!(after(&part)[2].starts_with("CAIRo|"));
    let whole = steps::replace(std::slice::from_ref(&city), &text("air"), &text("x"), true);
    assert!(after(&whole)[2].starts_with("Cairo|"));
    let number = steps::replace(
        &["Amount".into()],
        &Cell::Number(4.0),
        &Cell::Number(-5.0),
        true,
    );
    assert!(after(&number)[3].contains("|-5|"));
    let split = steps::split("Note", "-", &["Note.1".into(), "Note.2".into()]);
    assert_eq!(
        after(&split)[..3],
        [
            "City|Date|Amount|Note.1|Note.2",
            "القاهرة|@46115|10.5|a|b",
            "Cairo|@46016|1200|c|-",
        ]
    );
    let by = std::slice::from_ref(&city);
    let amount = Some(("Amount", Holds::Number));
    let total = |t: &str| after(&steps::group(by, "T", t, amount));
    assert_eq!(total("sum"), ["City|T", "القاهرة|14.5", "Cairo|2400"]);
    assert_eq!(total("count"), ["City|T", "القاهرة|2", "Cairo|2"]);
    assert_eq!(total("average")[1], "القاهرة|7.25");
    assert_eq!(total("min")[1], "القاهرة|4");
    assert_eq!(total("max")[2], "Cairo|1200");
    let typed = steps::types(&[("Note".into(), Holds::Whole)], Some("en-GB"));
    assert_eq!(
        after(&typed)[1..4],
        [
            "القاهرة|@46115|10.5|!",
            "Cairo|@46016|1200|!",
            "القاهرة|@46023|4|-",
        ]
    );
}

#[test]
fn steps_are_added_and_taken_out() {
    let sort = steps::sort("Amount", true);
    let two = steps::add(&steps::add(HEAD, &sort).unwrap(), &sort).unwrap();
    assert_eq!(
        steps::names(&two),
        [
            "Source",
            "Promoted Headers",
            "Changed Type",
            "Sorted Rows",
            "Sorted Rows1"
        ]
    );
    let one = steps::remove(&two, "Sorted Rows").unwrap();
    assert_eq!(steps::names(&one).last().unwrap(), "Sorted Rows1");
    given(&one);
    assert_eq!(steps::remove(&one, "Sorted Rows1").unwrap(), HEAD);
    assert!(steps::remove(HEAD, "Source").is_err());
}

#[test]
fn what_is_not_known_names_its_step() {
    let web = "let Source = Csv.Document(Web.Contents(\"https://a.example/b\")), A = Table.Distinct(Source) in A";
    let read = |_: &str| -> Result<Vec<u8>, String> { panic!("nothing is read") };
    let stop = run(web, None, Ways::British, &read).unwrap_err();
    assert_eq!(stop.step.as_deref(), Some("Source"));
    let circle = "let A = B, B = A in A";
    assert!(run(circle, None, Ways::British, &read).is_err());
}

#[test]
fn the_part_of_the_workbook_comes_back_the_same() {
    let mut m = Mashup::new("en-GB");
    m.set_section(&format!(
        "section Section1;\r\n\r\nshared #\"مبيعات 1\" = {HEAD};"
    ));
    let steps = steps::names(HEAD);
    m.tell("مبيعات 1", &steps, &[("FillCount", Some("l4".into()))]);
    m.tell("مبيعات 1", &steps, &[("FillCount", Some("l5".into()))]);
    assert_eq!(m.about.matches("FillCount").count(), 1);
    assert_eq!(m.about.matches("<Item>").count(), 5);
    let back = Mashup::read(&m.write().unwrap()).unwrap();
    assert_eq!(back, m);
    assert_eq!(back.language(), "en-GB");
    m.rename("مبيعات 1", "Sales");
    assert!(m.about.contains("Section1/Sales/Changed%20Type"));
    m.forget("Sales");
    assert_eq!(m.about.matches("<Item>").count(), 1);
}
