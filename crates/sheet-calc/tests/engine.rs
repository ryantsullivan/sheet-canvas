//! The shared engine keeps the promises of `CalcEngine`, and calculates the example workbook.

use std::path::Path;

use sheet_calc::Engine;
use sheet_model::book::{Book, Files};
use sheet_model::calc::{CalcBook, CalcEngine, CalcError, CellEdit, CellInput, CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::files::PublishedValue;
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellValue, ErrorCode};

fn at(a1: &str) -> CellRef {
    CellRef { sheet: 0, cell: a1.parse().unwrap() }
}

fn number(n: f64) -> CellValue {
    CellValue::Number(n)
}

fn edit(a1: &str, input: impl Into<CellInput>) -> CellEdit {
    CellEdit { at: at(a1), input: input.into() }
}

/// An engine with one sheet, `A`, calculated. Cells are written as in JSON.
fn engine(cells: &str) -> Engine {
    let book: CalcBook =
        serde_json::from_str(&format!(r#"{{"sheets": [{{"name": "A", "cells": {cells}}}]}}"#))
            .unwrap();
    let mut engine = Engine::new();
    engine.load(&book).unwrap();
    engine.recalculate().unwrap();
    engine
}

fn example(name: &str) -> Book {
    let root = &Path::new("../../examples").join(name);
    let mut files = Files::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_string();
                files.insert(name, std::fs::read_to_string(path).unwrap());
            }
        }
    }
    Book::read(&files).unwrap().0
}

#[test]
fn the_example_calculates_to_what_it_publishes() {
    let book = example("bike-share.sheet");
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    let done = engine.recalculate().unwrap();
    assert_eq!(done.failed, []);

    let published = &book.published["plan"];
    let from: SheetRange = published.source.range.parse().unwrap();
    let sheet = book.sheet_order().iter().position(|id| book.sheet_name(id) == from.sheet).unwrap();
    let values = engine.values(RangeRef { sheet: sheet as u32, range: from.range }).unwrap();
    // The first row is the heads of the published columns.
    assert_eq!(values.len(), published.rows.len() + 1);
    for (row, expected) in values[1..].iter().zip(&published.rows) {
        for (value, expected) in row.iter().zip(expected) {
            match (value, expected) {
                (CellValue::Number(a), PublishedValue::Number(b)) => {
                    assert!((a - b).abs() < 1e-6, "{a} is not {b}");
                }
                (CellValue::Text(a), PublishedValue::Text(b)) => assert_eq!(a, b),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn the_dashboard_example_follows_its_filters() {
    let mut book = example("harbour-kayaks.sheet");
    let trips = &book.sheets["trips"].cells;
    let revenue = |region: Option<&str>| -> f64 {
        let rows = (2..=37).filter(|&row| {
            let at = trips.cells[&CellPos::new(row, 2)].content.clone();
            region.is_none_or(|r| at == Content::Text(r.into()))
        });
        let number = |row| match trips.cells[&CellPos::new(row, 4)].content {
            Content::Number(n) => n,
            _ => panic!("row {row} has no number"),
        };
        rows.map(number).sum()
    };
    let expected = [(None, revenue(None)), (Some("Islands"), revenue(Some("Islands")))];
    for (region, revenue) in expected {
        if let Some(region) = region {
            let cells = &mut book.sheets.get_mut("dashboard").unwrap().cells.cells;
            cells.get_mut(&CellPos::new(1, 2)).unwrap().content = Content::Text(region.into());
        }
        let mut engine = Engine::new();
        engine.load(&book.calc()).unwrap();
        assert_eq!(engine.recalculate().unwrap().failed, []);
        assert_eq!(engine.value(at("B7")).unwrap(), CellValue::Number(revenue));
        let CellValue::Text(said) = engine.value(at("B13")).unwrap() else { panic!("no takeaway") };
        assert!(said.starts_with("Revenue is ") && said.contains(" budget, at $"), "{said}");
    }
}

#[test]
fn a_load_reports_every_cell_with_a_value() {
    let book = r#"{"sheets": [{"name": "A", "cells":
        [["A1", 2], ["B1", {"formula": "=A1*2"}], ["C1", null], ["D1", "x"]]}]}"#;
    let mut engine = Engine::new();
    engine.load(&serde_json::from_str(book).unwrap()).unwrap();
    assert_eq!(engine.recalculate().unwrap().changed, [at("A1"), at("B1"), at("D1")]);
    assert_eq!(engine.recalculate().unwrap().changed, []);

    engine.set_cells(&[edit("A1", number(3.0)), edit("D1", CellValue::Blank)]).unwrap();
    assert_eq!(engine.recalculate().unwrap().changed, [at("A1"), at("B1"), at("D1")]);
    assert_eq!(engine.value(at("B1")).unwrap(), number(6.0));
    assert_eq!(engine.value(at("D1")).unwrap(), CellValue::Blank);
}

#[test]
fn a_formula_that_cannot_be_calculated_says_so() {
    let mut engine = engine(
        r#"[["A1", {"formula": "=1+"}], ["A2", {"formula": "=CUBEVALUE(1)"}], ["A3", {"formula": "=A3"}],
            ["B1", {"formula": "=IFERROR(A1,0)"}]]"#,
    );
    let error = |a1: &str| match engine.value(at(a1)).unwrap() {
        CellValue::Error { error } => error,
        other => panic!("{a1} is {other:?}"),
    };
    assert_eq!(error("A1"), ErrorCode::Unreadable);
    assert_eq!(error("A2"), ErrorCode::Unsupported);
    assert_eq!(error("A3"), ErrorCode::Circular);
    assert_eq!(error("B1"), ErrorCode::Unreadable, "a failure does not become a number");
    let failed = engine.recalculate().unwrap().failed;
    let cells: Vec<CellRef> = failed.iter().map(|f| f.at).collect();
    assert_eq!(cells, [at("A1"), at("A2"), at("A3")]);
    assert!(failed[1].why.contains("CUBEVALUE"), "{failed:?}");
}

