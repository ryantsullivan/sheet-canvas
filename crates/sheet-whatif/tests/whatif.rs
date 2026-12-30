//! What-if on the example workbook, with the calculation library that ships.

use std::path::Path;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::route::Call;
use sheet_live::{Files, Refused, Session, Wire, scenario, wire};
use sheet_model::cells::SheetCells;
use sheet_whatif::{compare, goal_seek, sensitivity};
use yrs::{Doc, Transact};

struct Room {
    doc: Doc,
    session: Session,
}

impl Room {
    fn new(files: &Files) -> Self {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let calc = Box::new(sheet_calc::Engine::new());
        let mut session = Session::new("t", SheetKit::neutral(), calc);
        session.sync(&doc);
        Self { doc, session }
    }

    /// The example workbook. Everything it can calculate, it does.
    fn example() -> Self {
        let root = Path::new("../../examples/bike-share.sheet");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let object = |path: &Path| serde_json::from_str::<Value>(&read(path)).unwrap();
        let Value::Object(book) = object(&root.join("workbook.json")) else { panic!() };
        let mut files = Files { book, ..Files::default() };
        for entry in std::fs::read_dir(root.join("sheets")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "cells") {
                let id = path.file_stem().unwrap().to_str().unwrap().to_string();
                files.sheets.insert(id, SheetCells::read(&read(&path)).0);
            }
        }
        for part in ["tables/stations.json", "scenarios/downside.json"] {
            files.parts.insert(part.into(), object(&root.join(part)));
        }
        Self::new(&files)
    }

    fn small(cells: &str) -> Self {
        let sheet = SheetCells::read(&format!("# sheet: Plan\n{cells}\n")).0;
        let Value::Object(book) = json!({"version": 1, "name": "S", "sheets": [{"id": "plan"}]})
        else {
            panic!()
        };
        Self::new(&Files { book, sheets: [("plan".to_string(), sheet)].into(), ..Files::default() })
    }

    fn set(&mut self, args: Value) -> Result<Value, Refused> {
        let version = self.session.version();
        scenario::set_scenario(
            &mut self.session,
            &mut self.doc.transact_mut(),
            &Call::direct(&version),
            args,
        )
    }

    fn file(&self, id: &str) -> Option<&Value> {
        self.session.files().parts.get(&format!("scenarios/{id}.json"))
    }
}

fn row<'a>(rows: &'a Value, cell: &str) -> &'a Value {
    let mut all = rows.as_array().unwrap().iter();
    all.find(|row| row["cell"] == cell).unwrap_or_else(|| panic!("no {cell} in {rows}"))
}

#[test]
fn scenarios_stand_beside_the_base() {
    let room = Room::example();
    let out = compare(&room.session, json!({})).unwrap();
    assert_eq!(out["columns"], json!(["Base", "Wet summer"]));
    assert_eq!(row(&out["inputs"], "RidesPerBikeDay")["values"], json!(["3.5", "2.9"]));
    assert_eq!(row(&out["inputs"], "BikesAdded")["values"], json!(["150", "100"]));
    // By hand: bikes 400, 550, 700 or 400, 500, 600, each 330 days at $2.40 a ride.
    let base = (1650.0 * (3.5 * 330.0 * 2.4 - 1150.0) - 3.0 * 480_000.0_f64).round();
    let wet = (1500.0 * (2.9 * 330.0 * 2.4 - 1150.0) - 3.0 * 480_000.0_f64).round();
    let profit = row(&out["outputs"], "TotalProfit");
    let digits = |value: &Value| {
        let text = value.as_str().unwrap();
        let n: f64 = text.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap();
        if text.contains(['-', '(']) { -n } else { n }
    };
    assert_eq!(digits(&profit["values"][0]), base);
    assert_eq!(digits(&profit["values"][1]), wet);
    assert_eq!(digits(&profit["change"][1]), wet - base);
    let relative = format!("{:+.1}%", (wet - base) / base * 100.0);
    assert_eq!(profit["relative"], json!([null, relative]));
    // A share of a percentage would be misread as points.
    let margin = row(&out["outputs"], "FinalMargin");
    assert!(margin.get("relative").is_none());
    assert!(margin["change"][1].as_str().unwrap().ends_with(" points"));
    assert_eq!(out["version"], room.session.version());
}

