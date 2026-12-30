//! Linking a data file and building pivots on it, as Claude's calls do.

use std::sync::Arc;

use canvas_engine::{Engine, EngineConfig, Fonts, Module};
use serde_json::{Value, json};
use sheet_canvas::SheetModule;

const BOOK: &str = "plans/trips.sheet";

/// A project with one workbook, and Claude's hands on it.
struct Desk {
    engine: Arc<Engine>,
    module: Arc<SheetModule>,
    dir: tempfile::TempDir,
    version: Value,
}

impl Desk {
    async fn new() -> Self {
        Self::with(&["Summary", "Trips"]).await
    }

    async fn with(sheets: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
        config.root = dir.path().to_path_buf();
        config.state_dir = dir.path().join(".sheet-canvas");
        let module = Arc::new(SheetModule::new(&config));
        let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
        let mut desk = Self { engine, module, dir, version: Value::Null };
        let new = json!({"name": "Trips", "sheets": sheets, "kit": "neutral"});
        desk.call("new_workbook", new).await.unwrap();
        desk
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> Value {
        let text = std::fs::read_to_string(self.dir.path().join(BOOK).join(path)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Calls a tool with the version of the last answer.
    async fn call(&mut self, tool: &str, mut args: Value) -> Result<Value, String> {
        args["path"] = BOOK.into();
        if !self.version.is_null() {
            args["version"] = self.version.clone();
        }
        let out = self.module.call(&self.engine, tool, args).await.map_err(|e| e.to_string())?;
        let out = out.structured.unwrap();
        self.version = out["version"].clone();
        Ok(out)
    }

    async fn link(&mut self, args: Value) -> Value {
        self.call("link_data", args).await.unwrap()
    }

    async fn pivot(&mut self, args: Value) -> Value {
        self.call("add_pivot", args).await.unwrap()
    }

    async fn refused(&mut self, tool: &str, args: Value) -> String {
        self.call(tool, args).await.unwrap_err()
    }
}

const TRIPS: &str = "day,zip,fare,rider name
03/04/2027,02110,\"$1,250.50\",Ann
05/04/2027,02111,$10,n/a
06/04/2027,02110,$20,Bo
";

fn column<'a>(out: &'a Value, name: &str) -> &'a Value {
    let mut all = out["columns"].as_array().unwrap().iter();
    all.find(|column| column["name"] == name).unwrap_or_else(|| panic!("{name}: {out}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_agrees_to_the_types_before_they_count() {
    let mut desk = Desk::new().await;
    desk.write("data/bike-trips.csv", TRIPS);
    let file = json!({"file": "data/bike-trips.csv", "confirmed": true});
    assert!(desk.refused("link_data", file).await.contains("show the person"));
    let out = desk.link(json!({"file": "./data/bike-trips.csv"})).await;
    assert_eq!(out["source"], "BikeTrips");
    assert_eq!(out["rows"], 3);
    assert_eq!(column(&out, "zip")["type"], "text");
    assert_eq!(column(&out, "fare")["type"], "number");
    assert!(column(&out, "day")["doubt"].is_string(), "{out}");
    assert!(out["askThePerson"].as_str().unwrap().contains("ask first about day"), "{out}");
    let book = desk.call("read_workbook", json!({})).await.unwrap();
    assert_ne!(book["linkedData"][0]["confirmed"], true);

    // A pivot over it says so until then.
    let pivot = json!({"name": "FareByZip", "source": "BikeTrips", "at": "Summary!A1",
        "rows": [{"column": "zip"}], "values": [{"column": "fare", "as": "sum"}], "totals": true});
    let out = desk.pivot(pivot.clone()).await;
    assert!(out["pivot"]["typesNotConfirmed"].is_string(), "{out}");
    assert_eq!(out["pivot"]["firstRows"][1][0], "02110");
    assert_eq!(out["pivot"]["inFormulas"], "FareByZip[fare]");

    let settled = json!({"name": "biketrips", "confirmed": true, "empty": ["n/a"], "columns": [
        {"name": "day", "type": "date", "order": "dmy"},
        {"name": "rider name", "rename": "Rider"}]});
    let out = desk.link(settled).await;
    assert!(out.get("askThePerson").is_none(), "{out}");
    assert!(column(&out, "day").get("doubt").is_none(), "{out}");
    assert_eq!(column(&out, "Rider")["blanks"], 1);
    let saved = desk.read("data/bike-trips.json");
    assert_eq!(saved["confirmed"], true);
    assert_eq!(saved["columns"][3], json!({"name": "Rider", "from": "rider name", "type": "text"}));

    // Where it shows is no matter of types. Another type is.
    let out = desk.link(json!({"name": "BikeTrips", "at": "Trips!A1"})).await;
    assert_eq!(out["shown"]["firstRows"][0], json!(["day", "zip", "fare", "Rider"]));
    assert!(out.get("askThePerson").is_none(), "{out}");
    let other = json!({"name": "BikeTrips", "columns": [{"name": "zip", "type": "number"},
        {"name": "fare", "leaveOut": true}]});
    let out = desk.link(other).await;
    assert!(out["askThePerson"].is_string());
    assert_eq!(out["notRead"], json!(["fare"]));
    let back = json!({"name": "BikeTrips", "columns": [{"name": "fare", "leaveOut": false}]});
    assert_eq!(column(&desk.link(back).await, "fare")["type"], "number");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pivot_is_made_changed_and_removed() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "city,trips\nPorto,1\nLisbon,2\nPorto,3\n");
    desk.link(json!({"file": "data/trips.csv", "name": "Trips"})).await;
    desk.link(json!({"name": "Trips", "confirmed": true})).await;
    let fields = json!({"name": "ByCity", "source": "trips", "at": "Summary!A1",
        "rows": [{"column": "city"}], "values": [{"column": "trips", "as": "sum"}]});
    let out = desk.pivot(fields.clone()).await;
    let rows = json!([["city", "trips"], ["Lisbon", "2"], ["Porto", "4"]]);
    assert_eq!(out["pivot"]["firstRows"], rows);
    let sum = json!({"blocks": [{"at": "Summary!D1", "values": "=SUM(ByCity[trips])"}]});
    let out = desk.call("write_range", sum).await.unwrap();
    assert_eq!(out["values"]["Summary!D1"], "6");

    // The same name is the same pivot, in the same place.
    let mut other = fields.clone();
    other.as_object_mut().unwrap().remove("at");
    other["values"] = json!([{"column": "trips", "as": "max"}]);
    let out = desk.pivot(other).await;
    assert_eq!(out["pivot"]["ref"], "Summary!A1:B3");
    assert_eq!(out["errors"][0]["cell"], "Summary!D1");

    let wrong = |key: &str, value: Value| {
        let mut wrong = fields.clone();
        wrong[key] = value;
        wrong
    };
    for (key, value, why) in [
        ("source", json!("Rides"), "no table or linked source named `Rides`"),
        ("values", json!([{"column": "fare", "as": "sum"}]), "fare"),
        (
            "values",
            json!([{"column": "trips", "as": "sum", "size": 2}]),
            "`values[0].size` means nothing",
        ),
        ("rows", json!([{"column": "city", "by": "month"}]), "city"),
        ("name", json!("Trips"), "already the name of a linked source"),
    ] {
        let said = desk.refused("add_pivot", wrong(key, value)).await;
        assert!(said.contains(why), "{key}: {said}");
    }
    let said = desk.refused("link_data", json!({"name": "Trips", "remove": true})).await;
    assert!(said.contains("ByCity"), "{said}");
    desk.pivot(json!({"name": "ByCity", "remove": true})).await;
    assert_eq!(desk.link(json!({"name": "Trips", "remove": true})).await["removed"], "Trips");
    assert!(!desk.dir.path().join(BOOK).join("data/trips.json").exists());
    assert!(desk.dir.path().join("data/trips.csv").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_linked_says_why() {
    let mut desk = Desk::new().await;
    desk.write("data/notes.pdf", "x");
    desk.write("data/q1.csv", "a;b\n1,5;x\n2,25;y\n");
    for (args, why) in [
        (json!({"file": "../trips.csv"}), "inside the project"),
        (json!({"file": "data/none.csv"}), "there is no file"),
        (json!({"file": "data/notes.pdf"}), "going by its ending"),
        (json!({"name": "Trips"}), "Give its `file`"),
        (json!({}), "Give `file`"),
        (json!({"file": "data/q1.csv", "sheet": "One"}), "Only an Excel file"),
        (json!({"file": "data/q1.csv", "columns": [{"name": "c"}]}), "columns are a, b"),
    ] {
        let said = desk.refused("link_data", args).await;
        assert!(said.contains(why), "{said}");
    }
    // Q1 would be a cell in a formula.
    let out = desk.link(json!({"file": "data/q1.csv"})).await;
    assert_eq!(out["source"], "Data_Q1");
    assert!(column(&out, "a")["doubt"].is_string(), "{out}");
    let out = desk.link(json!({"name": "Data_Q1", "decimal": ","})).await;
    assert_eq!(column(&out, "a")["type"], "number", "{out}");
    assert!(column(&out, "a").get("doubt").is_none(), "{out}");
    assert_eq!(desk.read("data/data-q1.json")["source"]["delimiter"], ";");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_file_or_sheet_does_not_take_a_links_place() {
    let mut desk = Desk::new().await;
    desk.write("north/visits.csv", "city,visits\nPorto,1\n");
    desk.write("south/visits.csv", "city,visits\nFaro,2\n");
    assert_eq!(desk.link(json!({"file": "north/visits.csv"})).await["source"], "Visits");
    assert_eq!(desk.link(json!({"file": "south/visits.csv"})).await["source"], "Visits2");
    assert_eq!(desk.link(json!({"file": "north/visits.csv"})).await["source"], "Visits");
    assert_eq!(desk.read("data/visits.json")["source"]["path"], "north/visits.csv");

    // Nobody saw the types of the file that is there now.
    desk.link(json!({"name": "Visits", "confirmed": true})).await;
    desk.write("data/stays.csv", "city,nights\nFaro,2\n");
    let other = json!({"name": "Visits", "file": "data/stays.csv", "confirmed": true});
    assert!(desk.link(other).await["askThePerson"].is_string());
    let out = desk.link(json!({"name": "Visits", "confirmed": true})).await;
    assert!(out.get("askThePerson").is_none(), "{out}");
    assert_eq!(desk.read("data/visits.json")["confirmed"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_settled_outlives_another_way_of_reading() {
    let mut desk = Desk::new().await;
    desk.write("data/staff.csv", "day,pay,left\n31/01/2027,$5.00,n/a\n05/02/2027,$6.50,1\n");
    let out = desk
        .link(json!({"file": "data/staff.csv", "columns": [{"name": "pay", "leaveOut": true}]}))
        .await;
    assert_eq!(out["notRead"], json!(["pay"]));
    let out = desk.link(json!({"name": "Staff", "empty": ["n/a"]})).await;
    assert_eq!(out["notRead"], json!(["pay"]));
    assert_eq!(column(&out, "left")["type"], "number");

    // What someone chose stays when the texts are read in another way.
    desk.link(json!({"name": "Staff", "columns": [{"name": "left", "type": "text"}]})).await;
    let out = desk.link(json!({"name": "Staff", "empty": []})).await;
    assert_eq!(column(&out, "left")["type"], "text");

    // There and back again.
    let day = |rest: Value| {
        let mut day = json!({"name": "day"});
        day.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        json!({"name": "Staff", "columns": [day]})
    };
    desk.link(day(json!({"type": "text"}))).await;
    let out = desk.link(day(json!({"type": "date"}))).await;
    assert_eq!(column(&out, "day")["order"], "dmy");
    let out = desk.link(day(json!({"order": "mdy"}))).await;
    assert!(column(&out, "day")["doubt"].as_str().unwrap().contains("31/01/2027"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn names_change_all_at_once_and_pivots_follow() {
    let mut desk = Desk::new().await;
    desk.write("data/costs.csv", "a,b\nx,2\ny,3\n");
    desk.link(json!({"file": "data/costs.csv", "at": "Trips!A1"})).await;
    desk.pivot(json!({"name": "ByA", "source": "Costs", "at": "Summary!A1",
        "rows": [{"column": "a"}], "values": [{"column": "b", "as": "sum"}]}))
        .await;
    let sum = json!({"blocks": [{"at": "Summary!D1", "values": "=SUM(Costs[b])"}]});
    desk.call("write_range", sum).await.unwrap();
    let swap = json!({"name": "Costs",
        "columns": [{"name": "a", "rename": "b"}, {"name": "b", "rename": "a"}]});
    let out = desk.link(swap).await;
    assert!(out.get("brokenPivots").is_none(), "{out}");
    let pivot = desk.read("pivots/by-a.json");
    assert_eq!(pivot["rows"][0]["column"], "b");
    assert_eq!(pivot["values"][0]["column"], "a");
    let cells = std::fs::read_to_string(desk.dir.path().join(BOOK).join("sheets/summary.cells"));
    assert!(cells.unwrap().contains("=SUM(Costs[a])"));

    let gone = json!({"name": "Costs", "columns": [{"name": "a", "leaveOut": true}]});
    let out = desk.link(gone).await;
    assert_eq!(out["brokenPivots"][0]["name"], "ByA");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_saved_with_another_delimiter_is_read_by_it() {
    let mut desk = Desk::new().await;
    desk.write("data/fares.csv", "city,fare\nPorto,1\n");
    desk.link(json!({"file": "data/fares.csv"})).await;
    desk.link(json!({"name": "Fares", "confirmed": true})).await;
    desk.write("data/fares.csv", "city;fare\nPorto;1\n");
    let out = desk.link(json!({"name": "Fares"})).await;
    assert_eq!(column(&out, "fare")["type"], "number");
    assert_eq!(desk.read("data/fares.json")["source"]["delimiter"], ";");
    // And back, though the other one is written down now.
    desk.write("data/fares.csv", "city,fare\nPorto,1.5\n");
    let out = desk.link(json!({"name": "Fares"})).await;
    assert!(column(&out, "fare").get("problem").is_none(), "{out}");
    assert!(desk.read("data/fares.json")["source"].get("delimiter").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn another_file_shows_where_it_differs() {
    let mut desk = Desk::new().await;
    desk.write("data/jan.csv", "day,note\n31/01/2027,a\n05/01/2027,b\n");
    desk.write("data/feb.csv", "day,note\n02/28/2027,a\n02/05/2027,b\n");
    desk.link(json!({"file": "data/jan.csv", "name": "Days"})).await;
    desk.link(json!({"name": "Days", "confirmed": true})).await;
    let other = json!({"name": "Days", "file": "data/feb.csv", "confirmed": true});
    let out = desk.link(other).await;
    assert!(out["askThePerson"].as_str().unwrap().contains("ask first about day"), "{out}");
    assert!(column(&out, "note").get("doubt").is_none(), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_header_brings_in_its_columns() {
    let mut desk = Desk::new().await;
    desk.write("data/report.csv", "Report 2027,,\n,city,fare\n1,Porto,2\n");
    desk.link(json!({"file": "data/report.csv"})).await;
    let out = desk.link(json!({"name": "Report", "skip": 1})).await;
    assert!(out.get("notRead").is_none(), "{out}");
    assert_eq!(column(&out, "fare")["type"], "number");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sheet_of_an_excel_file_tells_links_apart() {
    let mut desk = Desk::new().await;
    std::fs::create_dir_all(desk.dir.path().join("data")).unwrap();
    let mut book = rust_xlsxwriter::Workbook::new();
    for name in ["North", "South"] {
        let sheet = book.add_worksheet().set_name(name).unwrap();
        sheet.write(0, 0, "city").unwrap().write(1, 0, name).unwrap();
    }
    book.save(desk.dir.path().join("data/areas.xlsx")).unwrap();
    let link = |sheet: Value| json!({"file": "data/areas.xlsx", "sheet": sheet});
    let second = desk.link(link(json!("South"))).await;
    let first = desk.link(json!({"file": "data/areas.xlsx"})).await;
    assert_ne!(first["source"], second["source"]);
    assert_eq!(desk.link(link(Value::Null)).await["source"], first["source"]);
    // The next file need not have the same sheets.
    let mut book = rust_xlsxwriter::Workbook::new();
    for name in ["East", "Notes"] {
        let sheet = book.add_worksheet().set_name(name).unwrap();
        sheet.write(0, 0, "city").unwrap().write(1, 0, name).unwrap();
    }
    book.save(desk.dir.path().join("data/next.xlsx")).unwrap();
    let next = json!({"name": first["source"], "file": "data/next.xlsx"});
    assert_eq!(column(&desk.link(next).await, "city")["examples"], json!(["East"]));

    // The only sheet of a file, by its name.
    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet().set_name("Only").unwrap();
    sheet.write(0, 0, "a").unwrap().write(0, 1, "b").unwrap().write(1, 0, 1).unwrap();
    book.save(desk.dir.path().join("data/one.xlsx")).unwrap();
    desk.link(json!({"file": "data/one.xlsx", "columns": [{"name": "b", "leaveOut": true}]})).await;
    let out = desk.link(json!({"file": "data/one.xlsx", "sheet": "only"})).await;
    assert_eq!((&out["source"], &out["notRead"]), (&json!("One"), &json!(["b"])));
    assert_eq!(desk.link(link(json!("south"))).await["source"], second["source"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_keeps_what_makes_it_read_right() {
    let mut desk = Desk::new().await;
    // Jan2 would be a cell.
    desk.write("north/jan.csv", "id;amount\n1;1,5\n2;2,25\n");
    desk.write("south/jan.csv", "id;amount\n3;1,250\n");
    let first = json!({"file": "north/jan.csv", "decimal": ",",
        "columns": [{"name": "id", "leaveOut": true}]});
    assert_eq!(desk.link(first).await["source"], "Jan");
    assert_eq!(desk.link(json!({"file": "south/jan.csv"})).await["source"], "Jan_2");

    desk.link(json!({"name": "Jan", "confirmed": true})).await;
    desk.link(json!({"name": "Jan", "delimiter": ";", "decimal": ",", "skip": 0})).await;
    assert_eq!(desk.read("data/jan.json")["confirmed"], true);
    let out = desk.link(json!({"name": "Jan", "file": "south/jan.csv"})).await;
    assert_eq!(out["notRead"], json!(["id"]));
    assert_eq!(desk.read("data/jan.json")["source"]["decimal"], ",");

    let blank = json!({"name": "Jan", "columns": [{"name": "amount", "rename": " "}]});
    assert!(desk.refused("link_data", blank).await.contains("needs a name"));

    desk.write("data/days.csv", "day\n31/01/2027\n05/02/2027\n");
    desk.link(json!({"file": "data/days.csv"})).await;
    let wrong = json!({"name": "Days", "columns": [{"name": "day", "order": "mdy"}],
        "confirmed": true});
    let out = desk.link(wrong.clone()).await;
    assert!(column(&out, "day")["doubt"].as_str().unwrap().contains("31/01/2027"), "{out}");
    assert!(out["askThePerson"].is_string());
    // Told once, the person can still want it.
    assert!(desk.link(wrong).await.get("askThePerson").is_none());

    // Text with a doubt is settled by saying that it is text.
    desk.write("data/zips.csv", "zip,City\n02110,Porto\n02111,Faro\n");
    desk.link(json!({"file": "data/zips.csv"})).await;
    let zip = json!({"name": "Zips", "columns": [{"name": "zip", "type": "text"}],
        "confirmed": true});
    assert!(desk.link(zip).await.get("askThePerson").is_none());
    let city = json!({"name": "Zips", "columns": [{"name": "city", "type": "number"}],
        "confirmed": true});
    let out = desk.link(city).await;
    assert!(column(&out, "City")["doubt"].as_str().unwrap().contains("and 1 more"), "{out}");
    assert!(out["askThePerson"].is_string());

    // The case of a header does not matter to the reader either.
    desk.link(json!({"name": "Zips", "columns": [
        {"name": "city", "type": "text", "rename": "Town"}]}))
        .await;
    desk.write("data/zips.csv", "ZIP;city\n02110;Porto,PT\n");
    let out = desk.link(json!({"name": "Zips"})).await;
    assert!(column(&out, "Town").get("problem").is_none(), "{out}");
    let taken = json!({"name": "Zips", "columns": [{"name": "Town", "leaveOut": true},
        {"name": "zip", "rename": "Town"}]});
    assert!(desk.refused("link_data", taken).await.contains("Leave it out first"));
    // Brought back under its own name, though another column has that now.
    let drop = json!({"name": "Zips", "columns": [{"name": "Town", "leaveOut": true}]});
    desk.link(drop).await;
    desk.link(json!({"name": "Zips", "columns": [{"name": "zip", "rename": "City"}]})).await;
    let back = json!({"name": "Zips",
        "columns": [{"name": "city", "leaveOut": false, "rename": "Place"}]});
    let out = desk.link(back).await;
    assert_eq!(column(&out, "Place")["inFile"], "city");
    assert_eq!(column(&out, "City")["type"], "text");

    // Another way of reading can break a type that was agreed.
    desk.write("data/fees.csv", "fee\n1\nn/a\n");
    desk.link(json!({"file": "data/fees.csv", "empty": ["n/a"]})).await;
    desk.link(json!({"name": "Fees", "confirmed": true})).await;
    let out = desk.link(json!({"name": "Fees", "empty": [], "confirmed": true})).await;
    assert!(out["askThePerson"].is_string(), "{out}");

    // The file itself can also stop fitting what was agreed.
    desk.write("data/fees.csv", "fee\n1\n2\n");
    desk.link(json!({"name": "Fees", "columns": [{"name": "fee", "type": "number"}]})).await;
    let out = desk.link(json!({"name": "Fees", "confirmed": true})).await;
    assert!(out.get("tellThePerson").is_none(), "{out}");
    desk.write("data/fees.csv", "fee\n1\n12 EUR\n");
    let out = desk.link(json!({"name": "Fees"})).await;
    assert!(out["tellThePerson"].is_string(), "{out}");

    // A file with nothing in common is read by its own delimiter.
    desk.write("data/stays.csv", "town,nights\nFaro,2\n");
    let out = desk.link(json!({"name": "Jan", "file": "data/stays.csv"})).await;
    assert_eq!(column(&out, "nights")["type"], "number");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_names_the_sheet_of_its_cell() {
    let mut desk = Desk::with(&["Summary"]).await;
    desk.write("data/trips.csv", "city,trips\nPorto,1\nLisbon,2\n");
    desk.link(json!({"file": "data/trips.csv"})).await;
    desk.pivot(json!({"name": "ByCity", "source": "Trips", "at": "A3",
        "rows": [{"column": "city"}], "values": [{"as": "count"}],
        "filters": [{"column": "city", "op": "equal", "value": {"ref": "$B$1"}}]}))
        .await;
    assert_eq!(desk.read("pivots/by-city.json")["filters"][0]["value"]["ref"], "Summary!B1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_and_a_pivot_can_be_suggested() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n2027-05-03,20\n");
    // Here everything is a suggestion, also the link itself.
    desk.call("set_mode", json!({"mode": "suggest"})).await.unwrap();
    desk.version = desk.call("read_workbook", json!({})).await.unwrap()["version"].clone();

    let file = json!({"file": "data/trips.csv", "name": "Trips"});
    let why = desk.refused("link_data", file.clone()).await;
    assert!(why.contains("needs a `reason`"), "{why}");
    let with = |mut args: Value| {
        args["reason"] = "Fares by month".into();
        args
    };
    let out = desk.link(with(file)).await;
    assert!(out["suggestion"].is_string(), "{out}");
    assert!(out["askThePerson"].is_string());
    // The person agrees to the types of a source that is only suggested, and Claude goes on from it.
    let out = desk.link(with(json!({"name": "Trips", "confirmed": true}))).await;
    assert!(out.get("askThePerson").is_none(), "{out}");
    let pivot = json!({"name": "ByMonth", "source": "Trips", "at": "Summary!A1",
        "rows": [{"column": "day", "by": "month"}], "values": [{"column": "fare", "as": "sum"}]});
    let out = desk.pivot(with(pivot.clone())).await;
    assert!(out["suggestion"].is_string(), "{out}");
    // It shows what it will be, although nothing of it is in the workbook.
    assert_eq!(out["pivot"]["firstRows"][1][1], "10", "{out}");
    assert!(out.get("errors").is_none(), "{out}");
    let again = desk.pivot(with(pivot)).await;
    assert_eq!(again["pivot"], out["pivot"]);
    let why = desk.refused("link_data", with(json!({"name": "Trips", "remove": true}))).await;
    assert!(why.contains("ByMonth"), "{why}");
    assert!(!desk.dir.path().join(BOOK).join("pivots/by-month.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn linking_and_agreeing_land_at_once_where_nothing_shows() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n");
    let out = desk.link(json!({"file": "data/trips.csv", "mode": "direct"})).await;
    assert!(out.get("suggestion").is_none(), "{out}");
    let out = desk.link(json!({"name": "Trips", "confirmed": true})).await;
    assert!(out.get("suggestion").is_none(), "{out}");
    let specs = desk.module.tools();
    let pivot = specs.iter().find(|tool| tool.name == "add_pivot").unwrap();
    assert!(pivot.input_schema["properties"]["reason"].is_object());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_to_a_pivot_in_use_is_suggested_with_its_numbers() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n2027-05-03,20\n");
    desk.link(json!({"file": "data/trips.csv"})).await;
    desk.link(json!({"name": "Trips", "confirmed": true})).await;
    let pivot = |top: Value| {
        let mut args = json!({"name": "ByMonth", "source": "Trips", "at": "Summary!A1",
            "reason": "Only spring", "values": [{"column": "fare", "as": "sum", "label": "Fare"}],
            "rows": [{"column": "day", "by": "month"}]});
        if !top.is_null() {
            args["filters"] = top;
        }
        args
    };
    desk.pivot(pivot(Value::Null)).await;
    let sum = json!({"blocks": [{"at": "Trips!A1", "values": "=SUM(ByMonth[Fare])"}]});
    desk.call("write_range", sum).await.unwrap();
    desk.call(
        "name_range",
        json!({"names": [{"name": "Total", "ref": "Trips!A1", "watch": true}]}),
    )
    .await
    .unwrap();
    desk.call("set_mode", json!({"mode": "suggest"})).await.unwrap();
    desk.version = desk.call("read_workbook", json!({})).await.unwrap()["version"].clone();

    let filter = json!([{"column": "fare", "op": "greater", "value": 10}]);
    let out = desk.pivot(pivot(filter)).await;
    assert!(out["suggestion"].is_string() && out.get("errors").is_none(), "{out}");
    assert_eq!(out["watchedMoved"][0]["from"], "30", "{out}");
    assert_eq!(out["watchedMoved"][0]["to"], "20", "{out}");
    let list = desk.call("list_suggestions", json!({})).await.unwrap();
    assert_eq!(list["together"]["watchedMoved"][0]["to"], "20", "{list}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_column_is_renamed_at_once_or_not_at_all() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n");
    desk.link(json!({"file": "data/trips.csv", "at": "Trips!A1"})).await;
    let sum = json!({"blocks": [{"at": "Summary!A1", "values": "=SUM(Trips[fare])"}]});
    desk.call("write_range", sum).await.unwrap();
    desk.call("set_mode", json!({"mode": "suggest"})).await.unwrap();
    desk.version = desk.call("read_workbook", json!({})).await.unwrap()["version"].clone();
    let rename = |mode: Value| {
        json!({"name": "Trips", "reason": "Clearer", "mode": mode,
            "columns": [{"name": "fare", "rename": "price"}]})
    };
    let why = desk.refused("link_data", rename(Value::Null)).await;
    assert!(why.contains("cannot wait as a suggestion"), "{why}");
    desk.call("set_mode", json!({"mode": "auto"})).await.unwrap();
    desk.version = desk.call("read_workbook", json!({})).await.unwrap()["version"].clone();
    let out = desk.link(rename("direct".into())).await;
    assert!(out.get("suggestion").is_none(), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn going_on_from_a_suggested_source_stays_a_suggestion() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n");
    let link = json!({"file": "data/trips.csv", "mode": "suggest", "reason": "The trips"});
    desk.link(link).await;
    let agreed = json!({"name": "Trips", "confirmed": true, "reason": "The trips"});
    let out = desk.link(agreed).await;
    assert!(out.get("suggestion").is_some(), "{out}");
    assert!(!desk.dir.path().join(BOOK).join("data/trips.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_suggested_first_goes_on_as_a_suggestion() {
    let mut desk = Desk::new().await;
    desk.write("data/trips.csv", "day,fare\n2027-04-03,10\n2027-05-03,20\n");
    desk.link(json!({"file": "data/trips.csv"})).await;
    let pivot = |by: &str, mode: Value| {
        json!({"name": "ByMonth", "source": "Trips", "at": "Summary!A1", "mode": mode,
            "reason": "Fares", "rows": [{"column": "day", "by": by}],
            "values": [{"column": "fare", "as": "sum"}]})
    };
    desk.pivot(pivot("month", "suggest".into())).await;
    let out = desk.pivot(pivot("year", Value::Null)).await;
    assert!(out.get("suggestion").is_some(), "{out}");
    assert_eq!(out["pivot"]["firstRows"][1][1], "30", "{out}");
    assert!(!desk.dir.path().join(BOOK).join("pivots/by-month.json").exists());

    // What stands where its rows will be would break it.
    let book = desk.call("read_workbook", json!({})).await.unwrap();
    let note = json!({"version": book["version"], "reason": "A note",
        "blocks": [{"at": "Summary!A2", "values": "Notes"}]});
    let note = desk.call("write_range", note).await;
    assert!(note.is_err() || note.unwrap().get("suggestion").is_some());

    // A column takes its new name along to a pivot that waits, when the source waits as well.
    desk.write("data/stays.csv", "day,cost\n2027-04-03,10\n");
    let link = json!({"file": "data/stays.csv", "mode": "suggest", "reason": "Stays"});
    desk.link(link).await;
    let costs = json!({"name": "Costs", "source": "Stays", "at": "Trips!A1", "reason": "Stays",
        "mode": "suggest", "values": [{"column": "cost", "as": "sum"}]});
    desk.pivot(costs).await;
    let rename = json!({"name": "Stays", "reason": "Stays",
        "columns": [{"name": "cost", "rename": "price"}]});
    let out = desk.link(rename).await;
    assert!(out.get("suggestion").is_some() && out.get("brokenPivots").is_none(), "{out}");
}
