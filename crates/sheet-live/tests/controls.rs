//! The controls of a dashboard, on the example that has some.

use std::path::Path;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::board::{self, Asked, Board, Shows, board, choose, write};
use sheet_live::controls::ControlView;
use sheet_live::offline::offline;
use sheet_live::page::Page;
use sheet_live::route::{Call, Kind};
use sheet_live::suggest::Stamp;
use sheet_live::{Draft, Files, Session, Wire, show, wire};
use sheet_model::CellPos;
use sheet_model::cells::SheetCells;
use sheet_model::entry::Locale;
use sheet_model::files::Author;
use yrs::{Doc, ReadTxn, StateVector, Transact};

const DASHBOARD: &str = "dashboards/plan.json";

/// The example, with changes to its files and the text of its cells.
fn open(change: impl FnOnce(&mut Files), cells: impl FnOnce(String) -> String) -> (Doc, Session) {
    let root = Path::new("../../examples/lake-hire.sheet");
    let text = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
    let parse = |file: &str| -> Value { serde_json::from_str(&text(file)).unwrap() };
    let Value::Object(book) = parse("workbook.json") else { panic!("it is an object") };
    let mut files = Files { book, sheets: Default::default(), parts: Default::default() };
    let plan = SheetCells::read(&cells(text("sheets/plan.cells"))).0;
    files.sheets.insert("plan".into(), plan);
    for part in [
        DASHBOARD,
        "charts/profit-by-month.json",
        "scenarios/rainy-summer.json",
        "scenarios/bigger-fleet.json",
    ] {
        files.parts.insert(part.into(), parse(part));
    }
    change(&mut files);
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let mut session = Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    session.sync(&doc);
    (doc, session)
}

fn example() -> (Doc, Session) {
    open(|_| (), |text| text)
}

fn seen(session: &Session) -> Board {
    board(session, "plan", &Asked::default()).unwrap()
}

fn control<'a>(board: &'a Board, label: &str) -> &'a ControlView {
    board.controls.iter().find(|control| control.label == label).unwrap()
}

fn set(doc: &Doc, session: &mut Session, name: &str, value: Value) {
    let chosen = choose(session, "plan", name, &value).unwrap();
    let change = |draft: &mut Draft| {
        write(draft, chosen);
        Ok(())
    };
    let version = session.version();
    session.edit(&mut doc.transact_mut(), &version, |_| Ok(Vec::new()), change).unwrap();
}

fn refused(session: &Session, name: &str, value: Value) -> String {
    choose(session, "plan", name, &value).unwrap_err().0
}

fn profit(board: &Board) -> &str {
    let Shows::Kpi { value: Some(value), .. } = &board.tiles[0].shows else { panic!("no profit") };
    value
}

#[test]
fn controls_say_where_they_stand_and_how_far_they_go() {
    let (_, session) = example();
    let board = seen(&session);
    assert!(board.problems.is_empty(), "{:?}", board.problems);
    assert!(board.controls.iter().all(|c| c.problem.is_none() && !c.changed), "{board:#?}");
    let price = control(&board, "Price for a day");
    assert_eq!((price.value.as_str(), price.number), ("$45", Some(45.0)));
    assert_eq!((price.min, price.max, price.step), (Some(20.0), Some(90.0), Some(1.0)));
    let open = control(&board, "Open");
    assert_eq!(open.options, ["June to August", "April to October", "All year"]);
    assert_eq!(control(&board, "A guide on every boat").value, "FALSE");
    let presets: Vec<_> = board.presets.iter().map(|p| (p.name.as_str(), p.on)).collect();
    assert_eq!(presets, [("Rainy summer", false), ("Bigger fleet", false)]);
}

#[test]
fn a_control_reaches_the_results_and_goes_back() {
    let (doc, mut session) = example();
    let before = profit(&seen(&session)).to_string();
    set(&doc, &mut session, "price for a day", json!(60));
    let board = seen(&session);
    assert_ne!(profit(&board), before);
    let price = control(&board, "Price for a day");
    assert!(price.changed);
    assert_eq!((price.value.as_str(), price.start.as_deref()), ("$60", Some("$45")));
    set(&doc, &mut session, "Plan!B2", Value::Null);
    let board = seen(&session);
    assert_eq!(profit(&board), before);
    assert!(!control(&board, "Price for a day").changed);
}

