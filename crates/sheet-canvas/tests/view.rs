//! The tools behind a workbook inside a conversation, as Claude and the view call them.

use std::path::Path;
use std::sync::Arc;

use canvas_engine::serde_json::{Value, json};
use canvas_engine::{Engine, EngineConfig, Fonts, Module, ToolError};
use sheet_canvas::SheetModule;

const KAYAKS: &str = "harbour-kayaks.sheet";
const BIKES: &str = "bike-share.sheet";

struct Desk {
    engine: Arc<Engine>,
    module: Arc<SheetModule>,
    dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in [KAYAKS, BIKES, "data"] {
            copy(&Path::new("../../examples").join(name), &dir.path().join(name));
        }
        let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
        config.root = dir.path().to_path_buf();
        config.state_dir = dir.path().join(".sheet-canvas");
        let module = Arc::new(SheetModule::new(&config));
        let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
        Self { engine, module, dir }
    }

    async fn call(&self, tool: &str, args: Value) -> Result<Value, ToolError> {
        let out = self.module.call(&self.engine, tool, args).await?;
        Ok(out.structured.unwrap())
    }

    async fn ask(&self, ask: Value) -> Value {
        let args = json!({ "path": KAYAKS, "ask": ask });
        self.call("workbook_view", args).await.unwrap()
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

fn board() -> Value {
    json!({ "op": "dashboard", "sheet": "dashboard" })
}

/// The value of the first tile, which is the revenue.
fn revenue(answer: &Value) -> &Value {
    &answer["ok"]["tiles"][0]["value"]
}

#[tokio::test(flavor = "multi_thread")]
async fn it_shows_what_was_meant() {
    let desk = Desk::new();
    let show = |path: &str, range: Value| {
        let args = json!({ "path": path, "range": range });
        desk.call("show_workbook", args)
    };
    let first = show(KAYAKS, Value::Null).await.unwrap();
    assert_eq!((&first["sheetId"], &first["dashboard"]), (&json!("dashboard"), &json!(true)));
    assert_eq!(first["name"], "Harbour Kayaks: the 2026 season");

    let sheet = show(KAYAKS, json!("Trips!B2:C4")).await.unwrap();
    assert_eq!((&sheet["sheetId"], &sheet["dashboard"]), (&json!("trips"), &json!(false)));
    assert_eq!(sheet["range"], "Trips!B2:C4");
    assert_eq!(sheet["at"], json!({ "top": 2, "left": 2, "bottom": 4, "right": 3 }));

    let whole = show(BIKES, json!("Plan")).await.unwrap();
    assert_eq!((whole.get("range"), whole.get("at")), (None, None), "{whole}");
    // A table goes before the sheet that is called the same.
    let table = show(BIKES, json!("Stations")).await.unwrap();
    assert!(table["at"].is_object(), "{table}");
    let cells = show(KAYAKS, json!("Dashboard!B1")).await.unwrap();
    assert_eq!(cells["dashboard"], false);
    let gone = show(KAYAKS, json!("Nowhere")).await.unwrap_err();
    assert!(gone.0.contains("Nowhere"), "{gone}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_view_gets_answers_of_one_moment_and_nothing_twice() {
    let desk = Desk::new();
    let range = json!({ "top": 1, "left": 1, "bottom": 2, "right": 3 });
    let ask = json!([
        { "op": "workbook" },
        { "op": "look" },
        board(),
        { "op": "sheet", "sheet": "trips" },
        { "op": "cells", "sheet": "trips", "range": range },
        { "op": "inputs", "sheet": "trips", "range": range },
        { "op": "chart", "chart": "revenue-by-month", "theme": "dark", "frame": { "width": 500, "height": 300 } },
        { "op": "spark", "sheet": "dashboard", "tile": "revenue", "theme": "light", "width": 200, "height": 40 },
        { "op": "dashboard", "sheet": "trips" },
        { "op": "unheard" },
    ]);
    let first = desk.ask(ask.clone()).await;
    let answers = first["ask"].as_array().unwrap();
    assert_eq!(answers[0]["ok"]["sheets"][0]["dashboard"], true);
    assert_eq!(answers[0]["ok"].get("canUndo"), None);
    assert!(answers[1]["ok"]["roles"].is_object());
    assert_eq!(revenue(&answers[2]), "$317,815");
    assert_eq!(answers[3]["ok"]["name"], "Trips");
    assert_eq!(answers[4]["ok"][0][2]["text"], "Month");
    assert_eq!(answers[5]["ok"].as_array().unwrap().len(), 6);
    assert_eq!(answers[5]["ok"][1], json!([1, 2, "Region"]));
    assert!(answers[6]["ok"]["svg"].as_str().unwrap().starts_with("<svg"), "{}", answers[6]);
    assert!(answers[7]["ok"].as_str().unwrap().starts_with("<svg"), "{}", answers[7]);
    assert!(answers[8]["error"].as_str().unwrap().contains("has no dashboard"));
    assert!(answers[9]["error"].is_string());

    // Nothing happened, so what the view has stays as it is.
    let have = json!({ "path": KAYAKS, "version": first["version"], "have": ask, "ask": [] });
    let same = desk.call("workbook_view", have.clone()).await.unwrap();
    assert_eq!((same.get("have"), &same["version"]), (None, &first["version"]));

    let now = desk.call("read_workbook", json!({ "path": KAYAKS })).await.unwrap();
    let filter = json!({ "path": KAYAKS, "version": now["version"], "sheet": "Dashboard",
        "values": [{ "filter": "Region", "value": "River" }] });
    desk.call("set_filter", filter).await.unwrap();
    let news = desk.call("workbook_view", have).await.unwrap();
    assert_eq!(revenue(&news["have"][2]), "$46,820");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_set_in_the_view_is_the_persons() {
    let desk = Desk::new();
    desk.call("show_workbook", json!({ "path": KAYAKS })).await.unwrap();
    let filter = json!({ "path": KAYAKS, "sheet": "dashboard", "ask": [board()],
        "values": [["Dashboard!B1", "Islands"]] });
    let set = desk.call("workbook_view_filter", filter.clone()).await.unwrap();
    assert_eq!(revenue(&set["ask"][0]), "$136,610");
    assert_eq!(set.get("notSaved"), None);
    let file = desk.dir.path().join(KAYAKS).join("sheets/dashboard.cells");
    assert!(std::fs::read_to_string(file).unwrap().contains("Islands"));

    // The view keeps asking, and that does not take the news from Claude.
    desk.ask(json!([board()])).await;
    let read = json!({ "path": KAYAKS, "range": "Dashboard!B1" });
    let heard = desk.call("read_range", read).await.unwrap();
    assert_eq!(heard["changedByOthers"], json!(["Dashboard!B1"]));

    let mut wrong = filter;
    wrong["values"] = json!([["Dashboard!B1", "Moon"]]);
    let why = desk.call("workbook_view_filter", wrong).await.unwrap_err();
    assert!(why.0.contains("Moon"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_answer_comes_in_parts() {
    let desk = Desk::new();
    let block = |n: u32| {
        let range = json!({ "top": n * 50 + 1, "left": 1, "bottom": n * 50 + 50, "right": 16 });
        json!({ "op": "cells", "sheet": "trips", "range": range })
    };
    let whole = json!({ "op": "cells", "sheet": "trips", "range": { "top": 1, "left": 1, "bottom": 500, "right": 16 } });
    let mut ask = vec![whole; 40];
    ask.push(block(0));
    let answer = desk.ask(json!(ask)).await;
    let answers = answer["ask"].as_array().unwrap();
    let there = answers.iter().filter(|answer| !answer.is_null()).count();
    assert!(there > 0 && there < 40, "{there}");
    assert!(answers[there..].iter().all(Value::is_null));
    assert!(answer.to_string().len() < 130_000);
}
