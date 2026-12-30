//! Tables made and changed on a page with the real calculation.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::page::{Page, SheetEdit, SheetsEdit};
use sheet_live::{Files, Session, Wire, wire};
use sheet_model::CellPos;
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use yrs::{Doc, ReadTxn, StateVector, Transact};

const SHEET: &str = "# sheet: Plan
A1 \"Van\"
B1 2027
C1 \"Load [kg]\"
A2 \"Oak\"
B2 5
C2 400  fmt:integer
A3 \"Elm\"
B3 8
C3 350  fmt:integer
A5 \"Notes\"
F1 =SUM(C2:C3)
";

fn page(parts: Value) -> Page {
    let Value::Object(book) = json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
        "names": [{"name": "Most", "ref": "=MAX(Plan!$B$2:$B$3)"}]})
    else {
        unreachable!()
    };
    let Value::Object(parts) = parts else { unreachable!() };
    let files = Files {
        book,
        sheets: BTreeMap::from([("plan".to_string(), SheetCells::read(SHEET).0)]),
        parts: parts.into_iter().collect(),
    };
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let calc = Box::new(sheet_calc::Engine::new());
    let session = Session::new("t", SheetKit::neutral(), calc);
    let mut page =
        Page::new(session, Locale { year: 2026, day_first: false, decimal_comma: false }, 7);
    page.receive(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
    page
}

fn rect(a1: &str) -> Value {
    let (a, b) = a1.split_once(':').unwrap_or((a1, a1));
    let (a, b): (CellPos, CellPos) = (a.parse().unwrap(), b.parse().unwrap());
    json!({"top": a.row, "left": a.col, "bottom": b.row, "right": b.col})
}

fn apply(page: &mut Page, edit: Value) -> Result<(), String> {
    let edits: Vec<SheetEdit> = serde_json::from_value(json!([edit])).unwrap();
    page.apply("plan", edits).map_err(|refused| refused.0)
}

fn make(page: &mut Page, range: &str) -> Result<(), String> {
    apply(page, json!({"type": "table", "range": rect(range), "headers": true}))
}

fn change(page: &mut Page, to: Value) -> Result<(), String> {
    let mut edit = json!({"type": "retable", "table": "table1"});
    edit.as_object_mut().unwrap().extend(to.as_object().unwrap().clone());
    apply(page, edit)
}

fn set(page: &mut Page, a1: &str, input: &str) {
    let pos: CellPos = a1.parse().unwrap();
    let cells = json!([{"row": pos.row, "col": pos.col, "input": input}]);
    apply(page, json!({"type": "set", "cells": cells})).unwrap();
}

fn input(page: &Page, a1: &str) -> String {
    let pos: CellPos = a1.parse().unwrap();
    page.input("plan", serde_json::from_value(json!({"row": pos.row, "col": pos.col})).unwrap())
}

fn text(page: &mut Page, a1: &str) -> String {
    page.session().shown("plan", a1.parse().unwrap()).text
}

fn table(page: &mut Page) -> Value {
    page.session().files().parts.get("tables/table1.json").cloned().unwrap_or_default()
}

#[test]
fn cells_become_a_table_with_named_columns() {
    let mut page = page(json!({}));
    make(&mut page, "A1:C3").unwrap();
    assert_eq!(
        table(&mut page),
        json!({"version": 1, "name": "Table1", "ref": "Plan!A1:C3",
            "columns": ["Van", "2027", "Load [kg]"], "banded": true})
    );
    // The header is text from now on.
    set(&mut page, "F2", "=SUM(Table1[2027])+ISTEXT(B1)");
    assert_eq!(text(&mut page, "F2"), "14");

    let shown = &page.sheet("plan").unwrap()["tables"][0];
    assert_eq!((&shown["id"], &shown["name"]), (&json!("table1"), &json!("Table1")));
    assert_eq!(shown["range"], rect("A1:C3"));
    let views = page.views("plan", serde_json::from_value(rect("A1:D4")).unwrap());
    let parts: Vec<Value> = views.iter().map(|(row, _, view)| json!([row, view])).collect();
    let part = |row: u64| parts.iter().find(|p| p[0] == row).map(|p| p[1]["table"].clone());
    assert_eq!((part(1), part(2)), (Some(json!("header")), Some(json!("row"))));
    assert_eq!(part(3), Some(json!("band")));

    // Undo takes the header's change with it.
    page.undo();
    page.undo();
    assert_eq!((table(&mut page), input(&page, "B1")), (Value::Null, "2027".into()));
    set(&mut page, "F2", "=ISNUMBER(B1)");
    assert_eq!(text(&mut page, "F2"), "TRUE");
}

#[test]
fn cells_without_headers_get_some() {
    // There is room under the cells, so nothing beside them moves.
    let mut page = page(json!({}));
    let edit = |range: &str| json!({"type": "table", "range": rect(range), "headers": false});
    apply(&mut page, edit("A2:C3")).unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!A2:C4");
    assert_eq!((input(&page, "A2"), input(&page, "A3")), ("Column1".into(), "Oak".into()));
    assert_eq!((input(&page, "F1"), input(&page, "A5")), ("=SUM(C3:C4)".into(), "Notes".into()));

    // What reads the empty cells under them keeps reading empty ones.
    page.undo();
    set(&mut page, "E3", "=C4-C3");
    apply(&mut page, edit("A2:C3")).unwrap();
    assert_eq!((input(&page, "E4"), text(&mut page, "E4")), ("=C5-C4".into(), "-350".into()));
    page.undo();

    // Without room, a new row.
    set(&mut page, "B4", "9");
    apply(&mut page, edit("A2:C3")).unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!A2:C4");
    assert_eq!((input(&page, "B5"), input(&page, "A6")), ("9".into(), "Notes".into()));
}