#[test]
fn a_scenario_is_made_changed_and_taken_away() {
    let mut room = Room::example();
    let before = room.session.value("summary", "B2".parse().unwrap());
    let out = room
        .set(json!({"name": "Late start", "note": "The permit slips.", "inputs": [
            {"cell": "Inputs!B9", "value": "2027-07-01"}, {"cell": "Inputs!B4", "value": 3}]}))
        .unwrap();
    assert_eq!(out["scenario"]["inputs"][1]["cell"], "RidesPerBikeDay");
    assert_eq!(out["scenario"]["inputs"][1]["base"], "3.5");
    // The names of the cells are kept, since they follow the cells when rows move.
    let file = json!({"version": 1, "name": "Late start", "order": 1, "note": "The permit slips.", "overrides": [
        {"ref": "StartDate", "value": {"date": "2027-07-01"}}, {"ref": "RidesPerBikeDay", "value": 3}]});
    assert_eq!(room.file("late-start"), Some(&file));
    assert_eq!(room.session.value("summary", "B2".parse().unwrap()), before);

    room.set(json!({"name": "late START", "rename": "Late", "note": null, "inputs": [
        {"cell": "StartDate", "value": null}, {"cell": "RidesPerBikeDay", "value": 3.2}]}))
        .unwrap();
    let file = json!({"version": 1, "name": "Late", "order": 1, "overrides": [{"ref": "RidesPerBikeDay", "value": 3.2}]});
    assert_eq!(room.file("late-start"), Some(&file));

    // One that was in the file by its address is found by its name.
    room.set(json!({"name": "Wet summer", "inputs": [{"cell": "BikesAdded", "value": 90}]}))
        .unwrap();
    assert_eq!(room.file("downside").unwrap()["overrides"].as_array().unwrap().len(), 2);

    assert_eq!(room.set(json!({"name": "Late", "remove": true})).unwrap()["removed"], "Late");
    assert_eq!(room.file("late-start"), None);
}

#[test]
fn a_scenario_only_changes_inputs() {
    let mut room = Room::example();
    let inputs = |cell: &str, value: Value| json!({"name": "New", "inputs": [{"cell": cell, "value": value}]});
    for (args, why) in [
        (inputs("Plan!B3", json!(1)), "holds the formula"),
        (inputs("Inputs!B2:B3", json!(1)), "an input is one cell"),
        (inputs("RidesPerBikeDay", json!("5%")), "has to be a number"),
        (inputs("StartDate", json!(3)), "has to be a date"),
        (inputs("RidesPerBikeDay", json!("=1+1")), "not a formula"),
        (inputs("RidesPerBikeDay", Value::Null), "give the `inputs`"),
        (json!({"name": "New"}), "give the `inputs`"),
        (json!({"name": "base", "inputs": [{"cell": "FixedCost", "value": 1}]}), "another name"),
        (json!({"name": "Wet summer", "rename": "Base"}), "another name"),
        (json!({"name": "New", "remove": true}), "The scenarios are Wet summer"),
        (
            json!({"name": "Wet summer", "inputs": [{"cell": "FixedCost", "value": null}]}),
            "does not change",
        ),
        (
            json!({"name": "New", "inputs": [{"cell": "FixedCost", "value": 1}, {"cell": "Inputs!B7", "value": 2}]}),
            "two values",
        ),
    ] {
        let refused = room.set(args.clone()).unwrap_err();
        assert!(refused.0.contains(why), "{args}: {refused}");
    }
    assert_eq!(room.session.scenarios().len(), 1);
}