#[test]
fn an_error_the_engine_has_no_name_for_is_kept() {
    let mut engine =
        engine(r##"[["A1", {"error": "#FIELD!"}], ["B1", {"formula": "=A1+1"}], ["C1", 1]]"##);
    let field = CellValue::error(ErrorCode::Field);
    assert_eq!(engine.value(at("A1")).unwrap(), field);
    assert!(matches!(engine.value(at("B1")).unwrap(), CellValue::Error { .. }));
    let row = RangeRef { sheet: 0, range: "A1:C1".parse().unwrap() };
    assert_eq!(engine.values(row).unwrap()[0][0], field);

    // One such error for another is a change, and the same one is not.
    engine.set_cells(&[edit("A1", ErrorCode::Blocked)]).unwrap();
    assert_eq!(engine.recalculate().unwrap().changed, [at("A1")]);
    engine.set_cells(&[edit("A1", ErrorCode::Blocked)]).unwrap();
    assert_eq!(engine.recalculate().unwrap().changed, []);
    engine.set_cells(&[edit("A1", number(1.0))]).unwrap();
    assert_eq!(engine.recalculate().unwrap().changed, [at("A1"), at("B1")]);
    assert_eq!(engine.value(at("A1")).unwrap(), number(1.0));
}

#[test]
fn what_reads_an_unknown_range_is_an_error() {
    let mut book = Book::new("A");
    let text = "# sheet: A\nA1   1  fill:A1:C1000000\nE1   =IFERROR(SUM(B5:B6),0)\nE2   =1+1\n";
    book.add_sheet("a", "A").unwrap().cells = sheet_model::cells::SheetCells::read(text).0;
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("E1")).unwrap(), CellValue::error(ErrorCode::Unreadable));
    assert_eq!(engine.value(at("E2")).unwrap(), number(2.0));
}

#[test]
fn precedents_and_dependents_follow_names() {
    let book = r#"{"sheets": [{"name": "A", "cells": [["A1", 2], ["B1", {"formula": "=Rate*SUM(A1:A3)"}]]}],
        "names": [{"name": "Rate", "formula": "=A!$A$1"}]}"#;
    let mut engine = Engine::new();
    engine.load(&serde_json::from_str(book).unwrap()).unwrap();
    engine.recalculate().unwrap();
    let read: Vec<String> =
        engine.precedents(at("B1")).unwrap().iter().map(|r| r.range.to_string()).collect();
    assert_eq!(read, ["A1", "A1:A3"]);
    assert_eq!(engine.dependents(at("A1")).unwrap(), [at("B1")]);
    assert_eq!(engine.precedents(at("A1")).unwrap(), []);
}

#[test]
fn a_preview_leaves_the_workbook_alone() {
    let mut engine = engine(r#"[["A1", 21], ["B1", {"formula": "=2*A1"}]]"#);
    engine.set_cells(&[edit("A1", number(1.0))]).unwrap();
    let impact = engine.preview(&[edit("A1", number(5.0))], &[at("B1")]).unwrap();
    assert_eq!((&impact[0].before, &impact[0].after), (&number(2.0), &number(10.0)));
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("B1")).unwrap(), number(2.0));
}