#[test]
fn some_cells_cannot_be_a_table() {
    let merged = json!({"sheets/plan.json": {"version": 1, "merges": ["A5:B5"]}});
    let mut page = page(merged);
    assert!(make(&mut page, "A1:C5").unwrap_err().contains("merged"));
    make(&mut page, "A1:B3").unwrap();
    assert_eq!(
        make(&mut page, "B1:C3").unwrap_err(),
        "Some of these cells are in the table Table1."
    );
    // One row alone gets an empty one, where there is room.
    assert!(
        apply(&mut page, json!({"type": "table", "range": rect("C1"), "headers": true})).is_err()
    );
    make(&mut page, "F1:G1").unwrap();
    assert_eq!(page.sheet("plan").unwrap()["tables"][1]["range"], rect("F1:G2"));
}

#[test]
fn a_total_row_comes_and_goes() {
    let mut page = page(json!({}));
    make(&mut page, "A1:C3").unwrap();
    change(&mut page, json!({"totals": true})).unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!A1:C4");
    assert_eq!(table(&mut page)["totals"], true);
    assert_eq!(input(&page, "A4"), "Total");
    assert_eq!(input(&page, "C4"), "=SUBTOTAL(109,Table1[Load '[kg']])");
    assert_eq!(text(&mut page, "C4"), "750");
    assert_eq!(input(&page, "A5"), "Notes");

    // Another function comes from the cell's list.
    let at = serde_json::from_value(json!({"row": 4, "col": 2})).unwrap();
    let choices = page.choices("plan", at);
    let lowest = json!(choices.iter().find(|choice| choice.text == "Lowest").unwrap());
    set(&mut page, "B4", lowest["input"].as_str().unwrap());
    assert_eq!(text(&mut page, "B4"), "5");

    change(&mut page, json!({"totals": false, "banded": false})).unwrap();
    assert_eq!(
        (table(&mut page)["ref"].clone(), table(&mut page).get("totals")),
        (json!("Plan!A1:C3"), None)
    );
    assert_eq!((input(&page, "A4"), table(&mut page)["banded"].clone()), ("".into(), json!(false)));

    // What is under the table moves down when it is in the way.
    set(&mut page, "B4", "=B3");
    change(&mut page, json!({"totals": true})).unwrap();
    assert_eq!((input(&page, "B5"), input(&page, "A6")), ("=B3".into(), "Notes".into()));
    assert_eq!(text(&mut page, "C4"), "750");
}

#[test]
fn everything_follows_a_new_name() {
    let mut page = page(json!({
        "charts/load.json": {"version": 1, "type": "bar", "categories": "Table1[Van]",
            "series": [{"values": "Table1[2027]"}]},
        "pivots/vans.json": {"version": 1, "name": "Vans", "source": "Table1", "at": "Plan!J1",
            "rows": [{"column": "Van"}], "values": [{"as": "count"}]},
    }));
    make(&mut page, "A1:C3").unwrap();
    set(&mut page, "F2", "=SUM(Table1[2027])");
    assert!(change(&mut page, json!({"name": "B2"})).unwrap_err().contains("cannot be a name"));
    assert!(change(&mut page, json!({"name": "most"})).unwrap_err().contains("already"));
    assert!(change(&mut page, json!({"name": "Vans"})).unwrap_err().contains("already"));
    change(&mut page, json!({"name": " Fleet ", "totals": true})).unwrap();
    assert_eq!(
        (input(&page, "F2"), text(&mut page, "F2")),
        ("=SUM(Fleet[2027])".into(), "13".into())
    );
    assert_eq!(input(&page, "C4"), "=SUBTOTAL(109,Fleet[Load '[kg']])");
    let parts = &page.session().files().parts;
    assert_eq!(parts["tables/table1.json"]["name"], "Fleet");
    assert_eq!(parts["pivots/vans.json"]["source"], "Fleet");
    assert_eq!(parts["charts/load.json"]["series"][0]["values"], "Fleet[2027]");
    change(&mut page, json!({"name": "FLEET"})).unwrap();
    assert_eq!(table(&mut page)["name"], "FLEET");
}

#[test]
fn a_table_takes_in_more_cells_or_lets_some_go() {
    let mut page = page(json!({}));
    make(&mut page, "A1:B2").unwrap();
    change(&mut page, json!({"range": rect("A1:D3")})).unwrap();
    assert_eq!(table(&mut page)["columns"], json!(["Van", "2027", "Load [kg]", "Column1"]));
    assert_eq!(input(&page, "D1"), "Column1");
    change(&mut page, json!({"range": rect("B1:C2")})).unwrap();
    assert_eq!(table(&mut page)["columns"], json!(["2027", "Load [kg]"]));
    let refused = |page: &mut Page, to: &str| change(page, json!({"range": rect(to)})).unwrap_err();
    assert!(refused(&mut page, "B2:C3").contains("row 1"));
    assert!(refused(&mut page, "B1:C1").contains("under its headers"));
    change(&mut page, json!({"totals": true})).unwrap();
    assert!(refused(&mut page, "B1:C2").contains("total row"));
    // Both at once is no contradiction.
    change(&mut page, json!({"totals": false, "range": rect("B1:C3")})).unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!B1:C3");
}

