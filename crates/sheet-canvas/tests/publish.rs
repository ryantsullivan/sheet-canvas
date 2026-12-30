//! Ranges written to files for other canvases to read.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use canvas_engine::serde_json::{Value, from_str, json};
use canvas_engine::{Engine, EngineConfig, Fonts, Module};
use sheet_canvas::SheetModule;

const BIKES: &str = "examples/bike-share.sheet";
const NEW: &str = "plans/fleet.sheet";

struct Desk {
    engine: Arc<Engine>,
    module: Arc<SheetModule>,
    dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let from = Path::new("../../examples/bike-share.sheet");
        copy(from, &dir.path().join(BIKES));
        let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
        config.root = dir.path().to_path_buf();
        config.state_dir = dir.path().join(".sheet-canvas");
        let module = Arc::new(SheetModule::new(&config));
        let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
        Self { engine, module, dir }
    }

    async fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        let out = self.module.call(&self.engine, tool, args).await;
        out.map(|out| out.structured.unwrap()).map_err(|why| why.to_string())
    }

    async fn publish(&self, path: &str, name: &str, range: &str, more: Value) -> Value {
        let mut args = json!({"path": path, "name": name, "range": range});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call("publish_range", args).await.unwrap()
    }

    async fn write(&self, path: &str, blocks: Value) {
        let read = self.call("read_workbook", json!({"path": path})).await.unwrap();
        let args =
            json!({"path": path, "version": read["version"], "mode": "direct", "blocks": blocks});
        self.call("write_range", args).await.unwrap();
    }

    fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(file)).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let mut git = Command::new("git");
        git.arg("-C").arg(self.dir.path());
        git.args(["-c", "user.name=Sam", "-c", "user.email=sam@bikes.example"]);
        let out = git.args(["-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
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
async fn the_example_is_what_the_tool_writes() {
    let desk = Desk::new();
    let file = format!("{BIKES}/publish/plan.json");
    let example = desk.text(&file);
    std::fs::remove_file(desk.dir.path().join(&file)).unwrap();
    let title = json!({"title": "Revenue and profit"});
    let out = desk.publish(BIKES, "plan", "Plan!A1:D8", title).await;
    assert_eq!((&out["changed"], &out["header"]), (&json!(true), &json!(true)));
    assert_eq!(desk.text(&file), example);
    // The title stays, and what says the same is not written again.
    let again = desk.publish(BIKES, "plan", "Plan!A1:D8", json!({})).await;
    assert_eq!(again["changed"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_value_reads_back_as_itself() {
    let desk = Desk::new();
    desk.call("new_workbook", json!({"path": NEW, "name": "Fleet", "sheets": ["Log"]}))
        .await
        .unwrap();
    desk.write(
        NEW,
        json!([
            {"at": "Log!A1", "values": [["Day", "What", "Share", "Done", ""]], "role": "header"},
            {"at": "Log!A2", "values": [["2027-01-31", "Say \"hi\", twice", 0.125, true, 1]]},
            {"at": "Log!A3", "values": [["2027-02-28", "", "=1/0", false, "x"]]},
            {"at": "Log!C2", "values": 0.125, "format": "percent1"}]),
    )
    .await;
    let out = desk.publish(NEW, "log", "Log", json!({"csv": true})).await;
    assert_eq!(out["notes"], json!(["Readers get an error in place of a value for Log!C3."]));
    let made: Value = from_str(&desk.text(&format!("{NEW}/publish/log.json"))).unwrap();
    let kinds = made["columns"].as_array().unwrap().iter().map(|c| c["type"].clone());
    assert_eq!(kinds.collect::<Vec<_>>(), ["date", "text", "number", "boolean", "mixed"]);
    assert_eq!(made["columns"][4]["name"], "E");
    assert_eq!(made["columns"][2]["format"], "0.0%");
    assert_eq!(made["rows"][0][0], json!({"date": "2027-01-31"}));
    assert_eq!(made["rows"][1][1], Value::Null);
    assert_eq!(made["rows"][1][2], json!({"error": "#DIV/0!"}));
    assert_eq!(
        desk.text(&format!("{NEW}/publish/log.csv")),
        "Day,What,Share,Done,E\n2027-01-31,\"Say \"\"hi\"\", twice\",0.125,TRUE,1\n\
         2027-02-28,,#DIV/0!,FALSE,x\n"
    );

    // The copy beside it follows without being asked for, until it is not wanted.
    let hash = made["source"]["hash"].clone();
    desk.write(NEW, json!([{"at": "Log!C3", "values": 0.5}])).await;
    let out = desk.publish(NEW, "log", "Log!A:E", json!({})).await;
    assert_eq!((&out["changed"], &out["notes"]), (&json!(true), &Value::Null));
    assert!(desk.text(&format!("{NEW}/publish/log.csv")).contains("2027-02-28,,0.5,"));
    let made: Value = from_str(&desk.text(&format!("{NEW}/publish/log.json"))).unwrap();
    assert_ne!(made["source"]["hash"], hash);
    assert_eq!(made["source"]["range"], "Log!A1:E3");
    let out = desk.publish(NEW, "log", "Log!A2:B3", json!({"csv": false})).await;
    assert_eq!((&out["wasRange"], &out["columns"]), (&json!("Log!A1:E3"), &json!(["A", "B"])));
    assert!(!desk.dir.path().join(NEW).join("publish/log.csv").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_goes_missing_without_a_word() {
    let desk = Desk::new();
    desk.call("new_workbook", json!({"path": NEW, "name": "Fleet", "sheets": ["Log"]}))
        .await
        .unwrap();
    desk.write(
        NEW,
        json!([{"at": "Log!A1", "values": [["Day", "=1/0"], ["Mon", 1], ["Tue", 2]], "role": "header"},
            {"at": "Log!A2", "values": [["Mon", 1], ["Tue", 2]], "role": "calc"}]),
    )
    .await;
    // A hidden header still names the columns, and its errors are told.
    let settings = json!({"version": 1, "rows": [{"range": "1", "hidden": true}]});
    let folder = desk.dir.path().join(NEW);
    std::fs::write(folder.join("sheets/log.json"), settings.to_string()).unwrap();
    let file = folder.join("publish/log.json");
    for more in [json!({}), json!({"header": true})] {
        let out = desk.publish(NEW, "log", "Log!A1:B3", more).await;
        assert_eq!((&out["rows"], &out["columns"]), (&json!(2), &json!(["Day", "#DIV/0!"])));
        assert_eq!(out["notes"], json!(["Readers get an error in place of a value for Log!B1."]));
    }
    // What a newer version wrote there stays.
    let mut made: Value = from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    made["note"] = json!("Checked");
    std::fs::write(&file, made.to_string()).unwrap();
    assert_eq!(desk.publish(NEW, "log", "Log!A1:B3", json!({})).await["changed"], false);

    // The data file of the pivot is not in this project, so there is nothing where its rows were.
    let args = json!({"path": BIKES, "name": "rides", "range": "Summary!D2:F6"});
    let why = desk.call("publish_range", args).await.unwrap_err();
    assert!(why.contains("missing values") && why.contains("RidesByMonth"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commit_is_that_of_the_numbers() {
    let desk = Desk::new();
    desk.git(&["init", "-q"]);
    desk.git(&["add", "examples"]);
    desk.git(&["commit", "-qm", "With linked data"]);
    desk.publish(BIKES, "linked", "Plan!A1:D8", json!({})).await;
    let made: Value = from_str(&desk.text(&format!("{BIKES}/publish/linked.json"))).unwrap();
    assert_eq!(made["source"].get("commit"), None);

    let desk = Desk::new();
    for part in ["data", "pivots", "publish"] {
        std::fs::remove_dir_all(desk.dir.path().join(BIKES).join(part)).unwrap();
    }
    desk.git(&["init", "-q"]);
    desk.git(&["add", "examples"]);
    desk.git(&["commit", "-qm", "Plan"]);
    let head = desk.git(&["rev-parse", "HEAD"]);
    // Which has git print more than it was asked for.
    desk.git(&["config", "log.showSignature", "true"]);
    let source = || {
        let made = desk.text(&format!("{BIKES}/publish/new.json"));
        from_str::<Value>(&made).unwrap()["source"].clone()
    };
    desk.publish(BIKES, "new", "Plan!A1:D8", json!({})).await;
    assert_eq!(source()["commit"], json!(head));

    // Neither the published file itself nor a commit of something else changes the workbook.
    desk.git(&["add", "examples"]);
    desk.git(&["commit", "-qm", "Publish"]);
    let out = desk.publish(BIKES, "new", "Plan!A1:D8", json!({})).await;
    assert_eq!(out["changed"], false);

    desk.write(BIKES, json!([{"at": "Inputs!B2", "values": 1000}])).await;
    desk.publish(BIKES, "new", "Plan!A1:D8", json!({})).await;
    assert_eq!(source().get("commit"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_published_says_why_and_leaves_the_files_alone() {
    let desk = Desk::new();
    let why = async |name: &str, range: &str| {
        let args = json!({"path": BIKES, "name": name, "range": range});
        desk.call("publish_range", args).await.unwrap_err()
    };
    assert!(why("../plan", "Plan").await.contains("cannot be the name"));
    assert!(why("new", "Profits").await.contains("is not a range"));
    assert!(why("new", "Plan!A1:D1").await.contains("no rows under the header"));
    assert!(why("new", "Plan!A1:ZZ9000").await.contains("at most 100000"));

    let folder = desk.dir.path().join(BIKES).join("publish");
    std::fs::write(folder.join("later.json"), "{\"format\": \"sheet-range.v2\"}\n").unwrap();
    assert!(why("later", "Plan!A1:D8").await.contains("left alone"));
    assert!(desk.text(&format!("{BIKES}/publish/later.json")).contains("v2"));

    std::fs::remove_dir_all(&folder).unwrap();
    #[cfg(unix)]
    {
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), &folder).unwrap();
        assert!(why("plan", "Plan!A1:D8").await.contains("leads out of the project"));
        assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
    }
}
