//! Charts and dashboards that Claude's tools add to the example and change.

use std::path::Path;

use serde_json::{Value, json};
use sheet_kit::SheetKit;
use sheet_live::route::{Call, Tool};
use sheet_live::{Files, Session, Wire, show, wire};
use sheet_model::cells::SheetCells;
use yrs::{Doc, Transact};

struct Open {
    doc: Doc,
    session: Session,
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
        Self { doc, session }
    }

    fn call(&mut self, tool: Tool, args: Value) -> Result<Value, String> {
        let version = self.session.version();
        let mut txn = self.doc.transact_mut();
        tool(&mut self.session, &mut txn, &Call::direct(&version), args).map_err(|why| why.0)
    }

    fn part(&self, path: &str) -> &Value {
        &self.session.files().parts[path]
    }
}

#[test]
fn a_chart_keeps_what_a_call_leaves_out() {
    let mut open = Open::example();
    let was = open.part("charts/revenue-by-month.json").clone();
    let out = open.call(
        show::add_chart,
        json!({"id": "revenue-by-month", "title": "Revenue", "subtitle": null, "legend": "right"}),
    );
    assert_eq!(out.unwrap()["tiles"], json!(["Dashboard: by-month"]));
    let is = open.part("charts/revenue-by-month.json");
    assert_eq!((&is["title"], &is["legend"]), (&json!("Revenue"), &json!("right")));
    assert_eq!((is.get("subtitle"), &is["series"]), (None, &was["series"]));
}

#[test]
fn a_chart_finds_its_cells_and_its_id() {
    let mut open = Open::example();
    let new = json!({"type": "column", "title": "2027 revenue!", "categories": "Trips[Month]",
        "series": [{"values": "trips[revenue]"}]});
    let out = open.call(show::add_chart, new.clone()).unwrap();
    assert_eq!(out["chart"], "chart-2027-revenue");
    assert!(out["notShown"].is_string());
    let file = open.part("charts/chart-2027-revenue.json");
    let values = file["series"][0]["values"].as_str().unwrap();
    assert!(values.starts_with("Trips!") && values.contains("2:"), "{file}");
    assert_eq!(open.call(show::add_chart, new).unwrap()["chart"], "chart-2027-revenue-2");
}

#[test]
fn a_chart_that_would_not_draw_is_refused() {
    let mut open = Open::example();
    let mut refused = |args: Value| open.call(show::add_chart, args).unwrap_err();
    let series = json!([{"values": "Dashboard!B16:B27"}]);
    for (args, why) in [
        (json!({"type": "column"}), "series"),
        (json!({"series": series}), "type"),
        (json!({"type": "bars", "series": series}), "bars"),
        (json!({"type": "scatter", "series": series}), "`x`"),
        (json!({"type": "bar", "series": [{"values": "Nowhere!B1:B2"}]}), "Nowhere"),
        (json!({"type": "bar", "series": [{"values": "Trips[Nothing]"}]}), "no column `Nothing`"),
        (json!({"type": "bar", "series": series, "colour": "red"}), "no field `colour`"),
        (json!({"type": "bar", "series": series, "place": {"width": 300}}), "`cell`"),
        (
            json!({"type": "bar", "series": series, "axes": {"value": {"format": "pounds"}}}),
            "pounds",
        ),
        (
            json!({"type": "bar", "series": [{"values": "Trips[Trips]", "color": "red"}]}),
            "no color `red`",
        ),
        (json!({"type": "bar", "series": [{"values": "Dashboard!B16:D27"}]}), "12 rows of 3"),
        (json!({"id": "Nice Id", "type": "bar", "series": series}), "cannot be an id"),
        (json!({"id": "gone", "title": "Gone"}), "The charts are revenue-by-month"),
    ] {
        let said = refused(args.clone());
        assert!(said.contains(why), "{args}: {said}");
    }
}

