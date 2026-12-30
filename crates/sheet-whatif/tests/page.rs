//! The scenarios of a page: its panel's table and what a person changes there.

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::page::Page;
use sheet_live::{Files, Refused, Session, Wire, wire};
use sheet_model::CellPos;
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use sheet_whatif::{Job, figure, inputs_in, outcome, overview};
use yrs::{Doc, ReadTxn, StateVector, Transact};

const CELLS: &str = r#"# sheet: Plan
A1 "Price"
B1 10  @input fmt:usd
C1 "Region"
D1 "North"
A2 "Rides"
B2 200  @input
A3 "Growth"
B3 0.05  @input fmt:pct
A4 "Start"
B4 2027-01-31  @input
A5 "Revenue"
B5 =B1*B2*(1+B3)  @output fmt:usd
A6 "Ratio"
B6 =1/(B2-100)  @output
A7 "Days"
B7 =(B4-DATE(2027,1,1))*7
D7 =B1:B2*2
"#;

fn open(scenarios: &[(&str, Value)]) -> Page {
    open_with(CELLS, scenarios)
}

fn open_with(cells: &str, scenarios: &[(&str, Value)]) -> Page {
    let (sheet, problems) = SheetCells::read(cells);
    assert!(problems.is_empty(), "{problems:?}");
    let Value::Object(book) = json!({"version": 1, "name": "S", "sheets": [{"id": "plan"}]}) else {
        panic!()
    };
    let styles = json!({"version": 1, "formats": {"usd": "$#,##0", "pct": "0%"}});
    let mut files =
        Files { book, sheets: [("plan".to_string(), sheet)].into(), ..Files::default() };
    files.parts.insert("styles.json".into(), styles);
    for (id, scenario) in scenarios {
        files.parts.insert(format!("scenarios/{id}.json"), scenario.clone());
    }
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let session = Session::new("page", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    let mut page =
        Page::new(session, Locale { year: 2027, day_first: false, decimal_comma: false }, 7);
    page.restart(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
    page
}

fn slow() -> Value {
    json!({"version": 1, "name": "Slow", "overrides": [{"ref": "Plan!B2", "value": 150}]})
}

fn edit(page: &mut Page, edit: Value) -> Result<(), String> {
    page.scenario(serde_json::from_value(edit).unwrap()).map_err(|refused| refused.0)
}

fn set(page: &mut Page, id: &str, row: u32, text: &str) -> Result<(), String> {
    let at = page.session().cell_key("plan", CellPos::new(row, 2));
    edit(page, json!({"type": "set", "id": id, "at": at, "text": text}))
}

#[test]
fn the_table_and_each_outcome_stand_beside_the_base() {
    let mut page = open(&[("slow", slow())]);
    let also = [page.session().cell_key("plan", "B3".parse().unwrap())];
    let table = overview(page.session(), &also);
    assert_eq!(table["inputs"][0]["label"], "Rides");
    assert_eq!(table["inputs"][0]["base"], "200");
    assert_eq!(table["inputs"][1]["base"], "5%");
    let slow = &table["scenarios"][0];
    assert_eq!(slow["values"], json!([{"text": "150", "typed": "150"}, null]));
    assert_eq!(table["outputs"][0]["label"], "Revenue");
    assert_eq!(table["outputs"][0]["base"], "$2,100");
    let out = outcome(page.session(), "slow").unwrap();
    assert_eq!(out["values"].as_array().unwrap().len(), table["outputs"].as_array().unwrap().len());
    let key = &table["outputs"][0]["key"];
    assert_eq!(
        out["values"][0],
        json!({"key": key, "text": "$1,575", "change": "-$525", "relative": "-25.0%"})
    );
    assert!(out.get("errors").is_none());
    // The workbook has its own value still.
    assert_eq!(overview(page.session(), &[])["inputs"][0]["base"], "200");

    set(&mut page, "slow", 2, "100").unwrap();
    let out = outcome(page.session(), "slow").unwrap();
    assert_eq!(out["errors"]["cells"], json!(["Plan!B6"]));
    assert_eq!(out["values"][1]["text"], "#DIV/0!");
}

#[test]
fn values_are_typed_as_in_their_cells_and_each_is_one_step() {
    let mut page = open(&[("slow", slow())]);
    set(&mut page, "slow", 3, "2%").unwrap();
    set(&mut page, "slow", 4, "3/1/2027").unwrap();
    let file = |page: &mut Page| page.session().files().parts["scenarios/slow.json"].clone();
    let overrides = file(&mut page)["overrides"].clone();
    assert_eq!(overrides[1]["value"], json!(0.02));
    assert_eq!(overrides[2]["value"], json!({"date": "2027-03-01"}));
    let table = overview(page.session(), &[]);
    assert_eq!(table["scenarios"][0]["values"][1], json!({"text": "2%", "typed": "2%"}));

    for (row, text, why) in
        [(3, "soon", "has to be a number"), (5, "3", "formula"), (4, "=A1", "not a formula")]
    {
        let refused = set(&mut page, "slow", row, text).unwrap_err();
        assert!(refused.contains(why), "{refused}");
    }
    // Emptied, the input has the workbook's own value again.
    set(&mut page, "slow", 4, "").unwrap();
    set(&mut page, "slow", 3, " ").unwrap();
    assert_eq!(file(&mut page)["overrides"].as_array().unwrap().len(), 1);
    assert!(set(&mut page, "slow", 2, "").unwrap_err().contains("Delete the scenario"));
    // One that it does not change can stay empty.
    set(&mut page, "slow", 1, "").unwrap();

    assert_eq!(page.undo(), None);
    assert_eq!(file(&mut page)["overrides"].as_array().unwrap().len(), 2);
    page.redo();
    assert_eq!(file(&mut page)["overrides"].as_array().unwrap().len(), 1);
}

#[test]
fn scenarios_are_made_named_copied_and_deleted() {
    let mut page = open(&[("slow", slow())]);
    let price = page.session().cell_key("plan", "B1".parse().unwrap());
    let add =
        |name: &str, text: &str| json!({"type": "add", "name": name, "at": price, "text": text});
    assert!(edit(&mut page, add("slow", "$12")).unwrap_err().contains("already a scenario"));
    assert!(edit(&mut page, add("Dear", "")).unwrap_err().contains("needs a value"));
    edit(&mut page, add("Dear", "$12")).unwrap();
    edit(&mut page, json!({"type": "copy", "id": "dear", "name": "Dearer"})).unwrap();
    edit(&mut page, json!({"type": "note", "id": "dearer", "note": " A new fare. "})).unwrap();
    edit(&mut page, json!({"type": "rename", "id": "slow", "name": "Quiet"})).unwrap();
    assert!(
        edit(&mut page, json!({"type": "rename", "id": "slow", "name": "DEAR"})).is_err(),
        "two would have one name"
    );
    let table = overview(page.session(), &[]);
    let names: Vec<_> = table["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Quiet", "Dear", "Dearer"]);
    assert_eq!(table["scenarios"][2]["note"], "A new fare.");
    edit(&mut page, json!({"type": "note", "id": "dearer", "note": ""})).unwrap();
    edit(&mut page, json!({"type": "remove", "id": "dear"})).unwrap();
    assert!(edit(&mut page, json!({"type": "remove", "id": "dear"})).is_err());
    let table = overview(page.session(), &[]);
    assert_eq!(table["scenarios"].as_array().unwrap().len(), 2);
    assert_eq!(table["scenarios"][0]["note"], Value::Null);
}

#[test]
fn a_lost_input_is_told_and_can_be_taken_out() {
    let mut lost = slow();
    lost["overrides"].as_array_mut().unwrap().extend([
        json!({"ref": "#REF!", "value": 3}),
        json!({"ref": "Plan!B5", "value": 3}),
        json!({"ref": "Plan!B2", "value": 90}),
    ]);
    let gone = json!({"version": 1, "name": "Gone", "overrides": [{"ref": "#REF!", "value": 1}]});
    let mut page = open(&[("slow", lost), ("gone", gone)]);
    let table = overview(page.session(), &[]);
    assert_eq!(table["scenarios"][1]["problems"].as_array().unwrap().len(), 3);
    assert!(outcome(page.session(), "slow").is_err());
    edit(&mut page, json!({"type": "clean", "id": "slow"})).unwrap();
    // The first of two values stays.
    assert_eq!(page.session().files().parts["scenarios/slow.json"], slow());
    assert!(outcome(page.session(), "slow").is_ok());
    let refused = edit(&mut page, json!({"type": "clean", "id": "gone"})).unwrap_err();
    assert!(refused.contains("Delete the scenario"), "{refused}");
}

#[test]
fn a_file_that_does_not_read_is_no_reason_to_lose_the_rest() {
    let mut half = slow();
    half["overrides"].as_array_mut().unwrap().push(json!({"ref": "Plan!B1", "value": null}));
    let mut page = open(&[("half", half), ("list", json!([])), ("odd", json!({"version": 1}))]);
    edit(&mut page, json!({"type": "clean", "id": "half"})).unwrap();
    assert_eq!(page.session().files().parts["scenarios/half.json"], slow());
    let copy = json!({"type": "copy", "id": "list", "name": "Other"});
    assert!(edit(&mut page, copy).unwrap_err().contains("does not read"));
    let clean = json!({"type": "clean", "id": "odd"});
    assert!(edit(&mut page, clean).unwrap_err().contains("does not read"));
}

#[test]
fn the_selected_cells_that_can_be_inputs_are_found() {
    let mut page = open(&[]);
    let mut find = |range: &str| {
        let found = inputs_in(page.session(), "plan", &[range.parse().unwrap()]);
        found.map(|cells| cells.iter().map(ToString::to_string).collect::<Vec<_>>())
    };
    assert_eq!(find("A1:D9").unwrap(), ["B1", "B2", "B3", "B4"]);
    assert_eq!(find("B3").unwrap(), ["B3"]);
    assert!(find("B5").unwrap_err().0.contains("formula"));
    for none in ["D1", "A1:A9", "F9"] {
        assert!(find(none).unwrap_err().0.contains("An input holds a number"));
    }
}

#[test]
fn an_input_is_the_same_cell_after_others_moved() {
    let mut page = open(&[("slow", slow())]);
    let growth = page.session().cell_key("plan", "B3".parse().unwrap());
    let insert = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
    page.apply("plan", serde_json::from_value(insert).unwrap()).unwrap();
    let table = overview(page.session(), std::slice::from_ref(&growth));
    assert_eq!(table["inputs"][1]["cell"], "Plan!B4");
    assert_eq!(table["inputs"][1]["label"], "Growth");
    edit(&mut page, json!({"type": "set", "id": "slow", "at": growth, "text": "1%"})).unwrap();
    let file = &page.session().files().parts["scenarios/slow.json"];
    assert_eq!(file["overrides"][1]["ref"], "Plan!B4");
}

#[test]
fn a_text_that_looks_like_a_number_stays_one() {
    let coast =
        json!({"version": 1, "name": "Coast", "overrides": [{"ref": "Plan!D1", "value": "007"}]});
    let mut page = open(&[("coast", coast)]);
    let table = overview(page.session(), &[]);
    assert_eq!(table["scenarios"][0]["values"][0]["typed"], "'007");
    let at = page.session().cell_key("plan", "D1".parse().unwrap());
    edit(&mut page, json!({"type": "set", "id": "coast", "at": at, "text": "'008"})).unwrap();
    let file = &page.session().files().parts["scenarios/coast.json"];
    assert_eq!(file["overrides"][0]["value"], "008");
}

/// The answer, and how often the page could do something else before it.
fn finish(page: &mut Page, job: Result<Job, Refused>) -> (Value, usize) {
    let mut job = job.unwrap();
    for pauses in 0.. {
        if let Some(answer) = job.step(page.session()).unwrap() {
            return (answer, pauses);
        }
    }
    unreachable!()
}

fn key(page: &mut Page, cell: &str) -> String {
    page.session().cell_key("plan", cell.parse().unwrap())
}

#[test]
fn inputs_are_ranked_step_by_step_as_the_tool_ranks_them() {
    let mut page = open(&[]);
    let revenue = key(&mut page, "B5");
    let job = Job::rank(page.session(), &revenue, 0.1);
    let (ranked, pauses) = finish(&mut page, job);
    assert_eq!(pauses, 6);
    let args = json!({"outputs": ["Plan!B5"], "drivers": {"by": 0.1}});
    let tool = sheet_whatif::sensitivity(page.session(), args).unwrap();
    for (row, same) in
        ranked["drivers"].as_array().unwrap().iter().zip(tool["drivers"].as_array().unwrap())
    {
        assert_eq!(row["cell"], same["cell"]);
        assert_eq!(row["swing"], same["swing"]);
        assert_eq!(row["less"]["output"], same["less"]["output"]);
    }
    let rows = ranked["drivers"].as_array().unwrap();
    let first = rows.iter().find(|row| row["label"] == "Price").unwrap();
    assert_eq!(first["key"], key(&mut page, "B1"));
    let less = first["less"]["value"].as_f64().unwrap();
    assert!((less - 1890.0).abs() < 1e-9, "{less}");
    assert_eq!(ranked["output"]["value"], json!(2100.0));

    // An output with an error at one end has no number there to draw.
    let ratio = key(&mut page, "B6");
    let job = Job::rank(page.session(), &ratio, 0.5);
    let (ranked, _) = finish(&mut page, job);
    assert_eq!(ranked["drivers"][0]["less"]["value"], Value::Null);
    assert_eq!(ranked["drivers"][0]["less"]["output"], "#DIV/0!");
}

#[test]
fn a_goal_typed_as_in_its_cell_is_reached_step_by_step() {
    let mut page = open(&[]);
    let (revenue, price, growth) =
        (key(&mut page, "B5"), key(&mut page, "B1"), key(&mut page, "B3"));
    let goal = page.number_for(&revenue, "$2,625").unwrap();
    let job = Job::goal(page.session(), &revenue, goal, &price);
    let (found, pauses) = finish(&mut page, job);
    assert!(pauses > 1);
    assert_eq!(found["reached"], true);
    assert_eq!(found["answer"]["typed"], "12.5");
    assert_eq!(
        (&found["answer"]["shows"], &found["answer"]["exact"]),
        (&json!("$13"), &json!("12.5"))
    );
    let args = json!({"output": "Plan!B5", "target": 2625, "input": "Plan!B1"});
    let tool = sheet_whatif::goal_seek(page.session(), args).unwrap();
    assert_eq!(found["answer"]["value"], tool["answer"]["value"]);
    assert_eq!(found["answer"]["output"], tool["answer"]["output"]);

    // What it says to type gives the same number in a scenario, also in percent.
    let job = Job::goal(page.session(), &revenue, 2150.0, &growth);
    let (found, _) = finish(&mut page, job);
    assert_eq!(found["answer"]["exact"], "7.5%");
    let typed = &found["answer"]["typed"];
    edit(&mut page, json!({"type": "add", "name": "Goal", "at": growth, "text": typed})).unwrap();
    let id = page.session().scenarios()[0].id.clone();
    assert_eq!(outcome(page.session(), &id).unwrap()["values"][0]["text"], "$2,150");
    assert!(page.number_for(&revenue, "a lot").is_err());
}

#[test]
fn a_changed_workbook_ends_what_was_being_worked_out() {
    let mut page = open(&[]);
    let (revenue, price) = (key(&mut page, "B5"), key(&mut page, "B1"));
    let mut job = Job::rank(page.session(), &revenue, 0.1).unwrap();
    assert!(job.step(page.session()).unwrap().is_none());
    edit(&mut page, json!({"type": "add", "name": "Low", "at": price, "text": "8"})).unwrap();
    assert!(job.step(page.session()).is_err());
}

#[test]
fn a_selected_result_can_be_looked_at_and_an_input_cannot() {
    let mut page = open(&[]);
    let row = figure(page.session(), "plan", "B5".parse().unwrap()).unwrap();
    assert_eq!((&row["label"], &row["base"]), (&json!("Revenue"), &json!("$2,100")));
    assert!(figure(page.session(), "plan", "B1".parse().unwrap()).is_err());
}

#[test]
fn a_cell_that_an_array_formula_fills_is_a_result() {
    let mut page = open(&[]);
    assert_eq!(figure(page.session(), "plan", "D8".parse().unwrap()).unwrap()["base"], "400");
    let (filled, rides) = (key(&mut page, "D8"), key(&mut page, "B2"));
    let job = Job::goal(page.session(), &filled, 500.0, &rides);
    assert_eq!(finish(&mut page, job).0["answer"]["typed"], "250");
}

#[test]
fn a_date_between_two_days_can_be_kept() {
    let mut page = open(&[]);
    let (days, start) = (key(&mut page, "B7"), key(&mut page, "B4"));
    let job = Job::goal(page.session(), &days, 100.0, &start);
    let (found, _) = finish(&mut page, job);
    assert_eq!(found["nearestWhole"].as_array().unwrap().len(), 2);
    let typed = &found["answer"]["typed"];
    edit(&mut page, json!({"type": "add", "name": "Start", "at": start, "text": typed})).unwrap();
}

#[test]
fn a_person_chooses_the_outputs() {
    let mut page = open(&[]);
    let outputs = |page: &mut Page| -> Vec<(String, bool)> {
        let table = overview(page.session(), &[]);
        let rows = table["outputs"].as_array().unwrap().iter();
        rows.map(|row| (row["cell"].as_str().unwrap().to_string(), row["watched"] == true))
            .collect()
    };
    let before = outputs(&mut page);
    let key = page.session().cell_key("plan", "B1".parse().unwrap());
    edit(&mut page, json!({"type": "follow", "at": key, "on": true})).unwrap();
    let now = outputs(&mut page);
    assert_eq!(now.len(), before.len() + 1, "{before:?} {now:?}");
    assert!(now.iter().all(|(_, watched)| *watched), "{now:?}");
    let again = edit(&mut page, json!({"type": "follow", "at": key, "on": true}));
    assert!(again.unwrap_err().contains("already"));
    edit(&mut page, json!({"type": "follow", "at": key, "on": false})).unwrap();
    assert_eq!(outputs(&mut page).len(), before.len());
}

#[test]
fn a_workbook_without_outputs_shows_its_last_results() {
    let mut page = open_with("# sheet: Plan\nA1 4\nA2 6\nA3 =A1+A2\nA4 =A3*2\nB4 =\"a\"&A1\n", &[]);
    let table = overview(page.session(), &[]);
    assert_eq!(table["chosen"], false);
    let rows = table["outputs"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["cell"], "Plan!A4");
    assert_eq!(overview(open(&[]).session(), &[])["chosen"], true);
}
