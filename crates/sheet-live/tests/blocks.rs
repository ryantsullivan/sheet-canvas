//! Linked sources and pivots on the sheets, calculated, with an engine that reads the files.

use std::path::Path;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::blocks::{self, questions};
use sheet_live::page::{Page, SheetEdit};
use sheet_live::route::{Call, Kind, land};
use sheet_live::suggest::{Part, Pick, Settled, Stamp, Suggested, Why};
use sheet_live::{
    Block, Draft, Files, Refused, Session, Wire, build, chart, read, show, target, wire,
};
use sheet_model::cells::{CellLine, Content, SheetCells};
use sheet_model::entry::Locale;
use sheet_model::files::Author;
use sheet_model::{CellPos, CellValue, ErrorCode};
use yrs::{Doc, ReadTxn, StateVector, Transact};

const CELLS: &str = "# sheet: Main
A1 \"Region\"
B1 \"Quarter\"
C1 \"Sales\"
A2 \"North\"
B2 \"Q1\"
C2 10
A3 \"South\"
B3 \"Q1\"
C3 20
A4 \"North\"
B4 \"Q2\"
C4 =C3*2
A6 =SUM(ByRegion[Sales])
B6 =SUM(E1:G20)
C6 \"North\"
";

type Tool = fn(&mut Session, &mut yrs::TransactionMut, &Call, Value) -> Result<Value, Refused>;

struct Open {
    doc: Doc,
    session: Session,
    /// The same document as another process follows it.
    other: Session,
}

fn new_session() -> Session {
    Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()))
}

fn pivot(name: &str, at: &str, more: Value) -> Value {
    let mut out = json!({
        "version": 1, "name": name, "source": "Sales", "at": at,
        "rows": [{ "column": "Region" }], "values": [{ "column": "Sales", "as": "sum" }]
    });
    out.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    out
}

fn open(parts: &[(&str, Value)]) -> Open {
    let book = json!({ "version": 1, "name": "Test", "sheets": [{ "id": "main" }] });
    let Value::Object(book) = book else { unreachable!() };
    let mut files = Files { book, ..Files::default() };
    files.sheets.insert("main".into(), SheetCells::read(CELLS).0);
    let table = json!({
        "version": 1, "name": "Sales", "ref": "Main!A1:C4", "columns": ["Region", "Quarter", "Sales"]
    });
    files.parts.insert("tables/sales.json".into(), table);
    for (path, value) in parts {
        files.parts.insert(path.to_string(), value.clone());
    }
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let (mut session, mut other) = (new_session(), new_session());
    session.sync(&doc);
    other.sync(&doc);
    Open { doc, session, other }
}

impl Open {
    fn change(&mut self, change: impl FnOnce(&mut Draft)) -> Result<(), Refused> {
        let mut txn = self.doc.transact_mut();
        let change = |draft: &mut Draft| {
            change(draft);
            Ok(())
        };
        self.session.change(&mut txn, change)?;
        self.other.sync_in(&mut txn);
        let mut new = new_session();
        new.sync_in(&mut txn);
        for session in [&self.session, &self.other] {
            assert_eq!(session.files(), new.files());
            assert_eq!(session.blocks(), new.blocks());
            for sheet in new.order() {
                assert_eq!(session.cells(sheet), new.cells(sheet));
                for pos in new.cells(sheet).keys() {
                    assert_eq!(session.value(sheet, *pos), new.value(sheet, *pos), "{pos}");
                }
            }
        }
        Ok(())
    }

    fn put(&mut self, at: &str, content: Option<Content>) -> Result<(), Refused> {
        let pos = at.parse().unwrap();
        let line = content.map(CellLine::new);
        self.change(|draft| draft.sheet("main").unwrap().put(pos, line))
    }

    /// What the engine does: reads the files that something asks about.
    fn answer(&mut self) {
        let root = Path::new("../..");
        let asked = questions(&self.session).into_iter();
        let answers: Vec<_> =
            asked.map(|asked| (asked.id, sheet_source::answer(root, &asked.query))).collect();
        let ids: Vec<String> = answers.iter().map(|(id, _)| id.clone()).collect();
        let mut txn = self.doc.transact_mut();
        blocks::answer(&mut txn, &answers, &ids);
        self.session.sync_in(&mut txn);
        self.other.sync_in(&mut txn);
    }

    fn value(&self, at: &str) -> CellValue {
        self.session.value("main", at.parse().unwrap())
    }

    fn texts(&self, range: &str) -> Vec<String> {
        let range: sheet_model::CellRange = range.parse().unwrap();
        let cells = (range.start.row..=range.end.row).flat_map(|row| {
            (range.start.col..=range.end.col).map(move |col| CellPos::new(row, col))
        });
        cells.map(|pos| self.session.shown("main", pos).text).collect()
    }

    fn block(&self, name: &str) -> &Block {
        self.session.blocks().iter().find(|b| b.name == name).unwrap()
    }

    fn problem(&self, name: &str) -> &str {
        &self.block(name).problem.as_ref().unwrap().1
    }
}

fn number(n: f64) -> CellValue {
    CellValue::Number(n)
}

fn by_region() -> (&'static str, Value) {
    ("pivots/by-region.json", pivot("ByRegion", "Main!E1", json!({ "totals": true })))
}

fn rides(more: Value) -> Value {
    let mut out: Value = serde_json::from_str(
        &std::fs::read_to_string("../../examples/bike-share.sheet/data/rides.json").unwrap(),
    )
    .unwrap();
    out.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    out
}

#[test]
fn a_pivot_over_a_table_follows_its_cells_and_formulas_read_it() {
    let mut open = open(&[by_region()]);
    assert_eq!(
        open.texts("E1:F4"),
        ["Region", "Sales", "North", "50", "South", "20", "Total", "70"]
    );
    assert_eq!((open.value("A6"), open.value("B6")), (number(70.0), number(140.0)));
    open.put("C3", Some(Content::Number(30.0))).unwrap();
    assert_eq!(open.texts("F2:F4"), ["70", "30", "100"]);
    assert_eq!(open.value("A6"), number(100.0));
    // Another region makes it longer, and one less shorter again.
    open.put("A3", Some(Content::Text("East".into()))).unwrap();
    open.put("A4", Some(Content::Text("West".into()))).unwrap();
    assert_eq!(open.texts("E2:E5"), ["East", "North", "West", "Total"]);
    open.put("A4", Some(Content::Text("East".into()))).unwrap();
    assert_eq!(open.texts("E2:E5"), ["East", "North", "Total", ""]);
    assert_eq!(open.value("A6"), number(100.0));
}

#[test]
fn a_result_is_not_typed_over_and_something_in_its_way_is_named() {
    let mut open = open(&[by_region()]);
    let Refused(why) = open.put("F2", Some(Content::Number(1.0))).unwrap_err();
    assert!(why.contains("Main!E1:F4 is the result of ByRegion"), "{why}");
    // Below it there is room to type, until it grows.
    open.put("E5", Some(Content::Text("Note".into()))).unwrap();
    open.put("A3", Some(Content::Text("East".into()))).unwrap();
    assert_eq!(open.texts("E4:E5"), ["Total", "Note"]);
    open.put("A4", Some(Content::Text("West".into()))).unwrap();
    assert_eq!(open.value("E1"), CellValue::error(ErrorCode::Spill));
    assert!(open.problem("ByRegion").contains("Main!E5"), "{}", open.problem("ByRegion"));
    for at in ["A6", "B6"] {
        assert!(matches!(open.value(at), CellValue::Error { .. }), "{at}: {:?}", open.value(at));
    }
    open.put("E5", None).unwrap();
    assert_eq!(open.texts("E2:E5"), ["East", "North", "West", "Total"]);
    assert_eq!(open.value("A6"), number(70.0));
}

#[test]
fn a_filter_reads_a_cell_and_follows_it() {
    let filter = json!({ "filters": [{ "column": "Region", "op": "equal", "value": { "ref": "Main!C6" } }] });
    let mut open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", filter))]);
    assert_eq!(open.texts("E2:E3"), ["North", ""], "{:?}", open.block("ByRegion"));
    open.put("C6", Some(Content::Text("South".into()))).unwrap();
    assert_eq!(open.texts("E2:F2"), ["South", "20"]);
    open.put("C6", None).unwrap();
    assert_eq!(open.texts("E2:E3"), ["North", "South"]);
}