#[test]
fn whole_columns_count_as_far_as_they_hold_something() {
    let mut page = page(json!({}));
    let whole = json!({"top": 1, "left": 2, "bottom": 1_048_576, "right": 3});
    let look = json!({"type": "look", "ranges": [whole], "style": {"bold": true}});
    apply(&mut page, look).unwrap();
    apply(&mut page, json!({"type": "table", "range": whole, "headers": true})).unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!B1:C3");
}

#[test]
fn cells_that_leave_a_table_still_read_it() {
    let mut page = page(json!({}));
    set(&mut page, "D1", "Twice");
    make(&mut page, "A1:D3").unwrap();
    set(&mut page, "D2", "=[@2027]*2");
    change(&mut page, json!({"range": rect("A1:C3")})).unwrap();
    assert_eq!(
        (input(&page, "D2"), text(&mut page, "D2")),
        ("=Table1[@2027]*2".into(), "10".into())
    );
}

#[test]
fn cells_stay_when_a_table_goes() {
    let mut page = page(json!({
        "charts/load.json": {"version": 1, "type": "bar", "categories": "Table1[Van]",
            "series": [{"values": "Table1[2027]"}]},
        "dashboards/plan.json": {"version": 1, "tiles": [
            {"id": "vans", "type": "table", "source": "Table1"}]},
    }));
    make(&mut page, "A1:C3").unwrap();
    set(&mut page, "D2", "=Table1[@2027]*2");
    change(&mut page, json!({"range": rect("A1:D3"), "totals": true})).unwrap();
    set(&mut page, "D3", "=[@2027]*2");
    set(&mut page, "F2", "=SUM(Table1[2027])+ROWS(Table1[Van])");
    let before = ["D2", "D3", "D4", "F2"].map(|at| text(&mut page, at));
    assert_eq!(before, ["10", "16", "26", "15"]);
    apply(&mut page, json!({"type": "untable", "table": "table1"})).unwrap();
    assert_eq!(table(&mut page), Value::Null);
    assert_eq!(["D2", "D3", "D4", "F2"].map(|at| text(&mut page, at)), before);
    assert_eq!(input(&page, "D3"), "=Plan!$B3*2");
    assert_eq!(input(&page, "F2"), "=SUM(Plan!$B$2:$B$3)+ROWS(Plan!$A$2:$A$3)");
    let parts = &page.session().files().parts;
    assert_eq!(parts["charts/load.json"]["series"][0]["values"], "Plan!$B$2:$B$3");
    assert_eq!(parts["dashboards/plan.json"]["tiles"][0]["source"], "Plan!A1:D3");
    page.undo();
    assert_eq!(input(&page, "D3"), "=[@2027]*2");
}

#[test]
fn each_row_reads_itself_when_a_table_goes() {
    let mut page = page(json!({"sheets/plan.json": {"version": 1, "conditional": [
        {"range": "F2:F3", "rule": "formula", "formula": "=Table1[@2027]>5", "style": "loud"}]}}));
    make(&mut page, "A1:C3").unwrap();
    // From the header row to under the table.
    let cells = json!([{"row": 1, "col": 5, "input": "=Table1[@2027]"}]);
    apply(&mut page, json!({"type": "set", "cells": cells})).unwrap();
    let cells: Vec<Value> =
        (2..=4).map(|row| json!({"row": row, "col": 5, "input": "=Table1[@2027]"})).collect();
    let fill = json!({"source": rect("E1"), "target": rect("E1:E4")});
    apply(&mut page, json!({"type": "set", "cells": cells, "fill": fill})).unwrap();
    let before = ["E1", "E2", "E3", "E4"].map(|at| text(&mut page, at));
    assert_eq!(before, ["2027", "5", "8", "0"]);
    apply(&mut page, json!({"type": "untable", "table": "table1"})).unwrap();
    assert_eq!(["E1", "E2", "E3", "E4"].map(|at| text(&mut page, at)), before);
    let rules = &page.session().files().parts["sheets/plan.json"]["conditional"];
    assert_eq!(rules[0]["formula"], "=Plan!$B2>5");
}

#[test]
fn a_table_that_a_pivot_reads_stays() {
    let mut page = page(json!({
        "pivots/vans.json": {"version": 1, "name": "Vans", "source": "Table1", "at": "Plan!J1",
            "rows": [{"column": "Van"}], "values": [{"as": "count"}]},
    }));
    make(&mut page, "A1:C3").unwrap();
    let refused = apply(&mut page, json!({"type": "untable", "table": "table1"})).unwrap_err();
    assert!(refused.contains("pivot Vans"), "{refused}");
}

