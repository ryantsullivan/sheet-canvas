//! Claude's tools against a real engine and real files: a small model is built, read, looked at and
//! changed on disk, the way a conversation would.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use canvas_engine::serde_json::{Value, json};
use canvas_engine::{Content, Engine, EngineConfig, Fonts, Module, ToolError, ToolOutput, doc_key};
use sheet_canvas::SheetModule;

const BOOK: &str = "plans/fleet.sheet";

struct Desk {
    engine: Arc<Engine>,
    module: Arc<SheetModule>,
}

impl Desk {
    fn new(root: &Path) -> Self {
        Self::with(root, None)
    }

    fn with_page(root: &Path, web: &Path) -> Self {
        Self::with(root, Some(web))
    }

    fn with(root: &Path, web: Option<&Path>) -> Self {
        let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
        config.root = root.to_path_buf();
        config.state_dir = root.join(".sheet-canvas");
        config.web_dir = web.map(Path::to_path_buf);
        let module = Arc::new(SheetModule::new(&config));
        let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
        Self { engine, module }
    }

    async fn output(&self, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
        self.module.call(&self.engine, tool, args).await
    }

    async fn call(&self, tool: &str, args: Value) -> Value {
        match self.output(tool, args.clone()).await {
            Ok(out) => out.structured.unwrap(),
            Err(error) => panic!("{tool} {args}: {error}"),
        }
    }
}