#[test]
fn a_pivot_that_feeds_what_it_reads_is_a_circle() {
    let mut open = open(&[by_region()]);
    open.put("C2", Some(Content::Formula("=F2+1".into()))).unwrap();
    assert_eq!(open.value("E1"), CellValue::error(ErrorCode::Circular));
    assert!(matches!(open.value("A6"), CellValue::Error { .. }));
    open.put("C2", Some(Content::Number(1.0))).unwrap();
    assert_eq!(open.texts("F2:F4"), ["41", "20", "61"]);
}

#[test]
fn a_pivot_can_read_a_pivot() {
    let mut second = pivot("Again", "Main!I1", json!({}));
    second["source"] = "ByRegion".into();
    let open = open(&[by_region(), ("pivots/again.json", second)]);
    // A pivot is no source of its own yet, and says so.
    assert!(open.problem("Again").contains("ByRegion"), "{}", open.problem("Again"));
}

#[test]
fn a_linked_file_waits_for_the_engine_and_then_shows() {
    let by_rider = json!({
        "version": 1, "name": "ByRider", "source": "Rides", "at": "Main!K1",
        "rows": [{ "column": "Rider" }], "values": [{ "column": "Rides", "as": "sum" }]
    });
    let mut open = open(&[
        ("data/rides.json", rides(json!({ "at": "Main!E1" }))),
        ("pivots/by-rider.json", by_rider),
    ]);
    open.put("A7", Some(Content::Formula("=SUM(ByRider[Rides])".into()))).unwrap();
    open.put("A8", Some(Content::Formula("=SUM(H1:H200)".into()))).unwrap();
    assert!(open.block("Rides").waits() && open.block("ByRider").waits());
    for at in ["A7", "A8"] {
        assert!(matches!(open.value(at), CellValue::Error { .. }), "{at}: {:?}", open.value(at));
    }
    open.answer();
    let rides = open.block("Rides");
    assert_eq!((rides.problem.as_ref(), rides.at.range.to_string()), (None, "E1:H97".into()));
    assert_eq!(open.texts("E1:H1"), ["Day", "Station", "Rider", "Rides"]);
    assert_eq!(open.texts("F2:H2"), ["Harbour Square", "Member", "352"]);
    let CellValue::Number(total) = open.value("A7") else { panic!("{:?}", open.value("A7")) };
    assert!(total > 0.0);
    assert_eq!(open.value("A8"), number(total));

    // What it asks changes, so the old answer does not count, and never shows.
    let path = "pivots/by-rider.json";
    open.change(|draft| {
        draft.part(path)["values"] = json!([{ "column": "Rides", "as": "average" }]);
    })
    .unwrap();
    assert!(open.block("ByRider").waits());
    assert!(matches!(open.value("A7"), CellValue::Error { .. }));
}

#[test]
fn the_first_rows_of_a_long_file_never_stand_for_all_of_it() {
    let mut open = open(&[("data/rides.json", rides(json!({ "at": "Main!E1", "rows": 10 })))]);
    open.answer();
    let block = open.block("Rides");
    assert_eq!((block.cut_from, block.at.range.to_string()), (Some(96), "E1:H11".into()));
    open.put("A7", Some(Content::Formula("=SUM(H2:H11)".into()))).unwrap();
    open.put("A8", Some(Content::Formula("=SUM(Rides[Rides])".into()))).unwrap();
    for at in ["A7", "A8"] {
        assert!(matches!(open.value(at), CellValue::Error { .. }), "{at}: {:?}", open.value(at));
    }
}

#[test]
fn a_page_moves_a_pivot_with_its_cell_and_keeps_typing_out_of_it() {
    let filter = json!({ "filters": [{ "column": "Region", "op": "equal", "value": { "ref": "Main!C6" } }] });
    let open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", filter))]);
    let mut page =
        Page::new(new_session(), Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    let whole = open.doc.transact().encode_state_as_update_v1(&StateVector::default());
    page.receive(&whole).unwrap();
    let edit = |value: Value| -> SheetEdit { serde_json::from_value(value).unwrap() };
    let typed = json!({ "type": "set", "cells": [{ "row": 2, "col": 6, "input": "9" }] });
    let Refused(why) = page.apply("main", vec![edit(typed)]).unwrap_err();
    assert!(why.contains("result of ByRegion"), "{why}");
    // A paste would push the pivot out, and a new header is the column's new name.
    let paste = json!({ "type": "move", "from": { "top": 6, "left": 1, "bottom": 6, "right": 1 },
        "to": { "row": 1, "col": 5 } });
    let Refused(why) = page.apply("main", vec![edit(paste)]).unwrap_err();
    assert!(why.contains("result of ByRegion"), "{why}");
    // Nor can a part of it be cut, or lines go in or out inside it.
    for change in [
        json!({ "type": "move", "from": { "top": 2, "left": 6, "bottom": 2, "right": 6 },
            "to": { "row": 1, "col": 20 } }),
        json!({ "type": "insert", "axis": "row", "at": 2, "count": 1 }),
        json!({ "type": "remove", "axis": "col", "from": 6, "to": 6 }),
    ] {
        let was = page.apply("main", vec![edit(change)]);
        assert!(was.is_err_and(|Refused(why)| why.contains("result of ByRegion")));
    }
    let header = json!({ "type": "set", "cells": [{ "row": 1, "col": 1, "input": "Area" }] });
    page.apply("main", vec![edit(header)]).unwrap();
    let shown = page.session().shown("main", "E1".parse().unwrap()).text;
    assert_eq!(shown, "Region");
    let shown = page.session().shown("main", "E2".parse().unwrap()).text;
    assert_eq!(shown, "North");
    page.undo().unwrap();
    let insert = json!({ "type": "insert", "axis": "row", "at": 1, "count": 2 });
    page.apply("main", vec![edit(insert)]).unwrap();
    let texts = |page: &mut Page, cells: [&str; 3]| {
        cells.map(|at| page.session().shown("main", at.parse().unwrap()).text)
    };
    assert_eq!(texts(&mut page, ["E1", "E3", "E4"]), ["", "Region", "North"]);
    // The filter's cell goes, and the pivot says so rather than counting everything.
    let remove = json!({ "type": "remove", "axis": "row", "from": 8, "to": 8 });
    page.apply("main", vec![edit(remove)]).unwrap();
    assert_eq!(texts(&mut page, ["E3", "E4", "E5"]), ["#CALC!", "", ""]);
    page.undo().unwrap();
    assert_eq!(texts(&mut page, ["E3", "E4", "E5"]), ["Region", "North", ""]);
}

#[test]
fn a_session_that_followed_every_change_shows_the_results_a_new_one_does() {
    let mut second = pivot("Counts", "Main!I2", json!({ "totals": true }));
    second["rows"] = json!([{ "column": "Quarter" }]);
    second["columns"] = json!([{ "column": "Region" }]);
    let mut open = open(&[by_region(), ("pivots/counts.json", second)]);
    let mut seed = 11_u32;
    let mut next = |most: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % most
    };
    let mut refused = 0;
    for step in 0..250 {
        let pos = CellPos::new(next(7) + 1, next(11) + 1);
        let content = match next(6) {
            0 | 1 => None,
            2 => Some(Content::Number(f64::from(step))),
            3 => Some(Content::Text(["North", "East", "Q1", "Q3"][next(4) as usize].into())),
            4 => Some(Content::Formula("=SUM(C2:C3)+F3".into())),
            _ => Some(Content::Formula("=E2".into())),
        };
        // A table's own headers stay.
        if pos.row > 1 || pos.col > 3 {
            // `put` compares the session with a new one after each change.
            refused += u32::from(open.put(&pos.to_string(), content).is_err());
        }
    }
    assert!(refused > 0);
}

#[test]
fn claude_reads_what_is_a_result_and_where_it_comes_from() {
    let linked = rides(json!({ "at": "Main!K1", "rows": 5 }));
    let mut open = open(&[by_region(), ("data/rides.json", linked)]);
    open.answer();
    let out = read::overview(&open.session);
    assert_eq!(
        out["pivots"],
        json!([{ "name": "ByRegion", "source": "Sales", "ref": "Main!E1:F4" }])
    );
    let rides = &out["linkedData"][0];
    assert_eq!((&rides["ref"], &rides["rows"]), (&json!("Main!K1:N6"), &json!(96)));
    let at = target::resolve(&open.session, "Main!A1:F4").unwrap();
    let out = read::range(&open.session, &at, None, 100).unwrap();
    let said = "Main!E1:F4 is the result of ByRegion and cannot be typed over";
    assert_eq!(out["results"], json!([said]));
}