/// A longer list, with a formula in each row, a total and something that reads it.
fn trips() -> Page {
    let mut page = page(json!({"sheets/plan.json": {"version": 1, "rows": [
        {"range": "12:14", "size": 40}, {"range": "20", "hidden": true}]}}));
    let rows = [
        ["Depot", "Trips", "Rate", "Cost"],
        ["North", "7", "2", "=B11*C11"],
        ["south", "3", "2.5", "=B12*C12"],
        ["", "5", "2", "=B13*C13"],
        ["North", "12", "3", "=B14*C14"],
        ["Harbour", "3", "4", "=B15*C15"],
    ];
    for (row, line) in (10..).zip(rows) {
        for (col, input) in ["A", "B", "C", "D"].iter().zip(line) {
            set(&mut page, &format!("{col}{row}"), input);
        }
    }
    make(&mut page, "A10:D15").unwrap();
    change(&mut page, json!({"totals": true})).unwrap();
    page
}

fn filter(page: &mut Page, column: &str, filter: Value) -> Result<(), String> {
    apply(page, json!({"type": "filter", "table": "table1", "column": column, "filter": filter}))
}

fn sort(page: &mut Page, column: &str, descending: bool) {
    let edit =
        json!({"type": "sort", "table": "table1", "column": column, "descending": descending});
    apply(page, edit).unwrap();
}

fn rows(page: &mut Page) -> Value {
    page.session().files().parts["sheets/plan.json"].get("rows").cloned().unwrap_or_default()
}

fn column(page: &mut Page, col: &str) -> Vec<String> {
    (11..=15).map(|row| text(page, &format!("{col}{row}"))).collect()
}

#[test]
fn rows_are_sorted_with_their_formulas() {
    let mut page = trips();
    let before = page.session().files().sheets["plan"].cells.len();
    sort(&mut page, "Trips", false);
    // Those that are the same keep their order.
    assert_eq!(column(&mut page, "A"), ["south", "Harbour", "", "North", "North"]);
    assert_eq!(column(&mut page, "D"), ["7.5", "12", "10", "14", "36"]);
    assert_eq!(input(&page, "D11"), "=B11*C11");
    assert_eq!(text(&mut page, "D16"), "79.5");
    // The formulas are one run.
    assert_eq!(page.session().files().sheets["plan"].cells.len(), before - 4);

    // Empty cells are last both ways.
    sort(&mut page, "Depot", false);
    assert_eq!(column(&mut page, "A"), ["Harbour", "North", "North", "south", ""]);
    sort(&mut page, "Depot", true);
    assert_eq!(column(&mut page, "A"), ["south", "North", "North", "Harbour", ""]);
    page.undo();
    assert_eq!(column(&mut page, "A"), ["Harbour", "North", "North", "south", ""]);
}

#[test]
fn a_filter_reaches_the_status_bar_and_the_charts() {
    let mut page = trips();
    let chart = json!({"version": 1, "type": "column", "categories": "Plan!A11:A15",
        "series": [{"name": "Trips", "values": "Plan!B11:B15"}]});
    let chart: sheet_model::files::Chart = serde_json::from_value(chart).unwrap();
    let drawn = |page: &mut Page| {
        let (data, problems) = sheet_live::chart::data(page.session(), &chart);
        assert_eq!(problems, [""; 0]);
        (data.categories.len(), data.series[0].values.len())
    };
    let ranges = [serde_json::from_value(rect("B11:B15")).unwrap()];
    assert_eq!(drawn(&mut page), (5, 5));
    assert_eq!(page.summary("plan", &ranges)["count"], 5);
    filter(&mut page, "Depot", json!({"op": "equal", "value": ["NORTH", ""]})).unwrap();
    assert_eq!(drawn(&mut page), (3, 3));
    assert_eq!(page.summary("plan", &ranges)["count"], 3);

    // Names from other rows, which no filter hides, stay with their values.
    for row in 31..=35 {
        set(&mut page, &format!("A{row}"), &format!("Row {}", row - 20));
    }
    let apart = json!({"version": 1, "type": "column", "categories": "Plan!A31:A35",
        "series": [{"values": "Plan!B11:B15"}]});
    let apart = serde_json::from_value(apart).unwrap();
    let (data, _) = sheet_live::chart::data(page.session(), &apart);
    let names: Vec<&str> = data.categories.iter().map(|one| one.text.as_str()).collect();
    assert_eq!(names, ["Row 11", "Row 13", "Row 14"]);
    assert_eq!(data.series[0].values.len(), 3);
    // A series in a row that is hidden takes nothing from the one beside it.
    let across = json!({"version": 1, "type": "column", "categories": "Plan!A10:B10",
        "series": [{"values": "Plan!A12:B12"}, {"values": "Plan!A13:B13"}]});
    let across = serde_json::from_value(across).unwrap();
    let (data, _) = sheet_live::chart::data(page.session(), &across);
    let lengths: Vec<usize> = data.series.iter().map(|one| one.values.len()).collect();
    assert_eq!((data.categories.len(), lengths), (2, vec![0, 2]));
}

