//! Queries on a sheet: brought in, changed, refreshed, saved.

use super::Book;

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hc-query-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, data).unwrap();
        path.to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn told(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn block(b: &Book) -> Vec<String> {
    let t = &b.sheet().tables[0].range;
    (t.start.row..=t.end.row)
        .map(|r| {
            let row: Vec<String> = (t.start.col..=t.end.col).map(|c| b.shown(r, c)).collect();
            row.join("|")
        })
        .collect()
}

const SALES: &str =
    "City,Date,Amount\nالقاهرة,03/04/2026,10.5\nCairo,25/12/2025,20\nGiza,01/01/2026,4\n";

fn sales(dir: &Dir) -> Book {
    let path = dir.write("Sales 2026.csv", SALES);
    let mut b = Book::blank(false);
    let said = b
        .use_tool("query.fromFile", &told(&[("path", &path)]))
        .unwrap();
    assert_eq!(said, "Sales 2026: 3 rows");
    b
}

fn again(b: &Book) -> Book {
    Book::open("a.xlsx", &b.to_bytes("a.xlsx").unwrap(), None).unwrap()
}

#[test]
fn a_file_becomes_a_table_with_steps() {
    let dir = Dir::new("table");
    let mut b = sales(&dir);
    assert_eq!(b.tabs().len(), 2);
    assert_eq!(
        block(&b),
        [
            "City|Date|Amount",
            "القاهرة|3 Apr 2026|10.5",
            "Cairo|25 Dec 2025|20",
            "Giza|1 Jan 2026|4",
        ]
    );
    let q = b.query_here().unwrap();
    assert_eq!(q.steps, ["Source", "Promoted Headers", "Changed Type"]);
    assert_eq!(q.table, Some(("Sales 2026".into(), "A1:C4".into())));
    assert!(b.passing_tabs().contains(&"Query"));
    b.act("undo").unwrap();
    assert_eq!(b.tabs().len(), 1);
    assert!(b.queries().is_empty());
}

#[test]
fn each_tool_changes_the_table_and_undo_takes_it_back() {
    let dir = Dir::new("tools");
    let mut b = sales(&dir);
    let whole = block(&b);
    let mut try_one = |id: &str, given: &[(&str, &str)], after: &[&str]| {
        b.use_tool(id, &told(given))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(block(&b), after, "{id}");
        b.act("undo").unwrap();
        assert_eq!(block(&b), whole, "undo of {id}");
    };
    try_one(
        "query.filterRows",
        &[
            ("column", "Amount"),
            ("condition", "greaterThan"),
            ("value", "١٠"),
        ],
        &[
            "City|Date|Amount",
            "القاهرة|3 Apr 2026|10.5",
            "Cairo|25 Dec 2025|20",
        ],
    );
    try_one(
        "query.filterRows",
        &[
            ("column", "Date"),
            ("condition", "atMost"),
            ("value", "1/1/2026"),
        ],
        &[
            "City|Date|Amount",
            "Cairo|25 Dec 2025|20",
            "Giza|1 Jan 2026|4",
        ],
    );
    try_one(
        "query.sortRows",
        &[("column", "Amount"), ("order", "descending")],
        &[
            "City|Date|Amount",
            "Cairo|25 Dec 2025|20",
            "القاهرة|3 Apr 2026|10.5",
            "Giza|1 Jan 2026|4",
        ],
    );
    try_one(
        "query.removeColumns",
        &[("column", "City, Date")],
        &["Amount", "10.5", "20", "4"],
    );
    try_one(
        "query.renameColumn",
        &[("column", "City"), ("name", "المدينة")],
        &[
            "المدينة|Date|Amount",
            "القاهرة|3 Apr 2026|10.5",
            "Cairo|25 Dec 2025|20",
            "Giza|1 Jan 2026|4",
        ],
    );
    try_one(
        "query.replaceValues",
        &[("column", "City"), ("old", "Giza"), ("new", "الجيزة")],
        &[
            "City|Date|Amount",
            "القاهرة|3 Apr 2026|10.5",
            "Cairo|25 Dec 2025|20",
            "الجيزة|1 Jan 2026|4",
        ],
    );
    try_one(
        "query.splitColumn",
        &[("column", "City"), ("at", "i")],
        &[
            "City.1|City.2|Date|Amount",
            "القاهرة||3 Apr 2026|10.5",
            "Ca|ro|25 Dec 2025|20",
            "G|za|1 Jan 2026|4",
        ],
    );
    try_one(
        "query.groupBy",
        &[("column", "City"), ("total", "sum"), ("of", "Amount")],
        &["City|Sum of Amount", "القاهرة|10.5", "Cairo|20", "Giza|4"],
    );
    try_one(
        "query.type",
        &[("column", "Amount"), ("type", "currency")],
        &[
            "City|Date|Amount",
            "القاهرة|3 Apr 2026|10.50",
            "Cairo|25 Dec 2025|20.00",
            "Giza|1 Jan 2026|4.00",
        ],
    );
    try_one(
        "query.removeDuplicates",
        &[],
        &whole.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    try_one(
        "query.removeStep",
        &[("step", "Changed Type")],
        &[
            "City|Date|Amount",
            "القاهرة|03/04/2026|10.5",
            "Cairo|25/12/2025|20",
            "Giza|01/01/2026|4",
        ],
    );
    try_one(
        "query.headers",
        &[],
        &[
            "القاهرة|03/04/2026|10.5",
            "Cairo|25 Dec 2025|20",
            "Giza|1 Jan 2026|4",
        ],
    );
}

#[test]
fn refresh_keeps_what_the_person_added() {
    let dir = Dir::new("refresh");
    let mut b = sales(&dir);
    // A formula and a note beside the table, which it takes in, and a sum
    // elsewhere.
    b.pick(0, 3);
    b.enter("Twice").unwrap();
    b.pick(1, 3);
    b.enter("=C2*2").unwrap();
    b.pick(1, 3);
    b.pick_area(super::Area {
        top: 1,
        left: 3,
        bottom: 3,
        right: 3,
    });
    b.run("edit.fillDown", serde_json::json!({})).unwrap();
    b.pick(0, 4);
    b.enter("Seen").unwrap();
    b.pick(3, 4);
    b.enter("yes").unwrap();
    b.pick(0, 7);
    b.enter("=SUM(C2:C4)").unwrap();
    assert_eq!(b.sheet().tables[0].range.a1(), "A1:E4");
    dir.write(
        "Sales 2026.csv",
        format!("{SALES}Luxor,02/01/2026,100\nAswan,03/01/2026,1\n"),
    );
    b.pick(1, 0);
    assert_eq!(
        b.use_tool("query.refresh", &[]).unwrap(),
        "Sales 2026: 5 rows"
    );
    assert_eq!(
        block(&b),
        [
            "City|Date|Amount|Twice|Seen",
            "القاهرة|3 Apr 2026|10.5|21|",
            "Cairo|25 Dec 2025|20|40|",
            "Giza|1 Jan 2026|4|8|yes",
            "Luxor|2 Jan 2026|100|200|",
            "Aswan|3 Jan 2026|1|2|",
        ]
    );
    assert_eq!(b.shown(0, 7), "135.5");
    // Fewer rows, a column gone and a new one.
    dir.write("Sales 2026.csv", "City,Amount,Who\nCairo,7,Mona\n");
    let e = b.use_tool("query.refresh", &[]).unwrap_err().to_string();
    assert!(e.contains("Changed Type") && e.contains("Date"), "{e}");
    b.use_tool("query.removeStep", &told(&[("step", "Changed Type")]))
        .unwrap();
    assert_eq!(
        block(&b),
        ["City|Amount|Who|Twice|Seen", "Cairo|7|Mona|14|"]
    );
    let mut b = again(&b);
    assert_eq!(
        block(&b),
        ["City|Amount|Who|Twice|Seen", "Cairo|7|Mona|14|"]
    );
    dir.write(
        "Sales 2026.csv",
        "City,Amount,Who\nCairo,8,Mona\nGiza,9,Ali\n",
    );
    b.go_to(1);
    let files = b.files_to_ask("query.refresh");
    assert_eq!(files.len(), 1);
    assert!(
        b.use_tool("query.refresh", &[])
            .unwrap_err()
            .to_string()
            .contains("not picked")
    );
    b.allow_files(&files);
    assert!(b.files_to_ask("data.refreshAll").is_empty());
    b.use_tool("data.refreshAll", &[]).unwrap();
    assert_eq!(block(&b)[1..], ["Cairo|8|Mona|16|", "Giza|9|Ali|18|"]);
}

#[test]
fn a_query_goes_on_with_another_file() {
    let dir = Dir::new("other");
    let mut b = sales(&dir);
    b.use_tool(
        "query.sortRows",
        &told(&[("column", "City"), ("order", "ascending")]),
    )
    .unwrap();
    let path = dir.write(
        "next.csv",
        "City,Date,Amount\nTanta,5/6/2026,x\nSuez,4/6/2026,-3\n",
    );
    let said = b
        .use_tool("query.changeSource", &told(&[("path", &path)]))
        .unwrap();
    assert_eq!(
        said,
        "Sales 2026: 2 rows. 1 values could not be read and are empty"
    );
    assert_eq!(block(&b)[1..], ["Suez|4 Jun 2026|-3", "Tanta|5 Jun 2026|"]);
    assert_eq!(b.query_here().unwrap().files, [path]);
}

#[test]
fn an_excel_file_is_a_source() {
    let dir = Dir::new("excel");
    let mut other = Book::blank(true);
    for (r, row) in [
        ["الاسم", "التاريخ"],
        ["منى", "3/4/2026"],
        ["علي", "4/4/2026"],
    ]
    .iter()
    .enumerate()
    {
        for (c, text) in row.iter().enumerate() {
            other.pick(r as u32, c as u32);
            other.enter(text).unwrap();
        }
    }
    let path = dir.write("ناس.xlsx", other.to_bytes("a.xlsx").unwrap());
    let mut b = Book::blank(false);
    b.use_tool("query.fromFile", &told(&[("path", &path), ("name", "ناس")]))
        .unwrap();
    assert_eq!(
        block(&b),
        ["الاسم|التاريخ", "منى|3 Apr 2026", "علي|4 Apr 2026"]
    );
    assert!(b.view().rtl);
    let e = b.use_tool("query.fromFile", &told(&[("path", &path), ("part", "x")]));
    assert!(e.unwrap_err().to_string().contains("ورقة1"));
    // A second one, and only it is taken away.
    b.use_tool("query.fromFile", &told(&[("path", &path)]))
        .unwrap();
    assert_eq!(b.queries().len(), 2);
    b.use_tool("query.rename", &told(&[("name", "People, all")]))
        .unwrap();
    let mut b = again(&b);
    assert_eq!(b.queries()[1].name, "People, all");
    assert!(b.queries()[1].table.is_some());
    b.pick_query("People, all").unwrap();
    b.use_tool("query.delete", &[]).unwrap();
    assert_eq!(b.queries().len(), 1);
    b.pick_query("ناس").unwrap();
    b.use_tool("query.delete", &[]).unwrap();
    assert!(b.queries().is_empty());
    let b = again(&b);
    assert!(
        b.wb()
            .sheets
            .iter()
            .all(|s| s.tables.iter().all(|t| t.query_table.is_none()))
    );
}

#[test]
fn files_of_other_computers_are_not_read() {
    let mut b = Book::blank(false);
    for path in ["\\\\server\\share\\a.csv", "//server/a.csv"] {
        assert!(
            b.use_tool("query.fromFile", &told(&[("path", path)]))
                .is_err()
        );
    }
    let dir = Dir::new("far");
    let mut b2 = sales(&dir);
    b2.allow_files(&["\\\\server\\a.csv".into()]);
    let e = b2.do_query(
        "let Source = Csv.Document(File.Contents(\"\\\\server\\a.csv\")) in Source",
        None,
        crate::query::run::Ways::British,
    );
    assert!(
        e.unwrap_err()
            .to_string()
            .contains("only files on this device")
    );
    // A protected sheet stays as it is.
    b2.run("review.protectSheet", serde_json::json!({}))
        .unwrap();
    assert!(b2.use_tool("query.refresh", &[]).is_err());
}