#[test]
fn what_is_missing_is_never_read_as_blank() {
    // One pivot's filter is a cell of another, which has no room.
    let first = by_region();
    let filter = json!({ "filters": [{ "column": "Region", "op": "equal", "value": { "ref": "Main!E2" } }] });
    let mut open = open(&[first, ("pivots/second.json", pivot("Second", "Main!I1", filter))]);
    assert_eq!(open.texts("I2:J2"), ["North", "50"]);
    open.put("A3", Some(Content::Text("East".into()))).unwrap();
    assert_eq!(open.texts("I2:J2"), ["East", "20"]);
    open.put("E5", Some(Content::Text("Note".into()))).unwrap();
    open.put("A4", Some(Content::Text("West".into()))).unwrap();
    assert_eq!(open.value("E1"), CellValue::error(ErrorCode::Spill));
    assert!(open.problem("Second").contains("missing"), "{}", open.problem("Second"));
}

#[test]
fn neighbours_are_no_circle_and_no_gap() {
    // One with columns could get as wide as the sheet, but never over another's first cell.
    let wide = json!({ "columns": [{ "column": "Quarter" }] });
    let other = json!({
        "version": 1, "name": "Other", "ref": "Main!T1:U2", "columns": ["Kind", "Count"]
    });
    let mut beside = pivot("Beside", "Main!P1", json!({}));
    beside["source"] = "Other".into();
    beside["rows"] = json!([{ "column": "Kind" }]);
    beside["values"] = json!([{ "column": "Count", "as": "sum" }]);
    let mut open = open(&[
        ("pivots/by-region.json", pivot("ByRegion", "Main!E1", wide)),
        ("pivots/beside.json", beside),
        ("tables/other.json", other),
    ]);
    for (at, text) in [("T1", "Kind"), ("U1", "Count"), ("T2", "New")] {
        open.put(at, Some(Content::Text(text.into()))).unwrap();
    }
    open.put("U2", Some(Content::Number(4.0))).unwrap();
    open.put("C2", Some(Content::Formula("=Q2+6".into()))).unwrap();
    assert_eq!(open.block("ByRegion").problem, None);
    assert_eq!(open.texts("E1:G2"), ["Region", "Q1", "Q2", "North", "10", "40"]);
    assert_eq!(open.value("C2"), number(10.0));
}

#[test]
fn cells_below_the_first_rows_of_a_long_file_can_be_used() {
    let mut open = open(&[("data/rides.json", rides(json!({ "at": "Main!E1", "rows": 3 })))]);
    open.answer();
    open.put("E15", Some(Content::Number(5.0))).unwrap();
    open.put("A8", Some(Content::Formula("=E15*2".into()))).unwrap();
    assert_eq!(open.value("A8"), number(10.0));
}

#[test]
fn a_table_that_lost_its_rows_counts_none() {
    let mut count = pivot("ByRegion", "Main!E1", json!({}));
    count["rows"] = json!([]);
    count["values"] = json!([{ "as": "count" }]);
    let mut open = open(&[("pivots/by-region.json", count)]);
    assert_eq!(open.texts("E1:E2"), ["Rows", "3"]);
    open.change(|draft| {
        let table = draft.part("tables/sales.json");
        table["ref"] = "Main!A1:C1".into();
        table.insert("totals".into(), true.into());
    })
    .unwrap();
    assert_eq!(open.texts("E1:E2"), ["Rows", "0"]);
}

#[test]
fn a_block_without_a_place_says_why() {
    let open = open(&[
        ("pivots/a.json", pivot("Lost", "Sumary!A1", json!({}))),
        ("pivots/b.json", pivot("Odd", "Main!E1", json!({ "values": [{ "as": "median" }] }))),
    ]);
    let out = read::overview(&open.session);
    let problem = |at: usize| out["pivots"][at]["problem"].as_str().unwrap().to_string();
    assert!(problem(0).contains("no sheet `Sumary`"), "{}", problem(0));
    assert!(problem(1).contains("median"), "{}", problem(1));
}