#[test]
fn a_scenario_that_lost_an_input_is_not_calculated() {
    let mut room = Room::example();
    room.set(json!({"name": "Fine", "inputs": [{"cell": "FixedCost", "value": 1}]})).unwrap();
    // Someone turns the input into a formula.
    let version = room.session.version();
    let write = json!({"blocks": [{"at": "Inputs!B3", "values": "=B2/4"}]});
    let mut txn = room.doc.transact_mut();
    sheet_live::build::write_range(&mut room.session, &mut txn, &Call::direct(&version), write)
        .unwrap();
    drop(txn);
    let out = compare(&room.session, json!({})).unwrap();
    assert_eq!(out["columns"], json!(["Base", "Fine"]));
    assert_eq!(out["notCompared"][0]["scenario"], "Wet summer");
    let args = json!({"output": "TotalProfit", "target": 0, "input": "FixedCost", "scenario": "Wet summer"});
    assert!(goal_seek(&room.session, args).unwrap_err().0.contains("cannot be calculated"));
    let overview = sheet_live::read::overview(&room.session);
    assert!(
        overview["scenarios"][0]["problems"][0].as_str().unwrap().contains("holds the formula")
    );
    // It can still be mended.
    room.set(json!({"name": "Wet summer", "inputs": [{"cell": "Inputs!B3", "value": null}]}))
        .unwrap();
    assert!(compare(&room.session, json!({})).unwrap().get("notCompared").is_none());
}

#[test]
fn checks_that_fail_in_a_scenario_are_named() {
    let mut room = Room::example();
    room.set(json!({"name": "More bikes", "inputs": [{"cell": "BikesStart", "value": 500}]}))
        .unwrap();
    let out = compare(&room.session, json!({"scenarios": ["More bikes"]})).unwrap();
    assert_eq!(out["warnings"][0]["scenario"], "More bikes");
    assert_eq!(out["warnings"][0]["checksFailing"]["cells"], json!(["Summary!B5"]));
}

#[test]
fn a_goal_is_reached_and_nothing_is_written() {
    let room = Room::example();
    let version = room.session.version();
    let args = json!({"output": "TotalProfit", "target": 0, "input": "RidesPerBikeDay"});
    let out = goal_seek(&room.session, args).unwrap();
    // By hand: the rides that pay for the bikes and the fixed cost.
    let rides = (3.0 * 480_000.0 / 1650.0 + 1150.0) / (330.0 * 2.4);
    assert_eq!(out["reached"], true);
    assert!((out["answer"]["value"].as_f64().unwrap() - rides).abs() < 1e-8, "{out}");
    assert_eq!(out["input"]["now"], "3.5");
    assert!(out["watchedMoved"].as_array().unwrap().iter().any(|m| m["output"] == "FinalMargin"));
    assert_eq!(room.session.version(), version);

    // Bikes come whole, so the numbers on either side are there too.
    let args = json!({"output": "TotalProfit", "target": 1_000_000, "input": "BikesAdded"});
    let out = goal_seek(&room.session, args).unwrap();
    assert_eq!(out["nearestWhole"].as_array().unwrap().len(), 2, "{out}");

    let args = json!({"output": "TotalProfit", "target": 0, "input": "RidesPerBikeDay", "scenario": "Wet summer"});
    let rides = (3.0 * 480_000.0 / 1500.0 + 1150.0) / (330.0 * 2.4);
    let out = goal_seek(&room.session, args).unwrap();
    assert!((out["answer"]["value"].as_f64().unwrap() - rides).abs() < 1e-8, "{out}");
}

#[test]
fn a_goal_out_of_reach_says_why() {
    let room = Room::example();
    let seek = |args: Value| goal_seek(&room.session, args);
    let out = seek(
        json!({"output": "TotalProfit", "target": 1e9, "input": "RidesPerBikeDay", "between": [0, 10]}),
    );
    let out = out.unwrap();
    assert_eq!((&out["reached"], &out["closest"]["value"]), (&json!(false), &json!(10.0)));
    assert!(out["why"].as_str().unwrap().contains("Tried from 0.0 to 10.0"), "{out}");
    let out = seek(json!({"output": "TotalProfit", "target": 1, "input": "Stations!B2"})).unwrap();
    assert!(out["why"].as_str().unwrap().contains("does not move"), "{out}");
    assert!(out.get("closest").is_none());
    for (args, why) in [
        (json!({"output": "Inputs!B2", "target": 1, "input": "FixedCost"}), "is not calculated"),
        (json!({"output": "TotalProfit", "target": 1, "input": "Plan!B2"}), "holds the formula"),
        (
            json!({"output": "TotalProfit", "target": "30%", "input": "FixedCost"}),
            "has to be a number",
        ),
        (
            json!({"output": "TotalProfit", "target": 1, "input": "FixedCost", "between": [2, 1]}),
            "lowest",
        ),
        (json!({"output": "TotalProfit", "target": 1, "input": "Inputs!C2"}), "holds no number"),
    ] {
        let refused = seek(args).unwrap_err();
        assert!(refused.0.contains(why), "{refused}");
    }
}