#[test]
fn a_value_past_the_limits_or_between_the_steps_is_refused() {
    let (_, session) = example();
    let no = |name: &str, value: Value| refused(&session, name, value);
    assert_eq!(no("Price for a day", json!(91)), "Price for a day goes from $20 to $90.");
    assert_eq!(no("Boats", json!(2.5)), "Boats goes in steps of 1: 2 or 3.");
    assert_eq!(no("Boats", json!("many")), "Boats takes a number.");
    assert_eq!(no("Boats", json!("=1+1")), "Boats takes a number.");
    assert!(no("Open", json!("Never")).contains("June to August, April to October, All year."));
    assert!(no("A guide on every boat", json!("yes")).contains("true or false"));
    assert!(no("Colour", json!(1)).starts_with("There is no control `Colour`. The controls are"));
    // Steps of a hundredth do not add up exactly.
    for n in 20..=95 {
        choose(&session, "plan", "Plan!B4", &json!(f64::from(n) / 100.0)).unwrap();
    }
    // As it is typed: the cell shows percents.
    for text in ["38%", "38"] {
        let writes = choose(&session, "plan", "Plan!B4", &json!(text)).unwrap();
        assert!(format!("{writes:?}").contains("Number(0.38)"), "{writes:?}");
    }
}

#[test]
fn a_start_is_what_the_cell_held_when_the_control_was_first_used() {
    let forget = |files: &mut Files| {
        let controls = files.parts[DASHBOARD]["controls"].clone();
        let mut controls = controls.as_array().unwrap().clone();
        controls.iter_mut().for_each(|c| _ = c.as_object_mut().unwrap().remove("start"));
        files.parts.get_mut(DASHBOARD).unwrap()["controls"] = controls.into();
    };
    let (doc, mut session) = open(forget, |text| text.replace("B2   45", "B2   50"));
    assert_eq!(control(&seen(&session), "Price for a day").start, None);
    // Back to a start that nobody has left.
    assert_eq!(choose(&session, "plan", "Price for a day", &Value::Null).unwrap(), []);
    set(&doc, &mut session, "Price for a day", json!(60));
    set(&doc, &mut session, "Price for a day", json!(70));
    assert_eq!(control(&seen(&session), "Price for a day").start.as_deref(), Some("$50"));
    set(&doc, &mut session, "Price for a day", json!({"keep": true}));
    let board = seen(&session);
    let price = control(&board, "Price for a day");
    assert_eq!((price.start.as_deref(), price.changed), (Some("$70"), false));
}

#[test]
fn a_preset_sets_its_controls_and_puts_back_the_others() {
    let (doc, mut session) = example();
    set(&doc, &mut session, "Open", json!("All year"));
    let preset = seen(&session).presets.remove(1);
    for (cell, value) in preset.values {
        set(&doc, &mut session, &cell, value);
    }
    let board = seen(&session);
    assert_eq!(board.presets.iter().map(|p| p.on).collect::<Vec<_>>(), [false, true]);
    assert_eq!(control(&board, "Open").value, "April to October");
    assert_eq!(control(&board, "Boats").value, "40");
}

#[test]
fn a_scenario_is_a_preset_only_when_every_input_has_a_control() {
    let more = |files: &mut Files| {
        let rainy = files.parts.get_mut("scenarios/rainy-summer.json").unwrap();
        let cost = json!({"ref": "Plan!B9", "value": 200});
        rainy["overrides"].as_array_mut().unwrap().push(cost);
        files.parts.get_mut("scenarios/bigger-fleet.json").unwrap()["overrides"][1]["value"] =
            json!(400);
    };
    let (_, session) = open(more, |text| text);
    let presets = seen(&session).presets;
    assert_eq!(presets.len(), 1);
    assert_eq!(presets[0].problem.as_deref(), Some("Boats goes from 1 to 80."));
}

#[test]
fn a_control_says_what_is_wrong_with_its_cell() {
    let (_, session) =
        open(|_| (), |text| text.replace("B2   45", "B2   =40+5").replace("B3   24", "B3   200"));
    let board = seen(&session);
    let problem = |label: &str| control(&board, label).problem.clone().unwrap();
    assert_eq!(problem("Price for a day"), "Plan!B2 holds a formula, so it cannot be set here.");
    assert_eq!(problem("Boats"), "Boats goes from 1 to 80.");
    assert!(refused(&session, "Price for a day", json!(50)).contains("formula"));
    // One that someone typed over can still be set to something that fits.
    choose(&session, "plan", "Boats", &json!(30)).unwrap();
}