#[test]
fn a_chart_turned_into_dots_and_back_draws_the_same() {
    let mut page = page(json!({
        "charts/vans.json": {"version": 1, "type": "column", "categories": "Plan!A2:A3",
            "place": {"sheet": "plan", "cell": "H1", "width": 300, "height": 200},
            "series": [
                {"name": {"ref": "Plan!C1"}, "values": "Plan!C2:C3"},
                {"name": {"ref": "Plan!B1"}, "values": "Plan!B2:B3", "color": "chart-3"}]},
    }));
    let chart = |page: &mut Page| page.session().files().parts["charts/vans.json"].clone();
    let first = chart(&mut page);
    let turn = |kind: &str| json!({"type": "rechart", "float": "vans", "to": {"kind": kind}});
    apply(&mut page, turn("scatter")).unwrap();
    let dots = chart(&mut page);
    assert_eq!(dots["series"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&dots["series"][0]["x"], &dots["categories"]),
        (&json!("Plan!C2:C3"), &json!("Plan!A2:A3"))
    );
    apply(&mut page, turn("column")).unwrap();
    assert_eq!(chart(&mut page), first);
}

#[test]
fn filters_hide_rows_and_leave_them_out_of_the_total() {
    let mut page = trips();
    filter(&mut page, "Depot", json!({"op": "equal", "value": ["NORTH", ""]})).unwrap();
    assert_eq!(
        rows(&mut page),
        json!([{"range": "12", "size": 40, "filtered": true}, {"range": "13:14", "size": 40},
            {"range": "15", "filtered": true}, {"range": "20", "hidden": true}])
    );
    assert_eq!(text(&mut page, "D16"), "60");
    let shown = page.sheet("plan").unwrap();
    assert_eq!(shown["rows"]["bands"][0], json!([12, 12, 0.0]));
    assert_eq!(shown["tables"][0]["filters"][0]["column"], "Depot");

    // Every filter has to let a row show.
    filter(&mut page, "Trips", json!({"op": "between", "value": 6, "to": 10})).unwrap();
    assert_eq!(text(&mut page, "D16"), "14");
    // Another order takes the rows that are hidden along.
    sort(&mut page, "Trips", true);
    assert_eq!(column(&mut page, "B"), ["12", "7", "5", "3", "3"]);
    assert_eq!(text(&mut page, "D16"), "14");
    set(&mut page, "B10", "Rides");
    assert_eq!(table(&mut page)["filters"][1]["column"], "Rides");
    filter(&mut page, "Rides", Value::Null).unwrap();
    assert_eq!(text(&mut page, "D16"), "60");
    let edit = json!({"type": "filter", "table": "table1"});
    apply(&mut page, edit).unwrap();
    assert_eq!(table(&mut page).get("filters"), None);
    assert_eq!(
        rows(&mut page),
        json!([{"range": "12:14", "size": 40}, {"range": "20", "hidden": true}])
    );

    assert!(filter(&mut page, "Rides", json!({"op": "greater", "value": [1, 2]})).is_err());
    assert!(filter(&mut page, "Gone", json!({"op": "greater", "value": 1})).is_err());
}

#[test]
fn the_rows_that_a_filter_hides_are_left_alone() {
    let mut page = trips();
    filter(&mut page, "Depot", json!({"op": "equal", "value": "North"})).unwrap();
    apply(&mut page, json!({"type": "clear", "ranges": [rect("B11:B15")]})).unwrap();
    assert_eq!(column(&mut page, "B"), ["", "3", "5", "", "3"]);
    let look = json!({"type": "look", "ranges": [rect("B11:B15")], "role": "input"});
    apply(&mut page, look).unwrap();
    let role = |page: &mut Page, at: &str| {
        page.session().cells("plan").get(&at.parse().unwrap()).and_then(|line| line.role)
    };
    assert!(role(&mut page, "B11").is_some() && role(&mut page, "B12").is_none());
    let cells: Vec<Value> =
        (12..=14).map(|row| json!({"row": row, "col": 3, "input": "9"})).collect();
    let fill = json!({"source": rect("C11"), "target": rect("C11:C14")});
    apply(&mut page, json!({"type": "set", "cells": cells, "fill": fill})).unwrap();
    assert_eq!(column(&mut page, "C"), ["2", "2.5", "2", "9", "4"]);
    apply(&mut page, json!({"type": "remove", "axis": "row", "from": 11, "to": 14})).unwrap();
    assert_eq!(text(&mut page, "A11"), "south");
    assert_eq!(table(&mut page)["ref"], "Plan!A10:D14");

    // The rows come back when the table goes.
    apply(&mut page, json!({"type": "untable", "table": "table1"})).unwrap();
    assert!(!rows(&mut page).to_string().contains("filtered"));
}

#[test]
fn a_column_lists_its_values() {
    let mut page = trips();
    let values = |page: &Page, column: &str| {
        let answer = page.column("plan", "table1", column, "").unwrap();
        let all = answer["values"].as_array().unwrap().clone();
        let words = |v: &Value| {
            format!("{}{}", v["text"].as_str().unwrap(), if v["on"] == true { "" } else { " off" })
        };
        (answer["kind"].clone(), all.iter().map(words).collect::<Vec<_>>())
    };
    assert_eq!(
        values(&page, "Trips"),
        (json!("number"), ["3", "5", "7", "12"].map(String::from).to_vec())
    );
    filter(&mut page, "Depot", json!({"op": "notEqual", "value": "North"})).unwrap();
    assert_eq!(values(&page, "Trips").1, ["3", "5"]);
    assert_eq!(
        values(&page, "Depot"),
        (json!("text"), ["Harbour", "North off", "south", ""].map(String::from).to_vec())
    );
    let found = page.column("plan", "table1", "Depot", "NOR").unwrap()["values"].clone();
    assert_eq!((found.as_array().unwrap().len(), &found[0]["text"]), (1, &json!("North")));
}