#[test]
fn a_sheet_that_is_not_there_is_an_error() {
    let mut empty = Engine::new();
    empty.load(&CalcBook::default()).unwrap();
    assert_eq!(empty.recalculate().unwrap(), Default::default());
    assert_eq!(empty.value(at("A1")), Err(CalcError::NoSheet(0)));

    let mut engine = engine(r#"[["A1", 1]]"#);
    let far = CellRef { sheet: 7, ..at("A1") };
    let edits = [edit("A1", number(2.0)), CellEdit { at: far, input: number(1.0).into() }];
    assert_eq!(engine.set_cells(&edits), Err(CalcError::NoSheet(7)));
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("A1")).unwrap(), number(1.0), "no edit is made");
    // A workbook that cannot be loaded leaves the one before it.
    let twice = r#"{"sheets": [{"name": "A", "cells": []}, {"name": "a", "cells": []}]}"#;
    assert!(engine.load(&serde_json::from_str(twice).unwrap()).is_err());
    assert_eq!(engine.value(at("A1")).unwrap(), number(1.0));
}

#[test]
fn a_workbook_with_clashes_still_calculates() {
    let mut book = Book::new("A");
    for (id, cells) in [("a", "A1   1\n"), ("b", "A1   2\n"), ("c", "A1   =A!A1+Rate\n")] {
        let text = format!("# sheet: {}\n{cells}", if id == "c" { "Bad/name" } else { "A" });
        book.add_sheet(id, "").unwrap().cells = sheet_model::cells::SheetCells::read(&text).0;
    }
    for refers_to in ["A!A1", "A!B1"] {
        book.workbook.names.push(sheet_model::files::DefinedName {
            name: "Rate".into(),
            refers_to: refers_to.into(),
            sheet: None,
            note: None,
            other: Default::default(),
        });
    }
    let table = r#"{ "version": 1, "name": "T", "ref": "A!A1:C4", "columns": ["One"] }"#;
    book.tables.insert("t".into(), serde_json::from_str(table).unwrap());
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    engine.recalculate().unwrap();
    assert_eq!(engine.value(CellRef { sheet: 1, ..at("A1") }).unwrap(), number(2.0));
    assert_eq!(engine.value(CellRef { sheet: 2, ..at("A1") }).unwrap(), number(2.0));
}

#[test]
fn a_line_that_does_not_read_never_becomes_a_number() {
    let mut book = Book::new("A");
    let text =
        "# sheet: A\nA1   \"abc\nA2   5\nB1   =IFERROR(A1,0)\nB2   =COUNT(A1:A2)\nB3   =A2*2\n";
    book.add_sheet("a", "A").unwrap().cells = sheet_model::cells::SheetCells::read(text).0;
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    let done = engine.recalculate().unwrap();
    assert_eq!((done.changed.len(), done.failed.len()), (5, 0));
    for a1 in ["A1", "B1", "B2"] {
        assert_eq!(engine.value(at(a1)).unwrap(), CellValue::error(ErrorCode::Unreadable), "{a1}");
    }
    let unsupported = CellValue::error(ErrorCode::Unsupported);
    engine.set_cells(&[edit("A1", unsupported.clone())]).unwrap();
    assert_eq!(engine.recalculate().unwrap().failed, []);
    assert_eq!(engine.value(at("B1")).unwrap(), unsupported);
    engine.set_cells(&[edit("A1", number(1.0))]).unwrap();
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("B1")).unwrap(), number(1.0));
    assert_eq!(engine.value(at("B2")).unwrap(), number(2.0));
}

#[test]
fn now_is_in_the_time_zone_of_the_workbook() {
    let now = |timezone: &str| {
        let mut engine = Engine::new();
        let book = format!(
            r#"{{"timezone": "{timezone}", "sheets": [{{"name": "A", "cells": [["A1", {{"formula": "=NOW()"}}]]}}]}}"#
        );
        engine.load(&serde_json::from_str(&book).unwrap()).unwrap();
        engine.recalculate().unwrap();
        match engine.value(at("A1")).unwrap() {
            CellValue::Number(n) => n,
            other => panic!("{other:?}"),
        }
    };
    assert!(!Engine::knows_timezone("Mars/Base") && Engine::knows_timezone("America/Chicago"));
    assert!((now("Mars/Base") - now("UTC")).abs() < 0.01);
    let hours = (now("Asia/Tokyo") - now("UTC")) * 24.0;
    assert!((hours - 9.0).abs() < 0.1, "{hours}");
}

#[test]
fn names_that_differ_only_in_case_are_a_clash() {
    let mut book = Book::new("A");
    for (id, name) in [("a", "Straße"), ("b", "STRASSE"), ("c", "ὈΔΟΣ"), ("d", "ὀδοσ")] {
        book.add_sheet(id, name).unwrap();
    }
    Engine::new().load(&book.calc()).unwrap();
}

