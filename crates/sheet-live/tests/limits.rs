//! What cells accept, on a page with the real calculation.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::page::{Page, SheetEdit};
use sheet_live::{Files, Session, Wire, wire};
use sheet_model::CellPos;
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use yrs::{Doc, ReadTxn, StateVector, Transact};

const SHEET: &str = "# sheet: Plan
A1 \"Size\"
A2 5
A3 8
B2 3
B3 0.4  fmt:percent1
F1 \"On time\"
F2 \"Late\"
F3 =\"Very \"&LOWER(F2)
F4 2027-01-31
F5 12
G1 \"001\"  fmt:text
G2 0.4  fmt:percent1
G3 =F4+1  fmt:date
G4 46000  fmt:date
";

fn page(validation: &Value) -> Page {
    let Value::Object(book) = json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
        "names": [{"name": "States", "ref": "Plan!$F$1:$F$5"}]})
    else {
        unreachable!()
    };
    let parts = [
        ("sheets/plan.json", json!({"version": 1, "validation": validation})),
        (
            "tables/sizes.json",
            json!({"version": 1, "name": "Sizes", "ref": "Plan!A1:A3", "columns": ["Size"]}),
        ),
    ];
    let files = Files {
        book,
        sheets: BTreeMap::from([("plan".to_string(), SheetCells::read(SHEET).0)]),
        parts: parts.map(|(path, part)| (path.to_string(), part)).into(),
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

fn at(a1: &str) -> sheet_live::page::At {
    let pos: CellPos = a1.parse().unwrap();
    serde_json::from_value(json!({"row": pos.row, "col": pos.col})).unwrap()
}

fn rect(a1: &str) -> Value {
    let (a, b) = a1.split_once(':').unwrap_or((a1, a1));
    let (a, b): (CellPos, CellPos) = (a.parse().unwrap(), b.parse().unwrap());
    json!({"top": a.row, "left": a.col, "bottom": b.row, "right": b.col})
}

fn limit(
    page: &mut Page,
    was: Option<usize>,
    ranges: &[&str],
    limit: &Value,
) -> Result<(), String> {
    let ranges: Vec<Value> = ranges.iter().map(|range| rect(range)).collect();
    let edit = json!([{"type": "limit", "at": was, "ranges": ranges, "limit": limit}]);
    let edits: Vec<SheetEdit> = serde_json::from_value(edit).unwrap();
    page.apply("plan", edits).map(|_| ()).map_err(|refused| refused.0)
}

fn kept(page: &mut Page) -> Value {
    page.session().files().parts["sheets/plan.json"]["validation"].clone()
}

#[track_caller]
fn takes(page: &Page, cell: &str, yes: &[&str], no: &[&str]) {
    for typed in yes {
        assert_eq!(page.refusal("plan", at(cell), typed), None, "{typed}");
    }
    for typed in no {
        assert!(page.refusal("plan", at(cell), typed).is_some(), "{typed}");
    }
}

#[test]
fn typing_is_checked_as_excel_does() {
    let page = page(&json!([
        {"range": "C1", "type": "integer", "op": "between", "value": 0, "to": 24},
        {"range": "C2", "type": "decimal", "op": "lessOrEqual", "value": 0.5, "allowBlank": false},
        {"range": "C3", "type": "date", "op": "greaterOrEqual", "value": "2027-01-01"},
        {"range": "C4", "type": "textLength", "op": "between", "value": 2, "to": 4},
        {"range": "C5:C7", "type": "formula", "formula": "=AND(ISNUMBER(C5),C5>A$2,ROW(C5)>5)",
            "message": "More than the size."},
        {"range": "D1", "type": "decimal", "op": "less", "value": "=SUM(A2:A3)"},
        {"range": "B3", "type": "decimal", "op": "less", "value": 1},
        {"range": "D2:D4", "type": "formula", "formula": "=AND(ISODD(ROW()),COLUMN()=4)"},
        {"range": "D5", "type": "textLength", "op": "lessOrEqual", "value": 4},
    ]));
    takes(&page, "C1", &["0", "24", "", "=A2*2"], &["25", "1.5", "no", "=A2*9", "TRUE", "=1/0"]);
    takes(&page, "C2", &["0.5", "-3", "20%", "=B9"], &["0.6", "", "0.5 or so"]);
    takes(&page, "C3", &["2027-01-01", "1/5/2027"], &["2026-12-31", "soon"]);
    takes(&page, "C4", &["ab", "abcd", "123", "'001"], &["a", "abcde"]);
    takes(&page, "C5", &[], &["6"]);
    // The formula reads for each cell from the first one, and with what is typed in it.
    takes(&page, "C6", &["6", "=A2+1"], &["5", "six"]);
    takes(&page, "D1", &["12"], &["13", "14"]);
    // 40 in a cell of percentages is 40%.
    takes(&page, "B3", &["40"], &["140"]);
    takes(&page, "D3", &["1"], &[]);
    takes(&page, "D4", &[], &["1"]);
    takes(&page, "D5", &["TRUE", "=A2>1", "=B9&\"\""], &["=A2>9"]);
    takes(&page, "E9", &["anything"], &[]);
    let why = |cell: &str, typed: &str| page.refusal("plan", at(cell), typed).unwrap();
    assert_eq!(why("C1", "25"), "C1 takes a whole number between 0 and 24.");
    assert_eq!(why("C2", "2"), "C2 takes a number of at most 0.5.");
    assert_eq!(why("C3", "x"), "C3 takes a date from 2027-01-01.");
    assert_eq!(why("C4", "x"), "C4 takes text with between 2 and 4 characters.");
    assert_eq!(why("C6", "x"), "More than the size.");
    assert_eq!(why("D1", "x"), "D1 takes a number less than SUM(A2:A3).");
}

#[test]
fn a_list_offers_what_its_cells_show_and_takes_nothing_else() {
    let page = page(&json!([
        {"range": "C1:C3", "type": "list", "source": "Plan!$F$1:$F$9"},
        {"range": "C4", "type": "list", "source": "States"},
        {"range": "C5", "type": "list", "values": ["Yes", "No", 10]},
        {"range": "C6", "type": "list", "source": "Gone"},
        {"range": "C7", "type": "list", "source": "$A2:$B2"},
    ]));
    let given = |cell: &str| json!(page.choices("plan", at(cell)));
    let states = json!([
        {"text": "On time", "input": "On time"}, {"text": "Late", "input": "Late"},
        {"text": "Very late", "input": "Very late"},
        {"text": "2027-01-31", "input": "2027-01-31"}, {"text": "12", "input": "12"},
    ]);
    assert_eq!(given("C2"), states);
    assert_eq!(given("C4"), states);
    assert_eq!(given("C5")[2], json!({"text": "10", "input": "10"}));
    assert_eq!(given("C6"), json!([]));
    assert_eq!(given("C7")[1]["text"], "3");
    assert_eq!(given("E1"), json!([]));
    for choice in states.as_array().unwrap() {
        takes(&page, "C3", &[choice["input"].as_str().unwrap()], &[]);
    }
    takes(&page, "C1", &["late", "=A2+7", ""], &["Lat", "13"]);
    takes(&page, "C5", &["Yes", "10", "=5+5"], &["yes", "11"]);
    // A list that is gone keeps nobody from typing.
    takes(&page, "C6", &["anything"], &[]);
    let why = |cell: &str| page.refusal("plan", at(cell), "x").unwrap();
    assert_eq!(why("C1"), "C1 takes a value from Plan!F1:F9.");
    assert_eq!(why("C5"), "C5 takes Yes, No or 10.");
}

#[test]
fn every_choice_of_a_list_can_be_taken() {
    let page = page(&json!([
        {"range": "C1", "type": "list", "values": ["1/2", "5 May", "3/4/2027", "50%"]},
        {"range": "C8", "type": "list", "source": "G1:G4"},
        {"range": "B3", "type": "list", "values": [10, 20]},
        {"range": "B2", "type": "list", "source": "G2"},
    ]));
    for cell in ["C1", "C8", "B3", "B2"] {
        let choices = page.choices("plan", at(cell));
        assert!(!choices.is_empty());
        for choice in choices {
            takes(&page, cell, &[&choice.input], &[]);
        }
    }
    let of = |cell: &str| -> Vec<String> {
        page.choices("plan", at(cell)).into_iter().map(|choice| choice.input).collect()
    };
    assert_eq!(of("C8"), ["'001", "0.4", "2027-02-01", "2025-12-09"]);
    takes(&page, "C1", &[], &["3 Jan", "0.6"]);
    takes(&page, "B3", &["10%"], &["30"]);
}

#[test]
fn cells_have_one_validation_which_can_be_set_changed_and_taken_away() {
    let mut page = page(&json!([
        {"range": "C1:E9", "type": "formula", "formula": "=C1>$A$1", "message": "Too low"},
        {"range": "A1", "type": "newer", "kept": true},
    ]));
    limit(
        &mut page,
        None,
        &["D3:D4"],
        &json!({"type": "integer", "op": "greater", "value": "1,000"}),
    )
    .unwrap();
    let rest = |range: &str, first: &str| {
        json!({"range": range, "type": "formula", "formula": format!("={first}>$A$1"),
            "message": "Too low"})
    };
    let newer = json!({"range": "A1", "type": "newer", "kept": true});
    let mut now = vec![
        rest("C1:E2", "C1"),
        rest("C3:C4", "C3"),
        rest("E3:E4", "E3"),
        rest("C5:E9", "C5"),
        newer,
        json!({"range": "D3:D4", "type": "integer", "op": "greater", "value": 1000.0}),
    ];
    assert_eq!(kept(&mut page), json!(now));
    // Its place in the list stays, and the cells it had before are free.
    let list = json!({"type": "list", "source": "f1:f5", "allowBlank": false});
    limit(&mut page, Some(5), &["D4", "G1:G2"], &list).unwrap();
    now.pop();
    for range in ["D4", "G1:G2"] {
        now.push(json!({"range": range, "type": "list", "source": "Plan!$F$1:$F$5",
            "allowBlank": false}));
    }
    assert_eq!(kept(&mut page), json!(now));
    let shown = page.sheet("plan").unwrap()["limits"].clone();
    assert_eq!(
        shown[5],
        json!({"at": 6, "range": rect("G1:G2"), "words": "a value from Plan!F1:F5",
            "limit": {"type": "list", "source": "Plan!$F$1:$F$5", "allowBlank": false}})
    );
    limit(&mut page, None, &["A1:G9"], &Value::Null).unwrap();
    assert!(page.session().files().parts["sheets/plan.json"].get("validation").is_none());
    page.undo();
    assert_eq!(kept(&mut page), json!(now));
    // Formulas are written for the first cell of all.
    let own = json!({"type": "formula", "formula": "=C1>1"});
    limit(&mut page, None, &["C1:C2", "C2:D3"], &own).unwrap();
    let own = kept(&mut page).as_array().unwrap().clone();
    let own: Vec<_> = own.iter().filter(|one| one.get("message").is_none()).collect();
    let parts =
        own.iter().filter_map(|one| Some((one["range"].as_str()?, one["formula"].as_str()?)));
    assert_eq!(
        parts.collect::<Vec<_>>(),
        [("C1:C2", "=C1>1"), ("D2", "=D2>1"), ("C3:D3", "=C3>1")]
    );
}

#[test]
fn what_excel_or_the_workbook_cannot_hold_is_refused() {
    let mut page = page(&json!([]));
    let long = "x".repeat(256);
    let when = |kind: &str, value: &str, to: &str| json!({"type": kind, "op": "between", "value": value, "to": to});
    for (bad, why) in [
        (json!({"type": "list", "values": []}), "Type the choices"),
        (json!({"type": "list", "values": ["a, b"]}), "no commas"),
        (json!({"type": "list", "values": [long]}), "255 characters"),
        (json!({"type": "list", "source": "F1:G5"}), "one row or one column"),
        (json!({"type": "list", "source": "Sizes"}), "not a range or a name"),
        (json!({"type": "list", "source": "=INDIRECT(A1)"}), "not a range or a name"),
        (json!({"type": "list"}), "Type the choices"),
        (when("integer", "low", "9"), "low is not a number"),
        (when("date", "12", "2027-01-01"), "12 is not a date"),
        (when("date", "2027-02-01", "2027-01-01"), "above the highest"),
        (when("decimal", "9", "1"), "above the highest"),
        (json!({"type": "decimal", "op": "between", "value": 1}), "a lowest and a highest"),
        (json!({"type": "formula", "formula": "=SUM("}), "does not read"),
        (json!({"type": "formula", "formula": "A1>1"}), "Start the formula with ="),
        (json!({"type": "formula", "formula": "=COUNT(Sizes[Size])>1"}), "a table"),
        (json!({"type": "formula", "formula": "=A1>1", "message": long}), "in the message"),
        (json!({"type": "formula", "formula": "=OR(D9={1,2})"}), "in braces"),
        (json!({"type": "list", "source": "Gone!States"}), "is no"),
        (json!({"type": "near"}), "does not read"),
    ] {
        let refused = limit(&mut page, None, &["C1"], &bad).unwrap_err();
        assert!(refused.contains(why), "{refused}");
    }
    assert!(limit(&mut page, None, &[], &json!({"type": "formula", "formula": "=A1"})).is_err());
    assert_eq!(kept(&mut page), json!([]));
}

#[test]
fn a_source_that_goes_along_stays_as_it_was() {
    let mut page = page(&json!([{"range": "C5:C6", "type": "list", "source": "A2:B2"}]));
    let list = |source: &str| json!({"type": "list", "source": source, "message": "Hm."});
    let sources = |page: &mut Page| -> Vec<String> {
        let all = kept(page).as_array().unwrap().clone();
        all.iter().map(|one| one["source"].as_str().unwrap().to_string()).collect()
    };
    limit(&mut page, Some(0), &["C5:C6"], &list("A2:B2")).unwrap();
    assert_eq!(sources(&mut page), ["A2:B2"]);
    limit(&mut page, Some(0), &["C7:C8"], &list("A4:B4")).unwrap();
    assert_eq!(sources(&mut page), ["A4:B4"]);
    limit(&mut page, Some(0), &["C7"], &list("$F2:$G2")).unwrap();
    assert_eq!(sources(&mut page), ["Plan!$F2:$G2"]);
    limit(&mut page, Some(0), &["C7"], &list("Plan!States")).unwrap();
    assert_eq!(sources(&mut page), ["Plan!States"]);
    takes(&page, "C7", &["Late"], &["Lately"]);
}

#[test]
fn choices_show_their_color_and_checkboxes_their_box() {
    let mut page = page(&json!([
        {"range": "F1:F5", "type": "list", "values": ["On time", "late", 12, "2027-01-31"],
            "colors": {"On time": "green", "late": "red", "12": "blue", "2027-01-31": "pink"}},
        // The first one of a cell counts.
        {"range": "F1:H2", "type": "checkbox"},
        {"range": "A2", "type": "checkbox"},
    ]));
    let marks = |page: &mut Page| -> Value {
        let marks = page.session().marks("plan", "A1:H5".parse().unwrap());
        marks.into_iter().map(|(pos, mark)| (pos.to_string(), json!(mark))).collect()
    };
    let (open, green) = (json!({"check": false}), json!({"pill": "green"}));
    // G1 holds a text and A2 a number, which show as they are.
    assert_eq!(
        marks(&mut page),
        json!({"F1": green, "F2": {"pill": "red"}, "F4": {"pill": "pink"}, "F5": {"pill": "blue"},
            "H1": open, "H2": open})
    );
    assert_eq!(json!(page.choices("plan", at("F1")))[0]["color"], "green");
    takes(&page, "H1", &["TRUE", "false", ""], &["yes", "1"]);
    let why = page.refusal("plan", at("H1"), "yes").unwrap();
    assert_eq!(why, "H1 takes TRUE or FALSE, as a checkbox.");

    let wrong = |page: &mut Page, wrong: Value| limit(page, None, &["E1"], &wrong).unwrap_err();
    let colors = json!({"type": "list", "values": ["a"], "colors": {"a": "mauve"}});
    assert!(wrong(&mut page, colors).contains("is not a color here. Take gray, red"));
    let other = json!({"type": "list", "values": ["a"], "colors": {"b": "red"}});
    assert!(wrong(&mut page, other).contains("`b` has a color and is not one of the choices"));
    limit(&mut page, None, &["F1:H5"], &json!({"type": "checkbox"})).unwrap();
    assert_eq!(marks(&mut page)["H5"], open);
    assert_eq!(marks(&mut page)["F1"], Value::Null);
}

#[test]
fn colors_follow_the_value_and_not_how_it_shows() {
    let mut page = page(&json!([
        {"range": "F1:G5", "type": "list", "values": ["Late", 0.4, "2025-12-09"],
            "colors": {"0.4": "blue", "2025-12-09": "pink"}},
    ]));
    let pill = |page: &mut Page, at: &str| {
        let marks = page.session().marks("plan", at.parse().unwrap());
        marks.values().next().map(|mark| json!(mark)["pill"].clone())
    };
    // One shows as 40%, the other as a day.
    assert_eq!(pill(&mut page, "G2"), Some(json!("blue")));
    assert_eq!(pill(&mut page, "G4"), Some(json!("pink")));
    let given = json!({"type": "list", "values": ["Late"], "colors": {"late": "red"}});
    limit(&mut page, Some(0), &["F1:G5"], &given).unwrap();
    assert_eq!(pill(&mut page, "F2"), Some(json!("red")));
    assert_eq!(json!(page.choices("plan", at("F2")))[0]["color"], "red");
}

#[test]
fn a_checkbox_is_ticked_in_a_cell_for_text() {
    let mut page = page(&json!([{"range": "G1", "type": "checkbox"}]));
    let set = |page: &mut Page, input: &str| {
        let edit = json!({"type": "set", "cells": [{"row": 1, "col": 7, "input": input}]});
        let edit: SheetEdit = serde_json::from_value(edit).unwrap();
        page.apply("plan", vec![edit]).unwrap();
        let marks = page.session().marks("plan", "G1".parse().unwrap());
        marks.values().next().and_then(|mark| json!(mark)["check"].as_bool())
    };
    assert_eq!(set(&mut page, "TRUE"), Some(true));
    assert_eq!(set(&mut page, "FALSE"), Some(false));
}