#[test]
fn a_long_column_tells_what_its_filter_names_past_the_list() {
    let mut page = page(json!({}));
    let mut cells = vec![json!({"row": 10, "col": 1, "input": "Load"})];
    for n in 0..2100 {
        let input = format!("2026-02-01 {:02}:{:02}:30", n / 60, n % 60);
        let input = if n < 1400 { input } else { format!("O-{n}") };
        cells.push(json!({"row": 11 + n, "col": 1, "input": input}));
    }
    apply(&mut page, json!({"type": "set", "cells": cells})).unwrap();
    make(&mut page, "A10:B2110").unwrap();
    let unlisted = |page: &Page| {
        let answer = page.column("plan", "table1", "Load", "").unwrap();
        assert_eq!(
            (answer["values"].as_array().unwrap().len(), &answer["more"]),
            (2000, &json!(true))
        );
        answer["unlisted"].clone()
    };
    // As the cells have them, whatever the case, and what is nowhere stays.
    let names = json!({"op": "notEqual", "value": ["o-2099", "O-1500", "Gone"]});
    filter(&mut page, "Load", names).unwrap();
    assert_eq!(unlisted(&page), json!(["Gone", "O-2099"]));
    // Whether one that does not fit in the list shows.
    let more_on =
        |page: &Page| page.column("plan", "table1", "Load", "").unwrap()["moreOn"].clone();
    assert_eq!(more_on(&page), 99);
    filter(&mut page, "Load", json!({"op": "equal", "value": ["O-1500"]})).unwrap();
    assert_eq!(more_on(&page), 0);
    filter(&mut page, "Load", json!({"op": "equal", "value": ["o-2099"]})).unwrap();
    assert_eq!((more_on(&page), unlisted(&page)), (json!(1), json!(["O-2099"])));
}

#[test]
fn a_column_tells_midnight_from_its_day_and_what_it_leaves_out() {
    let mut page = page(json!({}));
    let times = ["When", "2026-02-01", "2026-02-01 08:00", "2026-02-02"];
    for (row, input) in (10..).zip(times) {
        set(&mut page, &format!("A{row}"), input);
    }
    set(&mut page, "B10", "Load");
    make(&mut page, "A10:B13").unwrap();
    let answer = page.column("plan", "table1", "When", "").unwrap();
    assert_eq!(answer["kind"], "date");
    assert_eq!(answer["values"][2]["value"], json!({"date": "2026-02-02"}));
    let midnight = answer["values"][0]["value"].clone();
    filter(&mut page, "When", json!({"op": "notEqual", "value": [midnight]})).unwrap();
    assert_eq!(hidden(&mut page), [11]);

    let day = json!([{"date": "2026-02-01"}, {"date": "2026-03-01"}]);
    filter(&mut page, "When", json!({"op": "notEqual", "value": day})).unwrap();
    let answer = page.column("plan", "table1", "When", "").unwrap();
    assert_eq!(answer["unlisted"], json!([{"date": "2026-03-01"}]));
}

#[test]
fn a_table_down_to_the_last_row_gets_no_total_row() {
    let mut page = page(json!({"tables/table1.json": {"version": 1, "name": "Table1",
        "ref": "Plan!A1:B1048576", "columns": ["Depot", "Trips"]}}));
    assert!(change(&mut page, json!({"totals": true})).unwrap_err().contains("no row left"));
    assert_eq!(table(&mut page)["ref"], "Plan!A1:B1048576");
}

fn hidden(page: &mut Page) -> Vec<u32> {
    let rows = page.sheet("plan").unwrap()["rows"]["filtered"].clone();
    let runs: Vec<(u32, u32)> = serde_json::from_value(rows).unwrap();
    runs.into_iter().flat_map(|(a, b)| a..=b).collect()
}

#[test]
fn hidden_rows_follow_what_happens_to_their_table() {
    let north = json!({"op": "equal", "value": "North"});
    // Its column goes, or leaves the table.
    let mut page = trips();
    filter(&mut page, "Depot", north.clone()).unwrap();
    assert_eq!(hidden(&mut page), [12, 13, 15]);
    apply(&mut page, json!({"type": "remove", "axis": "col", "from": 1, "to": 1})).unwrap();
    assert_eq!((hidden(&mut page), table(&mut page).get("filters")), (vec![], None));
    page.undo();
    change(&mut page, json!({"range": rect("B10:D16")})).unwrap();
    assert_eq!((hidden(&mut page), table(&mut page).get("filters")), (vec![], None));
    page.undo();

    // It moves.
    let to = json!({"row": 30, "col": 2});
    apply(&mut page, json!({"type": "move", "from": rect("A10:D16"), "to": to})).unwrap();
    assert_eq!(hidden(&mut page), [32, 33, 35]);
    page.undo();

    // Its rows get another height.
    let taller = json!({"type": "resize", "axis": "row", "from": 10, "to": 16, "size": 30});
    apply(&mut page, taller).unwrap();
    assert_eq!(hidden(&mut page), [12, 13, 15]);

    // Rows out of sight are not deleted alone, and go with the whole table.
    let remove = |from, to| json!({"type": "remove", "axis": "row", "from": from, "to": to});
    assert!(apply(&mut page, remove(12, 13)).unwrap_err().contains("A filter hides these rows"));
    apply(&mut page, remove(9, 17)).unwrap();
    assert!(!page.session().files().parts.contains_key("tables/table1.json"));
    assert_eq!(hidden(&mut page), Vec::<u32>::new());
    assert_eq!(text(&mut page, "A9"), "");
}