#[test]
fn an_output_that_jumps_past_the_goal_is_not_called_reached() {
    let room = Room::small("A1 10  @input\nB1 =IF(A1>=12,100,20)  @output\nC1 =1/(A1-20)  @output");
    let out =
        goal_seek(&room.session, json!({"output": "Plan!B1", "target": 50, "input": "Plan!A1"}));
    let out = out.unwrap();
    assert_eq!(out["reached"], false);
    assert!(out["why"].as_str().unwrap().contains("jumps"), "{out}");
}

#[test]
fn a_grid_of_two_inputs_matches_the_formula() {
    let room =
        Room::small("A1 100  @input\nA2 3  @input\nB1 =A1*A2+1  @output\nB2 =IF(A1>105,NA(),A1)");
    let args = json!({"outputs": ["Plan!B1"], "across": {"input": "Plan!A1", "by": [-0.1, 0, 0.1]},
        "down": {"input": "Plan!A2", "values": [1, 2, 3, 4]}});
    let out = sensitivity(&room.session, args).unwrap();
    assert_eq!(out["across"]["values"], json!(["90", "100", "110"]));
    assert_eq!(
        out["rows"],
        json!([
            ["91", "101", "111"],
            ["181", "201", "221"],
            ["271", "301", "331"],
            ["361", "401", "441"]
        ])
    );
    assert_eq!(out["output"]["now"], "301");
    // Along one input, several outputs, and an error stays an error.
    let args = json!({"outputs": ["Plan!B1", "Plan!B2"], "across": {"input": "Plan!A1"}});
    let out = sensitivity(&room.session, args).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["241", "271", "301", "331", "361"]));
    assert_eq!(out["outputs"][1]["values"], json!(["80", "90", "100", "#N/A", "#N/A"]));
}

#[test]
fn inputs_are_ranked_by_what_they_move() {
    let room = Room::example();
    let out =
        sensitivity(&room.session, json!({"outputs": ["TotalProfit"], "drivers": {}})).unwrap();
    let order: Vec<&str> =
        out["drivers"].as_array().unwrap().iter().map(|d| d["cell"].as_str().unwrap()).collect();
    // Rides, price and days all scale revenue, so they tie at the top; bikes added move least.
    assert_eq!(order.len(), 7, "{order:?}");
    assert_eq!(*order.last().unwrap(), "BikesAdded", "{out}");
    let top: std::collections::BTreeSet<&str> = order[..3].iter().copied().collect();
    assert_eq!(top, ["DaysInService", "RevenuePerRide", "RidesPerBikeDay"].into());
    assert_eq!(out["drivers"][0]["less"]["output"], "$778,920");
    let rides = row(&out["drivers"], "RidesPerBikeDay");
    // The cell shows one decimal, which would round 3.15 to 3.2.
    assert_eq!(rides["less"]["input"], "3.15");
    assert!(out["skipped"].as_array().is_none_or(|s| s.iter().all(|s| s["cell"] == "StartDate")));
    let args =
        json!({"outputs": ["TotalProfit"], "drivers": {"inputs": ["FixedCost", "Stations!B2"]}});
    let out = sensitivity(&room.session, args).unwrap();
    assert_eq!(out["unmoved"], json!(["Stations!B2"]));
}

