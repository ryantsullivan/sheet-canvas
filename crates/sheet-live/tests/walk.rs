//! Walkthroughs: what Claude may show and keep, and how their cells are found again.

use std::path::Path;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::route::{Call, Tool};
use sheet_live::suggest::Stamp;
use sheet_live::{Files, Session, Wire, arrange, build, walk, wire};
use sheet_model::cells::SheetCells;
use sheet_model::files::Author;
use yrs::{Doc, Transact};

struct Open {
    doc: Doc,
    session: Session,
    seed: u64,
}

impl Open {
    fn example() -> Self {
        let root = Path::new("../../examples/harbour-kayaks.sheet");
        let text = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        let parse = |file: &str| -> Value { serde_json::from_str(&text(file)).unwrap() };
        let Value::Object(book) = parse("workbook.json") else { panic!("it is an object") };
        let mut files = Files { book, sheets: Default::default(), parts: Default::default() };
        for id in ["dashboard", "trips"] {
            let sheet = SheetCells::read(&text(&format!("sheets/{id}.cells"))).0;
            files.sheets.insert(id.into(), sheet);
        }
        for part in [
            "tables/trips.json",
            "charts/revenue-by-month.json",
            "charts/revenue-by-region.json",
            "dashboards/dashboard.json",
        ] {
            files.parts.insert(part.into(), parse(part));
        }
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let calc = Box::new(sheet_calc::Engine::new());
        let mut session = Session::new("t", SheetKit::neutral(), calc);
        session.sync(&doc);
        Self { doc, session, seed: 0 }
    }

    fn walk(&mut self, args: Value) -> Result<Value, String> {
        self.seed += 1;
        let stamp = Stamp { author: Author::claude(), now: String::new(), seed: self.seed };
        let mut txn = self.doc.transact_mut();
        walk::walk_through(&mut self.session, &mut txn, &stamp, args).map_err(|why| why.0)
    }

    fn call(&mut self, tool: Tool, args: Value) {
        let version = self.session.version();
        let mut txn = self.doc.transact_mut();
        let done = tool(&mut self.session, &mut txn, &Call::direct(&version), args);
        done.unwrap_or_else(|why| panic!("{}", why.0));
    }

    fn now(&self) -> Value {
        walk::shown(&self.session)["now"].clone()
    }

    fn file(&self, id: &str) -> Option<&Value> {
        self.session.files().parts.get(&format!("walkthroughs/{id}.json"))
    }
}

fn stop(at: &str, say: &str) -> Value {
    json!({"at": at, "say": say})
}

#[test]
fn a_walkthrough_shows_and_leaves_the_workbook_as_it_was() {
    let mut open = Open::example();
    let (version, files) = (open.session.version(), open.session.files().clone());
    let out = open
        .walk(json!({"stops": [
            {"at": ["trips!d2:d4", "Trips!F2"], "say": "Each trip has its [revenue](trips!d2)."},
            stop("Revenue", "It adds up to [the total](Revenue) of [all trips](Trips)."),
            stop("tile:Dashboard/margin", "This is what is left."),
            stop("chart:revenue-by-month", "Summer makes the year."),
        ]}))
        .unwrap();
    assert_eq!(out, json!({"version": version, "stops": 4}));
    assert_eq!((open.session.version(), open.session.files()), (version, &files));
    let now = open.now();
    assert_eq!(now["name"], Value::Null);
    let stops = now["stops"].as_array().unwrap();
    assert_eq!(stops[0]["sheet"], "trips");
    assert_eq!(
        stops[0]["lit"][0],
        json!({"range": {"top": 2, "left": 4, "bottom": 4, "right": 4}, "label": "Trips!D2:D4"})
    );
    let chip = &stops[0]["say"][1];
    assert_eq!((&chip["words"], &chip["address"]), (&json!("revenue"), &json!("Trips!D2")));
    assert!(chip["value"].as_str().unwrap().contains("4,650"), "{chip}");
    assert_eq!(stops[1]["lit"][0]["label"], "Dashboard!B7");
    assert_eq!(stops[1]["say"][3]["value"], Value::Null);
    assert_eq!(stops[2]["lit"], json!([{"tile": "margin", "label": "Margin"}]));
    // This chart is on the dashboard only.
    assert_eq!(
        (&stops[3]["sheet"], &stops[3]["lit"][0]["tile"]),
        (&json!("dashboard"), &json!("by-month"))
    );
}

#[test]
fn a_new_one_takes_the_place_of_the_last() {
    let mut open = Open::example();
    open.walk(json!({"stops": [stop("Trips!A1", "One.")]})).unwrap();
    let first = open.now();
    open.walk(json!({"stops": [stop("Trips!A1", "One.")]})).unwrap();
    assert_ne!(open.now()["id"], first["id"]);
}