#[test]
fn a_fill_past_hidden_rows_takes_the_look_along() {
    let mut page = trips();
    let look = json!({"type": "look", "ranges": [rect("C11")], "format": "percent0"});
    apply(&mut page, look).unwrap();
    filter(&mut page, "Depot", json!({"op": "equal", "value": "North"})).unwrap();
    let cells: Vec<Value> =
        (12..=14).map(|row| json!({"row": row, "col": 3, "input": "2"})).collect();
    let fill = json!({"source": rect("C11"), "target": rect("C11:C14")});
    apply(&mut page, json!({"type": "set", "cells": cells, "fill": fill})).unwrap();
    assert_eq!(column(&mut page, "C"), ["200%", "2.5", "2", "2%", "4"]);
}

#[test]
fn a_menu_tells_values_apart_as_a_filter_does() {
    let mut page = trips();
    for (at, input) in [
        ("A12", "NORTH"),
        ("A13", "=\"\""),
        ("B11", "soon"),
        ("B12", "2026-02-01"),
        ("B13", "2026-02-01"),
        ("B14", "=B12+0.42743518"),
        ("B15", ""),
    ] {
        set(&mut page, at, input);
    }
    let depots = page.column("plan", "table1", "Depot", "").unwrap()["values"].clone();
    let texts: Vec<&str> =
        depots.as_array().unwrap().iter().map(|v| v["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["Harbour", "North", ""]);
    filter(&mut page, "Depot", json!({"op": "equal", "value": [""]})).unwrap();
    assert_eq!(hidden(&mut page), [11, 12, 14, 15]);
    filter(&mut page, "Depot", Value::Null).unwrap();

    let days = page.column("plan", "table1", "Trips", "").unwrap()["values"].clone();
    assert_eq!(days[0]["value"], json!({"date": "2026-02-01"}));
    assert_eq!(days[0]["text"], "2026-02-01");
    // A time that is not a whole second is found by the one it shows.
    let look = json!({"type": "look", "ranges": [rect("B14")], "format": "datetime"});
    apply(&mut page, look).unwrap();
    let days = page.column("plan", "table1", "Trips", "").unwrap()["values"].clone();
    filter(&mut page, "Trips", json!({"op": "equal", "value": [days[1]["value"]]})).unwrap();
    assert_eq!(hidden(&mut page), [11, 12, 13, 15]);
}

#[test]
fn comments_are_sorted_with_their_rows() {
    let on = |row: &str, to: &str| {
        json!({"version": 1, "status": "open", "comments": [], "anchors": [
            {"sheet": "plan", "from": [row, "c2"], "to": [to, "c2"], "a1": "B2"}]})
    };
    let mut page = page(json!({
        "tables/table1.json": {"version": 1, "name": "Table1", "ref": "Plan!A1:B4",
            "columns": ["Depot", "Trips"]},
        "comments/one.json": on("r2", "r2"), "comments/all.json": on("r2", "r4"),
    }));
    for (at, input) in [("B2", "9"), ("B3", "4"), ("B4", "6")] {
        set(&mut page, at, input);
    }
    sort(&mut page, "Trips", false);
    let mut at = |id: &str| {
        let spot = page.session().talk(id).unwrap().spots[0].at.clone().unwrap();
        spot.range.to_string()
    };
    assert_eq!([at("one"), at("all")], ["B4", "B2:B4"]);
}

#[test]
fn a_table_takes_in_what_is_typed_right_under_or_beside_it() {
    let mut page = page(json!({}));
    let rows = [["Depot", "Trips", "Rate", "Cost"], ["North", "7", "2", "=B11*C11"]];
    for (row, line) in (10..).zip(rows) {
        for (col, input) in ["A", "B", "C", "D"].iter().zip(line) {
            set(&mut page, &format!("{col}{row}"), input);
        }
    }
    for (at, input) in [("A12", "South"), ("B12", "3"), ("C12", "25%"), ("D12", "=B12*C12")] {
        set(&mut page, at, input);
    }
    set(&mut page, "F1", "=SUM(D11:D12)");
    make(&mut page, "A10:D12").unwrap();
    set(&mut page, "F2", "=SUM(Table1[Cost])");

    // The new row looks like the last one, and its cost is worked out.
    set(&mut page, "A13", "Harbour");
    assert_eq!(table(&mut page)["ref"], "Plan!A10:D13");
    assert_eq!(input(&page, "D13"), "=B13*C13");
    set(&mut page, "B13", "8");
    set(&mut page, "C13", "50");
    assert_eq!(text(&mut page, "C13"), "50%");
    assert_eq!([text(&mut page, "F1"), text(&mut page, "F2")], ["18.75", "18.75"]);
    assert_eq!(input(&page, "F1"), "=SUM(D11:D13)");

    set(&mut page, "E10", "Note");
    assert_eq!(table(&mut page)["columns"][4], "Note");
    set(&mut page, "F12", "late");
    assert_eq!(table(&mut page)["columns"][5], "Column1");
    assert_eq!(text(&mut page, "F10"), "Column1");
    // One step takes back what was typed and the column.
    page.undo();
    assert_eq!(table(&mut page)["ref"], "Plan!A10:E13");

    // A total by hand stays under the table, by its cells or its name.
    for total in ["=SUM(B11:B13)", "=SUM(Table1[Trips])"] {
        set(&mut page, "B14", total);
        assert_eq!(text(&mut page, "B14"), "18", "{total}");
        assert_eq!(table(&mut page)["ref"], "Plan!A10:E13");
        set(&mut page, "B14", "");
    }

    // Not where something is already, not for emptied cells, and not under a total row.
    set(&mut page, "C16", "x");
    apply(&mut page, json!({"type": "set", "cells": [{"row": 14, "col": 1, "input": ""}]}))
        .unwrap();
    assert_eq!(table(&mut page)["ref"], "Plan!A10:E13");
    change(&mut page, json!({"totals": true})).unwrap();
    set(&mut page, "A15", "below");
    assert_eq!(table(&mut page)["ref"], "Plan!A10:E14");
}

#[test]
fn a_copy_of_a_sheet_is_about_itself() {
    let mut page = page(json!({
        "charts/loads.json": {"version": 1, "type": "column",
            "place": {"sheet": "plan", "cell": "H1", "width": 300, "height": 200},
            "categories": "Plan!A2:A3", "series": [{"values": "Table1[2027]"}]},
        "charts/tile.json": {"version": 1, "type": "bar",
            "place": {"sheet": "costs", "cell": "B2", "width": 300, "height": 200},
            "categories": "Plan!A2:A3", "series": [{"values": "Plan!C2:C3"}]},
        "dashboards/plan.json": {"version": 1, "title": "Fleet", "tiles": [
            {"id": "total", "type": "kpi", "title": "Vans", "value": "Plan!F1"},
            {"id": "bars", "type": "chart", "chart": "tile"},
            {"id": "vans", "type": "table", "source": "Table1"}]},
        "sheets/plan.json": {"version": 1, "freeze": {"rows": 1, "cols": 0}},
    }));
    make(&mut page, "A1:C3").unwrap();
    set(&mut page, "F2", "=SUM(Table1[2027])+Plan!B2");
    let copy: SheetsEdit = serde_json::from_value(
        json!({"type": "duplicate", "from": "plan", "id": "plan-2", "name": "Next plan"}),
    )
    .unwrap();
    page.arrange(copy).unwrap();
    let files = page.session().files().clone();
    let part = |path: &str| files.parts.get(path).cloned().unwrap_or_default();
    assert_eq!(page.session().order(), ["plan", "plan-2"]);
    let made = part("tables/table1-2.json");
    assert_eq!((&made["name"], &made["ref"]), (&json!("Table1_2"), &json!("'Next plan'!A1:C3")));
    let chart = part("charts/loads-2.json");
    assert_eq!(chart["place"]["sheet"], "plan-2");
    assert_eq!(chart["categories"], "'Next plan'!A2:A3");
    assert_eq!(chart["series"][0]["values"], "Table1_2[2027]");
    let tiles = &part("dashboards/plan-2.json")["tiles"];
    assert_eq!(tiles[0]["value"], "'Next plan'!F1");
    assert_eq!((&tiles[1]["chart"], &tiles[2]["source"]), (&json!("tile-2"), &json!("Table1_2")));
    assert_eq!(part("charts/tile-2.json")["series"][0]["values"], "'Next plan'!C2:C3");
    // The first one floats on another sheet, which gets no second one.
    assert_eq!(part("charts/tile-2.json").get("place"), None);
    assert_eq!(part("sheets/plan-2.json")["freeze"]["rows"], 1);

    // A change to the copy leaves the first one alone.
    let cells = json!([{"type": "set", "cells": [{"row": 2, "col": 2, "input": "100"}]}]);
    page.apply("plan-2", serde_json::from_value(cells).unwrap()).unwrap();
    let shown = |page: &mut Page, sheet: &str| page.session().shown(sheet, "F2".parse().unwrap());
    assert_eq!(
        (shown(&mut page, "plan-2").text, text(&mut page, "F2")),
        ("208".into(), "18".into())
    );
    page.undo();
    page.undo();
    assert_eq!(page.session().order(), ["plan"]);
    assert!(!page.session().files().parts.keys().any(|path| path.contains("-2")));
}

#[test]
fn rows_and_columns_are_frozen_and_let_go() {
    let mut page = page(json!({}));
    let frozen = |page: &Page| page.sheet("plan").unwrap()["frozen"].clone();
    apply(&mut page, json!({"type": "freeze", "rows": 2, "cols": 1})).unwrap();
    assert_eq!(frozen(&page), json!({"rows": 2, "cols": 1}));
    apply(&mut page, json!({"type": "freeze", "rows": 0, "cols": 0})).unwrap();
    assert_eq!(frozen(&page), json!({"rows": 0, "cols": 0}));
    assert!(apply(&mut page, json!({"type": "freeze", "rows": 1_048_576, "cols": 0})).is_err());
    page.undo();
    assert_eq!(frozen(&page), json!({"rows": 2, "cols": 1}));
}