#[test]
fn a_drag_is_one_step_to_take_back() {
    let (doc, _) = example();
    let session = Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    let mut page =
        Page::new(session, Locale { year: 2026, day_first: false, decimal_comma: false }, 7);
    page.restart(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
    let drag = |page: &mut Page, n: f64, more: bool| {
        page.filter("plan", &[("Plan!B2".into(), json!(n))], more).unwrap();
    };
    let price = |page: &mut Page| page.session().shown("plan", CellPos::new(2, 2)).text;
    for (n, more) in [(50.0, false), (55.0, true), (55.0, true), (60.0, true), (70.0, false)] {
        drag(&mut page, n, more);
    }
    assert_eq!(page.unsent().len(), 2);
    page.undo();
    assert_eq!(price(&mut page), "$60");
    page.undo();
    assert_eq!(price(&mut page), "$45");
    page.redo();
    assert_eq!(price(&mut page), "$60");
    // What was typed in between is a step of its own.
    drag(&mut page, 61.0, false);
    let typed = json!([{"type": "set", "cells": [{"row": 3, "col": 2, "input": "30"}]}]);
    page.apply("plan", serde_json::from_value(typed).unwrap()).unwrap();
    drag(&mut page, 62.0, true);
    page.undo();
    assert_eq!(price(&mut page), "$61");
    assert_eq!(page.session().shown("plan", CellPos::new(3, 2)).text, "30");
}

#[test]
fn a_file_of_its_own_has_controls_and_presets_that_work() {
    let more = |files: &mut Files| {
        let secret =
            json!({"version": 1, "name": "Hush", "overrides": [{"ref": "Plan!B9", "value": 1}]});
        files.parts.insert("scenarios/hush.json".into(), secret);
    };
    let (_, session) = open(more, |text| text + "H1   \"private\"\n");
    let made = offline(&session, "plan").unwrap();
    assert_eq!((&made.whole, &made.notes), (&None, &vec![]));
    let text = format!("{:?}", made.files);
    assert!(!text.contains("Hush") && !text.contains("private"), "{text}");
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &made.files.wire()));
    let mut alone = Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    alone.sync(&doc);
    assert_eq!(seen(&alone).presets, seen(&session).presets);
    let (doc_here, mut here) = example();
    for (name, value) in [("Boats", json!(40)), ("Open", json!("All year"))] {
        set(&doc, &mut alone, name, value.clone());
        set(&doc_here, &mut here, name, value);
    }
    assert_eq!(profit(&seen(&alone)), profit(&seen(&here)));
}

