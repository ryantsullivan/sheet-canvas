//! Parts of the example workbooks as other canvases ask for them.

use std::path::Path;
use std::sync::Arc;

use canvas_engine::embed::{EmbedRef, EmbedView};
use canvas_engine::serde_json::{Value, json};
use canvas_engine::{Engine, EngineConfig, Fonts, Module};
use sheet_canvas::SheetModule;

const BIKES: &str = "models/bike-share.sheet";
const KAYAKS: &str = "models/harbour-kayaks.sheet";

struct Desk {
    engine: Arc<Engine>,
    module: Arc<SheetModule>,
    dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let examples = Path::new("../../examples");
        for name in ["bike-share.sheet", "harbour-kayaks.sheet", "data"] {
            let to = if name == "data" { "examples/data" } else { &format!("models/{name}") };
            copy(&examples.join(name), &dir.path().join(to));
        }
        let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
        config.root = dir.path().to_path_buf();
        config.state_dir = dir.path().join(".sheet-canvas");
        let module = Arc::new(SheetModule::new(&config));
        let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
        Self { engine, module, dir }
    }

    async fn show(&self, src: &str, view: Option<&str>, w: f64, h: f64) -> EmbedView {
        let part =
            EmbedRef { kind: "sheet".into(), src: src.into(), view: view.map(str::to_string) };
        let drawn = self.engine.embed(&part, w, h).await;
        if let Ok(folder) = std::env::var("KEEP_SVG") {
            let name = view.unwrap_or("first").replace([':', '/', '!'], "-");
            std::fs::write(format!("{folder}/{name}-{w}.svg"), &drawn.svg).unwrap();
        }
        drawn
    }

    /// Writes cells, and what else each block says, in a new sheet of the bike workbook.
    async fn write(&self, sheet: &str, blocks: Value) {
        let read = self.call("read_workbook", json!({"path": BIKES})).await;
        let args = json!({"path": BIKES, "version": read["version"], "new_sheets": [sheet], "blocks": blocks});
        self.call("write_range", args).await;
    }

    async fn chart(&self, id: &str, more: Value) {
        let read = self.call("read_workbook", json!({"path": BIKES})).await;
        let mut args = json!({"path": BIKES, "version": read["version"], "type": "column",
            "title": id, "place": {"cell": "Stations!H2"}});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call("add_chart", args).await;
    }

    async fn why(&self, view: &str, w: f64, h: f64) -> String {
        self.show(BIKES, Some(view), w, h).await.problem.unwrap_or_default()
    }

    /// Calls a tool. Changes are made at once, since these are about what shows of them.
    async fn call(&self, tool: &str, mut args: Value) -> Value {
        if args.get("version").is_some() {
            args["mode"] = "direct".into();
        }
        self.module.call(&self.engine, tool, args).await.unwrap().structured.unwrap()
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &to),
            false => std::fs::copy(entry.path(), to).map(|_| ()).unwrap(),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_view_that_is_offered_can_be_shown() {
    let desk = Desk::new();
    for book in [BIKES, KAYAKS] {
        let views = desk.module.embed_views(&desk.engine, book).await.unwrap();
        assert!(views.len() > 3, "{views:?}");
        for option in views {
            let shown = desk.show(book, Some(&option.view), 1100.0, 560.0).await;
            assert_eq!(shown.problem, None, "{}", option.view);
            assert_eq!(shown.live, [format!("sheet:{book}")]);
            assert!(shown.svg.contains("width=\"1100\" height=\"560\""), "{}", option.view);
            assert!(!shown.title.is_empty() || shown.rows.is_some(), "{}", option.view);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_range_follows_the_workbook_and_is_a_table_where_it_can_be() {
    let desk = Desk::new();
    let plan = || desk.show(BIKES, Some("Plan!A1:D8"), 600.0, 300.0);
    let before = plan().await;
    let rows = before.rows.unwrap();
    assert_eq!(rows[0].len(), 4);
    // As the cells show it, and without the letters and numbers around a sheet.
    assert_eq!(rows[1][1], "400");
    assert!(!before.svg.contains(">A</text>"));
    assert_eq!(before.title, "Plan!A1:D8 in Bike share: three-year plan");

    let read = desk.call("read_range", json!({"path": BIKES, "range": "Inputs!B2"})).await;
    let blocks = json!([{"at": "Inputs!B2", "values": 1000}]);
    let args = json!({"path": BIKES, "version": read["version"], "blocks": blocks});
    desk.call("write_range", args).await;
    let after = plan().await;
    assert_eq!(after.rows.unwrap()[1][1], "1,000");
    assert_ne!(before.svg, after.svg);

    // Without a header there is no table, only the picture.
    assert_eq!(desk.show(BIKES, Some("Inputs!A2:B4"), 600.0, 300.0).await.rows, None);
    assert_eq!(desk.show(BIKES, None, 600.0, 300.0).await.problem, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_is_as_wide_as_its_numbers_and_labels_need() {
    let desk = Desk::new();
    // On its sheet the column is too narrow, which nobody can change on a slide.
    let total = desk.show(BIKES, Some("TotalProfit"), 600.0, 300.0).await;
    assert!(total.svg.contains(">$1,236,300</text>") && !total.svg.contains("##"));
    let stations = desk.show(BIKES, Some("Stations"), 600.0, 300.0).await;
    assert!(!stations.svg.contains("clip-path"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chart_sends_its_numbers_only_when_they_say_all_of_it() {
    let desk = Desk::new();
    // Dollars, value labels and a source: the rows have no place for these.
    let picture = desk.show(BIKES, Some("chart:revenue-and-cost"), 600.0, 300.0).await;
    assert_eq!((picture.rows, picture.chart), (None, None));
    assert_eq!(picture.title, "Revenue passes $1.9 million in the third year");

    let read = desk.call("read_workbook", json!({"path": BIKES})).await;
    let mut version = read["version"].clone();
    let mut add = async |id: &str, values: &str, more: Value| {
        let mut args = json!({"path": BIKES, "version": version, "type": "column",
            "title": id, "categories": "Stations!A2:A5", "series": [{"name": id, "values": values}],
            "place": {"cell": "Stations!H2"}});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        version = desk.call("add_chart", args).await["version"].clone();
    };
    add("Bikes", "Stations!B2:B5", json!({})).await;
    add("Dollars", "Plan!B4:D4", json!({"categories": "Plan!B1:D1"})).await;
    add("Labelled", "Stations!B2:B5", json!({"axes": {"value": {"max": 500}}})).await;

    let labelled = json!([{"name": "Sales", "values": "Plan!B4:D4", "labels": true}]);
    let years = json!({"categories": "Plan!B1:D1", "series": labelled, "source": "Plan sheet",
        "axes": {"value": {"format": "currency0"}}});
    add("Sourced", "", years).await;
    let rides = json!({"axes": {"value": {"format": "currency0"}}});
    add("Two units", "Stations!B2:B5", rides).await;

    let bikes = desk.show(BIKES, Some("chart:bikes"), 600.0, 300.0).await;
    assert_eq!((bikes.chart.as_deref(), &*bikes.title), (Some("column"), "Bikes"));
    let rows = bikes.rows.unwrap();
    assert_eq!(rows[0], [json!(""), json!("Bikes")]);
    assert_eq!(rows[1], [json!("Harbour Square"), json!(160.0)]);
    assert_eq!(rows.len(), 5);
    // The axis of shares has percentages, whatever the numbers are in.
    let shares = json!({"type": "column-stacked-100", "categories": "Plan!B1:D1"});
    add("Shares", "Plan!B4:D4", shares).await;
    let shares = desk.show(BIKES, Some("chart:shares"), 600.0, 300.0).await;
    assert_eq!((shares.chart.as_deref(), shares.native_chart), (Some("percentColumn"), None));

    // With units the rows come apart, for a canvas that knows to write them on the numbers.
    let dollars = desk.show(BIKES, Some("chart:dollars"), 600.0, 300.0).await;
    let chart = dollars.native_chart.unwrap();
    assert_eq!((&*chart.chart, chart.units.as_deref(), chart.labels), ("column", Some("$"), false));
    assert_eq!(chart.rows[1], [json!("2027"), json!(1108800.0)]);
    let sourced = desk.show(BIKES, Some("chart:sourced"), 600.0, 300.0).await;
    let chart = sourced.native_chart.unwrap();
    assert_eq!((chart.source.as_deref(), chart.labels), (Some("Plan sheet"), true));
    for id in ["chart:labelled", "chart:two-units", "chart:revenue-and-cost"] {
        assert_eq!(desk.show(BIKES, Some(id), 600.0, 300.0).await.native_chart, None, "{id}");
    }
    for id in ["chart:dollars", "chart:labelled"] {
        let shown = desk.show(BIKES, Some(id), 600.0, 300.0).await;
        assert_eq!((shown.problem, shown.chart), (None, None), "{id}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_shown_says_why() {
    let desk = Desk::new();
    let why = async |view: &str, w: f64, h: f64| {
        desk.show(BIKES, Some(view), w, h).await.problem.unwrap_or_default()
    };
    let unknown = why("Profits", 600.0, 300.0).await;
    assert_eq!(unknown, "`Profits` is not a range, a name, a table or a sheet of this workbook");
    assert!(why("chart:gone", 600.0, 300.0).await.contains("There is no chart `gone`"));
    assert!(why("tile:plan", 600.0, 300.0).await.contains("needs a sheet and a tile"));
    // Never a part of a range that looks like all of it, nor text that nobody can read.
    assert!(why("Plan!A1:Z200", 600.0, 300.0).await.contains("too large"));
    assert!(why("Plan!A1:D8", 40.0, 20.0).await.contains("too large"));
    let gone = desk.show("models/gone.sheet", None, 600.0, 300.0).await;
    assert!(gone.problem.is_some());
    assert!(desk.dir.path().join("models").is_dir());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_shown_in_part() {
    let desk = Desk::new();
    let long = "A sentence that goes on and on, far past what any column of a table should have, \
                and which its writer never thought of wrapping over a few lines";
    desk.write(
        "Edge",
        json!([
            {"at": "Edge!A1", "values": [["Item", "Amount"]], "role": "header"},
            {"at": "Edge!A2", "values": [["One", 1234567890123i64], ["Two", 2]], "format": "currency2"},
            {"at": "Edge!A5", "values": [[long, 1]]},
            {"at": "Edge!A7", "values": [["North"], ["South"]]}]),
    )
    .await;
    let wide = desk.show(BIKES, Some("Edge!A1:B3"), 600.0, 300.0).await;
    assert!(wide.svg.contains("1,234,567,890,123") && wide.problem.is_none());
    assert!(desk.why("Edge!A5:B5", 900.0, 300.0).await.contains("Edge!A5 has more text"));
    // A list of names has no header, so none of them becomes one.
    let names = desk.show(BIKES, Some("Edge!A7:A8"), 600.0, 300.0).await;
    assert_eq!((names.rows, names.problem), (None, None));

    // A chart is in the picture whole or not at all.
    let whole = desk.show(BIKES, Some("Plan"), 1100.0, 560.0).await;
    assert!(whole.svg.contains("Revenue passes"));
    let part = desk.show(BIKES, Some("Plan!A1:G8"), 1100.0, 560.0).await;
    assert!(!part.svg.contains("Revenue passes") && part.problem.is_none());
    assert!(desk.why("chart:revenue-and-cost", 60.0, 40.0).await.contains("too large"));

    // Nor a chart without a series that it should have, or with a value that is not a number.
    desk.write("Odd", json!([{"at": "Odd!A1", "values": [["a", 1], ["b", "=1/0"]]}])).await;
    let odd = json!({"categories": "Odd!A1:A2", "series": [{"name": "x", "values": "Odd!B1:B2"}]});
    desk.chart("odd", odd).await;
    let odd = desk.why("chart:odd", 600.0, 300.0).await;
    assert!(odd.contains("with an error, not drawn"), "{odd}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rows_of_a_chart_are_those_of_its_picture() {
    let desk = Desk::new();
    desk.write(
        "Grow",
        json!([{"at": "Grow!A1", "values": [["a", 1000, 2, 0.07, 0.123, 200], ["b", 3000, 4, 0.29, 0.5, 400]]},
            {"at": "Grow!A9", "values": "end"}]),
    )
    .await;
    let read = desk.call("read_workbook", json!({"path": BIKES})).await;
    let formats = json!({"kilo": "#,##0.0,\"k\"", "silent": "#,##0,"});
    let cells = json!([{"range": "Grow!C1:C2", "format": "kilo"}, {"range": "Grow!D1:E2", "format": "percent0"},
        {"range": "Grow!F1:F2", "format": "silent"}]);
    let args =
        json!({"path": BIKES, "version": read["version"], "formats": formats, "cells": cells});
    desk.call("set_style", args).await;

    let series = json!([{"values": "Grow!B1:B9"}]);
    desk.chart("room", json!({"categories": "Grow!A1:A9", "series": series})).await;
    let room = desk.show(BIKES, Some("chart:room"), 600.0, 300.0).await;
    let rows = room.rows.unwrap();
    assert_eq!(rows.len(), 3, "without the blank end: {rows:?}");
    assert_eq!(rows[0][1], "Series 1");
    // Shown in thousands and as a share, so these are the numbers and the units.
    let series = json!([{"values": "Grow!C1:C2"}]);
    desk.chart("thousands", json!({"categories": "Grow!A1:A2", "series": series})).await;
    let shown = desk.show(BIKES, Some("chart:thousands"), 600.0, 300.0).await;
    assert_eq!((shown.rows, shown.problem), (None, None));
    let chart = shown.native_chart.unwrap();
    assert_eq!((chart.units.as_deref(), &chart.rows[1][1]), (Some("k"), &json!(0.002)));
    assert_eq!((&*shown.title, chart.title.as_deref()), ("thousands", Some("thousands")));
    let read = desk.call("read_workbook", json!({"path": BIKES})).await;
    let untitled =
        json!({"path": BIKES, "version": read["version"], "id": "thousands", "title": null});
    desk.call("add_chart", untitled).await;
    // Without a title, the picture still has a description, and the chart no heading.
    let shown = desk.show(BIKES, Some("chart:thousands"), 600.0, 300.0).await;
    assert!(!shown.title.is_empty() && shown.native_chart.unwrap().title.is_none());
    let series = json!([{"values": "Grow!D1:D2", "labels": true}]);
    desk.chart("share", json!({"categories": "Grow!A1:A2", "series": series})).await;
    let shown = desk.show(BIKES, Some("chart:share"), 600.0, 300.0).await;
    let chart = shown.native_chart.unwrap();
    assert_eq!((chart.units.as_deref(), &chart.rows[1][1]), (Some("%"), &json!(7.0)));
    // Thousands that nothing says are thousands.
    let series = json!([{"values": "Grow!F1:F2"}]);
    desk.chart("silent", json!({"categories": "Grow!A1:A2", "series": series})).await;
    let shown = desk.show(BIKES, Some("chart:silent"), 600.0, 300.0).await;
    assert_eq!((shown.rows, shown.native_chart, shown.problem), (None, None, None));
    // A label that hides digits would show them there.
    let series = json!([{"values": "Grow!D1:D2", "labels": true},
        {"values": "Grow!E1:E2", "labels": true}]);
    desk.chart("hides", json!({"categories": "Grow!A1:A2", "series": series})).await;
    assert_eq!(desk.show(BIKES, Some("chart:hides"), 600.0, 300.0).await.native_chart, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_cells_stay_hidden() {
    let desk = Desk::new();
    let book = desk.dir.path().join(BIKES);
    let file = |name: &str| book.join(name);
    let mut index: Value =
        canvas_engine::serde_json::from_slice(&std::fs::read(file("workbook.json")).unwrap())
            .unwrap();
    index["sheets"].as_array_mut().unwrap().push(json!({"id": "edge"}));
    std::fs::write(file("workbook.json"), index.to_string()).unwrap();
    let cells = "# sheet: Edge\nA1 \"A title that is wider than its column\"\nA2 1\nB2 \"Secret\"\n\
                 C2 2\nA5 5\n";
    std::fs::write(file("sheets/edge.cells"), cells).unwrap();
    let settings = json!({"version": 1, "merges": ["A1:B1"],
        "columns": [{"range": "B", "hidden": true}], "rows": [{"range": "5", "hidden": true}]});
    std::fs::write(file("sheets/edge.json"), settings.to_string()).unwrap();

    // The title makes room for itself beside the hidden column, not in it.
    let shown = desk.show(BIKES, Some("Edge!A1:C2"), 900.0, 300.0).await;
    assert_eq!(shown.problem, None);
    assert!(shown.svg.contains("wider than its column") && !shown.svg.contains("Secret"));
    for view in ["Edge!A5", "Edge!B1:B2"] {
        assert!(desk.why(view, 600.0, 300.0).await.contains("is hidden"), "{view}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn charts_on_a_sheet_come_with_its_cells() {
    let desk = Desk::new();
    let series = json!([{"name": "Bikes", "values": "Stations!B2:B5"}]);
    let good = json!({"categories": "Stations!A2:A5", "series": series,
        "place": {"cell": "Stations!B10", "width": 300, "height": 200}});
    desk.chart("Below the cells", good).await;
    // The table goes before the sheet that is called the same, and has no charts.
    let table = desk.show(BIKES, Some("Stations"), 1100.0, 900.0).await;
    assert!(!table.svg.contains("Below the cells") && table.rows.is_some());
    for view in ["'Stations'", "Stations!A:H"] {
        let shown = desk.show(BIKES, Some(view), 1100.0, 900.0).await;
        assert!(shown.svg.contains("Below the cells") && shown.problem.is_none(), "{view}");
    }

    let tiny = json!({"categories": "Stations!A2:A5", "series": series,
        "place": {"cell": "Plan!A20", "width": 120, "height": 80}});
    desk.chart("Tiny", tiny).await;
    assert!(desk.why("Plan!A19:C30", 1100.0, 900.0).await.contains("`tiny` is too small"));

    desk.write("Odd", json!([{"at": "Odd!A1", "values": [["a", 1], ["b", "=1/0"]]}])).await;
    let odd = json!({"categories": "Odd!A1:A2", "series": [{"name": "x", "values": "Odd!B1:B2"}],
        "place": {"cell": "Stations!B20", "width": 300, "height": 200}});
    desk.chart("Not whole", odd).await;
    assert!(desk.why("'Stations'", 1100.0, 900.0).await.contains("not drawn"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tile_is_shown_for_itself_and_whole() {
    let desk = Desk::new();
    let path = desk.dir.path().join(KAYAKS).join("dashboards/dashboard.json");
    let mut board: Value =
        canvas_engine::serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    board["takeaway"] = json!({"ref": "Gone!B1"});
    let tiles = board["tiles"].as_array_mut().unwrap();
    let list = tiles.iter_mut().find(|tile| tile["id"] == "trips-list").unwrap();
    list["width"] = json!(3);
    std::fs::write(&path, board.to_string()).unwrap();

    // What is wrong with the takeaway is not in the picture of a tile.
    let revenue = desk.show(KAYAKS, Some("tile:dashboard/revenue"), 600.0, 300.0).await;
    assert_eq!(revenue.problem, None);
    let whole = desk.show(KAYAKS, Some("Dashboard"), 1100.0, 900.0).await;
    assert!(whole.problem.is_some());
    // Nobody can scroll to the last columns of a table on a slide.
    let list = desk.show(KAYAKS, Some("tile:dashboard/trips-list"), 1100.0, 560.0).await;
    let why = list.problem.unwrap_or_default();
    assert_eq!(why, "The tile `trips-list` is too small for all that is in it");
}