#[test]
fn a_table_asks_for_one_shape() {
    let room = Room::example();
    let along = json!({"input": "FixedCost"});
    for (args, why) in [
        (json!({}), "Give `across`"),
        (json!({"down": along}), "Give `across`"),
        (json!({"across": along, "drivers": {}}), "Give `across`"),
        (json!({"across": along, "down": {"input": "RidesPerBikeDay"}}), "shows one output"),
        (json!({"outputs": ["TotalProfit"], "across": along, "down": along}), "same input"),
        (json!({"across": {"input": "StartDate"}}), "Give its `values`"),
        (json!({"across": {"input": "FixedCost", "values": ["5%"]}}), "Give numbers"),
        (json!({"across": {"input": "FixedCost", "values": []}}), "1 to 15"),
    ] {
        let refused = sensitivity(&room.session, args.clone()).unwrap_err();
        assert!(refused.0.contains(why), "{args}: {refused}");
    }
}

#[test]
fn one_cell_of_a_filled_row_changes_alone() {
    let mut room = Room::small("A1 5  @input fill:A1:C1\nA2 =A1*100+B1*10+C1  @output");
    for (name, cell) in [("First", "Plan!A1"), ("Second", "Plan!B1")] {
        room.set(json!({"name": name, "inputs": [{"cell": cell, "value": 7}]})).unwrap();
    }
    let out = compare(&room.session, json!({})).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["555", "755", "575"]));
}

#[test]
fn an_input_without_a_name_is_followed_when_rows_move() {
    let mut room = Room::small("A1 5  @input\nA2 7  @input\nB1 =A1*A2  @output");
    room.set(json!({"name": "Case", "inputs": [{"cell": "Plan!A2", "value": 10}]})).unwrap();
    assert_eq!(room.file("case").unwrap()["overrides"][0]["id"], "plan/r2/c1");
    // A row is put in between, as a change on disk does it.
    let mut files = room.session.files().clone();
    let text = "# sheet: Plan\n# rows: r1 r9 r2\nA1 5  @input\nA2 1  @input\nA3 7  @input\nB1 =A1*A3  @output\n";
    files.sheets.insert("plan".into(), SheetCells::read(text).0);
    let mut moved = Room::new(&files);
    let out = compare(&moved.session, json!({})).unwrap();
    assert_eq!(out["inputs"][0]["cell"], "Plan!A3");
    assert_eq!(out["outputs"][0]["values"], json!(["35", "50"]));
    // Setting the cell that has the old address now is another input.
    moved.set(json!({"name": "Case", "inputs": [{"cell": "Plan!A2", "value": 3}]})).unwrap();
    let list = moved.file("case").unwrap()["overrides"].as_array().unwrap().clone();
    assert_eq!(list.len(), 2, "{list:?}");
    moved.set(json!({"name": "Case", "inputs": [{"cell": "Plan!A3", "value": null}]})).unwrap();
    assert_eq!(moved.file("case").unwrap()["overrides"][0]["value"], 3);

    // Its row is gone, so the case is not calculated.
    let mut files = moved.session.files().clone();
    let text =
        "# sheet: Plan\n# rows: r1 r2 next=r10\nA1 5  @input\nA2 7  @input\nB1 =A1*A2  @output\n";
    files.sheets.insert("plan".into(), SheetCells::read(text).0);
    let mut lost = Room::new(&files);
    let out = compare(&lost.session, json!({})).unwrap();
    assert!(out["notCompared"][0]["why"][0].as_str().unwrap().contains("no longer there"), "{out}");
    // The input that is lost is taken out by its old address, which another cell has now.
    lost.set(json!({"name": "Case", "inputs": [
        {"cell": "Plan!A2", "value": null}, {"cell": "Plan!A1", "value": 6}]}))
        .unwrap();
    let out = compare(&lost.session, json!({})).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["35", "42"]));
}

#[test]
fn a_new_case_never_changes_one_whose_file_has_its_name() {
    let mut room = Room::example();
    // The file of Wet summer is downside.json.
    let before = room.file("downside").cloned();
    assert!(room.set(json!({"name": "downside", "remove": true})).is_err());
    room.set(json!({"name": "downside", "inputs": [{"cell": "FixedCost", "value": 6e5}]})).unwrap();
    assert_eq!(room.file("downside").cloned(), before);
    assert_eq!(room.file("downside-2").unwrap()["name"], "downside");
}

