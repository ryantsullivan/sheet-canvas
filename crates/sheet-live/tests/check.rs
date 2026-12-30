//! The audit of an open workbook, with the cells to mark on the page.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::check::check;
use sheet_live::page::Page;
use sheet_live::{Files, Session, Wire, wire};
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use yrs::{Doc, ReadTxn, StateVector, Transact};

const PLAN: &str = "# sheet: Next year's plan
A1 \"Rides\"
B1 100  @input
C1 200  @input
A2 \"Price\"
B2 3  @input
C2 0  @input
A3 \"Rides per euro\"
B3 =B1/B2  fill:B3:C3
";

#[test]
fn every_finding_comes_with_its_cells() {
    let Value::Object(book) = json!({"version": 1, "name": "Kayaks", "sheets": [{"id": "plan"}]})
    else {
        unreachable!()
    };
    let sheets = BTreeMap::from([("plan".to_string(), SheetCells::read(PLAN).0)]);
    let files = Files { book, sheets, ..Files::default() };
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let update = doc.transact().encode_state_as_update_v1(&StateVector::default());
    let session = Session::new("test", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    let mut page =
        Page::new(session, Locale { year: 2027, day_first: false, decimal_comma: false }, 0);
    page.receive(&update).unwrap();

    let found = json!(check(page.session()));
    assert_eq!(found.get("notCalculated"), None);
    let findings = found["findings"].as_array().unwrap();
    let error = findings.iter().find(|f| f["rule"] == "formula-error").unwrap();
    assert_eq!(error["severity"], "error");
    assert_eq!(
        error["places"],
        json!([{"sheet": "plan", "address": "'Next year''s plan'!C3",
            "range": {"top": 3, "left": 3, "bottom": 3, "right": 3}}])
    );
    // The most serious come first.
    assert_eq!(findings[0]["severity"], "error");
}
