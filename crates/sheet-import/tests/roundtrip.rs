//! What our own exporter writes comes back as the workbook it was.

mod support;

use std::path::Path;

use sheet_kit::SheetKit;
use sheet_model::book::Files;
use sheet_trace::Model;

fn example(name: &str) -> Files {
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name))
}

fn read(root: &Path) -> Files {
    fn walk(root: &Path, folder: &Path, out: &mut Files) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path.strip_prefix(root).unwrap().display().to_string();
                out.insert(name, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = Files::new();
    walk(root, root, &mut out);
    out.retain(|name, _| !name.starts_with("publish/"));
    out
}

fn there_and_back(files: &Files) -> (Files, usize) {
    let live = support::open(files);
    let kit = SheetKit::neutral();
    let model = Model::with_results(live.book(), &kit, live.results(), |at| live.value_at(at));
    let export = sheet_export::workbook(&model, true, &live.cases());
    let bytes = sheet_export::write_xlsx(&export.book).unwrap();
    let import = support::import(&bytes).unwrap();
    let back = support::files(&import.book);
    assert_eq!(support::problems(&back), Vec::<String>::new());
    assert_eq!(support::differing(&import), Vec::<String>::new());
    let same = support::compare(&import, &support::open(&back)).same;
    (back, same)
}

/// The cells of a sheet without how their numbers show, since Excel has no names for formats.
fn cells(files: &Files, sheet: &str) -> Vec<String> {
    let text = &files[&format!("sheets/{sheet}.cells")];
    let lines = text.lines().filter(|line| !line.starts_with(['#', '!']) && !line.is_empty());
    let plain = |line: &str| {
        let words = line.split(' ').filter(|word| !word.is_empty());
        words.filter(|word| !word.starts_with("fmt:")).collect::<Vec<_>>().join(" ")
    };
    lines.map(plain).collect()
}

#[test]
fn a_model_comes_back_with_its_formulas_roles_and_names() {
    let files = example("harbour-kayaks.sheet");
    let (back, same) = there_and_back(&files);
    assert!(same > 50, "{same}");
    let sheets =
        files.keys().filter_map(|name| name.strip_prefix("sheets/")?.strip_suffix(".cells"));
    for sheet in sheets {
        assert_eq!(cells(&back, sheet), cells(&files, sheet), "{sheet}");
    }
    let read = |files: &Files, name: &str| {
        serde_json::from_str::<serde_json::Value>(&files[name]).unwrap()
    };
    let filters = |files| read(files, "tables/trips.json")["filters"].clone();
    assert_eq!(filters(&back), filters(&files));
    let filtered = |files| {
        let rows = read(files, "sheets/trips.json")["rows"].as_array().unwrap().clone();
        let own = rows.iter().filter(|row| row["filtered"] == true);
        own.map(|row| row["range"].clone()).collect::<Vec<_>>()
    };
    assert!(!filtered(&files).is_empty());
    assert_eq!(filtered(&back), filtered(&files));
}

#[test]
fn a_workbook_with_charts_tables_and_comments_comes_back() {
    let files = example("bike-share.sheet");
    let (back, same) = there_and_back(&files);
    assert!(same > 30, "{same}");
    let count =
        |files: &Files, folder: &str| files.keys().filter(|n| n.starts_with(folder)).count();
    // The other chart draws a pivot, whose data file nobody reads here.
    assert_eq!(count(&back, "charts/"), 1);
    // Only open comments go along in an export.
    let open = |files: &Files| {
        let threads = files.iter().filter(|(name, _)| name.starts_with("comments/"));
        threads.filter(|(_, text)| text.contains(r#""status": "open""#)).count()
    };
    assert_eq!((count(&back, "comments/"), open(&files)), (1, 1));
    for (name, text) in files.iter().filter(|(name, _)| name.starts_with("tables/")) {
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(read(&back[name])["columns"], read(text)["columns"]);
    }
}

#[test]
fn a_scenario_comes_back_without_what_only_sets_cells_back() {
    let mut files = example("bike-share.sheet");
    let text = r#"{ "version": 1, "name": "More bikes", "overrides": [{ "ref": "Inputs!B3", "value": 200 }] }"#;
    files.insert("scenarios/more-bikes.json".into(), text.into());
    let (back, _) = there_and_back(&files);
    let cases = |files: &Files| {
        let mut all = support::open(files).cases();
        for one in &mut all {
            assert_eq!(one.problem, None, "{}", one.name);
            one.inputs.sort_by_key(|(at, _)| (at.sheet, at.cell));
        }
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all.into_iter().map(|one| (one.name, one.note, one.inputs)).collect::<Vec<_>>()
    };
    assert_eq!(cases(&back), cases(&files));
    assert_eq!(cases(&back).len(), 2);
}

/// Which of the pivots come back as they were, each as its file is, and what is said of the others.
#[test]
fn pivots_come_back_from_their_pivot_tables() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = read(&root.join("../sheet-export/tests/books/native-pivots.sheet"));
    let live = support::open(&files);
    let kit = SheetKit::neutral();
    let model = Model::with_results(live.book(), &kit, live.results(), |at| live.value_at(at));
    let native = sheet_export::native_pivots(&model);
    assert_eq!(native.len(), 6);
    let export = sheet_export::workbook_with(&model, true, &live.cases(), &native);
    let bytes = sheet_export::write_xlsx(&export.book).unwrap();
    let import = support::import(&bytes).unwrap().with_pivots();
    let back = support::files(&import.book);
    assert_eq!(support::problems(&back), Vec::<String>::new());
    assert_eq!(support::differing(&import), Vec::<String>::new());

    let pivot = |text: &str| {
        let mut own = serde_json::from_str::<serde_json::Value>(text).unwrap();
        for value in own["values"].as_array_mut().unwrap() {
            // A count counts the rows of a column in Excel, and formats have no names there.
            let own = value.as_object_mut().unwrap();
            own.remove("format");
            if own["as"] == "count" {
                own.remove("column");
            }
        }
        own
    };
    let mut names: Vec<String> = Vec::new();
    let is_pivot = |name: &&String| name.starts_with("pivots/");
    for name in back.keys().filter(is_pivot) {
        let own = pivot(&back[name]);
        let was = files.iter().filter(|(name, _)| is_pivot(name)).map(|(_, text)| pivot(text));
        let was = was.into_iter().find(|was| was["name"] == own["name"]).unwrap();
        assert_eq!(own, was);
        names.push(own["name"].as_str().unwrap().into());
    }
    names.sort();
    assert_eq!(names, ["Across", "All", "Best", "ByBoat", "ByDay", "ByRegion"]);

    // They show what they showed before.
    let now = support::open(&back);
    for (sheet, id) in (0..).zip(live.order()) {
        let title = live.book().sheet_name(id);
        if title == "ByMonth sheet" {
            continue;
        }
        let mut order = now.order().iter();
        let there = order.position(|own| now.book().sheet_name(own) == title).unwrap() as u32;
        for (row, col) in (1..60).flat_map(|row| (1..12).map(move |col| (row, col))) {
            let cell = sheet_model::CellPos::new(row, col);
            let at = |sheet| sheet_model::calc::CellRef { sheet, cell };
            assert_eq!(now.value_at(at(there)), live.value_at(at(sheet)), "{title}!{cell}");
        }
    }
}

/// A small workbook with one sheet, `Plan`.
fn small(cells: &str) -> Files {
    let book =
        r#"{ "version": 1, "name": "Rides", "sheets": [{ "id": "plan" }, { "id": "rides" }] }"#;
    let files = [
        ("workbook.json", book.to_string()),
        ("sheets/plan.json", r#"{ "version": 1 }"#.to_string()),
        ("sheets/plan.cells", cells.to_string()),
        ("sheets/rides.json", r#"{ "version": 1 }"#.to_string()),
        ("sheets/rides.cells", "# sheet: All rides\nA1 1\nB1 2\nC1 5\n".to_string()),
    ];
    files.into_iter().map(|(name, text)| (name.to_string(), text)).collect()
}

#[test]
fn sparklines_come_back_as_their_formulas() {
    let rows =
        "A1 3\nB1 5\nC1 4\nA2 8\nB2 -2\nC2 6\nA3 1\nB3 1\nC3 7\nA5 0.4\nA6 0.9\nA7 40\nB7 80\n";
    let sparks = [
        "D1   =SPARKLINE(A1:C1)  fill:D1:D3",
        r##"E1   =SPARKLINE(A1:C1,{"color","#8a5cf6";"highcolor","success";"lastcolor","danger";"empty","ignore";"linewidth",2;"ymin",-3;"ymax",9;"axis",TRUE;"rtl",TRUE})  fill:E1:E3"##,
        r#"F1   =SPARKLINE(A1:C1,{"charttype","column";"negcolor","danger"},$A$1:$C$3)  fill:F1:F3"#,
        r#"G1   =SPARKLINE(A1:C1,{"charttype","winloss"})  fill:G1:G3"#,
        "J1   =COUNTA(D1:H1)  @calc",
        "H1   =SPARKLINE('All rides'!A1:C1)",
        r#"A4   =SPARKLINE(A1:A3,{"charttype","column"})  fill:A4:C4"#,
        r#"B5   =SPARKLINE(A5,{"charttype","bar"})  @calc  fill:B5:B6"#,
        r#"D5   =SPARKLINE(A5,{"charttype","bar"},$A$5:$A$6)  @calc  fill:D5:D6"#,
        r#"C7   =SPARKLINE(A7,{"charttype","bar";"color","success"},$B$7)  @calc"#,
    ];
    let files = small(&format!("{rows}{}\n", sparks.join("\n")));
    let (back, _) = there_and_back(&files);
    let back = cells(&back, "plan");
    for own in sparks {
        let plain = own.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(back.contains(&plain), "{plain}\n{}", back.join("\n"));
    }
}

#[test]
fn a_waterfall_comes_back_from_its_columns() {
    let mut files = example("flower-stand.sheet");
    let path = "charts/sales-to-profit.json";
    let read = |files: &Files| serde_json::from_str::<serde_json::Value>(&files[path]).unwrap();
    let mut chart = read(&files);
    chart["series"][0]["good"] = "down".into();
    chart["series"][0]["color"] = "chart-4".into();
    chart["series"][0]["highlight"] = serde_json::json!([2, 7]);
    chart["series"][0]["name"] = serde_json::json!({ "ref": "Season!A8" });
    files.insert(path.into(), chart.to_string());
    let (back, _) = there_and_back(&files);
    let sheets = back.keys().filter(|name| name.ends_with(".cells")).collect::<Vec<_>>();
    assert_eq!(sheets, ["sheets/season.cells"]);
    let name = back.keys().find(|name| name.starts_with("charts/")).unwrap();
    let now = serde_json::from_str::<serde_json::Value>(&back[name]).unwrap();
    for key in ["type", "title", "subtitle", "categories", "series"] {
        assert_eq!(now[key], chart[key], "{key}");
    }
    let plain = |files| -> Vec<String> {
        let lines = cells(files, "season").into_iter();
        lines.map(|line| line.split(" @").next().unwrap().to_string()).collect()
    };
    assert_eq!(plain(&back), plain(&files));
}

#[test]
fn columns_coloured_by_their_sign_come_back() {
    for (way, kind, lit) in [("up", "column", vec![]), ("down", "bar", vec![2])] {
        let mut files = example("bike-share.sheet");
        let path = "charts/revenue-and-cost.json";
        let mut chart = serde_json::from_str::<serde_json::Value>(&files[path]).unwrap();
        chart["type"] = kind.into();
        chart["series"].as_array_mut().unwrap().truncate(1);
        chart["series"][0]["good"] = way.into();
        if !lit.is_empty() {
            chart["series"][0]["highlight"] = lit.into();
        }
        files.insert(path.into(), chart.to_string());
        let (back, _) = there_and_back(&files);
        let read = |text: &String| serde_json::from_str::<serde_json::Value>(text).unwrap();
        let all = back.iter().filter(|(name, _)| name.starts_with("charts/")).map(|(_, t)| read(t));
        let now = all.into_iter().find(|now| now["title"] == chart["title"]).unwrap();
        assert_eq!(now["series"], chart["series"]);
    }
}

#[test]
fn colored_choices_and_checkboxes_come_back() {
    let files = example("tea-stall.sheet");
    let (back, _) = there_and_back(&files);
    let kept = |files: &Files| -> serde_json::Value {
        let text = &files["sheets/notes.json"];
        serde_json::from_str::<serde_json::Value>(text).unwrap()
    };
    assert_eq!(kept(&back)["validation"], kept(&files)["validation"]);
    // The rules that color them in Excel are not left behind.
    assert_eq!(kept(&back).get("conditional"), None);
}

#[test]
fn choices_of_every_kind_and_empty_checkboxes_come_back() {
    let mut files = example("tea-stall.sheet");
    let settings = r#"{ "version": 1, "validation": [
        { "range": "B4:B7", "type": "list", "values": ["2027-01-31", "Done", 0, 2.5],
          "colors": { "0": "red", "2027-01-31": "pink", "Done": "green", "2.5": "blue" } },
        { "range": "C4:C60", "type": "checkbox" }] }"#;
    files.insert("sheets/notes.json".into(), settings.into());
    // Text in the color of an input, on its own.
    let cells = files.get_mut("sheets/notes.cells").unwrap();
    cells.push_str("E30 \"Ask Mira\"  style:blue\n");
    let styles = files.entry("styles.json".into()).or_insert_with(|| r#"{ "version": 1 }"#.into());
    let mut own: serde_json::Value = serde_json::from_str(styles).unwrap();
    own["styles"]["blue"] = serde_json::json!({ "color": "accent" });
    *styles = own.to_string();
    let (back, _) = there_and_back(&files);
    let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let sheet = read(&back["sheets/notes.json"]);
    assert_eq!(sheet.get("conditional"), None, "{sheet}");
    let all = sheet["validation"].as_array().unwrap();
    assert_eq!(all[0]["colors"], read(settings)["validation"][0]["colors"]);
    assert_eq!(all[1], serde_json::json!({ "range": "C4:C60", "type": "checkbox" }));
    let note = cells_of(&back, "E30");
    assert!(!note.contains("@input"), "{note}");
}

fn cells_of(files: &Files, at: &str) -> String {
    let all = cells(files, "notes");
    all.into_iter().find(|line| line.starts_with(at)).unwrap_or_default()
}

#[test]
fn a_waterfall_with_filtered_rows_comes_back_whole() {
    let mut files = example("flower-stand.sheet");
    let path = "charts/sales-to-profit.json";
    let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let mut sheet = read(&files["sheets/season.json"]);
    let row = serde_json::json!({ "range": "6", "filtered": true });
    match sheet["rows"].as_array_mut() {
        Some(rows) => rows.push(row),
        None => sheet["rows"] = serde_json::json!([row]),
    }
    files.insert("sheets/season.json".into(), sheet.to_string());
    let (back, _) = there_and_back(&files);
    let name = back.keys().find(|name| name.starts_with("charts/")).unwrap();
    for key in ["type", "categories", "series"] {
        assert_eq!(read(&back[name])[key], read(&files[path])[key], "{key}");
    }
}