/// Sales by region in a pivot, a total over it, and a price that the sales are made with.
fn with_pivot() -> Room {
    let cells = "# sheet: Main
A1 \"Region\"
B1 \"Units\"
C1 \"Sales\"
A2 \"North\"
B2 10
C2 =B2*$H$1
A3 \"South\"
B3 20
C3 =B3*$H$1
A4 \"North\"
B4 30
C4 =B4*$H$1
H1 2
H2 =SUM(ByRegion[Sales])
H3 5
H4 =H3*2
";
    let object = |value: Value| match value {
        Value::Object(map) => map,
        _ => panic!(),
    };
    let book = object(json!({"version": 1, "name": "P", "sheets": [{"id": "main"}]}));
    let mut files = Files { book, ..Files::default() };
    files.sheets.insert("main".into(), SheetCells::read(cells).0);
    let table = json!({"version": 1, "name": "Sales", "ref": "Main!A1:C4",
        "columns": ["Region", "Units", "Sales"]});
    files.parts.insert("tables/sales.json".into(), table);
    let pivot = json!({"version": 1, "name": "ByRegion", "source": "Sales", "at": "Main!E1",
        "rows": [{"column": "Region"}], "values": [{"column": "Sales", "as": "sum"}]});
    files.parts.insert("pivots/by-region.json".into(), pivot);
    Room::new(&files)
}

#[test]
fn pivots_follow_the_values_that_are_tried() {
    let mut room = with_pivot();
    let out = goal_seek(&room.session, json!({"output": "H2", "target": 300, "input": "H1"}));
    let out = out.unwrap();
    assert_eq!(out["reached"], true, "{out}");
    assert_eq!(out["answer"]["value"], 5.0);
    // A cell of the pivot itself can be the goal: North sells 40.
    let out = goal_seek(&room.session, json!({"output": "F2", "target": 120, "input": "H1"}));
    assert_eq!(out.unwrap()["answer"]["value"], 3.0);

    let values: Vec<f64> = (1..=9).map(f64::from).collect();
    let args = json!({"outputs": ["H2", "F2"], "across": {"input": "H1", "values": values}});
    let out = sensitivity(&room.session, args).unwrap();
    let sums: Vec<String> = (1..=9).map(|n| (n * 60).to_string()).collect();
    assert_eq!(row(&out["outputs"], "Main!H2")["values"], json!(sums));
    let north: Vec<String> = (1..=9).map(|n| (n * 40).to_string()).collect();
    assert_eq!(out["outputs"][1]["values"], json!(north));

    // An input that no pivot reads still gives what it should.
    let args = json!({"outputs": ["H4"], "across": {"input": "H3", "values": [1, 2]}});
    let out = sensitivity(&room.session, args).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["2", "4"]));

    let args = json!({"name": "Dear", "inputs": [{"cell": "Main!H1", "value": 3}]});
    room.set(args).unwrap();
    let out = compare(&room.session, json!({"outputs": ["H2"]})).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["120", "180"]));
}

#[test]
fn what_a_pivot_shows_is_no_input() {
    let mut room = with_pivot();
    let args = json!({"name": "Dear", "inputs": [{"cell": "Main!F2", "value": 3}]});
    let why = room.set(args).unwrap_err().0;
    assert!(why.contains("ByRegion"), "{why}");
    let args = json!({"output": "H2", "target": 300, "input": "F2"});
    assert!(goal_seek(&room.session, args).unwrap_err().0.contains("ByRegion"));
}

#[test]
fn inputs_behind_a_pivot_are_not_left_out_in_silence() {
    let room = with_pivot();
    let args = json!({"outputs": ["H2"], "drivers": {"inputs": ["H1", "B2"]}});
    let out = sensitivity(&room.session, args).unwrap();
    assert_eq!(out["drivers"][0]["cell"], "Main!H1", "{out}");
    assert_eq!(out["drivers"][0]["swing"], "24");
    let why = sensitivity(&room.session, json!({"outputs": ["H2"], "drivers": {}})).unwrap_err().0;
    assert!(why.contains("ByRegion"), "{why}");
}