#[test]
fn claude_adds_controls_and_sets_them() {
    let (doc, mut session) = example();
    let call = |session: &mut Session, controls: Value| {
        let version = session.version();
        let args = json!({"sheet": "Trial", "controls": controls,
            "tiles": [{"id": "all", "type": "kpi", "value": "B9"}]});
        show::add_dashboard(session, &mut doc.transact_mut(), &Call::direct(&version), args)
            .map_err(|why| why.0)
    };
    for (control, why) in [
        (json!({"cell": "B1", "control": "slider"}), "needs `min` and `max`"),
        (json!({"cell": "B1", "control": "number", "min": 5, "max": 1}), "`min` below its `max`"),
        (json!({"cell": "B1", "control": "number", "step": 0}), "`step` above zero"),
        (json!({"cell": "B1", "control": "choice"}), "needs `options`"),
        (json!({"cell": "B1", "control": "toggle", "max": 5}), "takes no numbers"),
        (json!({"cell": "B1", "control": "number", "max": 5, "start": 6}), "`start`"),
        (json!({"cell": "B1", "control": "dial"}), "does not read"),
        (json!({"cell": "B1", "control": "number", "least": 5}), "no field `least`"),
    ] {
        let said = call(&mut session, json!([control])).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let twice = json!({"cell": "B1", "control": "number"});
    assert!(call(&mut session, json!([twice, twice])).unwrap_err().contains("two controls"));
    // An empty cell gets the start, so that formulas have something to work with.
    let out = call(
        &mut session,
        json!([
            {"cell": "B1", "control": "slider", "label": "Share", "min": 0, "max": 1, "start": 0.5},
            {"cell": "B2", "control": "choice", "label": "Size", "options": [1, 2, 5], "start": 2},
            {"cell": "B3", "control": "toggle", "label": "Rush"}
        ]),
    )
    .unwrap();
    assert_eq!(
        out["controls"],
        json!([{"control": "Share", "cell": "Trial!B1", "value": "0.5"},
            {"control": "Size", "cell": "Trial!B2", "value": "2"},
            {"control": "Rush", "cell": "Trial!B3", "value": "FALSE"}])
    );
    let version = session.version();
    let args = json!({"sheet": "Trial", "values": [{"filter": "Share", "value": 0.25},
        {"filter": "Size", "value": 5}]});
    let call = Call::direct(&version);
    let out = show::set_filter(&mut session, &mut doc.transact_mut(), &call, args).unwrap();
    assert_eq!(out["controls"][0]["start"], "0.5");
    assert_eq!(out["controls"][1]["value"], "5");
}

/// The example with one control more, on Plan!H1, and cells beside it.
fn with(knob: Value, cells: &str) -> (Doc, Session) {
    let mut knob = knob;
    knob["cell"] = json!("Plan!H1");
    knob["label"] = json!("New");
    let add = |files: &mut Files| {
        let file = files.parts.get_mut(DASHBOARD).unwrap();
        file["controls"].as_array_mut().unwrap().push(knob);
    };
    open(add, |text| format!("{}\n{cells}\n", text.trim_end()))
}

#[test]
fn a_control_that_cannot_be_set_does_not_stop_the_others() {
    let (doc, mut session) = open(|_| (), |text| text.replace("B2   45", "B2   =40+9"));
    let price = control(&seen(&session), "Price for a day").clone();
    assert!(price.fixed && !price.changed);
    let preset = seen(&session).presets.remove(0);
    assert_eq!(preset.problem, None);
    for (cell, value) in preset.values {
        set(&doc, &mut session, &cell, value);
    }
    assert!(seen(&session).presets[0].on);
}

#[test]
fn a_choice_shows_as_its_options_do() {
    let cells = "H1 0.05\nI1 0.05  fmt:percent0\nI2 0.08  fmt:percent0";
    let (doc, mut session) = with(json!({"control": "choice", "options": "Plan!I1:I2"}), cells);
    let new = control(&seen(&session), "New").clone();
    assert_eq!((new.value.as_str(), new.problem), ("5%", None));
    set(&doc, &mut session, "New", json!("8%"));
    assert_eq!(control(&seen(&session), "New").value, "8%");

    // Those that look the same are told apart.
    let knob = json!({"control": "choice", "options": [0.551, 0.552, 0.6]});
    let (doc, mut session) = with(knob, "H1 0.6  fmt:percent0");
    assert_eq!(control(&seen(&session), "New").options, ["0.551", "0.552", "60%"]);
    set(&doc, &mut session, "New", json!("0.552"));
    assert_eq!(control(&seen(&session), "New").value, "0.552");
}

#[test]
fn a_long_choice_says_how_many_are_left_out_and_shows_the_chosen_one() {
    let cells: Vec<String> = (1..=600).map(|n| format!("I{n} \"Name {n}\"")).collect();
    let cells = format!("H1 \"Name 550\"\n{}", cells.join("\n"));
    let (_, session) = with(json!({"control": "choice", "options": "Plan!I1:I600"}), &cells);
    let new = control(&seen(&session), "New").clone();
    assert_eq!((new.options.len(), new.more), (500, 100));
    assert!(new.options.contains(&new.value) && new.problem.is_none());
}

#[test]
fn dates_stay_dates() {
    let cells = "H1 2027-01-01\nI1 2027-01-01\nI2 2027-02-01";
    let knob = json!({"control": "choice", "options": "Plan!I1:I2"});
    let (doc, mut session) = with(knob, cells);
    let day = |session: &Session| control(&seen(session), "New").clone();
    let options = day(&session).options;
    set(&doc, &mut session, "New", json!(options[1]));
    assert_eq!(day(&session).value, options[1]);
    assert_eq!(session.shown("plan", CellPos::new(1, 8)).text, options[1]);
    // As a scenario gives it.
    set(&doc, &mut session, "New", json!({"date": "2027-01-01"}));
    assert_eq!(day(&session).value, options[0]);
    assert!(refused(&session, "New", json!({"date": "2027-03-01"})).contains("not one of"));
}

#[test]
fn a_value_that_does_not_fit_never_becomes_the_start() {
    let typed = |text: String| text.replace("B3   24", "B3   200");
    let forget = |files: &mut Files| {
        let boats = &mut files.parts.get_mut(DASHBOARD).unwrap()["controls"][2];
        assert_eq!(boats["label"], "Boats");
        boats.as_object_mut().unwrap().remove("start");
    };
    let (doc, mut session) = open(forget, typed);
    let keep = json!({"keep": true});
    assert_eq!(refused(&session, "Boats", keep), "Boats goes from 1 to 80.");
    set(&doc, &mut session, "Boats", json!(30));
    assert_eq!(control(&seen(&session), "Boats").start, None);
}

#[test]
fn a_decimal_comma_is_read_where_the_person_writes_one() {
    let (_, session) = with(json!({"control": "number"}), "H1 2");
    let typed = |decimal_comma| {
        let locale = Locale { year: 2026, day_first: false, decimal_comma };
        board::choose_typed(&session, "plan", "New", &json!("1,5"), locale)
    };
    assert!(format!("{:?}", typed(true).unwrap()).contains("Number(1.5)"));
    assert!(typed(false).is_err());
}

#[test]
fn a_new_list_of_controls_keeps_where_they_started() {
    let (doc, mut session) = example();
    set(&doc, &mut session, "Price for a day", json!(60));
    let send = |session: &mut Session, min: i64| {
        let price = json!({"cell": "Plan!B2", "control": "number", "label": "Price", "min": min});
        let asked = json!({"sheet": "Plan", "controls": [price]});
        let version = session.version();
        let call = Call::direct(&version);
        show::add_dashboard(session, &mut doc.transact_mut(), &call, asked).unwrap();
        control(&seen(session), "Price").start.clone()
    };
    assert_eq!(send(&mut session, 20).as_deref(), Some("$45"));
    // It does not fit any more.
    assert_eq!(send(&mut session, 50), None);
}

#[test]
fn a_start_that_is_a_day_is_kept_too() {
    let knob = json!({"cell": "Plan!H1", "control": "number", "label": "New"});
    let (doc, mut session) = with(knob, "H1 2027-05-03\n");
    set(&doc, &mut session, "New", json!({"date": "2027-05-10"}));
    let start = |session: &Session| control(&seen(session), "New").start.clone();
    let was = start(&session);
    assert!(was.is_some());
    let send = |session: &mut Session, more: Value| {
        let mut knob = json!({"cell": "Plan!H1", "control": "number", "label": "New"});
        knob.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let version = session.version();
        let asked = json!({"sheet": "Plan", "controls": [knob]});
        let call = Call::direct(&version);
        show::add_dashboard(session, &mut doc.transact_mut(), &call, asked).unwrap();
        start(session)
    };
    assert_eq!(send(&mut session, json!({"step": 1})), was);
    // A limit after that day leaves it behind.
    assert_eq!(send(&mut session, json!({"min": 46_600})), None);
}

#[test]
fn a_day_without_its_year_is_one_of_this_year() {
    let knob = json!({"cell": "Plan!H1", "control": "number", "label": "New"});
    let (doc, mut session) = with(knob, "H1 2027-05-03\n");
    let mut args = serde_json::Map::new();
    args.insert("version".into(), session.version().into());
    args.insert("mode".into(), "direct".into());
    let now = "2031-02-01T09:00:00Z".to_string();
    let stamp = Stamp { author: Author::claude(), now, seed: 0 };
    let call = Call::read(Kind::View, &mut args, stamp).unwrap();
    let args = json!({"sheet": "Plan", "values": [{"filter": "New", "value": "3/14"}]});
    show::set_filter(&mut session, &mut doc.transact_mut(), &call, args).unwrap();
    let day = control(&seen(&session), "New").number.unwrap();
    assert_eq!(sheet_model::Date::from_serial(day).unwrap().ymd(), (2031, 3, 14));
}