#[test]
fn a_renamed_column_keeps_the_pivot_and_what_reads_it() {
    let sorted = json!({ "totals": true, "sort": { "by": "Sales" } });
    let open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", sorted))]);
    let mut page =
        Page::new(new_session(), Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    let whole = open.doc.transact().encode_state_as_update_v1(&StateVector::default());
    page.receive(&whole).unwrap();
    let header = json!({ "type": "set", "cells": [{ "row": 1, "col": 3, "input": "Revenue" }] });
    page.apply("main", vec![serde_json::from_value(header).unwrap()]).unwrap();
    assert_eq!(page.session().value("main", "A6".parse().unwrap()), number(70.0));
    assert_eq!(page.session().blocks()[0].problem, None);
}

#[test]
fn a_chart_made_on_a_pivot_reads_it_by_name() {
    let open = open(&[by_region()]);
    let mut page =
        Page::new(new_session(), Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    let whole = open.doc.transact().encode_state_as_update_v1(&StateVector::default());
    page.receive(&whole).unwrap();
    let chart = json!({ "type": "chart", "kind": "pie",
        "range": { "top": 2, "left": 6, "bottom": 2, "right": 6 } });
    page.apply("main", vec![serde_json::from_value(chart).unwrap()]).unwrap();
    let parts = &page.session().files().parts;
    let (_, file) = parts.iter().find(|(path, _)| path.starts_with("charts/")).unwrap();
    assert_eq!(file["categories"], "ByRegion[Region]");
    assert_eq!(file["series"][0]["values"], "ByRegion[Sales]");
}

#[test]
fn a_chart_of_a_wide_pivot_reads_its_columns_without_their_total() {
    let mut wide = pivot("Wide", "Main!E1", json!({ "totals": true }));
    wide["columns"] = json!([{ "column": "Quarter" }]);
    let open = open(&[("pivots/wide.json", wide)]);
    let mut page =
        Page::new(new_session(), Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    let whole = open.doc.transact().encode_state_as_update_v1(&StateVector::default());
    page.receive(&whole).unwrap();
    let columns = page.session().blocks()[0].columns.clone();
    assert_eq!(columns.last().unwrap(), "Total");
    let chart = json!({ "type": "chart", "kind": "column",
        "range": { "top": 2, "left": 6, "bottom": 2, "right": 6 } });
    page.apply("main", vec![serde_json::from_value(chart).unwrap()]).unwrap();
    let parts = &page.session().files().parts;
    let (_, file) = parts.iter().find(|(path, _)| path.starts_with("charts/")).unwrap();
    let series = file["series"].as_array().unwrap().iter().map(|one| one["values"].clone());
    let names = columns[1..columns.len() - 1].iter().map(|name| json!(format!("Wide[{name}]")));
    assert_eq!(series.collect::<Vec<_>>(), names.collect::<Vec<_>>());
}

#[test]
fn random_numbers_have_no_total() {
    let mut open = open(&[by_region()]);
    // Two sessions draw different numbers, so this one is not compared with others.
    let line = CellLine::new(Content::Formula("=RAND()".into()));
    let change = |draft: &mut Draft| {
        draft.sheet("main").unwrap().put("C2".parse().unwrap(), Some(line));
        Ok(())
    };
    open.session.change(&mut open.doc.transact_mut(), change).unwrap();
    assert!(open.problem("ByRegion").contains("RAND or NOW"), "{}", open.problem("ByRegion"));
    open.put("C2", Some(Content::Formula("=YEAR(TODAY())".into()))).unwrap();
    assert_eq!(open.block("ByRegion").problem, None);
}

#[test]
fn random_numbers_that_a_formula_fills_have_no_total_either() {
    let filter = json!({ "filters": [{ "column": "Sales", "op": "greater", "value": { "ref": "Main!J2" } }] });
    let mut open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", filter))]);
    let line = CellLine::new(Content::Formula("=RANDARRAY(3)".into()));
    let change = |draft: &mut Draft| {
        draft.sheet("main").unwrap().put("J1".parse().unwrap(), Some(line));
        Ok(())
    };
    open.session.change(&mut open.doc.transact_mut(), change).unwrap();
    assert!(open.problem("ByRegion").contains("RAND or NOW"), "{}", open.problem("ByRegion"));
}

#[test]
fn a_pivot_is_between_its_table_and_what_reads_it() {
    let mut open = open(&[by_region()]);
    let from = |session: &Session, cell: &str| {
        let model = sheet_trace::Model::with_results(
            session.book(),
            session.kit(),
            session.results(),
            |at| session.value_at(at),
        );
        let cell = sheet_model::calc::CellRef { sheet: 0, cell: cell.parse().unwrap() };
        serde_json::to_string(&sheet_trace::explain(&model, cell)).unwrap()
    };
    let model = sheet_trace::Model::with_results(
        open.session.book(),
        open.session.kit(),
        open.session.results(),
        |at| open.session.value_at(at),
    );
    // C4 is in the table, F2:F3 are the pivot over it, and A6 adds those up.
    let cell = "C4".parse().unwrap();
    let from_cell =
        sheet_model::calc::RangeRef { sheet: 0, range: sheet_model::CellRange::new(cell, cell) };
    let on = sheet_trace::trace(&model, from_cell, sheet_trace::Direction::Dependents, 5, 50);
    let on = serde_json::to_string(&on).unwrap();
    assert!(on.contains("E1:F4") && on.contains("A6"), "{on}");
    let back = |cell: &str| {
        let cell = cell.parse().unwrap();
        let from = sheet_model::calc::RangeRef {
            sheet: 0,
            range: sheet_model::CellRange::new(cell, cell),
        };
        let back = sheet_trace::trace(&model, from, sheet_trace::Direction::Precedents, 5, 50);
        serde_json::to_string(&back).unwrap()
    };
    assert!(back("A6").contains("Main!C2"), "{}", back("A6"));
    assert!(back("F2").contains("Main!C2"), "{}", back("F2"));
    drop(model);
    let gone = json!({ "version": 1, "name": "ByRegion", "source": "Nothing", "at": "Main!E1",
        "rows": [{ "column": "Region" }], "values": [{ "column": "Sales", "as": "sum" }] });
    open.change(|draft| *draft.part("pivots/by-region.json") = gone.as_object().unwrap().clone())
        .unwrap();
    let why = from(&open.session, "A6");
    assert!(why.contains("The pivot ByRegion cannot be used here."), "{why}");
    let why = from(&open.session, "E1");
    assert!(why.contains("has no result here"), "{why}");
}

#[test]
fn a_pivot_without_rows_adds_up_to_nothing() {
    let filter = json!({ "filters": [{ "column": "Region", "op": "equal", "value": { "ref": "Main!C6" } }] });
    for totals in [false, true] {
        let mut more = filter.clone();
        more["totals"] = totals.into();
        let mut open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", more))]);
        open.put("C6", Some(Content::Text("West".into()))).unwrap();
        assert_eq!(open.block("ByRegion").problem, None);
        assert_eq!(open.value("A6"), number(0.0));
    }
}

#[test]
fn what_would_break_a_result_is_refused() {
    let mut open = open(&[by_region()]);
    let version = open.session.version();
    let mut call = |tool: Tool, args: Value| {
        let mut txn = open.doc.transact_mut();
        tool(&mut open.session, &mut txn, &Call::direct(&version), args)
    };
    let fill = json!({ "from": "Main!F2", "to": "Main!F2:F10" });
    let Refused(why) = call(build::fill, fill).unwrap_err();
    assert!(why.contains("result of ByRegion"), "{why}");
    let name = json!({ "names": [{ "name": "Regions", "ref": "ByRegion" }] });
    let Refused(why) = call(build::name_range, name).unwrap_err();
    assert!(why.contains("ByRegion[Sales]"), "{why}");

    let mut page =
        Page::new(new_session(), Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    let whole = open.doc.transact().encode_state_as_update_v1(&StateVector::default());
    page.receive(&whole).unwrap();
    let merge = json!({ "type": "merge",
        "ranges": [{ "top": 2, "left": 5, "bottom": 3, "right": 6 }] });
    let Refused(why) =
        page.apply("main", vec![serde_json::from_value(merge).unwrap()]).unwrap_err();
    assert!(why.contains("result of ByRegion"), "{why}");
}

#[test]
fn a_merged_cell_is_in_the_way() {
    let mut open = open(&[by_region()]);
    let merges = |list: Value| {
        move |draft: &mut Draft| {
            draft.part("sheets/main.json").insert("merges".into(), list);
        }
    };
    open.change(merges(json!(["E2:F3"]))).unwrap();
    assert!(open.problem("ByRegion").contains("E2:F3 is one merged cell"));
    open.change(merges(json!([]))).unwrap();
    assert_eq!(open.block("ByRegion").problem, None);
}

#[test]
fn a_chart_of_a_pivot_grows_with_it() {
    let mut open = open(&[by_region()]);
    let version = open.session.version();
    let chart = json!({ "id": "sales", "type": "bar", "title": "Sales",
        "categories": "byregion[region]", "series": [{ "name": "Sales", "values": "ByRegion[Sales]" }] });
    let mut txn = open.doc.transact_mut();
    show::add_chart(&mut open.session, &mut txn, &Call::direct(&version), chart).unwrap();
    drop(txn);
    let file = open.session.files().parts["charts/sales.json"].clone();
    assert_eq!(file["categories"], "ByRegion[Region]");
    let points = |session: &Session| chart::values(session, "ByRegion[Sales]").unwrap().0.len();
    assert_eq!(points(&open.session), 2);
    open.other.sync(&open.doc);
    open.put("A4", Some(Content::Text("West".into()))).unwrap();
    assert_eq!(points(&open.session), 3);
}

#[test]
fn a_merge_over_the_result_of_a_file_takes_its_place() {
    let source = json!({ "version": 1, "name": "Rides", "at": "Main!J1",
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" }, "confirmed": true,
        "columns": [{ "name": "Day", "type": "date" }, { "name": "Station", "type": "text" },
            { "name": "Rider", "type": "text" }, { "name": "Rides", "type": "number" }] });
    let mut open = open(&[("data/rides.json", source)]);
    open.answer();
    assert_eq!(open.block("Rides").problem, None);
    open.change(|draft| {
        draft.part("sheets/main.json").insert("merges".into(), json!(["J2:K3"]));
    })
    .unwrap();
    assert!(open.problem("Rides").contains("J2:K3 is one merged cell"));
}

#[test]
fn an_answer_says_what_the_file_did_to_the_numbers() {
    let mut open = open(&[by_region()]);
    let version = open.session.version();
    let mut txn = open.doc.transact_mut();
    let blocks =
        json!({ "blocks": [{ "at": "Main!A8", "values": [["=IFERROR(1/A6,1)", "=1/A6"]] }] });
    let mut out =
        build::write_range(&mut open.session, &mut txn, &Call::direct(&version), blocks).unwrap();
    drop(txn);
    assert!(out.get("errors").is_none(), "{out}");
    // The answer is brought up to date with what the cells show by then.
    out["errors"] = json!([{ "cell": "Main!A8", "error": "#GETTING_DATA" }]);
    build::settle(&open.session, &mut out);
    assert!(out.get("errors").is_none(), "{out}");
}

#[test]
fn an_answer_names_only_the_errors_of_its_own_suggestion() {
    let mut open = open(&[]);
    open.put("H1", Some(Content::Number(1.0))).unwrap();
    open.put("H2", Some(Content::Formula("=1/H1".into()))).unwrap();
    let mut write = |at: &str, value: Value, seed: u64| {
        let args = json!({ "blocks": [{ "at": at, "values": value }] });
        let stamp = Stamp { author: Author::claude(), now: "2027-01-05T09:00:00Z".into(), seed };
        let version = open.session.version();
        let about = json!({ "version": version, "mode": "suggest", "reason": "Checked" });
        let Value::Object(mut about) = about else { unreachable!() };
        let call = Call::read(Kind::Content, &mut about, stamp).unwrap();
        let mut txn = open.doc.transact_mut();
        let out = land(&mut open.session, &mut txn, build::write_range, &call, args).unwrap();
        drop(txn);
        let mut again = out.clone();
        build::settle(&open.session, &mut again);
        assert_eq!(out.get("errors"), again.get("errors"));
        out
    };
    let first = write("Main!H1", json!(0), 1);
    assert_eq!(first["errors"][0]["cell"], "Main!H2", "{first}");
    let next = write("Main!H9", json!("Notes"), 2);
    assert!(next["suggestion"].is_string() && next.get("errors").is_none(), "{next}");
    // What goes on in an earlier suggestion has errors of its own as well.
    let more = write("Main!H9", json!("=1/0"), 3);
    assert_eq!(more["errors"][0]["cell"], "Main!H9", "{more}");
}

#[test]
fn a_source_can_go_with_a_pivot_of_another_suggestion() {
    let source = json!({ "version": 1, "name": "Rides", "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }] });
    let by_ride = json!({ "version": 1, "name": "All", "source": "Rides", "at": "Main!T1",
        "values": [{ "column": "Rides", "as": "sum" }] });
    let mut open = open(&[("data/rides.json", source), ("pivots/all.json", by_ride)]);
    let mut remove = |path: &str, seed: u64| {
        let why = Why { reason: "Not used".into(), batch: None };
        let stamp = Stamp { author: Author::claude(), now: "2027-01-05T09:00:00Z".into(), seed };
        let version = open.session.version();
        let gone = |draft: &mut Draft| {
            draft.drop_part(path);
            Ok(())
        };
        let mut txn = open.doc.transact_mut();
        let touched = |_: &Session| Ok(Vec::new());
        let made = open.session.propose(&mut txn, &version, (&why, &stamp), touched, gone);
        let id = made.unwrap().1.id.unwrap();
        let all = open.session.suggestions();
        let fits = all.iter().flat_map(|open| &open.changes).all(|fit| fit.stale.is_none());
        (id, fits)
    };
    let (pivot, _) = remove("pivots/all.json", 1);
    let (source, fits) = remove("data/rides.json", 2);
    assert!(fits, "{:?}", open.session.suggestions());
    // Alone it still cannot, and says why. With the pivot it can.
    let mut txn = open.doc.transact_mut();
    let alone = open.session.settle(&mut txn, &[Pick::all(source.clone())], true).unwrap();
    assert!(alone.skipped[0].2.contains("source of All"), "{:?}", alone.skipped);
    let both = [Pick::all(pivot), Pick::all(source)];
    let done = open.session.settle(&mut txn, &both, true).unwrap();
    assert!(done.skipped.is_empty() && done.done.len() == 2, "{done:?}");
}

/// Suggests a change, as Claude does.
fn suggest(
    open: &mut Open,
    change: impl FnOnce(&mut Draft) -> Result<(), Refused>,
) -> Result<Suggested, Refused> {
    let why = Why { reason: "South was counted twice".into(), batch: None };
    let stamp = Stamp { author: Author::claude(), now: "2027-01-05T09:00:00Z".into(), seed: 7 };
    let version = open.session.version();
    let mut txn = open.doc.transact_mut();
    let nothing = |_: &Session| Ok(Vec::new());
    Ok(open.session.propose(&mut txn, &version, (&why, &stamp), nothing, change)?.1)
}

fn typed(cells: &[(&str, Content)]) -> impl FnOnce(&mut Draft) -> Result<(), Refused> + use<> {
    let line = |(a1, content): &(&str, Content)| {
        (a1.parse::<CellPos>().unwrap(), CellLine::new(content.clone()))
    };
    let cells: Vec<_> = cells.iter().map(line).collect();
    |draft| {
        draft.sheet("main").unwrap().cells.extend(cells);
        Ok(())
    }
}

fn accept(open: &mut Open, part: Part) -> Settled {
    let id = open.session.suggestions()[0].id.clone();
    let picks = [Pick { id, part }];
    open.session.settle(&mut open.doc.transact_mut(), &picks, true).unwrap()
}

#[test]
fn a_suggestion_holds_what_was_typed_and_never_a_result() {
    let mut open = open(&[by_region()]);
    let Refused(why) = suggest(&mut open, typed(&[("F2", Content::Number(1.0))])).unwrap_err();
    assert!(why.contains("result of ByRegion"), "{why}");
    let made = suggest(&mut open, typed(&[("C3", Content::Number(5.0))])).unwrap();
    assert_eq!(made.places, ["Main!C3"]);
    // What reads the pivot shows what the change does to it.
    assert_eq!(open.value("A6"), number(70.0));
    let after = open.session.suggested().unwrap();
    assert_eq!(after.value("main", "A6".parse::<CellPos>().unwrap()), number(25.0));
}

#[test]
fn a_suggestion_no_longer_fits_where_a_result_came_since() {
    let mut open = open(&[]);
    let note = || Content::Text("Checked".into());
    suggest(&mut open, typed(&[("F2", note()), ("F9", note()), ("F8", note())])).unwrap();
    let (path, value) = by_region();
    open.change(|draft| *draft.part(path) = value.as_object().unwrap().clone()).unwrap();
    let stale = |open: &Open| -> Vec<bool> {
        open.session.suggestions()[0].changes.iter().map(|fit| fit.stale.is_some()).collect()
    };
    assert_eq!(stale(&open), [true, false]);
    let done = accept(&mut open, Part::All);
    assert!(done.skipped[0].2.contains("filled by ByRegion now"), "{:?}", done.skipped);
    assert_eq!(open.value("F9"), CellValue::Text("Checked".into()));
    assert_eq!(stale(&open), [true]);
}

#[test]
fn a_suggestion_can_type_where_it_takes_a_pivot_away() {
    let mut open = open(&[by_region()]);
    suggest(&mut open, |draft| {
        draft.drop_part("pivots/by-region.json");
        typed(&[("E1", Content::Number(1.0))])(draft)
    })
    .unwrap();
    let after = open.session.suggested().unwrap();
    assert_eq!(after.value("main", CellPos::new(1, 5)), number(1.0));
    // The cell alone would be typed over the result.
    let key = |open: &Open, file: bool| {
        let changes = &open.session.suggestions()[0].changes;
        changes.iter().find(|fit| fit.key.starts_with("cells") != file).unwrap().key.clone()
    };
    let cell = Part::Key(key(&open, false));
    assert!(accept(&mut open, cell).done.is_empty());
    assert_eq!(accept(&mut open, Part::All).skipped, []);
    assert_eq!(open.value("E1"), number(1.0));
}

#[test]
fn a_formula_waits_for_the_pivot_it_reads() {
    let mut open = open(&[]);
    let (path, value) = by_region();
    suggest(&mut open, |draft| {
        *draft.part(path) = value.as_object().unwrap().clone();
        typed(&[("A9", Content::Formula("=SUM(ByRegion[Sales])".into()))])(draft)
    })
    .unwrap();
    let changes = open.session.suggestions()[0].changes.clone();
    let cell = changes.iter().find(|fit| fit.key.starts_with("cells")).unwrap().key.clone();
    let done = accept(&mut open, Part::Key(cell));
    assert_eq!(done.skipped[0].2, "It uses ByRegion, which is only suggested so far");
    assert_eq!(accept(&mut open, Part::All).skipped, []);
    assert_eq!(open.value("A9"), number(70.0));
}

#[test]
fn only_a_suggestion_that_reaches_a_filter_asks_a_file_again() {
    let source = json!({ "version": 1, "name": "Rides", "at": "Main!J1",
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" }, "confirmed": true,
        "columns": [{ "name": "Day", "type": "date" }, { "name": "Station", "type": "text" },
            { "name": "Rider", "type": "text" }, { "name": "Rides", "type": "number" }] });
    let by_station = json!({ "version": 1, "name": "ByStation", "source": "Rides", "at": "Main!T1",
        "rows": [{ "column": "Rider" }], "values": [{ "column": "Rides", "as": "sum" }],
        "filters": [{ "column": "Station", "op": "equal", "value": { "ref": "Main!S1" } }] });
    let asked = |formula: &str, at: &str| {
        let parts =
            [("data/rides.json", source.clone()), ("pivots/by-station.json", by_station.clone())];
        let mut open = open(&parts);
        open.put("S1", Some(Content::Formula(formula.into()))).unwrap();
        open.answer();
        let before = questions(&open.session).len();
        suggest(&mut open, typed(&[(at, Content::Text("South".into()))])).unwrap();
        questions(&open.session).len() - before
    };
    // The filter reads S1, which reads C6.
    assert_eq!(asked("=C6", "C6"), 1);
    assert_eq!(asked("=C6", "S1"), 1);
    assert_eq!(asked("=C6", "A20"), 0);
    // So does a name in a formula on the way, and no other name.
    for (name, more) in [("Chosen", 1), ("Other", 0)] {
        let parts =
            [("data/rides.json", source.clone()), ("pivots/by-station.json", by_station.clone())];
        let mut open = open(&parts);
        let named =
            |to: &str| json!([{ "name": "Chosen", "ref": to }, { "name": "Other", "ref": to }]);
        let names = named("Main!$C$6");
        open.change(|draft| drop(draft.book.insert("names".into(), names))).unwrap();
        open.put("S1", Some(Content::Formula("=Chosen".into()))).unwrap();
        open.answer();
        let before = questions(&open.session).len();
        let change = |draft: &mut Draft| {
            for entry in draft.book["names"].as_array_mut().unwrap() {
                if entry["name"] == name {
                    entry["ref"] = "Main!$B$2".into();
                }
            }
            Ok(())
        };
        suggest(&mut open, change).unwrap();
        assert_eq!(questions(&open.session).len() - before, more, "{name}");
    }
}

#[test]
fn a_file_holds_pivots_as_formulas_and_linked_rows_as_a_table() {
    let trips = json!({
        "version": 1, "name": "Trips", "at": "Main!E10", "confirmed": true,
        "source": { "path": "examples/no-such-file.csv", "format": "csv" },
        "columns": [{ "name": "a", "type": "text" }]
    });
    let mut open = open(&[
        ("pivots/by-region.json", pivot("ByRegion", "Main!E1", json!({ "totals": true }))),
        (
            "pivots/first.json",
            pivot(
                "First",
                "Main!I1",
                json!({
                    "columns": [{ "column": "Quarter" }],
                    "values": [{ "column": "Sales", "as": "sum" }, { "column": "Sales", "as": "distinct" }],
                    "filters": [{ "column": "Region", "op": "equal", "value": { "ref": "Main!C6" } }]
                }),
            ),
        ),
        ("data/trips.json", trips),
    ]);
    open.answer();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let formula = |at: &str| match &book.sheets["main"].cells.cells[&at.parse().unwrap()].content {
        Content::Formula(formula) => formula.clone(),
        other => format!("{other:?}"),
    };
    assert_eq!(formula("F2"), "=SUMIFS(Sales[Sales],Sales[Region],$E2)");
    assert_eq!(formula("F4"), "=SUM(Sales[Sales])");
    assert_eq!(
        formula("J2"),
        "=SUMIFS(Sales[Sales],Sales[Region],$I2,Sales[Quarter],\"=Q1\",Sales[Region],\"=North\")"
    );
    assert_eq!(formula("K2"), "Number(1.0)");
    assert_eq!(book.tables["pivots-by-region"].range, "Main!E1:F4");
    assert!(book.pivots.is_empty());
    // The cells of the missing rows are in what B6 adds up.
    assert_eq!(notes.len(), 4, "{notes:?}");
    assert!(notes[3].contains("no formula in Main!B6,"), "{notes:?}");
    assert!(notes[0].contains("Trips at Main!E10 are missing"), "{notes:?}");
    assert!(notes[2].contains("Q1: Distinct count of Sales"), "{notes:?}");
    assert!(book.data["trips"].at.is_none());
}

#[test]
fn a_file_keeps_the_error_of_a_formula_over_rows_that_are_not_all_there() {
    let rides = json!({
        "version": 1, "name": "Rides", "at": "Main!E1", "rows": 2, "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }]
    });
    let mut open = open(&[("data/rides.json", rides)]);
    open.put("A8", Some(Content::Formula("=SUM(Rides[Rides])".into()))).unwrap();
    open.answer();
    assert!(open.session.blocks()[0].cut_from.is_some(), "{:?}", open.session.blocks());
    let (book, notes) = sheet_live::export::for_file(&open.session);
    for at in ["B6", "A8"] {
        let line = &book.sheets["main"].cells.cells[&at.parse().unwrap()];
        assert!(matches!(line.content, Content::Error(_)), "{line:?}");
    }
    assert!(notes.iter().any(|note| note.contains("Main!B6")), "{notes:?}");
}

#[test]
fn a_file_leaves_out_what_reads_a_source_it_has_no_table_for() {
    let rides = json!({
        "version": 1, "name": "Rides", "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }]
    });
    let mut open = open(&[("data/rides.json", rides)]);
    open.change(|draft| {
        let names = [("AllRides", "=SUM(Rides[Rides])"), ("Twice", "=AllRides*2"), ("Two", "=Rate")];
        let mut names: Vec<Value> =
            names.iter().map(|(name, formula)| json!({ "name": name, "ref": formula })).collect();
        // On its own sheet, a name can be another one.
        names.push(json!({ "name": "Rate", "ref": "=2" }));
        names.push(json!({ "name": "Rate", "ref": "=AllRides", "sheet": "main" }));
        let rule = |formula| {
            json!({ "range": "A1:A3", "rule": "formula", "formula": formula, "style": "good" })
        };
        let rules = json!([rule("=C1>AllRides"), rule("=C1>2")]);
        draft.part("sheets/main.json").insert("conditional".into(), rules);
        draft.book.insert("names".into(), names.into());
    })
    .unwrap();
    open.put("A8", Some(Content::Formula("=SUM(Rides[Rides])".into()))).unwrap();
    open.put("A9", Some(Content::Formula("=IFERROR(Twice,0)".into()))).unwrap();
    open.answer();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    for at in ["A8", "A9"] {
        let line = &book.sheets["main"].cells.cells[&at.parse().unwrap()];
        assert!(matches!(line.content, Content::Error(_)), "{line:?}");
    }
    let names: Vec<&str> = book.workbook.names.iter().map(|name| name.name.as_str()).collect();
    assert_eq!(names, ["AllRides", "Twice", "Two", "Rate", "Rate"]);
    let refers: Vec<&str> =
        book.workbook.names.iter().map(|name| name.refers_to.as_str()).collect();
    assert_eq!(refers, ["=#REF!", "=#REF!", "=Rate", "=2", "=#REF!"]);
    assert_eq!(book.sheets["main"].settings.conditional.len(), 1);
    assert!(
        notes.iter().any(|note| note
            .contains("the name AllRides, the name Twice, the name Rate, a rule on Main!A1:A3")),
        "{notes:?}"
    );
}

#[test]
fn a_pivot_keeps_its_numbers_where_excel_takes_an_empty_text_for_a_filled_cell() {
    let filled = json!({ "filters": [{ "column": "Region", "op": "notEqual", "value": "" }] });
    let mut open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", filled))]);
    let note = |open: &Open| sheet_live::export::for_file(&open.session).1.join(" ");
    assert!(note(&open).contains("is a table of formulas"), "{}", note(&open));
    open.put("A2", Some(Content::Formula("=\"\"".into()))).unwrap();
    open.answer();
    assert!(note(&open).contains("is plain numbers in the file"), "{}", note(&open));
    // A code that is a text is a number for the filter.
    let coded = json!({ "filters": [{ "column": "Region", "op": "notEqual", "value": 5 }] });
    let coded = pivot("ByRegion", "Main!E1", coded);
    open.change(|draft| *draft.part("pivots/by-region.json") = coded.as_object().unwrap().clone())
        .unwrap();
    open.put("A2", Some(Content::Text("5".into()))).unwrap();
    assert!(note(&open).contains("Excel can take some texts"), "{}", note(&open));
}

#[test]
fn a_file_has_only_tables_that_excel_takes() {
    let plan = json!({
        "version": 1, "name": "Plan", "ref": "Main!H1:J20", "columns": ["One", "Two", "Three"]
    });
    let unread = json!({ "version": 1, "name": "Rides", "columns": 5 });
    let nowhere =
        json!({ "filters": [{ "column": "Region", "op": "equal", "value": "x" }], "totals": true });
    let bare = json!({
        "rows": [], "columns": [{ "column": "Quarter" }],
        "filters": [{ "column": "Region", "op": "equal", "value": "x" }]
    });
    let mut open = open(&[
        ("tables/plan.json", plan),
        ("data/rides.json", unread),
        ("pivots/a.json", pivot("ByRegion", "Main!E1", json!({}))),
        ("pivots/b.json", pivot("byregion", "Main!E12", json!({}))),
        ("pivots/c.json", pivot("InPlan", "Main!H8", json!({}))),
        ("pivots/d.json", pivot("Nowhere", "Main!M1", nowhere)),
        ("pivots/f.json", pivot("Bare", "Main!Y1", bare)),
    ]);
    open.put("A2", Some(Content::Text("x".repeat(300).into()))).unwrap();
    let across = json!({ "rows": [{ "column": "Quarter" }], "columns": [{ "column": "Region" }] });
    let across = pivot("Across", "Main!Q1", across);
    open.change(|draft| *draft.part("pivots/e.json") = across.as_object().unwrap().clone())
        .unwrap();
    open.put("A8", Some(Content::Formula("=SUM(Rides[Rides])".into()))).unwrap();
    open.answer();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let names: Vec<&str> = book.tables.values().map(|table| table.name.as_str()).collect();
    assert_eq!(names, ["ByRegion", "Nowhere", "Plan", "Sales"], "{notes:?}");
    let all = notes.join(" ");
    for part in [
        "byregion at Main!E12:F15 are not a table in the file, because something else has its name",
        "they stand in the table Plan",
        "more than 255 characters",
        "because they have no columns",
        "because no row passes its filters",
        "no formula in Main!A8",
    ] {
        assert!(all.contains(part), "{part}: {notes:?}");
    }
}

#[test]
fn a_file_says_which_cells_of_a_pivot_stay_empty() {
    let least = json!({
        "columns": [{ "column": "Quarter" }], "values": [{ "column": "Sales", "as": "min" }]
    });
    let open = open(&[("pivots/least.json", pivot("Least", "Main!E1", least))]);
    let blanks = (2..4).flat_map(|row| (6..8).map(move |col| CellPos::new(row, col)));
    assert_eq!(blanks.filter(|at| open.session.value("main", *at) == CellValue::Blank).count(), 1);
    let (_, notes) = sheet_live::export::for_file(&open.session);
    assert!(notes[0].ends_with("stay empty when their rows change."), "{notes:?}");
    assert!(!notes[0].contains("are values"), "{notes:?}");
}

#[test]
fn a_file_keeps_what_does_not_read_a_source_it_lacks() {
    let linked = |name: &str, at: Option<&str>| {
        let mut data = json!({
            "version": 1, "name": name, "confirmed": true, "rows": 2,
            "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
            "columns": [{ "name": "Rides", "type": "number" }]
        });
        if let Some(at) = at {
            data["at"] = at.into();
        }
        data
    };
    let plan =
        json!({ "version": 1, "name": "Plan", "ref": "Main!H1:I20", "columns": ["One", "Two"] });
    let chart = json!({
        "version": 1, "type": "column", "categories": "InPlan[Region]",
        "series": [
            { "name": { "ref": "InPlan" }, "values": "InPlan[Sales]" },
            { "name": "Rides", "values": "Rides[Rides]" }
        ]
    });
    let mut open = open(&[
        ("data/count.json", linked("Count", None)),
        ("data/total.json", linked("total", None)),
        ("data/rides.json", linked("Rides", Some("Main!T1"))),
        ("tables/plan.json", plan),
        ("pivots/in-plan.json", pivot("InPlan", "Main!H8", json!({}))),
        ("pivots/odd.json", pivot("By region", "Main!M1", json!({}))),
        ("charts/sales.json", chart),
    ]);
    open.change(|draft| {
        let names = json!([
            { "name": "Part", "ref": "=SUM(Main!$T$1:$T$9)" },
            { "name": "Place", "ref": "=Main!$T$1:$T$3" }
        ]);
        draft.book.insert("names".into(), names);
        let rule = |formula| {
            json!({ "range": "A1:A3", "rule": "formula", "formula": formula, "style": "good" })
        };
        let whole = json!({
            "range": "B1:B1048576", "rule": "formula", "formula": "=T2>5", "style": "good"
        });
        let rules = json!([rule("=SUM($T:$T)>0"), rule("=C1>5"), rule("=S1>5"), rule("=A1+$A$1+T3>0"), rule("=T2>5"), whole]);
        draft.part("sheets/main.json").insert("conditional".into(), rules);
    })
    .unwrap();
    for (at, formula) in [
        ("A8", "=COUNT(C2:C4)"),
        ("A9", "=LET(total,SUM(C2:C4),total/2)"),
        ("K8", "=SORT(InPlan[Sales])"),
        ("A10", "=SUM(InPlan[Sales])"),
        ("A11", "=A10*2"),
        ("A12", "=IFERROR(SUM(K8#),0)"),
        ("A13", "=100/K9"),
    ] {
        open.put(at, Some(Content::Formula(formula.into()))).unwrap();
    }
    open.answer();
    let styled = CellLine { style: Some("good".into()), ..CellLine::new(Content::Blank) };
    open.change(|draft| {
        draft.sheet("main").unwrap().put("K9".parse().unwrap(), Some(styled));
    })
    .unwrap();
    let shown = [open.value("K8"), open.value("K9")];
    assert!(shown.iter().all(|value| matches!(value, CellValue::Number(_))), "{shown:?}");
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let main = &book.sheets["main"];
    let content = |at: &str| main.cells.cells[&at.parse().unwrap()].content.clone();
    assert!(matches!(content("A8"), Content::Formula(_)), "{notes:?}");
    assert!(matches!(content("A9"), Content::Formula(_)), "{notes:?}");
    for (at, value) in ["K8", "K9"].into_iter().zip(shown) {
        assert!(
            matches!((content(at), value), (Content::Number(a), CellValue::Number(b)) if a == b)
        );
    }
    let names: Vec<&str> = book.workbook.names.iter().map(|name| name.refers_to.as_str()).collect();
    assert_eq!(names, ["=#REF!", "=Main!$T$1:$T$3"]);
    assert_eq!(main.settings.conditional.len(), 2);
    let chart = &book.charts["sales"];
    assert_eq!(chart.categories.as_deref(), Some("Main!H9:H10"));
    assert_eq!(chart.series[0].values, "Main!I9:I10");
    assert_eq!(chart.series.len(), 1);
    assert_eq!(chart.series[0].name.as_ref().unwrap().cell(), Some("Main!H8"));
    assert!(notes.iter().any(|note| note.ends_with("not in it: sales.")), "{notes:?}");
    assert!(matches!(content("A10"), Content::Number(_)), "{notes:?}");
    assert!(matches!(content("A11"), Content::Formula(_)), "{notes:?}");
    assert_eq!(content("A12"), Content::Number(70.0));
    assert!(matches!(content("A13"), Content::Formula(_)), "{notes:?}");
    assert_eq!(main.cells.cells[&"K9".parse().unwrap()].style.as_deref(), Some("good"));
    assert!(notes.join(" ").contains("a table is named with the letters A to Z"), "{notes:?}");
}

#[test]
fn a_file_does_not_take_one_pivot_for_another_with_its_name() {
    let plan =
        json!({ "version": 1, "name": "Plan", "ref": "Main!H1:I20", "columns": ["One", "Two"] });
    let north = json!({ "filters": [{ "column": "Region", "op": "equal", "value": "North" }] });
    let mut open = open(&[
        ("tables/plan.json", plan),
        ("pivots/a.json", pivot("ByRegion", "Main!H8", json!({}))),
        ("pivots/b.json", pivot("ByRegion", "Main!M1", north)),
    ]);
    open.put("A8", Some(Content::Formula("=SUM(ByRegion[Sales])".into()))).unwrap();
    let shown = open.value("A8");
    let (book, notes) = sheet_live::export::for_file(&open.session);
    assert!(book.tables.values().all(|table| table.name != "ByRegion"), "{notes:?}");
    let content = &book.sheets["main"].cells.cells[&"A8".parse().unwrap()].content;
    assert!(
        matches!((content, &shown), (Content::Number(a), CellValue::Number(b)) if a == b),
        "{content:?} {shown:?}"
    );
}

#[test]
fn a_file_holds_a_filled_column_over_a_source_it_lacks() {
    let rides = json!({
        "version": 1, "name": "Rides", "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }]
    });
    let mut open = open(&[("data/rides.json", rides)]);
    let formula = Content::Formula("=SUM(Rides[Rides])+ROW()".into());
    open.change(|draft| {
        let fill = Some(sheet_model::cells::Fill { rows: 20_000, cols: 1 });
        let line = CellLine { fill, ..CellLine::new(formula) };
        draft.sheet("main").unwrap().cells.insert("P1".parse().unwrap(), line);
    })
    .unwrap();
    let (book, _) = sheet_live::export::for_file(&open.session);
    let last = &book.sheets["main"].cells.cells[&"P20000".parse().unwrap()].content;
    assert!(matches!(last, Content::Error(_)), "{last:?}");
}

#[test]
fn a_file_keeps_formulas_that_never_show_the_same_twice() {
    let rides = json!({
        "version": 1, "name": "Rides", "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }]
    });
    let mut open = open(&[("data/rides.json", rides)]);
    let formula = Content::Formula("=OFFSET(C2,0,0)*RAND()".into());
    let pos = "A8".parse().unwrap();
    let mut txn = open.doc.transact_mut();
    let change = |draft: &mut Draft| {
        draft.sheet("main").unwrap().put(pos, Some(CellLine::new(formula)));
        Ok(())
    };
    open.session.change(&mut txn, change).unwrap();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let content = &book.sheets["main"].cells.cells[&pos].content;
    assert!(matches!(content, Content::Formula(_)), "{content:?} {notes:?}");
}

#[test]
fn a_file_keeps_the_value_of_a_formula_over_a_table_that_does_not_read() {
    let costs = json!({
        "version": 1, "name": "Costs", "ref": "Main!A1:C4", "banded": "yes",
        "columns": ["Region", "Quarter", "Sales"]
    });
    let mut open = open(&[("tables/costs.json", costs)]);
    open.put("A8", Some(Content::Formula("=SUM(Costs[Sales])".into()))).unwrap();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    assert!(!book.tables.contains_key("costs"));
    assert!(notes[0].contains("tables/costs.json"), "{notes:?}");
    let content = &book.sheets["main"].cells.cells[&"A8".parse().unwrap()].content;
    assert!(!matches!(content, Content::Formula(_)), "{content:?}");
}

#[test]
fn a_file_tells_formulas_that_change_by_themselves_from_those_that_lost_something() {
    let plan =
        json!({ "version": 1, "name": "Plan", "ref": "Main!H1:I20", "columns": ["One", "Two"] });
    let mut open = open(&[
        ("tables/plan.json", plan),
        ("pivots/in-plan.json", pivot("InPlan", "Main!H8", json!({}))),
    ]);
    let mut txn = open.doc.transact_mut();
    let change = |draft: &mut Draft| {
        for (at, formula) in [
            ("K8", "=SORT(InPlan[Sales])"),
            ("A12", "=IFERROR(SUM(K8#),0)*(1+RAND())"),
            ("P1", "=SEQUENCE(RANDBETWEEN(2,9))"),
            ("J9", "=K9*2"),
            ("R1", "=SUBTOTAL(9,InPlan[Sales])"),
            ("R2", "=SUBTOTAL(9,R1:R1)+1"),
            ("R3", "=ISFORMULA(I9)"),
            ("S4", "=SUBTOTAL(9,K8#)"),
            ("S5", "=SUBTOTAL(9,S4:S4,C2)"),
            ("R4", "=RANDBETWEEN(1,2)"),
            ("R5", "=OFFSET(C1,R4,0)"),
            ("R6", "=IFERROR(SUM(INDIRECT(\"InPlan[Sales]\")),0)"),
        ] {
            let line = CellLine::new(Content::Formula(formula.into()));
            draft.sheet("main").unwrap().put(at.parse().unwrap(), Some(line));
        }
        Ok(())
    };
    open.session.change(&mut txn, change).unwrap();
    let rules = |draft: &mut Draft| {
        let rule = |formula| json!({ "range": "A1:A3", "rule": "formula", "formula": formula, "style": "good" });
        let told = "=IFERROR(SUM(INDIRECT(\"InPlan[Sales]\")),0)>50";
        let rules = json!([rule(told), rule("=SUM(OFFSET(C1,1,0),0*LEN(\"not InPlan\"))>50")]);
        draft.part("sheets/main.json").insert("conditional".into(), rules);
        Ok(())
    };
    open.session.change(&mut txn, rules).unwrap();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    assert_eq!(book.sheets["main"].settings.conditional.len(), 1);
    let cells = &book.sheets["main"].cells.cells;
    let content = |at: &str| cells.get(&at.parse().unwrap()).map(|line| &line.content);
    assert!(matches!(content("K9"), Some(Content::Number(_))), "{notes:?}");
    assert!(matches!(content("A12"), Some(Content::Number(_))), "{notes:?}");
    assert!(matches!(content("P1"), Some(Content::Formula(_))), "{notes:?}");
    assert_eq!(content("P2"), None);
    assert_eq!(content("R2"), Some(&Content::Number(1.0)));
    assert_eq!(content("S5"), Some(&Content::Number(10.0)));
    assert_eq!(content("R3"), Some(&Content::Bool(false)));
    assert!(matches!(content("R5"), Some(Content::Formula(_))), "{notes:?}");
    assert!(!matches!(content("R6"), Some(Content::Formula(_))), "{notes:?}");
}

#[test]
fn a_file_lacks_nothing_where_a_sheet_goes_by_another_name_than_its_id() {
    let book = json!({ "version": 1, "name": "Test", "sheets": [{ "id": "sheet-1" }] });
    let Value::Object(book) = book else { unreachable!() };
    let mut files = Files { book, ..Files::default() };
    files.sheets.insert("sheet-1".into(), SheetCells::read(CELLS).0);
    let table = json!({
        "version": 1, "name": "Sales", "ref": "Main!A1:C4", "columns": ["Region", "Quarter", "Sales"]
    });
    files.parts.insert("tables/sales.json".into(), table);
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let mut session = new_session();
    session.sync(&doc);
    let (_, notes) = sheet_live::export::for_file(&session);
    assert!(!notes.join(" ").contains("does not read"), "{notes:?}");
}

#[test]
fn a_pivot_has_formulas_over_cells_that_keep_their_value() {
    let plan =
        json!({ "version": 1, "name": "Plan", "ref": "Main!H1:I20", "columns": ["One", "Two"] });
    let costs =
        json!({ "version": 1, "name": "Costs", "ref": "Main!P1:Q3", "columns": ["Kind", "Cost"] });
    let by_kind = json!({
        "version": 1, "name": "ByKind", "source": "Costs", "at": "Main!S1",
        "rows": [{ "column": "Kind" }], "values": [{ "column": "Cost", "as": "sum" }]
    });
    let mut open = open(&[
        ("tables/plan.json", plan),
        ("tables/costs.json", costs),
        ("pivots/in-plan.json", pivot("InPlan", "Main!H8", json!({}))),
        ("pivots/by-kind.json", by_kind),
    ]);
    for (at, content) in [
        ("P1", Content::Text("Kind".into())),
        ("Q1", Content::Text("Cost".into())),
        ("P2", Content::Text("Rent".into())),
        ("Q2", Content::Formula("=SUM(InPlan[Sales])".into())),
        ("P3", Content::Text("Power".into())),
        ("Q3", Content::Number(5.0)),
    ] {
        open.put(at, Some(content)).unwrap();
    }
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let content = |at: &str| &book.sheets["main"].cells.cells[&at.parse().unwrap()].content;
    assert_eq!(*content("Q2"), Content::Number(70.0));
    assert!(matches!(content("T2"), Content::Formula(_)), "{notes:?}");
}

#[test]
fn a_file_keeps_the_look_of_cells_under_and_beside_a_pivot() {
    let mut open = open(&[]);
    open.change(|draft| {
        let fill = Some(sheet_model::cells::Fill { rows: 50, cols: 2 });
        let line = CellLine { fill, style: Some("good".into()), ..CellLine::new(Content::Blank) };
        draft.sheet("main").unwrap().cells.insert("H1".parse().unwrap(), line);
        let there = pivot("There", "Main!H1", json!({}));
        *draft.part("pivots/there.json") = there.as_object().unwrap().clone();
    })
    .unwrap();
    let (book, _) = sheet_live::export::for_file(&open.session);
    let look = book.sheets["main"].cells.at("H20".parse().unwrap()).and_then(|line| line.style);
    assert_eq!(look.as_deref(), Some("good"));
}

#[test]
fn a_linked_source_with_one_column_name_twice_is_no_table_in_a_file() {
    let rides = json!({
        "version": 1, "name": "Rides", "at": "Main!K1", "confirmed": true,
        "source": { "path": "examples/data/bike-rides.csv", "format": "csv" },
        "columns": [{ "name": "Rides", "type": "number" }, { "name": "rides", "type": "number" }]
    });
    let mut open = open(&[("data/rides.json", rides)]);
    open.answer();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    assert!(book.tables.values().all(|table| table.name != "Rides"), "{notes:?}");
}

#[test]
fn a_pivot_whose_amounts_cancel_out_has_formulas() {
    let mut open = open(&[("pivots/by-region.json", pivot("ByRegion", "Main!E1", json!({})))]);
    for (at, amount) in [("C2", 0.1), ("C3", 0.2), ("C4", -0.3)] {
        open.put(at, Some(Content::Number(amount))).unwrap();
        open.put(&at.replace('C', "A"), Some(Content::Text("North".into()))).unwrap();
    }
    let (_, notes) = sheet_live::export::for_file(&open.session);
    assert!(notes[0].contains("is a table of formulas"), "{notes:?}");
}

#[test]
fn a_file_keeps_the_value_of_a_formula_whose_name_does_not_read() {
    let mut open = open(&[]);
    open.change(|draft| {
        draft.book.insert("names".into(), json!([{ "name": "Rate", "ref": "=2" }]));
        draft.book.insert("state".into(), json!("a word of a later version"));
    })
    .unwrap();
    open.put("A8", Some(Content::Formula("=Rate*2".into()))).unwrap();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let content = &book.sheets["main"].cells.cells[&"A8".parse().unwrap()].content;
    assert_eq!(*content, Content::Number(4.0), "{notes:?}");
    open.put("A8", Some(Content::Formula("=IFERROR(Rate*2,0)".into()))).unwrap();
    let (book, notes) = sheet_live::export::for_file(&open.session);
    let content = &book.sheets["main"].cells.cells[&"A8".parse().unwrap()].content;
    assert_eq!(*content, Content::Number(4.0), "{notes:?}");
}