#[test]
fn an_input_whose_cell_is_gone_can_be_taken_out() {
    let mut room = with_pivot();
    let args = json!({"name": "Dear", "inputs": [{"cell": "Main!H1", "value": 3},
        {"cell": "Main!H3", "value": 1}]});
    room.set(args).unwrap();
    let mut files = room.session.files().clone();
    let scenario = files.parts.get_mut("scenarios/dear.json").unwrap();
    scenario["overrides"][1] = json!({"ref": "#REF!", "value": 1});
    let mut room = Room::new(&files);
    let out = compare(&room.session, json!({"outputs": ["H2"]})).unwrap();
    assert_eq!(out["notCompared"][0]["scenario"], "Dear");
    room.set(json!({"name": "Dear", "inputs": [{"cell": "#REF!", "value": null}]})).unwrap();
    assert_eq!(room.file("dear").unwrap()["overrides"].as_array().unwrap().len(), 1);
    let out = compare(&room.session, json!({"outputs": ["H2"]})).unwrap();
    assert_eq!(out["outputs"][0]["values"], json!(["120", "180"]));
}

#[test]
fn taking_an_input_out_leaves_the_others() {
    let mut room = with_pivot();
    room.set(json!({"name": "Dear", "inputs": [{"cell": "Main!H1", "value": 3}]})).unwrap();
    let mut files = room.session.files().clone();
    let scenario = files.parts.get_mut("scenarios/dear.json").unwrap();
    // One that lost its cell still has the address that the other one has now.
    let lost = json!({"ref": "Main!H1", "id": "main/rzzz/czzz", "value": 9});
    let kept = json!({"ref": "Main!H3", "value": 1});
    scenario["overrides"].as_array_mut().unwrap().extend([lost.clone(), kept.clone()]);
    let mut room = Room::new(&files);
    let out = json!({"name": "Dear", "inputs": [{"cell": "Main!H1", "value": null}]});
    room.set(out.clone()).unwrap();
    assert_eq!(room.file("dear").unwrap()["overrides"], json!([lost, kept]));
    room.set(out).unwrap();
    assert_eq!(room.file("dear").unwrap()["overrides"], json!([kept]));
}

#[test]
fn a_blank_input_below_the_data_goes_by_its_address() {
    let mut room = Room::small("A1 5\nA2 7\nB1 =A1+A3  @output");
    let args = json!({"name": "Case", "inputs": [{"cell": "Plan!A3", "value": 1},
        {"cell": "Plan!A2", "value": 2}]});
    room.set(args).unwrap();
    let kept = &room.file("case").unwrap()["overrides"];
    assert_eq!(kept[0], json!({"ref": "Plan!A3", "value": 1}));
    assert_eq!(kept[1]["id"], "plan/r2/c1");
}

/// In a workbook with this many formulas, only those that the output needs run at each value tried.
#[test]
fn a_goal_in_a_large_workbook_is_what_the_workbook_gives() {
    let last = 3000;
    let mut cells = format!("# rows: r1..r{last}\n# cols: c1..c5\n");
    cells += &format!("A1  0.08  @input\nA2  =SUM(C1:C{last})  @output\nA3  =SUM(D1:D{last})\n");
    for row in 1..=last {
        cells += &format!("B{row}  {}  @input\n", row % 17);
    }
    cells += &format!("C1  =B1*$A$1  fill:C1:C{last}\nD1  =C1*2+B1  fill:D1:D{last}\n");
    let room = Room::small(&cells);
    let total: i32 = (1..=last).map(|row| row % 17).sum();
    let args = json!({"output": "Plan!A2", "target": f64::from(total) / 4.0, "input": "Plan!A1"});
    let out = goal_seek(&room.session, args).unwrap();
    assert_eq!(out["reached"], true, "{out}");
    let found = out["answer"]["value"].as_f64().unwrap();
    assert!((found - 0.25).abs() < 1e-9, "{out}");
    let args = json!({"outputs": ["Plan!A3"], "drivers": {"inputs": ["Plan!A1"], "by": 0.5}});
    let out = sensitivity(&room.session, args).unwrap();
    let swing = format!("{:.2}", f64::from(total) * 2.0 * 0.08);
    assert_eq!(out["drivers"][0]["swing"], json!(swing), "{out}");
}