#[test]
fn an_edit_off_the_sheet_changes_nothing() {
    let mut engine = engine(r#"[["A1", 1]]"#);
    let off = CellRef { sheet: 0, cell: sheet_model::CellPos::new(0, 1) };
    let edits = [edit("A1", number(2.0)), CellEdit { at: off, input: number(1.0).into() }];
    assert!(engine.set_cells(&edits).is_err());
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("A1")).unwrap(), number(1.0));
}

#[test]
fn a_circular_cell_never_becomes_a_number() {
    let engine = engine(
        r#"[["A1", {"formula": "=A1"}], ["B1", {"formula": "=IFERROR(A1,0)"}], ["B2", {"formula": "=COUNT(A1:A2)"}]]"#,
    );
    for a1 in ["A1", "B1", "B2"] {
        assert_eq!(engine.value(at(a1)).unwrap(), CellValue::error(ErrorCode::Circular), "{a1}");
    }
}

#[test]
fn formulas_can_write_names_in_any_case() {
    let book = r#"{"sheets": [{"name": "Plan", "cells": [["A1", "One"], ["A2", 5],
            ["C1", {"formula": "=plan!A2*RATE"}], ["C2", {"formula": "=SUM(t[one])"}]]}],
        "names": [{"name": "Rate", "formula": "=PLAN!$A$2"}],
        "tables": [{"name": "T", "range": {"sheet": 0, "range": "A1:A2"}, "columns": ["One"]}]}"#;
    let mut engine = Engine::new();
    engine.load(&serde_json::from_str(book).unwrap()).unwrap();
    engine.recalculate().unwrap();
    assert_eq!(engine.value(at("C1")).unwrap(), number(25.0));
    assert_eq!(engine.value(at("C2")).unwrap(), number(5.0));
}

#[test]
fn subtotal_leaves_out_hidden_rows() {
    let load = |hidden: &str, filtered: &str| {
        let book = format!(
            r#"{{"sheets": [{{"name": "A", "hidden_rows": {hidden}, "filtered_rows": {filtered},
                "cells": [["A1", 1], ["A2", 2], ["A3", 4], ["A4", 8],
                    ["B1", {{"formula": "=SUBTOTAL(9,A1:A4)"}}],
                    ["B2", {{"formula": "=SUBTOTAL(109,A1:A4)"}}]]}}]}}"#
        );
        let mut engine = Engine::new();
        engine.load(&serde_json::from_str(&book).unwrap()).unwrap();
        engine.recalculate().unwrap();
        ["B1", "B2"].map(|a1| engine.value(at(a1)).unwrap())
    };
    assert_eq!(load("[]", "[]"), [15.0, 15.0].map(number));
    assert_eq!(load("[[2, 3]]", "[]"), [15.0, 9.0].map(number));
    assert_eq!(load("[]", "[[2, 3]]"), [9.0, 9.0].map(number));
    // Hiding all that is left of a sheet is common, and takes no longer.
    assert_eq!(load("[[1, 1], [4, 1048576]]", "[]"), [15.0, 6.0].map(number));
}

#[test]
fn a_row_hidden_by_hand_leaves_other_subtotals_alone() {
    let book = r#"{"sheets": [{"name": "A", "hidden_rows": [[2, 2]], "cells": [["A1", 1], ["A2", 2],
        ["C1", 9], ["B1", {"formula": "=SUBTOTAL(9,OFFSET(A1,0,0,2,1))"}],
        ["B2", {"formula": "=SUBTOTAL(C1,A1:A2)"}]]}]}"#;
    let mut engine = Engine::new();
    engine.load(&serde_json::from_str(book).unwrap()).unwrap();
    engine.recalculate().unwrap();
    assert_eq!(["B1", "B2"].map(|a1| engine.value(at(a1)).unwrap()), [3.0, 3.0].map(number));
}

/// A dashboard's filter reads `All` as `<>All`, which has to take in every row.
#[test]
fn other_than_a_text_takes_in_blanks_and_numbers() {
    let engine = engine(
        r#"[["A1", "North"], ["B1", 1], ["B2", 2], ["A3", 7], ["B3", 4], ["A4", "All"], ["B4", 8],
            ["C1", {"formula": "=SUMIFS(B1:B4,A1:A4,\"<>All\")"}],
            ["C2", {"formula": "=COUNTIFS(A1:A4,\"<>All\",B1:B4,\">0\")"}]]"#,
    );
    assert_eq!(engine.value(at("C1")).unwrap(), number(7.0));
    assert_eq!(engine.value(at("C2")).unwrap(), number(3.0));
}