fn file(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(BOOK).join(name)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_is_built_read_and_looked_at() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet plan", "sheets": ["Inputs", "Plan"], "kit": "neutral"}))
        .await;
    assert_eq!(new["sheets"][1], json!({"id": "plan", "name": "Plan", "cells": 0}));

    let out = desk
        .call("write_range", json!({"path": BOOK, "version": new["version"], "blocks": [
            {"at": "Inputs!A1", "values": [["Bikes at the start", 400], ["Growth", 0.05]]},
            {"at": "Inputs!B2", "values": 0.05, "format": "percent0"},
            {"at": "Plan!A1", "values": ["", 2027, 2028, 2029], "role": "header", "format": "year"},
            {"at": "Plan!A2", "values": ["Bikes", "=Inputs!B1", "=B2*(1+Inputs!$B$2)"], "format": "integer"}]}))
        .await;
    assert_eq!(out["values"]["Plan!C2"], "420");
    let out = desk
        .call(
            "fill",
            json!({"path": BOOK, "version": out["version"], "from": "Plan!C2", "to": "C2:D2"}),
        )
        .await;
    let out = desk
        .call("name_range", json!({"path": BOOK, "version": out["version"], "names": [
            {"name": "Growth", "ref": "Inputs!B2", "note": "From the operations team", "watch": true}]}))
        .await;
    desk.call(
        "set_style",
        json!({"path": BOOK, "version": out["version"],
        "layout": [{"sheet": "Inputs", "columns": {"A": 200}}]}),
    )
    .await;

    // Everything is on disk once a call has answered.
    let plan = file(dir.path(), "sheets/plan.cells");
    assert!(plan.contains("C2   =B2*(1+Inputs!$B$2)  @calc fmt:integer fill:C2:D2"), "{plan}");
    assert!(file(dir.path(), "sheets/inputs.cells").contains("B2   0.05  @input fmt:percent0"));
    assert!(file(dir.path(), "workbook.json").contains("From the operations team"));

    let read = desk.call("read_range", json!({"path": BOOK, "range": "Inputs"})).await;
    assert_eq!(read["cells"].as_array().unwrap().len(), 4);
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    assert_eq!(book["watched"], json!([{"output": "Growth", "shows": "5%"}]));

    let look = desk
        .output("look", json!({"path": BOOK, "range": "Inputs!A1:C4", "theme": "dark"}))
        .await
        .unwrap();
    let png = look.content.iter().any(|part| !matches!(part, Content::Text(_)));
    assert!(png && look.structured.unwrap()["range"] == "Inputs!A1:C4");

    // A changed input shows what it does to an output that is watched.
    let out = desk
        .call(
            "name_range",
            json!({"path": BOOK, "version": book["version"], "names": [
            {"name": "LastFleet", "ref": "Plan!D2", "watch": true}]}),
        )
        .await;
    let out = desk
        .call(
            "write_range",
            json!({"path": BOOK, "version": out["version"], "blocks": [
            {"at": "Inputs!B1", "values": 800}]}),
        )
        .await;
    assert_eq!(out["watchedMoved"], json!([{"output": "LastFleet", "from": "441", "to": "882"}]));

    // A copy starts from the content and the kit, under its own name.
    desk.call("new_workbook", json!({"path": "copy.sheet", "name": "Copy", "from": BOOK})).await;
    let copy = desk.call("read_range", json!({"path": "copy.sheet", "range": "Plan"})).await;
    assert_eq!(copy["cells"].as_array().unwrap().len(), 8);
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_on_disk_are_seen_and_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new =
        desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "kit": "neutral"})).await;
    let args = |version: &Value, at: &str, value: i32| json!({"path": BOOK, "version": version, "mode": "direct", "blocks": [{"at": at, "values": value}]});
    let first = desk.call("write_range", args(&new["version"], "A1", 1)).await;

    // Git brings a change to one cell while Claude writes to another.
    let cells = file(dir.path(), "sheets/sheet1.cells").replace("A1   1", "A1   10");
    std::fs::write(dir.path().join(BOOK).join("sheets/sheet1.cells"), cells).unwrap();
    let out = desk.output("write_range", args(&first["version"], "B1", 2)).await.unwrap();
    // The new version covers the change from git, so the answer names it, once.
    assert_eq!(out.structured.unwrap()["changedByOthers"], json!(["Sheet1!A1"]));
    let [Content::Text(text)] = &out.content[..] else { panic!("one text") };
    assert!(text.contains("changedByOthers") && text.contains("Sheet1!A1"), "{text}");
    let told = desk.call("read_range", json!({"path": BOOK, "range": "B1"})).await;
    assert_eq!(told.get("changedByOthers"), None);
    let cells = file(dir.path(), "sheets/sheet1.cells");
    assert!(cells.contains("A1   10") && cells.contains("B1   2"), "{cells}");

    // A write to the cell that changed is refused, since Claude has not read it.
    let error = desk.output("write_range", args(&first["version"], "A1", 3)).await.unwrap_err();
    assert!(error.0.contains("Sheet1!A1"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_selection_reads_with_its_cells() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new =
        desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "kit": "neutral"})).await;
    assert_eq!(desk.call("get_selection", json!({})).await["selection"], Value::Null);
    desk.call("write_range", json!({"path": BOOK, "version": new["version"], "blocks": [{"at": "B2", "values": [5, 6]}]}))
        .await;
    let live = tokio::time::timeout(
        Duration::from_secs(5),
        desk.engine.docs.open(&doc_key("sheet", BOOK)),
    )
    .await
    .unwrap()
    .unwrap();
    live.awareness()
        .set_local_state(
            json!({"selection": {"sheet": "sheet1", "range": "A1:B4", "cell": "B2", "at": 7}}),
        )
        .unwrap();
    let out = desk.call("get_selection", json!({})).await;
    assert_eq!(
        (&out["path"], &out["range"], &out["cell"]),
        (&json!(BOOK), &json!("Sheet1!A1:B4"), &json!("Sheet1!B2"))
    );
    assert_eq!(out["cells"], json!(["B2   5  @input"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_calls_say_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "kit": "neutral"})).await;
    for (tool, args, why) in [
        ("new_workbook", json!({"path": BOOK, "name": "Again"}), "already a workbook"),
        ("new_workbook", json!({"path": "x.sheet", "name": "X", "kit": "gone"}), "There is no kit"),
        (
            "new_workbook",
            json!({"path": "x.sheet", "name": "X", "sheets": ["A", "a"]}),
            "two sheets",
        ),
        ("open_workbook", json!({"path": "plans/fleet"}), "plans/fleet"),
        ("open_workbook", json!({"path": "../fleet.sheet"}), "inside the project"),
        ("open_workbook", json!({"path": "gone.sheet"}), "gone.sheet"),
        ("read_range", json!({"path": BOOK, "range": "Costs!A1"}), "no sheet"),
        ("look", json!({"path": BOOK, "range": "A1", "theme": "blue"}), "`theme` must be one of"),
        ("write_range", json!({"path": BOOK, "blocks": []}), "version"),
        (
            "fill",
            json!({"path": BOOK, "version": "old-1", "from": "A1", "to": "A1:A2"}),
            "Read the cells",
        ),
    ] {
        let error = desk.output(tool, args).await.unwrap_err();
        assert!(error.0.contains(why), "{tool}: {error}");
    }
    assert!(!dir.path().join("x.sheet").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn cells_that_a_formula_fills_are_read_and_followed() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new =
        desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "kit": "neutral"})).await;
    let out = desk
        .call(
            "write_range",
            json!({"path": BOOK, "version": new["version"], "blocks": [
            {"at": "A1", "values": [[1, "=SEQUENCE(3,1,A1)"]]}]}),
        )
        .await;
    assert_eq!(out["values"]["Sheet1!B1"], "1");
    let read = desk.call("read_range", json!({"path": BOOK, "range": "Sheet1"})).await;
    assert_eq!(read["cells"][3], "B3   -> 3  (filled by a formula elsewhere)");
    let out = desk
        .call(
            "name_range",
            json!({"path": BOOK, "version": out["version"], "names": [
            {"name": "Last", "ref": "Sheet1!B3", "watch": true}]}),
        )
        .await;
    let out = desk
        .call(
            "write_range",
            json!({"path": BOOK, "version": out["version"], "blocks": [
            {"at": "A1", "values": 5}]}),
        )
        .await;
    assert_eq!(out["watchedMoved"], json!([{"output": "Last", "from": "3", "to": "7"}]));

    // A typed cell in the way, with the value the formula would give, and then taken out.
    let write = |version: &Value, value: Value| json!({"path": BOOK, "version": version, "blocks": [{"at": "B3", "values": value, "role": null}]});
    let out = desk.call("write_range", write(&out["version"], json!(7))).await;
    desk.call("write_range", write(&out["version"], json!(""))).await;
    let read = desk.call("read_range", json!({"path": BOOK, "range": "Sheet1!B3"})).await;
    assert_eq!(read["cells"], json!(["B3   -> 7  (filled by a formula elsewhere)"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_does_not_read_is_never_lost_or_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let folder = dir.path().join(BOOK);
    let new =
        desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "kit": "neutral"})).await;
    let styles = |name: &str| json!({ name: { "bold": true } });
    let style = |version: &Value, name: &str| json!({"path": BOOK, "version": version, "styles": styles(name)});
    let out = desk.call("set_style", style(&new["version"], "strong")).await;
    let good = file(dir.path(), "styles.json");

    // A merge left its marks in one file. A command changed it, and the next call knows.
    std::fs::write(folder.join("styles.json"), format!("<<<<<<< ours\n{good}")).unwrap();
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    assert!(book["problems"][0].as_str().unwrap().contains("styles.json"), "{book}");
    let out = desk.call("set_style", style(&out["version"], "loss")).await;
    assert!(out["notSaved"].as_str().unwrap().contains("styles.json"), "{out}");
    let error = desk
        .output("new_workbook", json!({"path": "copy.sheet", "name": "Copy", "from": BOOK}))
        .await
        .unwrap_err();
    assert!(error.0.contains("styles.json"), "{error}");

    // Put back as it was, it is healthy, and what waited is saved.
    std::fs::write(folder.join("styles.json"), good).unwrap();
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    assert_eq!(book.get("problems"), None, "{book}");
    assert!(file(dir.path(), "styles.json").contains("loss"));

    // Without its workbook.json, the sheets that are left are not written over.
    std::fs::remove_file(folder.join("workbook.json")).unwrap();
    let again = json!({"path": BOOK, "name": "Again", "kit": "neutral"});
    let error = desk.output("new_workbook", again.clone()).await.unwrap_err();
    assert!(error.0.contains("still holds files"), "{error}");

    // With the whole folder gone, a new workbook there is new.
    std::fs::remove_dir_all(&folder).unwrap();
    let mut again = again;
    again["sheets"] = json!(["Inputs"]);
    let new = desk.call("new_workbook", again).await;
    assert_eq!((&new["name"], new["sheets"].as_array().unwrap().len()), (&json!("Again"), 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_has_the_latest_and_a_folder_that_is_gone_is_said_to_be() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "sheets": ["Plan"]})).await;
    // Typed on the page a moment ago, and not saved yet.
    let live = desk.engine.docs.get(&doc_key("sheet", BOOK)).unwrap();
    {
        use canvas_engine::yrs::{Map, Transact, WriteTxn};
        let mut txn = live.doc().transact_mut();
        let cells = txn.get_or_insert_map("cells:plan");
        cells.insert(&mut txn, "r1/c1", r#"{"v":7}"#);
    }
    desk.call("new_workbook", json!({"path": "copy.sheet", "name": "Copy", "from": BOOK})).await;
    let copy = desk.call("read_range", json!({"path": "copy.sheet", "range": "Plan"})).await;
    assert_eq!(copy["cells"], json!(["A1   7"]));

    std::fs::remove_dir_all(dir.path().join(BOOK)).unwrap();
    let gone = desk.output("read_workbook", json!({"path": BOOK})).await.unwrap_err();
    assert!(gone.to_string().contains("not there any more"), "{gone}");
    assert!(!dir.path().join(BOOK).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn numbers_are_explained_traced_found_and_audited() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call(
            "new_workbook",
            json!({"path": BOOK, "name": "Fleet", "sheets": ["Inputs", "Plan"], "kit": "neutral"}),
        )
        .await;
    let out = desk
        .call("write_range", json!({"path": BOOK, "version": new["version"], "blocks": [
            {"at": "Inputs!A1", "values": [["What", "Value", "Source"]], "role": "header"},
            {"at": "Inputs!A2", "values": [["Bikes", 400, "Fleet register"], ["Fare", 2.4, ""]]},
            {"at": "Plan!A1", "values": ["", 2027, 2028, 2029, 2030], "role": "header", "format": "year"},
            {"at": "Plan!A2", "values": ["Income", "=Inputs!$B$2*Inputs!$B$3", "=B2*1.05", "=C2*1.05", "=D2*1.05"]}]}))
        .await;
    let ask = |more: Value| {
        let mut args = json!({"path": BOOK});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        args
    };

    let why = desk.call("explain", ask(json!({"cell": "Plan!E2"}))).await;
    let inputs: Vec<&Value> =
        why["inputs"].as_array().unwrap().iter().map(|input| &input["address"]).collect();
    assert!(
        inputs.contains(&&json!("Inputs!B2")) || inputs.contains(&&json!("Inputs!B2:B3")),
        "{why}"
    );
    let on = desk
        .call("trace", ask(json!({"range": "Inputs!B3", "direction": "dependents", "depth": 9})))
        .await;
    assert!(
        on["steps"].as_array().unwrap().iter().any(|step| step["address"] == "Plan!C2:E2"),
        "{on}"
    );
    let found = desk.call("find", ask(json!({"text": "1.05", "in": ["formulas"]}))).await;
    assert_eq!(found["matches"][0]["address"], "Plan!C2:E2");

    let audit = desk.call("audit", ask(json!({"checklist": true}))).await;
    let of = |audit: &Value, rule: &str| {
        let all = audit["findings"].as_array().unwrap().clone();
        all.into_iter().find(|f| f["rule"] == rule).map(|f| f["address"].clone())
    };
    assert_eq!(of(&audit, "hard-coded-number"), Some(json!("Plan!C2:E2")));
    assert_eq!(of(&audit, "input-without-source"), Some(json!("Inputs!B3")));
    assert!(audit["checklist"].as_str().unwrap().contains("Reviewer checklist"));

    // The next answer is about the workbook as it is after a change.
    desk.call(
        "write_range",
        json!({"path": BOOK, "version": out["version"], "blocks": [{"at": "Plan!D2", "values": 900}]}),
    )
    .await;
    let audit = desk.call("audit", ask(json!({}))).await;
    assert_eq!(of(&audit, "broken-pattern"), Some(json!("Plan!D2")));
    assert!(audit.get("checklist").is_none());
    let error = desk.output("explain", ask(json!({"cell": "Nowhere!B2"}))).await.err().unwrap();
    assert!(error.0.contains("Nowhere"), "{error}");
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        match entry.path() {
            path if path.is_dir() => copy(&path, &to.join(entry.file_name())),
            path => {
                std::fs::copy(path, to.join(entry.file_name())).unwrap();
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn results_from_a_data_file_follow_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let desk = Desk::new(root);
    let book = "examples/bike-share.sheet";
    let read = desk.call("read_range", json!({"path": book, "range": "RidesByMonth"})).await;
    let cells = read["cells"].as_array().unwrap();
    let first = cells.iter().find(|cell| cell.as_str().unwrap().starts_with("E2 ")).unwrap();
    assert!(first.as_str().unwrap().contains("@calc"), "{first}");
    assert_eq!(read["results"].as_array().unwrap().len(), 1);

    let version = read["version"].clone();
    let sum = json!({"path": book, "version": version, "mode": "direct", "blocks": [
        {"at": "Summary!A8", "values": "=SUM(RidesByMonth[Casual])/2"}]});
    let out = desk.call("write_range", sum).await;
    assert!(out.get("errors").is_none(), "{out}");
    let before = out["values"]["Summary!A8"].clone();

    // Nobody typed these numbers, and explain says where they are from.
    let why = desk.call("explain", json!({"path": book, "cell": "Summary!A8"})).await;
    let notes = why["notes"].to_string();
    assert!(notes.contains("pivot RidesByMonth is behind this number"), "{notes}");
    let why = desk.call("explain", json!({"path": book, "cell": "Summary!E2"})).await;
    assert_eq!(why["kind"], "result");
    let found = desk.call("audit", json!({"path": book, "range": "Summary!D1:G20"})).await;
    assert!(!found.to_string().contains("typed number"), "{found}");

    // The file changes, and every open page sees it without a tool being called.
    let file = root.join("examples/data/bike-rides.csv");
    let text = std::fs::read_to_string(&file).unwrap() + "2026-01-06,Mill Lane,Casual,100000\n";
    let live = desk.engine.docs.open(&doc_key("sheet", book)).await.unwrap();
    let results = || {
        use canvas_engine::yrs::Transact;
        let wire = sheet_live::Wire::read(&live.doc().transact());
        wire.get("results", "pivots/rides-by-month").cloned()
    };
    let was = results().unwrap();
    std::fs::write(&file, &text).unwrap();
    for _ in 0..100 {
        if results().unwrap() != was {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_ne!(results().unwrap(), was);
    let read = desk.call("read_range", json!({"path": book, "range": "Summary!A8"})).await;
    assert_ne!(read["cells"][0], before);

    // Without the file there are no numbers, old or new.
    std::fs::remove_file(&file).unwrap();
    let book = desk.call("read_workbook", json!({"path": book})).await;
    let problem = book["pivots"][0]["problem"].as_str().unwrap();
    assert!(problem.contains("there is no file at examples/data/bike-rides.csv"), "{problem}");
    // What reads it says why, and so does an error on the pivot itself.
    let ask = |cell: &str| json!({"path": "examples/bike-share.sheet", "cell": cell});
    let why = desk.call("explain", ask("Summary!A8")).await;
    assert!(why["notes"].to_string().contains("There is no file"), "{why}");
    assert!(!why.to_string().contains("does not have"), "{why}");

    // The whole folder goes and comes back, and the page sees that too.
    let folder = file.parent().unwrap();
    let away = root.join("away");
    let found = desk.call("audit", json!({"path": "examples/bike-share.sheet"})).await;
    assert!(found.to_string().contains("has no result here"), "{found}");
    for more in ["", "2026-01-07,Mill Lane,Casual,5\n"] {
        std::fs::rename(folder, &away).unwrap();
        desk.call("read_workbook", json!({"path": "examples/bike-share.sheet"})).await;
        let was = results().unwrap();
        assert!(was.contains("there is no file"), "{was}");
        std::fs::rename(&away, folder).unwrap();
        std::fs::write(&file, text.clone() + more).unwrap();
        for _ in 0..100 {
            if !results().unwrap().contains("there is no file") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // It is watched again once it is back.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let was = results().unwrap();
        assert!(!was.contains("there is no file"), "{was}");
        std::fs::write(&file, text.clone() + more + "2026-01-08,Mill Lane,Casual,7\n").unwrap();
        for _ in 0..100 {
            if results().unwrap() != was {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_ne!(results().unwrap(), was);
    }

    // A tile shows the result by its name, so it grows along.
    let book = desk.call("read_workbook", json!({"path": "examples/bike-share.sheet"})).await;
    let laid = json!({"path": "examples/bike-share.sheet", "version": book["version"],
        "sheet": "Months", "tiles": [{"title": "By month", "type": "table", "source": "ridesbymonth"}]});
    let laid = desk.call("add_dashboard", laid).await;
    assert_eq!(laid["tiles"][0]["problem"], Value::Null, "{laid}");
    let tiles = root.join("examples/bike-share.sheet/dashboards/months.json");
    let tiles = std::fs::read_to_string(tiles).unwrap();
    assert!(tiles.contains("\"RidesByMonth\""), "{tiles}");
    // Nothing of it is saved with the workbook.
    let folder = root.join("examples/bike-share.sheet");
    assert!(!folder.join("results").exists());
}

// Windows makes links only for developers.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_leads_elsewhere_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let (data, book) = (root.join("examples/data"), "examples/bike-share.sheet");
    for folder in ["v1", "v2"] {
        std::fs::create_dir(data.join(folder)).unwrap();
        std::fs::copy(data.join("bike-rides.csv"), data.join(folder).join("bike-rides.csv"))
            .unwrap();
    }
    let text = std::fs::read_to_string(data.join("bike-rides.csv")).unwrap();
    std::fs::write(data.join("v2/bike-rides.csv"), text + "2026-01-06,Mill Lane,Casual,100000\n")
        .unwrap();
    std::os::unix::fs::symlink("v1", data.join("current")).unwrap();
    let path = root.join(book).join("data/rides.json");
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, source.replace("data/bike", "data/current/bike")).unwrap();
    let desk = Desk::new(root);
    let read = desk.call("read_workbook", json!({"path": book})).await;
    assert_eq!(read["pivots"][0]["problem"], Value::Null, "{read}");
    let live = desk.engine.docs.open(&doc_key("sheet", book)).await.unwrap();
    let results = || {
        use canvas_engine::yrs::Transact;
        let wire = sheet_live::Wire::read(&live.doc().transact());
        wire.get("results", "pivots/rides-by-month").cloned()
    };
    let was = results();
    std::os::unix::fs::symlink("v2", data.join("next")).unwrap();
    std::fs::rename(data.join("next"), data.join("current")).unwrap();
    for _ in 0..100 {
        if results() != was {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_ne!(results(), was);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pivot_over_a_file_asks_by_the_day_at_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let book = "examples/bike-share.sheet";
    let path = root.join(book).join("pivots/rides-by-month.json");
    let mut pivot: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    pivot["filters"] = json!([{"column": "Day", "op": "less", "value": {"ref": "Summary!A9"}}]);
    std::fs::write(&path, pivot.to_string()).unwrap();
    let desk = Desk::new(root);
    let read = desk.call("read_workbook", json!({"path": book})).await;
    let today = json!({"path": book, "version": read["version"], "mode": "direct",
        "blocks": [{"at": "Summary!A9", "values": "=TODAY()"}]});
    desk.call("write_range", today).await;
    let live = desk.engine.docs.open(&doc_key("sheet", book)).await.unwrap();
    let results = || {
        use canvas_engine::yrs::Transact;
        let wire = sheet_live::Wire::read(&live.doc().transact());
        wire.get("results", "pivots/rides-by-month").cloned()
    };
    // These two are never on the same day.
    let (mut was, mut first) = (results(), true);
    for zone in ["Etc/GMT+12", "Etc/GMT-14", "Etc/GMT+12"] {
        live.awareness().set_local_state(json!({"timezone": zone})).unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let now = results();
        let read = desk.call("read_workbook", json!({"path": book})).await;
        assert_eq!(read["pivots"][0]["problem"], Value::Null, "{read}");
        assert_eq!(results(), now, "the tool had to read the file again");
        // The first can be the day it already was on this computer.
        assert!(first || now != was);
        (was, first) = (now, false);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dashboard_is_laid_out_filled_and_filtered() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call(
            "new_workbook",
            json!({"path": BOOK, "name": "Hires", "sheets": ["Hires"], "kit": "neutral"}),
        )
        .await;

    // The layout first, on a sheet that is not there yet: every tile says what it still needs.
    let laid = desk
        .call("add_dashboard", json!({"path": BOOK, "version": new["version"], "sheet": "Overview",
            "filters": [{"cell": "B1", "control": "choice", "label": "City", "options": "Hires!A2:A5"}],
            "tiles": [
                {"title": "Hires this year", "type": "kpi", "value": "B3", "format": "integer"},
                {"type": "chart", "chart": "hires-by-city", "width": 9}]}))
        .await;
    assert_eq!(laid["filters"][0]["value"], "All");
    assert_eq!(laid["tiles"][0]["id"], "hires-this-year");
    assert_eq!(laid["tiles"][0]["problem"], "Its cell is empty.");
    assert_eq!(laid["tiles"][1]["size"], "9x5");
    assert_eq!(laid["tiles"][1]["shows"], "chart hires-by-city");
    assert_eq!(laid["tiles"][1]["problem"], "There is no chart here.");
    let cells = file(dir.path(), "sheets/overview.cells");
    assert!(cells.lines().any(|line| line.starts_with("B1") && line.contains("All")), "{cells}");

    let out = desk
        .call("write_range", json!({"path": BOOK, "version": laid["version"], "blocks": [
            {"at": "Hires!A1", "values": [["City", "Hires"], ["Lisbon", 120], ["Porto", 80], ["Lisbon", 30], ["Braga", 10]]},
            {"at": "Overview!A1", "values": "City"},
            {"at": "Overview!B3", "values": "=SUMIFS(Hires!B2:B5,Hires!A2:A5,IF(B1=\"All\",\"<>All\",B1))"}]}))
        .await;
    let chart = json!({"path": BOOK, "version": out["version"], "id": "hires-by-city", "type": "bar",
        "title": "Hires by city", "categories": "Hires!A2:A5",
        "series": [{"name": {"ref": "Hires!B1"}, "values": "Hires!B2:B5"}]});
    let chart = desk.output("add_chart", chart).await.unwrap();
    assert!(chart.content.iter().any(|part| !matches!(part, Content::Text(_))));
    let chart = chart.structured.unwrap();
    assert_eq!(chart["tiles"], json!(["Overview: hires-by-city"]));
    assert_eq!(chart["notes"], Value::Null);

    let set = desk
        .call(
            "set_filter",
            json!({"path": BOOK, "version": chart["version"],
            "values": [{"filter": "City", "value": "lisbon"}]}),
        )
        .await;
    assert_eq!(set["tiles"][0]["shows"], "150");
    assert!(file(dir.path(), "sheets/overview.cells").contains("Lisbon"));

    // The chart floats on the sheet as well, over a cell that it hides, and `look` shows it.
    let out = desk
        .call(
            "add_chart",
            json!({"path": BOOK, "version": set["version"], "id": "hires-by-city",
            "subtitle": "Since January", "place": {"cell": "Hires!B4"}}),
        )
        .await;
    assert_eq!(out["place"], "Hires!B4");
    assert!(out["covers"].as_str().unwrap().contains("Hires!B4:F16"), "{out}");
    let look = desk.call("look", json!({"path": BOOK, "range": "Hires!A1:H20"})).await;
    assert_eq!(look["charts"], json!([{"id": "hires-by-city"}]));

    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    assert_eq!(
        book["dashboards"],
        json!([{"sheet": "Overview", "filters": ["Overview!B1"],
        "tiles": ["hires-this-year: kpi Overview!B3", "hires-by-city: chart hires-by-city"]}])
    );

    let gone = desk
        .call("add_chart", json!({"path": BOOK, "version": book["version"], "id": "hires-by-city", "remove": true}))
        .await;
    assert_eq!(gone["stillOn"], json!(["Overview: hires-by-city"]));
    assert!(!dir.path().join(BOOK).join("charts/hires-by-city.json").exists());
    let gone = desk
        .call(
            "add_dashboard",
            json!({"path": BOOK, "version": gone["version"], "sheet": "Overview", "remove": true}),
        )
        .await;
    assert_eq!(gone["removed"], "Overview");
    assert!(!dir.path().join(BOOK).join("dashboards/overview.json").exists());
    assert!(dir.path().join(BOOK).join("sheets/overview.cells").exists());
}

fn leave_comment(root: &Path, id: &str, on: &str, row: u32, text: &str) {
    let thread = json!({ "version": 1, "status": "open",
        "anchors": [{ "sheet": "plan", "from": [format!("r{row}"), "c1"], "to": [format!("r{row}"), "c2"], "a1": on }],
        "comments": [{ "id": "c-1", "author": { "kind": "person", "name": "Sam" }, "body": text,
            "createdAt": format!("2026-12-22T09:30:0{row}Z"), "toClaude": true }] });
    let folder = root.join(BOOK).join("comments");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{id}.json")), thread.to_string()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_reach_claude_and_are_answered_in_their_thread() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet plan", "sheets": ["Plan"]}))
        .await;
    desk.call(
        "write_range",
        json!({"path": BOOK, "version": new["version"], "blocks": [
        {"at": "Plan!A1", "values": [["Bikes", 400], ["Riders", "=B1*3"]]}]}),
    )
    .await;
    leave_comment(dir.path(), "t-2", "A2:B2", 2, "Why three?");
    leave_comment(dir.path(), "t-1", "A1:B1", 1, "Make it 500");
    std::fs::write(dir.path().join(BOOK).join("comments/t-3.json"), "{").unwrap();

    // Another session has not opened the workbook, and still finds them, oldest first.
    let desk = Desk::new(dir.path());
    let found = desk.call("get_feedback", json!({})).await;
    assert_eq!(found["count"], 2, "{found}");
    let [first, second] = &found["requests"].as_array().unwrap()[..] else { panic!("{found}") };
    assert_eq!((&first["thread"], &first["on"]), (&json!("t-1"), &json!(["Plan!A1:B1"])));
    assert_eq!((&second["workbook"], &second["thread"]), (&json!(BOOK), &json!("t-2")));
    assert!(second["cells"][1].as_str().unwrap().contains("=B1*3"), "{second}");
    assert!(found["problems"][0].as_str().unwrap().contains("comments/t-3.json"), "{found}");

    // Waiting hands out only what is new, and ends as soon as another one comes.
    let ask = json!({"path": BOOK, "timeout_sec": 1});
    let none = desk.call("await_requests", ask).await;
    assert_eq!((&none["count"], &none["timedOut"]), (&json!(0), &json!(true)));
    let later = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        leave_comment(dir.path(), "t-4", "A1:B1", 1, "And round it");
        let changed = [dir.path().join(BOOK).join("comments/t-4.json")].into();
        desk.engine.docs.handle_disk_changes(changed).await;
    };
    let (came, ()) =
        tokio::join!(desk.call("await_requests", json!({"path": BOOK, "timeout_sec": 30})), later);
    assert_eq!((&came["requests"][0]["thread"], &came["timedOut"]), (&json!("t-4"), &json!(false)));

    // What a person adds while Claude works is not passed over by the answer.
    let text = file(dir.path(), "comments/t-1.json");
    let mut thread: Value = canvas_engine::serde_json::from_str(&text).unwrap();
    let mut more = thread["comments"][0].clone();
    (more["id"], more["body"]) = ("c-more".into(), "Sorry, 600".into());
    thread["comments"].as_array_mut().unwrap().push(more);
    std::fs::write(dir.path().join(BOOK).join("comments/t-1.json"), thread.to_string()).unwrap();
    let done = json!({"path": BOOK, "thread": "t-1", "body": "Done: it is 600 now."});
    let why = desk.output("reply", done.clone()).await.unwrap_err();
    assert!(why.0.contains("Sorry, 600"), "{why}");
    let said = desk.call("reply", done).await;
    assert_eq!((&said["status"], &said["comments"]), (&json!("open"), &json!(3)));
    let text = file(dir.path(), "comments/t-1.json");
    assert!(text.contains("Done: it is 600 now."));

    // What came with that error counts as read, also with Claude's own answer in between.
    let mut thread: Value = canvas_engine::serde_json::from_str(&text).unwrap();
    let mut more = thread["comments"][0].clone();
    (more["id"], more["body"]) = ("c-last".into(), "And 700?".into());
    more["createdAt"] = "2099-01-01T00:00:00Z".into();
    thread["comments"].as_array_mut().unwrap().push(more);
    std::fs::write(dir.path().join(BOOK).join("comments/t-1.json"), thread.to_string()).unwrap();
    let done = json!({"path": BOOK, "thread": "t-1", "body": "Yes."});
    assert!(desk.output("reply", done.clone()).await.unwrap_err().0.contains("And 700?"));
    let again = desk.call("get_feedback", json!({"path": BOOK})).await;
    let requests = again["requests"].as_array().unwrap();
    let first = requests.iter().find(|request| request["thread"] == "t-1").unwrap();
    assert_eq!(first["readBefore"], true, "{again}");
    desk.call("reply", done).await;

    let done = desk.call("resolve", json!({"path": BOOK, "thread": "t-2"})).await;
    assert_eq!(done["status"], "resolved");
    let left = desk.call("get_feedback", json!({"path": BOOK})).await;
    assert!(left["problems"][0].as_str().unwrap().contains("comments/t-3.json"), "{left}");
    assert_eq!((&left["count"], &left["requests"][0]["thread"]), (&json!(1), &json!("t-4")));

    let wrong = json!({"path": BOOK, "thread": "t-9", "body": "Hello"});
    assert!(desk.output("reply", wrong).await.unwrap_err().to_string().contains("get_feedback"));
}

/// Copies an example into a project.
fn example(name: &str, root: &Path) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let to = to.join(entry.file_name());
            match entry.file_type().unwrap().is_dir() {
                true => copy(&entry.path(), &to),
                false => drop(std::fs::copy(entry.path(), to).unwrap()),
            }
        }
    }
    let examples = Path::new("../../examples");
    copy(&examples.join(name), &root.join(name));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dashboard_is_looked_at_whole_or_one_tile_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    const KAYAKS: &str = "harbour-kayaks.sheet";
    example(KAYAKS, dir.path());
    let desk = Desk::new(dir.path());
    for (name, args) in [
        ("whole", json!({"path": KAYAKS, "range": "Dashboard"})),
        ("dark", json!({"path": KAYAKS, "range": "Dashboard", "theme": "dark"})),
        ("tile", json!({"path": KAYAKS, "range": "Dashboard", "tile": "revenue"})),
    ] {
        let look = desk.output("look", args).await.unwrap();
        let png = look.content.iter().find_map(|part| match part {
            Content::Png(png) => Some(png),
            Content::Text(_) => None,
        });
        let png = png.expect("a picture");
        if let Ok(to) = std::env::var("PICTURES") {
            std::fs::write(Path::new(&to).join(format!("{name}.png")), png).unwrap();
        }
        let out = look.structured.unwrap();
        assert_eq!((&out["dashboard"], &out["cut"]), (&json!("Dashboard"), &Value::Null), "{out}");
        assert_eq!(out["tiles"], Value::Null, "{out}");
    }
    let cells = desk.call("look", json!({"path": KAYAKS, "range": "Dashboard!A1:C12"})).await;
    assert_eq!(cells["range"], "Dashboard!A1:C12");
    // A table goes before the sheet that is called the same.
    let folder = dir.path().join(KAYAKS).join("dashboards");
    std::fs::write(folder.join("trips.json"), r#"{"version": 1, "tiles": []}"#).unwrap();
    let table = Desk::new(dir.path());
    let seen = table.call("look", json!({"path": KAYAKS, "range": "Trips"})).await;
    assert_ne!(seen["range"], Value::Null, "{seen}");
    let seen = table.call("look", json!({"path": KAYAKS, "range": "'Trips'"})).await;
    assert_eq!(seen["dashboard"], "Trips", "{seen}");
    let tile = json!({"path": KAYAKS, "range": "Trips", "tile": "gone"});
    let error = table.output("look", tile).await.unwrap_err();
    assert!(error.0.starts_with("There is no tile `gone`."), "{error}");
    // And a sheet that is called like a cell is still found.
    let sheet = dir.path().join(KAYAKS).join("sheets/trips.cells");
    let cells = std::fs::read_to_string(&sheet).unwrap();
    std::fs::write(&sheet, cells.replacen("# sheet: Trips", "# sheet: Q1", 1)).unwrap();
    let seen = Desk::new(dir.path()).call("look", json!({"path": KAYAKS, "range": "Q1"})).await;
    assert_eq!(seen["dashboard"], "Q1", "{seen}");
    let gone = json!({"path": KAYAKS, "range": "Dashboard", "tile": "gone"});
    let error = desk.output("look", gone).await.unwrap_err();
    assert!(error.0.contains("The tiles are revenue, trips"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_to_a_sheet_with_content_waits_for_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet plan", "sheets": ["Plan"]}))
        .await;
    let made = desk
        .call(
            "write_range",
            json!({"path": BOOK, "version": new["version"], "blocks": [
            {"at": "Plan!A1", "values": [["Bikes", 400], ["Riders", "=B1*3"]]}]}),
        )
        .await;
    assert!(made.get("suggestion").is_none(), "{made}");
    let watch = json!([{"name": "Riders", "ref": "Plan!B2", "watch": true}]);
    let named = json!({"path": BOOK, "version": made["version"], "names": watch});
    desk.call("name_range", named).await;

    // Another session has not built the sheet, so what it changes is a suggestion.
    let desk = Desk::new(dir.path());
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    let mut more = json!({"path": BOOK, "version": book["version"],
        "blocks": [{"at": "Plan!B1", "values": 500}]});
    let why = desk.output("write_range", more.clone()).await.unwrap_err();
    assert!(why.0.contains("`reason`"), "{why}");
    more["reason"] = "The fleet grew".into();
    let out = desk.call("write_range", more).await;
    assert_eq!(out["watchedMoved"], json!([{"output": "Riders", "from": "1200", "to": "1500"}]));
    assert!(file(dir.path(), "sheets/plan.cells").contains("B1   400"));

    let read = |suggested: bool| json!({"path": BOOK, "range": "Plan!B1", "suggested": suggested});
    let now = desk.call("read_range", read(false)).await;
    assert!(now["cells"][0].as_str().unwrap().contains("400"), "{now}");
    let then = desk.call("read_range", read(true)).await;
    assert!(then["cells"][0].as_str().unwrap().contains("500"), "{then}");
    let list = desk.call("list_suggestions", json!({"path": BOOK})).await;
    assert_eq!(list["suggestions"][0]["id"], out["suggestion"]);
    assert_eq!(list["suggestions"][0]["changes"][0]["place"], "Plan!B1");

    let take = json!({"path": BOOK, "action": "accept", "id": out["suggestion"]});
    let taken = desk.call("resolve_suggestion", take).await;
    assert_eq!((&taken["open"], &taken["watchedMoved"]), (&json!([]), &out["watchedMoved"]));
    assert!(file(dir.path(), "sheets/plan.cells").contains("B1   500"));
    // An error that comes with a suggestion is in the answer that takes it as well.
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    let none = json!({"path": BOOK, "version": book["version"], "reason": "Check",
        "blocks": [{"at": "Plan!B2", "values": "=1/0"}]});
    let out = desk.call("write_range", none).await;
    assert_eq!(out["errors"][0]["cell"], "Plan!B2", "{out}");
    let take = json!({"path": BOOK, "action": "accept", "id": out["suggestion"]});
    let taken = desk.call("resolve_suggestion", take).await;
    assert_eq!(taken["errors"], out["errors"], "{taken}");
    let set = desk.call("set_mode", json!({"path": BOOK, "mode": "suggest"})).await;
    assert_eq!(set["mode"], "suggest");
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_tables_and_sheets_that_wait_are_taken_from_their_files() {
    let dir = tempfile::tempdir().unwrap();
    copy(Path::new("../../examples/tea-stall.sheet"), &dir.path().join("tea.sheet"));
    let desk = Desk::new(dir.path());
    let open = desk.call("list_suggestions", json!({"path": "tea.sheet"})).await;
    let all = open["suggestions"].as_array().unwrap();
    assert_eq!(all.len(), 3, "{open}");
    let changes = all.iter().flat_map(|open| open["changes"].as_array().unwrap());
    assert!(changes.clone().all(|change| change.get("stale").is_none()), "{open}");
    assert_eq!(changes.count(), 7);
    let mut taken = json!(null);
    for id in ["s-1", "s-2", "s-3"] {
        let take = json!({"path": "tea.sheet", "action": "accept", "id": id});
        taken = desk.call("resolve_suggestion", take).await;
    }
    assert_eq!(taken["open"], json!([]), "{taken}");
    let read = |name: &str| {
        std::fs::read_to_string(dir.path().join("tea.sheet/sheets").join(name)).unwrap()
    };
    let costs = read("costs.cells");
    assert!(!costs.contains("Old sign") && costs.contains("Insurance"), "{costs}");
    assert!(costs.contains("C8   =SUM(SeasonCosts[Cost])"), "{costs}");
    assert!(read("notes.cells").starts_with("# sheet: About these costs"));
    let book = desk.call("read_workbook", json!({"path": "tea.sheet"})).await;
    assert_eq!(book["watched"][0]["shows"], "$1,760", "{book}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_to_arrange_a_sheet_works_and_can_be_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet", "sheets": ["Rides", "Old"]}))
        .await;
    let rows = json!([["City", "Rides", "Level"], ["North", 40, "high"], ["South", 90, "low"]]);
    let blocks = json!([{"at": "Rides!A1", "values": rows}]);
    let args = json!({"path": BOOK, "version": new["version"], "blocks": blocks});
    let mut version = desk.call("write_range", args).await["version"].clone();
    let before = file(dir.path(), "sheets/rides.cells");
    let mut made = Vec::new();
    for (tool, args) in [
        ("set_table", json!({"at": "Rides!A1:C3", "name": "RidesByCity"})),
        (
            "edit_rows",
            json!({"sheet": "Rides", "action": "insert", "rows": 3, "values": [["East", 70, "mid"]]}),
        ),
        (
            "sort_range",
            json!({"at": "RidesByCity", "by": [{"column": "Rides", "descending": true}]}),
        ),
        (
            "set_validation",
            json!({"at": "Rides!C2:C4", "type": "list", "values": ["low", "mid", "high"]}),
        ),
        (
            "set_rule",
            json!({"at": "Rides!B2:B4", "rule": "cell", "op": "greater", "value": 60, "style": {"bold": true}}),
        ),
        ("merge_cells", json!({"at": "Rides!A7:C7"})),
        ("edit_sheet", json!({"sheet": "Old", "action": "remove"})),
    ] {
        let mut args = args;
        args["path"] = BOOK.into();
        args["version"] = version;
        let out = desk.call(tool, args).await;
        assert!(out.get("suggestion").is_none(), "{tool}: {out}");
        version = out["version"].clone();
        made.push(version.clone());
    }
    let now = file(dir.path(), "sheets/rides.cells");
    assert!(now.contains("A2   \"South\"") && now.contains("A4   \"North\""), "{now}");
    let sheet = file(dir.path(), "sheets/rides.json");
    assert!(sheet.contains("A7:C7") && sheet.contains("low"), "{sheet}");
    assert!(!dir.path().join(BOOK).join("sheets/old.cells").exists());

    for change in made.into_iter().rev() {
        desk.call("undo_change", json!({"path": BOOK, "version": change})).await;
    }
    assert_eq!(file(dir.path(), "sheets/rides.cells"), before);
    assert!(dir.path().join(BOOK).join("sheets/old.cells").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_changes_lands_whole_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let lines = |all: &[Value]| {
        let text: String = all.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(dir.path().join(".sheet-canvas/changes.jsonl"), text).unwrap();
    };
    let write = |at: &str, values: Value| json!({"tool": "write_range", "args": {"blocks": [{"at": at, "values": values}]}});
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet", "sheets": ["Rides"]}))
        .await;
    std::fs::create_dir_all(dir.path().join(".sheet-canvas")).unwrap();
    let args = |version: &Value| json!({"path": BOOK, "version": version, "file": ".sheet-canvas/changes.jsonl"});

    let rows = json!([["City", "Rides"], ["North", 40], ["South", 90]]);
    let table = json!({"tool": "set_table", "args": {"at": "Rides!A1:B3", "name": "RidesByCity"}});
    let total = write("Rides!B5", json!("=SUM(RidesByCity[Rides])"));
    lines(&[write("Rides!A1", rows.clone()), table.clone(), total.clone()]);
    let out = desk.call("run_changes", args(&new["version"])).await;
    assert_eq!((&out["ran"], &out["values"]["Rides!B5"]), (&json!(3), &json!("130")), "{out}");
    let before = file(dir.path(), "sheets/rides.cells");
    assert!(before.contains("B5   =SUM(RidesByCity[Rides])"), "{before}");

    // The second line cannot run, so the first one does not land either.
    lines(&[
        write("Rides!A7", json!("Note")),
        json!({"tool": "merge_cells", "args": {"at": "Rides!A2:B2"}}),
    ]);
    let why = desk.output("run_changes", args(&out["version"])).await.unwrap_err().0;
    assert!(why.contains("Line 2 (merge_cells)"), "{why}");
    assert_eq!(file(dir.path(), "sheets/rides.cells"), before);
    // Tools that read, or that read files of their own, and arguments of the whole call.
    for (line, says) in [
        (json!({"tool": "read_range", "args": {"range": "Rides!A1"}}), "read_range"),
        (json!({"tool": "link_data", "args": {"file": "a.csv"}}), "link_data"),
        (json!({"tool": "merge_cells", "args": {"at": "Rides!A8:B8", "mode": "direct"}}), "mode"),
    ] {
        lines(&[line]);
        let why = desk.output("run_changes", args(&out["version"])).await.unwrap_err().0;
        assert!(why.contains(says) && why.contains("ine 1"), "{why}");
    }

    lines(&[write("Rides!A7", json!("Note")), write("Rides!B2", json!(50))]);
    let mut waits = args(&out["version"]);
    waits["mode"] = "suggest".into();
    waits["reason"] = "The count was wrong".into();
    let waiting = desk.call("run_changes", waits).await;
    let id = waiting["suggestion"].as_str().unwrap_or_else(|| panic!("{waiting}"));
    assert_eq!(file(dir.path(), "sheets/rides.cells"), before);
    desk.call("resolve_suggestion", json!({"path": BOOK, "id": id, "action": "accept"})).await;
    let after = file(dir.path(), "sheets/rides.cells");
    assert!(after.contains("\"Note\"") && after.contains("B2   50"), "{after}");
}

#[tokio::test(flavor = "multi_thread")]
async fn several_changes_in_one_call_land_together() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet", "sheets": ["Tasks"]}))
        .await;
    let rows = json!([
        ["Task", "Status", "Done", "Cost"],
        ["Order the frames and the wheels", "Done", true, 1250000],
        ["Paint", "Next", false, 90]
    ]);
    let all = json!([
        {"tool": "write_range", "args": {"blocks": [{"at": "Tasks!A1", "values": rows}, {"at": "Tasks!A6", "values": [["All that is left before the shop opens in spring, with what each piece costs"]]}, {"at": "Tasks!F2", "values": [["=SPARKLINE(D2:D3)"]]}]}},
        {"tool": "set_table", "args": {"at": "Tasks!A1:D3", "name": "Tasks"}},
        {"tool": "set_validation", "args": {"at": "Tasks!B2:B3", "type": "list", "values": ["Next", "Done"], "colors": {"Done": "green"}}},
        {"tool": "set_validation", "args": {"at": "Tasks!C2:C3", "type": "checkbox"}},
        {"tool": "set_style", "args": {
            "cells": [{"range": "Tasks!D2:D3", "format": "currency2"}],
            "layout": [{"sheet": "Tasks", "columns": "fit"}]}}
    ]);
    let args =
        |changes: &Value| json!({"path": BOOK, "version": new["version"], "changes": changes});

    let mut wrong = all.clone();
    wrong[1]["args"]["at"] = "Gone!A1:D3".into();
    let why = desk.output("run_changes", args(&wrong)).await.unwrap_err().0;
    assert!(why.contains("Change 2 (set_table)") && why.contains("Gone"), "{why}");
    wrong[1] = json!({"tool": "read_range", "args": {"range": "Tasks!A1"}});
    let why = desk.output("run_changes", args(&wrong)).await.unwrap_err().0;
    assert!(why.contains("changes[1].tool") && why.contains("write_range"), "{why}");
    let both = json!({"path": BOOK, "version": new["version"], "changes": all, "file": "a.jsonl"});
    assert!(desk.output("run_changes", both).await.is_err());
    assert!(!file(dir.path(), "sheets/tasks.cells").contains("Paint"));

    let out = desk.call("run_changes", args(&all)).await;
    assert_eq!(out["ran"], 5, "{out}");
    let sheet: Value =
        canvas_engine::serde_json::from_str(&file(dir.path(), "sheets/tasks.json")).unwrap();
    let wide = |col: &str| {
        let own = sheet["columns"].as_array().unwrap().iter().find(|own| own["range"] == col);
        own.unwrap_or_else(|| panic!("{col}: {sheet}"))["size"].as_f64().unwrap()
    };
    // The longest task fits, and the line alone in its row asks for nothing.
    assert!((180.0..260.0).contains(&wide("A")), "{sheet}");
    assert!((90.0..130.0).contains(&wide("D")), "{sheet}");
    assert!(wide("C") < 80.0, "{sheet}");
    // A small chart has no words, and needs room all the same.
    assert!(wide("F") > 90.0, "{sheet}");

    // Beside an empty checkbox a task is no title, also where there is no table.
    let plain = json!([
        {"tool": "write_range", "args": {"new_sheets": ["Plain"], "blocks": [{"at": "Plain!A1", "values": [["Task", "Done"], ["Order the frames and the wheels", null]]}]}},
        {"tool": "set_validation", "args": {"at": "Plain!B2", "type": "checkbox"}},
        {"tool": "set_style", "args": {"layout": [{"sheet": "Plain", "columns": {"A": "fit"}}]}}
    ]);
    let args = json!({"path": BOOK, "version": out["version"], "changes": plain});
    desk.call("run_changes", args).await;
    let sheet: Value =
        canvas_engine::serde_json::from_str(&file(dir.path(), "sheets/plain.json")).unwrap();
    assert!(sheet["columns"][0]["size"].as_f64().unwrap() > 180.0, "{sheet}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cases_are_kept_compared_and_solved_without_touching_the_cells() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path());
    let new = desk
        .call(
            "new_workbook",
            json!({"path": BOOK, "name": "Fleet", "sheets": ["Plan"], "kit": "neutral"}),
        )
        .await;
    let out = desk
        .call(
            "write_range",
            json!({"path": BOOK, "version": new["version"], "blocks": [
            {"at": "Plan!A1", "values": [["Bikes", 400], ["Fare", 2.5], ["Income", "=B1*B2"]]}]}),
        )
        .await;
    let out = desk
        .call("name_range", json!({"path": BOOK, "version": out["version"], "names": [
            {"name": "Fare", "ref": "Plan!B2"}, {"name": "Income", "ref": "Plan!B3", "watch": true}]}))
        .await;
    let cells = file(dir.path(), "sheets/plan.cells");
    let out = desk
        .call(
            "set_scenario",
            json!({"path": BOOK, "version": out["version"], "name": "Downside",
            "inputs": [{"cell": "Fare", "value": 2}]}),
        )
        .await;
    let version = &out["version"];
    let kept = file(dir.path(), "scenarios/downside.json");
    assert!(kept.contains(r#"{ "ref": "Fare", "value": 2 }"#), "{kept}");

    let out = desk.call("compare_scenarios", json!({"path": BOOK})).await;
    assert_eq!(out["outputs"][0]["values"], json!(["1000", "800"]));
    let args = json!({"path": BOOK, "output": "Income", "target": 1200, "input": "Fare"});
    let out = desk.call("goal_seek", args).await;
    assert_eq!(out["answer"]["value"], 3.0);
    let args = json!({"path": BOOK, "across": {"input": "Fare", "values": [1, 2]}, "scenario": "Downside"});
    let out = desk.call("sensitivity", args).await;
    assert_eq!(out["outputs"][0]["values"], json!(["400", "800"]));
    assert_eq!(&out["version"], version);
    assert_eq!(file(dir.path(), "sheets/plan.cells"), cells);

    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    assert_eq!(book["scenarios"], json!([{"name": "Downside", "inputs": 1}]));
    desk.call(
        "set_scenario",
        json!({"path": BOOK, "version": version, "name": "Downside", "remove": true}),
    )
    .await;
    assert!(!dir.path().join(BOOK).join("scenarios/downside.json").exists());

    // Another session keeps a new case at once, though the sheet of its input has content, and suggests
    // a change to one that is there.
    let case = |version: &Value, fare: Value| {
        json!({"path": BOOK, "version": version, "name": "Upside", "reason": "More riders",
            "inputs": [{"cell": "Plan!B1", "value": fare}]})
    };
    let desk = Desk::new(dir.path());
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    let out = desk.call("set_scenario", case(&book["version"], json!(500))).await;
    assert!(out.get("suggestion").is_none(), "{out}");
    let desk = Desk::new(dir.path());
    let book = desk.call("read_workbook", json!({"path": BOOK})).await;
    let out = desk.call("set_scenario", case(&book["version"], json!(600))).await;
    assert!(out["suggestion"].is_string() && out["scenario"]["name"] == "Upside", "{out}");
    let incomes = |suggested: bool| json!({"path": BOOK, "suggested": suggested});
    let out = desk.call("compare_scenarios", incomes(false)).await;
    assert_eq!(out["outputs"][0]["values"], json!(["1000", "1250"]));
    let out = desk.call("compare_scenarios", incomes(true)).await;
    assert_eq!(out["outputs"][0]["values"], json!(["1000", "1500"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workbook_is_exported_to_excel() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let desk = Desk::new(root);
    let new = desk
        .call("new_workbook", json!({"path": BOOK, "name": "Fleet plan", "sheets": ["Plan"]}))
        .await;
    let write = |version: &Value, at: &str, values: Value| json!({"path": BOOK, "version": version, "mode": "direct", "blocks": [{"at": at, "values": values}]});
    let rows = json!([["Bikes", 400], ["Riders", "=B1*3"], ["Broken", "=1/0"]]);
    let out = desk.call("write_range", write(&new["version"], "Plan!A1", rows)).await;
    leave_comment(root, "t-1", "A1:B1", 1, "Is this the latest count?");

    // It is the workbook as it is now, with its formulas, their values and what is said about them.
    let made = desk.call("export", json!({"path": BOOK})).await;
    assert_eq!(made["file"], "build/plans/fleet.xlsx");
    let file = root.join("build/plans/fleet.xlsx");
    assert_eq!(made["bytes"], std::fs::metadata(&file).unwrap().len());
    assert_eq!(made["warnings"][0]["address"], "Plan!B3", "{made}");
    assert_eq!(std::fs::read_to_string(root.join("build/.gitignore")).unwrap(), "*\n");
    let sheet = part(&file, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains("<f>B1*3</f><v>1200</v>"), "{sheet}");
    assert!(part(&file, "xl/comments1.xml").unwrap().contains("latest count"));

    // A file for others goes without the comments.
    desk.call("export", json!({"path": BOOK, "comments": false})).await;
    assert_eq!(part(&file, "xl/comments1.xml"), None);

    // A key stops it, and the file from before is left as it was.
    let before = std::fs::read(&file).unwrap();
    let key = format!("ghp_{}", "a1".repeat(18));
    let out = desk.call("write_range", write(&out["version"], "Plan!C1", json!(key))).await;
    let why = desk.output("export", json!({"path": BOOK})).await.unwrap_err();
    assert!(why.0.contains("Nothing was exported") && why.0.contains("Plan!C1"), "{why}");
    assert!(!why.0.contains(&key), "{why}");
    assert_eq!(std::fs::read(&file).unwrap(), before);

    // A folder of this computer is only told.
    let path = root.join("trips.csv").display().to_string();
    desk.call("write_range", write(&out["version"], "Plan!C1", json!(path))).await;
    let made = desk.call("export", json!({"path": BOOK})).await;
    let notes = made["notes"].as_array().unwrap();
    assert!(notes.iter().any(|note| note.as_str().unwrap().contains("Plan!C1")), "{made}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dashboard_is_exported_as_one_page() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let path = "examples/harbour-kayaks.sheet";
    let ask = json!({"path": path, "dashboard": "Dashboard"});
    let web = root.join("web");
    std::fs::create_dir_all(&web).unwrap();
    let desk = Desk::with_page(root, &web);
    let why = desk.output("export", ask.clone()).await.unwrap_err();
    assert!(why.0.contains("missing from this build"), "{why}");

    let page = "<title>Dashboard</title><i id=\"saved\"></i><!--picture-->";
    std::fs::write(web.join("offline.html"), page).unwrap();
    let made = desk.call("export", ask.clone()).await;
    assert_eq!(made["file"], "build/examples/harbour-kayaks.dashboard.html");
    assert_eq!(made["sheets"], json!(["Dashboard", "Trips"]));
    let html = std::fs::read_to_string(root.join(made["file"].as_str().unwrap())).unwrap();
    assert!(html.starts_with("<title>Kayak trips 2026 - Harbour Kayaks: the 2026 season</title>"));
    assert!(html.contains("<svg") && !html.contains("id=\"saved\"></i>"));

    // A key in what it shows stops it. One that it does not show stays out of it.
    let key = format!("ghp_{}", "a1".repeat(18));
    let write = |version: &Value, at: &str| json!({"path": path, "version": version, "mode": "direct", "blocks": [{"at": at, "values": key}]});
    let out = desk.call("write_range", write(&made["version"], "Trips!Z1")).await;
    desk.call("export", ask.clone()).await;
    desk.call("write_range", write(&out["version"], "Trips!B2")).await;
    let why = desk.output("export", ask).await.unwrap_err();
    assert!(why.0.contains("Nothing was exported") && !why.0.contains(&key), "{why}");

    let odd = desk.output("export", json!({"path": path, "dashboard": true})).await.unwrap_err();
    assert_eq!(odd.0, "Nothing was done. `dashboard` must be text.");
    let sheet = json!({"path": path, "dashboard": "Trips"});
    let why = desk.output("export", sheet).await.unwrap_err();
    assert!(why.0.contains("has no dashboard"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dashboard_file_holds_a_pivot_over_data_unless_a_filter_changes_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let web = root.join("web");
    std::fs::create_dir_all(&web).unwrap();
    let page = "<title>Dashboard</title><i id=\"saved\"></i><!--picture-->";
    std::fs::write(web.join("offline.html"), page).unwrap();
    let desk = Desk::with_page(root, &web);
    let path = "examples/bike-share.sheet";
    let book = desk.call("read_workbook", json!({"path": path})).await;
    let laid = json!({"path": path, "version": book["version"], "sheet": "Months",
        "tiles": [{"title": "By month", "type": "table", "source": "RidesByMonth"}]});
    let laid = desk.call("add_dashboard", laid).await;
    let ask = json!({"path": path, "dashboard": "Months"});
    let made = desk.call("export", ask.clone()).await;
    assert_eq!(made["sheets"], json!(["Summary", "Months"]), "{made}");
    assert!(made["cells"].as_str().unwrap().starts_with("Only what"), "{made}");

    // Nobody reads the data file again where the dashboard is a file.
    let set = json!({"path": path, "version": laid["version"], "blocks": [
        {"at": "Months!A1", "values": [["Rider", "Casual"]]}, {"at": "Months!A3", "values": ["Casual", "Member"]}]});
    let out = desk.call("write_range", set).await;
    let pivot = json!({"path": path, "version": out["version"], "name": "Picked", "source": "Rides",
        "at": "Months!D1", "rows": [{"column": "Station"}], "values": [{"column": "Rides", "as": "sum"}],
        "filters": [{"column": "Rider", "op": "equal", "value": {"ref": "Months!B1"}}]});
    let out = desk.call("add_pivot", pivot).await;
    let laid = json!({"path": path, "version": out["version"], "sheet": "Months",
        "filters": [{"cell": "B1", "control": "choice", "options": "Months!A3:B3"}],
        "tiles": [{"title": "Picked", "type": "table", "source": "Picked"}]});
    desk.call("add_dashboard", laid).await;
    let why = desk.output("export", ask).await.unwrap_err();
    assert!(why.0.contains("Picked reads its data file again"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_walkthrough_says_whether_anyone_sees_it_and_saves_only_with_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let web = root.join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<title>Canvas</title>").unwrap();
    let desk = Desk::with_page(root, &web);
    let path = "examples/bike-share.sheet";
    let folder = root.join(path).join("walkthroughs");
    let files = || std::fs::read_dir(&folder).unwrap().count();
    let stops = json!([{"at": "Plan!B8:D8", "say": "Profit ends at [this](Plan!D8)."}]);

    let out = desk.call("walk_through", json!({"path": path, "stops": stops})).await;
    assert_eq!((&out["shown"], &out["stops"]), (&json!(false), &json!(1)));
    assert!(out["canvas"].as_str().unwrap().contains("sheet=examples"), "{out}");
    assert_eq!(files(), 1);

    let live = desk.engine.docs.open(&doc_key("sheet", path)).await.unwrap();
    live.awareness().set_local_state(json!({"timezone": "UTC"})).unwrap();
    let out =
        desk.call("walk_through", json!({"path": path, "stops": stops, "name": "Profit"})).await;
    assert_eq!((&out["shown"], out.get("canvas")), (&json!(true), None));
    let file = std::fs::read_to_string(folder.join("profit.json")).unwrap();
    assert!(file.contains("[this](Plan!D8)"), "{file}");

    let book = desk.call("read_workbook", json!({"path": path})).await;
    assert_eq!(book["walkthroughs"], json!(["How profit comes about", "Profit"]));
    desk.call("walk_through", json!({"path": path, "name": "how profit comes about"})).await;
    let gone = json!({"path": path, "name": "Profit", "remove": true});
    assert_eq!(desk.call("walk_through", gone.clone()).await["removed"], "Profit");
    assert_eq!(files(), 1);
    let why = desk.output("walk_through", gone).await.unwrap_err();
    assert!(why.0.contains("There is no walkthrough `Profit`"), "{why}");
}

/// The text of a file inside an Excel file, when it is there.
fn part(file: &Path, name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(file).unwrap()).unwrap();
    let part = zip.by_name(name).ok()?;
    Some(std::io::read_to_string(part).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pivot_is_exported_as_a_pivot_table_or_as_formulas() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let desk = Desk::new(root);
    let path = "examples/harbour-kayaks.sheet";
    let book = desk.call("read_workbook", json!({"path": path})).await;
    let pivot = json!({"path": path, "version": book["version"], "mode": "direct", "name": "ByRegion",
        "source": "Trips", "at": "Trips!H1", "rows": [{"column": "Region"}],
        "values": [{"column": "Revenue", "as": "sum"}]});
    let out = desk.call("add_pivot", pivot).await;
    let made = desk.call("export", json!({"path": path})).await;
    let file = root.join(made["file"].as_str().unwrap());
    assert!(part(&file, "xl/pivotTables/pivotTable1.xml").is_some(), "{made}");
    assert!(made["notes"].to_string().contains("ByRegion at Trips!H1 is a PivotTable"), "{made}");

    // No formula can read a PivotTable by its name.
    let reader = json!([{"at": "Trips!K1", "values": "=SUM(ByRegion[Revenue])"}]);
    let reader =
        json!({"path": path, "version": out["version"], "mode": "direct", "blocks": reader});
    desk.call("write_range", reader).await;
    let made = desk.call("export", json!({"path": path})).await;
    assert_eq!(part(&file, "xl/pivotTables/pivotTable1.xml"), None);
    let file = root.join(made["file"].as_str().unwrap());
    let sheets = (1..4).filter_map(|n| part(&file, &format!("xl/worksheets/sheet{n}.xml")));
    let formula = "SUMIFS(Trips[Revenue],Trips[Region],$H2)";
    assert!(sheets.into_iter().any(|sheet| sheet.contains(formula)), "{made}");
    assert!(
        made["notes"].to_string().contains("ByRegion at Trips!H1:I4 is a table of formulas"),
        "{made}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rows_of_a_data_file_are_in_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy(Path::new("../../examples"), &root.join("examples"));
    let desk = Desk::new(root);
    let made = desk.call("export", json!({"path": "examples/bike-share.sheet"})).await;
    let file = root.join(made["file"].as_str().unwrap());
    let tables = (1..9).filter_map(|n| part(&file, &format!("xl/tables/table{n}.xml")));
    assert!(tables.into_iter().any(|table| table.contains("RidesByMonth")), "{made}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_excel_file_becomes_a_workbook() {
    use rust_xlsxwriter::{Formula, Workbook};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut excel = Workbook::new();
    let sheet = excel.add_worksheet().set_name("Fleet plan").unwrap();
    sheet.write(0, 0, "Bikes").unwrap();
    sheet.write(0, 1, 400).unwrap();
    sheet.write(1, 1, Formula::new("=B1*3").set_result("1200")).unwrap();
    sheet.write(2, 1, Formula::new("=B1+1").set_result("7")).unwrap();
    sheet.write(3, 1, Formula::new("=B3*2").set_result("14")).unwrap();
    std::fs::create_dir(root.join("data")).unwrap();
    excel.save(root.join("data/Fleet 2027.xlsx")).unwrap();
    std::fs::write(root.join("data/trips.xlsx"), "a,b").unwrap();

    let desk = Desk::new(root);
    let args = json!({"file": "data/Fleet 2027.xlsx", "path": BOOK});
    let made = desk.call("import_xlsx", args.clone()).await;
    assert_eq!((&made["path"], &made["name"]), (&json!(BOOK), &json!("Fleet 2027")), "{made}");
    let font = "Cells now use the workbook's font here, Inter, instead of Calibri.";
    assert_eq!(made["notes"], json!([font]));
    // A cell that differs is named, and one that only reads it is counted.
    let differs =
        json!({"cell": "'Fleet plan'!B3", "formula": "=B1+1", "excel": 7.0, "here": 401.0});
    assert_eq!(made["check"], json!({"same": 1, "different": 2, "cells": [differs]}));
    let cells = file(root, "sheets/fleet-plan.cells");
    assert!(cells.contains("B2   =B1*3"), "{cells}");

    // It is a workbook like any other from here on.
    let write = json!({"path": BOOK, "version": made["version"], "mode": "direct", "blocks": [{"at": "'Fleet plan'!B1", "values": 10}]});
    let out = desk.call("write_range", write).await;
    assert_eq!(out["changed"], json!(["'Fleet plan'!B1"]));
    let read = desk.call("read_range", json!({"path": BOOK, "range": "'Fleet plan'!B2"})).await;
    assert!(read["cells"][0].as_str().unwrap().ends_with("-> 30"), "{read}");

    // Nothing is written over, read from outside the project, or left half made.
    let why = desk.output("import_xlsx", args).await.unwrap_err();
    assert!(why.0.contains("already a workbook"), "{why}");
    for (from, says) in [
        ("data/trips.xlsx", "not an Excel workbook"),
        ("data/gone.xlsx", "no file"),
        ("../other.xlsx", "inside the project"),
    ] {
        let why = desk.output("import_xlsx", json!({"file": from, "path": "b.sheet"})).await;
        let why = why.unwrap_err();
        assert!(why.0.contains(says), "{from}: {why}");
        assert!(!root.join("b.sheet").exists());
    }
}

/// Writes an Excel file again with some text of its parts replaced.
fn retyped(from: &Path, to: &Path, changes: &[(&str, &str, &str)]) {
    use std::io::Write;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(from).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(to).unwrap());
    for at in 0..zip.len() {
        let mut part = zip.by_index(at).unwrap();
        let name = part.name().unwrap().to_string();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut part, &mut text).unwrap();
        for (_, old, new) in changes.iter().filter(|(part, ..)| *part == name) {
            assert!(text.contains(old), "{name}: {text}");
            text = text.replacen(old, new, 1);
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(text.as_bytes()).unwrap();
    }
    out.finish().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_made_in_excel_come_back_as_a_suggestion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let desk = Desk::new(root);
    let made =
        desk.call("new_workbook", json!({"path": BOOK, "name": "Fleet", "sheets": ["Plan"]})).await;
    let write = |version: &Value, at: &str, values: Value| json!({"path": BOOK, "version": version, "blocks": [{"at": at, "values": values}]});
    let rows = json!([["Bikes", 400], ["Price", 3], ["Total", "=B1*B2"]]);
    let made = desk.call("write_range", write(&made["version"], "Plan!A1", rows)).await;
    let out = desk.call("export", json!({"path": BOOK})).await;
    let file = root.join(out["file"].as_str().unwrap());

    // Nothing was changed yet.
    let args = json!({"file": out["file"], "path": BOOK});
    let same = desk.call("import_edits", args).await;
    assert_eq!((&same["suggestion"], &same["notes"]), (&Value::Null, &json!([])), "{same}");

    let edit = [
        ("xl/worksheets/sheet1.xml", "<v>400</v>", "<v>450</v>"),
        (
            "docProps/core.xml",
            "<cp:lastModifiedBy></cp:lastModifiedBy>",
            "<cp:lastModifiedBy>Robin</cp:lastModifiedBy>",
        ),
    ];
    retyped(&file, &root.join("back.xlsx"), &edit);
    // What changed here since the export is not taken back.
    desk.call("write_range", write(&made["version"], "Plan!B2", json!(4))).await;
    let args = json!({"file": "back.xlsx", "path": BOOK});
    let back = desk.call("import_edits", args.clone()).await;
    let suggestion = &back["suggestion"];
    assert_eq!(
        (&suggestion["from"], &suggestion["places"]),
        (&json!("Robin"), &json!(["Plan!B1"]))
    );
    assert_eq!(back["notes"], json!([]));
    let read = desk.call("read_range", json!({"path": BOOK, "range": "Plan!B1"})).await;
    assert!(read["cells"][0].as_str().unwrap().contains("400"), "{read}");

    // Without what was kept of the export, the workbook as it is now has to do.
    std::fs::remove_dir_all(desk.engine.config.state_dir.join("exports")).unwrap();
    let back = desk.call("import_edits", args).await;
    assert_eq!(back["suggestion"]["places"], json!(["Plan!B1:B2"]), "{back}");
    assert!(back["notes"][0].as_str().unwrap().contains("is not kept here"), "{back}");
}