#[test]
fn tiles_are_changed_added_moved_and_taken_away() {
    let mut open = Open::example();
    let out = open
        .call(
            show::add_dashboard,
            json!({"sheet": "dashboard",
                "tiles": [
                    {"id": "trips", "title": null, "width": 4, "trend": null},
                    {"id": "about", "type": "kpi", "value": "B7", "title": "Money"},
                    {"type": "table", "source": "trips", "rows": 5}],
                "remove_tiles": ["per-trip"],
                "order": ["trips-2", "trips"]}),
        )
        .unwrap();
    let ids: Vec<&str> =
        out["tiles"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    let after =
        ["trips-2", "trips", "revenue", "margin", "by-month", "by-region", "trips-list", "about"];
    assert_eq!(ids, after);
    let file = open.part("dashboards/dashboard.json");
    assert_eq!(
        file["tiles"][1],
        json!({"id": "trips", "width": 4, "type": "kpi", "value": "Dashboard!B8"})
    );
    assert_eq!(file["tiles"][0]["source"], "Trips");
    // A note that becomes a number keeps nothing of its words.
    assert_eq!(
        file["tiles"][7],
        json!({"id": "about", "title": "Money", "type": "kpi", "value": "Dashboard!B7"})
    );
    // What the call left out is as it was.
    assert_eq!(file["filters"].as_array().unwrap().len(), 2);
    assert_eq!(file["takeaway"], json!({"ref": "Dashboard!B13"}));
}

#[test]
fn a_dashboard_that_would_not_read_is_refused() {
    let mut open = Open::example();
    let before = open.part("dashboards/dashboard.json").clone();
    for (args, why) in [
        (json!({"tiles": [{"title": "What"}]}), "needs its `type`"),
        (json!({"tiles": [{"type": "kpi", "title": "A"}]}), "missing field `value`"),
        (json!({"tiles": [{"type": "kpi", "value": "B7:B9"}]}), "several cells"),
        (json!({"tiles": [{"type": "note", "text": "Hi", "value": "B7"}]}), "no field `value`"),
        (json!({"tiles": [{"type": "note", "text": "Hi", "width": 13}]}), "from 1 to 12"),
        (json!({"tiles": [{"type": "table", "source": "Nowhere"}]}), "Nowhere"),
        (json!({"tiles": [{"type": "table", "source": "Trips[Region]"}]}), "is a column"),
        (json!({"remove_tiles": ["nothing"]}), "no tile `nothing`"),
        (json!({"order": ["trips", "trips"]}), "no tile `trips`"),
        (json!({"filters": [{"cell": "B1", "control": "choice"}]}), "needs its options"),
        (json!({"filters": [{"cell": "B2", "control": "dates"}]}), "`to`"),
        (json!({"filters": [{"cell": "B2", "to": "$B$2", "control": "dates"}]}), "a cell each"),
        (
            json!({"filters": [{"cell": "B1", "control": "choice", "columns": ["Trips[Rank]"]}]}),
            "Rank",
        ),
        (
            json!({"filters": [{"cell": "B1", "control": "choice", "columns": ["Region"]}]}),
            "Trips[Region]",
        ),
    ] {
        let mut args = args;
        args["sheet"] = "Dashboard".into();
        let said = open.call(show::add_dashboard, args.clone()).unwrap_err();
        assert!(said.contains(why), "{args}: {said}");
    }
    assert_eq!(*open.part("dashboards/dashboard.json"), before);
}

#[test]
fn an_empty_choice_starts_at_all_and_a_value_stays() {
    let mut open = Open::example();
    let filters = json!([
        {"cell": "B1", "control": "choice", "columns": ["Trips[Region]"]},
        {"cell": "H1", "control": "choice", "columns": ["Trips[Region]"], "label": "Other"},
        {"cell": "H2", "control": "toggle"}]);
    let args = json!({"values": [{"filter": "Region", "value": "River"}]});
    let first = open.call(show::set_filter, args);
    let first = first.unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(first["filters"][0]["value"], "River");
    let out = open.call(show::add_dashboard, json!({"sheet": "Dashboard", "filters": filters}));
    let out = out.unwrap();
    assert_eq!(out["changed"], json!(["Dashboard!H1", "Dashboard!H2"]));
    assert_eq!(out["filters"][0]["value"], "River");
    assert_eq!(out["filters"][1]["value"], "All");
    assert_eq!(out["filters"][2]["value"], "FALSE");
}

#[test]
fn a_filter_that_is_not_there_says_which_are() {
    let mut open = Open::example();
    let said = open
        .call(show::set_filter, json!({"values": [{"filter": "Colour", "value": "Red"}]}))
        .unwrap_err();
    assert!(said.contains("Region, Period"), "{said}");
    let said = open.call(
        show::set_filter,
        json!({"sheet": "Trips", "values": [{"filter": "Region", "value": "All"}]}),
    );
    assert!(said.unwrap_err().contains("no dashboard"));
}

#[test]
fn one_axis_changes_and_the_other_stays() {
    let mut open = Open::example();
    let args = json!({"id": "revenue-by-month", "axes": {"value": {"min": 0, "title": "Revenue"}}});
    open.call(show::add_chart, args).unwrap();
    let args = json!({"id": "revenue-by-month", "axes": {"value": {"title": null}}});
    open.call(show::add_chart, args).unwrap();
    let axes = &open.part("charts/revenue-by-month.json")["axes"];
    let value = json!({"format": "currency0", "min": 0.0});
    assert_eq!(*axes, json!({"category": {"format": "month"}, "value": value}));
}

#[test]
fn a_tile_changes_beside_a_field_that_no_longer_reads() {
    let mut open = Open::example();
    let mut file = open.part("dashboards/dashboard.json").clone();
    file["tiles"][0]["trend"] = "Gone!A1:A9".into();
    file["tiles"][0]["compare"]["later"] = true.into();
    let version = open.session.version();
    let change = |draft: &mut sheet_live::Draft| {
        *draft.part("dashboards/dashboard.json") = file.as_object().unwrap().clone();
        Ok(())
    };
    let mut txn = open.doc.transact_mut();
    open.session.edit(&mut txn, &version, |_| Ok(Vec::new()), change).unwrap();
    drop(txn);
    let tile = json!({"id": "revenue", "width": 4});
    open.call(show::add_dashboard, json!({"sheet": "Dashboard", "tiles": [tile]})).unwrap();
    let tile = &open.part("dashboards/dashboard.json")["tiles"][0];
    assert_eq!((&tile["width"], &tile["trend"]), (&json!(4), &json!("Gone!A1:A9")));
    assert_eq!(tile["compare"]["later"], true);
    let tile = json!({"id": "revenue", "compare": {"to": "C7", "label": null}});
    open.call(show::add_dashboard, json!({"sheet": "Dashboard", "tiles": [tile]})).unwrap();
    let tile = &open.part("dashboards/dashboard.json")["tiles"][0];
    assert_eq!(tile["compare"], json!({"to": "Dashboard!C7"}));
}

#[test]
fn dates_can_be_taken_away_again() {
    let mut open = Open::example();
    let year = json!({"values": [{"filter": "Period", "value": {"from": "2026-01-01", "to": "2026-12-31"}}]});
    let whole = open.call(show::set_filter, year).unwrap()["tiles"][0]["shows"].clone();
    let args = |value: &Value| json!({"values": [{"filter": "Period", "value": value}]});
    let from = json!({"from": "2026-02-01", "to": ""});
    let set = open.call(show::set_filter, args(&from)).unwrap();
    assert_eq!(set["filters"][1]["value"], from);
    assert!(open.call(show::set_filter, args(&json!({"from": "2026-02-01"}))).is_err());
    for nothing in [json!("All"), json!({"from": "", "to": ""}), Value::Null] {
        let some = json!({"from": "2026-01-01", "to": "2026-03-31"});
        let set = open.call(show::set_filter, args(&some)).unwrap();
        assert_eq!(set["filters"][1]["value"], some);
        let set = open.call(show::set_filter, args(&nothing)).unwrap();
        assert_eq!(set["filters"][1]["value"], json!({"from": "", "to": ""}));
        // Every number follows, not only the table.
        assert_eq!(set["tiles"][0]["shows"], whole);
    }
}

#[test]
fn a_file_from_a_newer_version_is_left_alone() {
    let mut open = Open::example();
    let version = open.session.version();
    let change = |draft: &mut sheet_live::Draft| {
        draft.part("charts/revenue-by-month.json").insert("version".into(), 2.into());
        Ok(())
    };
    let mut txn = open.doc.transact_mut();
    open.session.edit(&mut txn, &version, |_| Ok(Vec::new()), change).unwrap();
    drop(txn);
    let args = json!({"id": "revenue-by-month", "title": "Revenue"});
    let said = open.call(show::add_chart, args).unwrap_err();
    assert!(said.contains("newer"), "{said}");
}

#[test]
fn a_chart_says_what_it_hides() {
    let mut open = Open::example();
    let write =
        json!({"new_sheets": ["Spill"], "blocks": [{"at": "Spill!A1", "values": "=SEQUENCE(20)"}]});
    open.call(sheet_live::build::write_range, write).unwrap();
    let chart = |cell: &str| {
        json!({"type": "bar", "title": "One", "series": [{"values": "Spill!A1:A20"}],
            "place": {"cell": cell}})
    };
    let over = open.call(show::add_chart, chart("Spill!A5")).unwrap();
    assert!(over["covers"].is_string(), "{over}");
    let beside = open.call(show::add_chart, chart("Spill!B1")).unwrap();
    assert_eq!(beside["covers"], Value::Null);
    // A chart that starts where the picture ends is not in it.
    let at = sheet_live::target::resolve(&open.session, "Spill!A1:A4").unwrap();
    let measure = |text: &str, _: bool, size: f64| text.len() as f64 * size * 0.5;
    let options = sheet_live::draw::Options {
        theme: sheet_kit::Theme::Light,
        most_width: 1000.0,
        most_height: 1000.0,
        measure: &measure,
    };
    assert!(sheet_live::draw::picture(&open.session, &at, &options).charts.is_empty());
}

#[test]
fn a_filter_waits_for_its_table() {
    let mut open = Open::example();
    let filter = json!({"cell": "B1", "control": "choice", "columns": ["Later[Region]"]});
    let out = open.call(show::add_dashboard, json!({"sheet": "New", "filters": [filter]})).unwrap();
    assert!(out["filters"][0]["problem"].as_str().unwrap().contains("Later"), "{out}");
}

#[test]
fn a_whole_sheet_reaches_over_its_charts() {
    let mut open = Open::example();
    let chart = json!({"type": "bar", "title": "One", "series": [{"values": "Trips[Trips]"}],
        "place": {"cell": "Trips!K50", "width": 200, "height": 100}});
    open.call(show::add_chart, chart).unwrap();
    let seen = |text: &str| {
        let at = sheet_live::target::resolve(&open.session, text).unwrap();
        sheet_live::draw::with_charts(&open.session, at, text).range.end.to_string()
    };
    assert_eq!((seen("trips"), seen("'Trips'")), ("M54".into(), "M54".into()));
    assert_eq!(seen("Trips!A1:B9"), "B9");
}

#[test]
fn an_old_name_is_not_a_sheet() {
    let mut open = Open::example();
    let version = open.session.version();
    let change = |draft: &mut sheet_live::Draft| {
        draft.sheet("trips").unwrap().name = "Journeys".into();
        Ok(())
    };
    let mut txn = open.doc.transact_mut();
    open.session.edit(&mut txn, &version, |_| Ok(Vec::new()), change).unwrap();
    drop(txn);
    let filter = json!({"cell": "Z1", "control": "toggle", "label": "Late"});
    let note = json!({"sheet": "trips", "filters": [filter], "tiles": [{"type": "note", "text": "Hello"}]});
    let out = open.call(show::add_dashboard, note).unwrap();
    assert_eq!((&out["dashboard"], &out["changed"]), (&json!("trips"), &json!(["trips!Z1"])));
    assert_eq!(open.session.order().len(), 3);
}

#[test]
fn a_waterfall_finds_its_totals_and_takes_those_it_is_given() {
    let mut open = Open::example();
    let chart = |series: Value| json!({"id": "bridge", "type": "waterfall", "series": [series]});
    let values = "Dashboard!B16:B27";
    open.call(show::add_chart, chart(json!({"values": values}))).unwrap();
    let series = &open.part("charts/bridge.json")["series"][0];
    assert_eq!((&series["totals"], &series["labels"]), (&json!(["Dashboard!B16"]), &json!(true)));
    let own = json!({"values": values, "totals": ["Dashboard!$B$16", "Dashboard!B20"], "good": "down",
        "labels": false});
    open.call(show::add_chart, chart(own)).unwrap();
    let series = &open.part("charts/bridge.json")["series"][0];
    assert_eq!(series["totals"], json!(["Dashboard!B16", "Dashboard!B20"]));
    assert_eq!((&series["good"], series.get("labels")), (&json!("down"), None));
    // Which way is good is about the steps, so it does not colour columns by their sign.
    open.call(show::add_chart, json!({"id": "bridge", "type": "column"})).unwrap();
    assert_eq!(open.part("charts/bridge.json")["series"][0].get("good"), None);
    open.call(show::add_chart, json!({"id": "bridge", "type": "waterfall"})).unwrap();
    // What a call leaves out stays.
    open.call(show::add_chart, json!({"id": "bridge", "title": "Year"})).unwrap();
    assert_eq!(open.part("charts/bridge.json")["series"][0]["totals"].as_array().unwrap().len(), 2);

    let other = json!({"values": values, "totals": ["Dashboard!C20"]});
    let why = open.call(show::add_chart, chart(other)).unwrap_err();
    assert!(why.contains("is not one of the values"), "{why}");
    let two =
        json!({"id": "bridge", "series": [{"values": values}, {"values": "Dashboard!C16:C27"}]});
    let why = open.call(show::add_chart, two).unwrap_err();
    assert!(why.contains("has one series"), "{why}");
}