#[test]
fn what_cannot_be_shown_is_refused_with_its_stop() {
    let mut open = Open::example();
    let good = stop("Trips!A1", "Here.");
    for (bad, why) in [
        (stop("Nowhere!B2", "x"), "Stop 2"),
        (stop("chart:none", "x"), "`chart:none` is not in this workbook."),
        (stop("tile:dashboard/none", "x"), "`tile:dashboard/none` is not in this workbook."),
        (stop("tile:margin", "x"), "needs a sheet and a tile"),
        (stop("Trips!A1", "See [this](Nowhere!B2)."), "Stop 2"),
        (stop("Trips!A1", "  "), "`say` is 1 to 600 characters."),
        (stop("Trips!A1", &"x".repeat(601)), "`say` is 1 to 600 characters."),
        (json!({"at": [], "say": "x"}), "`at` names 1 to 12 places."),
        (json!({"at": ["Trips!A1", "Dashboard!B7"], "say": "x"}), "on one sheet"),
        (
            json!({"at": ["tile:dashboard/margin", "Dashboard!B7"], "say": "x"}),
            "either tiles or cells",
        ),
    ] {
        let said = open.walk(json!({"stops": [good, bad]})).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    open.walk(json!({})).unwrap_err();
    open.walk(json!({"stops": []})).unwrap_err();
    open.walk(json!({"stops": vec![good.clone(); 31]})).unwrap_err();
    assert!(
        open.walk(json!({"name": "Tour"})).unwrap_err().contains("There is no walkthrough `Tour`")
    );
    assert!(open.walk(json!({"stops": [good], "name": "Tour", "remove": true})).is_err());
    assert_eq!(open.now(), Value::Null);

    open.call(arrange::edit_sheet, json!({"sheet": "Trips", "action": "hide"}));
    assert!(open.walk(json!({"stops": [good]})).unwrap_err().contains("hidden"));
}

#[test]
fn a_named_one_is_kept_shown_again_and_removed() {
    let mut open = Open::example();
    let out = open
        .walk(json!({"name": "How revenue works", "stops": [
            stop("trips!d2", "A [trip](trips!d2)."), stop("revenue", "The [sum](trips[revenue]).")]}))
        .unwrap();
    assert_eq!(out["name"], "How revenue works");
    let file = open.file("how-revenue-works").unwrap();
    assert_eq!(file["stops"][0], json!({"at": ["Trips!D2"], "say": "A [trip](Trips!D2)."}));
    assert_eq!(file["stops"][1]["at"], json!(["revenue"]));
    assert_eq!(open.now()["kept"], "how-revenue-works");

    // The same name writes over it.
    open.walk(json!({"name": "how revenue works", "stops": [stop("Trips!D3", "New.")]})).unwrap();
    assert_eq!(walk::kept(&open.session).len(), 1);
    open.walk(json!({"stops": [stop("Trips!A1", "Another.")]})).unwrap();
    assert_eq!(open.now()["kept"], Value::Null);
    let version = open.session.version();
    assert_eq!(open.walk(json!({"name": "HOW REVENUE WORKS"})).unwrap()["stops"], 1);
    assert_eq!(
        (open.session.version(), &open.now()["stops"][0]["say"]),
        (version, &json!(["New."]))
    );

    assert!(
        open.walk(json!({"name": "Other"}))
            .unwrap_err()
            .contains("The workbook has how revenue works.")
    );
    let gone = open.walk(json!({"name": "How revenue works", "remove": true})).unwrap();
    assert_eq!(gone["removed"], "How revenue works");
    assert_eq!((open.file("how-revenue-works"), open.now()), (None, Value::Null));
}

#[test]
fn its_cells_are_found_again_after_new_rows_and_names() {
    for name in [None, Some("Tour")] {
        let mut open = Open::example();
        let mut args = json!({"stops": [
            stop("Trips!D4:D6", "See [this one](Trips!D5)."),
            stop("Trips!A3", "This row goes."),
            stop("tile:Dashboard/margin", "And [this](Revenue)."),
        ]});
        if let Some(name) = name {
            args["name"] = name.into();
        }
        open.walk(args).unwrap();
        let value = open.now()["stops"][0]["say"][1]["value"].clone();
        open.call(arrange::edit_rows, json!({"sheet": "Trips", "action": "insert", "rows": "2:4"}));
        open.call(arrange::edit_rows, json!({"sheet": "Trips", "action": "delete", "rows": 6}));
        open.call(
            arrange::edit_sheet,
            json!({"sheet": "Trips", "action": "rename", "name": "All trips"}),
        );
        let now = open.now();
        let first = &now["stops"][0];
        assert_eq!(first["lit"][0]["label"], "'All trips'!D6:D8", "{name:?}");
        assert_eq!(first["say"][1]["address"], "'All trips'!D7");
        assert_eq!(first["say"][1]["value"], value);
        match name {
            // The person can be at this stop, so it stays and says so.
            None => assert!(now["stops"][1]["gone"].is_string()),
            Some(_) => assert_eq!(now["stops"].as_array().unwrap().len(), 2),
        }
        let last = now["stops"].as_array().unwrap().last().unwrap();
        assert_eq!(last["lit"][0]["tile"], "margin");
    }
}

#[test]
fn a_name_that_is_changed_still_leads_to_its_cells() {
    let mut open = Open::example();
    open.walk(json!({"stops": [stop("Revenue", "The [total](Revenue).")]})).unwrap();
    let names = &open.session.files().book["names"];
    assert_eq!(names[0]["name"], "Revenue");
    let rename = json!({"names": [{"name": "Income", "ref": "Dashboard!B7"}, {"name": "Revenue", "ref": null}]});
    open.call(build::name_range, rename);
    let now = open.now();
    assert_eq!(now["stops"][0]["lit"][0]["label"], "Dashboard!B7");
    assert_eq!(now["stops"][0]["say"][1]["address"], "Dashboard!B7");
}
