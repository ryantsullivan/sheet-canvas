//! Whole workbooks read and write back without loss.

use std::path::Path;

use sheet_model::book::{Book, Files, Sheet};
use sheet_model::calc::CellInput;
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{
    Conditional, InputValue, Item, PublishedValue, SheetEntry, SheetSettings, TileKind, Validation,
    ValidationRule,
};

fn example() -> Files {
    folder("bike-share.sheet")
}

fn folder(name: &str) -> Files {
    let root = &Path::new("../../examples").join(name);
    let mut files = Files::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_string();
                files.insert(name, std::fs::read_to_string(path).unwrap());
            }
        }
    }
    files
}

/// Reads files that must have no problems.
fn clean(files: &Files) -> Book {
    let (book, problems) = Book::read(files).unwrap();
    assert_eq!(problems, []);
    book
}

/// The problems in the example with some files changed.
fn problems(changes: &[(&str, &str)]) -> Vec<String> {
    let mut files = example();
    files.extend(changes.iter().map(|(file, text)| (file.to_string(), text.to_string())));
    let (book, problems) = Book::read(&files).unwrap();
    let saved = book.save(&files);
    assert!(saved.write.is_empty() && saved.remove.is_empty(), "nothing changes: {saved:?}");
    problems.iter().map(ToString::to_string).collect()
}

#[test]
fn the_examples_are_written_the_way_the_writer_writes() {
    for name in ["bike-share.sheet", "harbour-kayaks.sheet", "lake-hire.sheet"] {
        let files = folder(name);
        let changes = clean(&files).save(&Files::new());
        assert!(changes.remove.is_empty() && changes.blocked.is_empty());
        assert_eq!(changes.write.keys().collect::<Vec<_>>(), files.keys().collect::<Vec<_>>());
        for (file, text) in &files {
            assert_eq!(&changes.write[file], text, "{name}/{file}");
        }
    }
}

#[test]
fn a_dashboard_keeps_what_it_does_not_know_and_says_what_is_wrong() {
    let board = r#"{"version": 1, "glow": 2, "filters": [
        {"cell": "Plan!A1", "control": "slider"}
    ], "tiles": [
        {"id": "a", "type": "note", "text": "Hello", "width": 3.0, "tone": "calm"},
        {"id": "b", "type": "hologram", "of": "Plan!A1"},
        {"id": "a", "type": "chart", "chart": "gone"}
    ]}"#;
    let mut found = problems(&[("dashboards/plan.json", board), ("dashboards/none.json", board)]);
    found.retain(|p| p.starts_with("dashboards/plan") || p.contains("sheets/none"));
    assert_eq!(
        found,
        [
            "dashboards/none.json: there is no sheets/none.cells for it to show",
            "dashboards/plan.json: filter 1 cannot be read; it is kept",
            "dashboards/plan.json: tile 2 cannot be read; it is kept",
            "dashboards/plan.json: two tiles have the id `a`",
            "dashboards/plan.json: the tile `a` shows a chart that is not there",
        ]
    );
    let mut files = folder("harbour-kayaks.sheet");
    files.insert("dashboards/dashboard.json".into(), board.into());
    let mut book = Book::read(&files).unwrap().0;
    book.dashboards.get_mut("dashboard").unwrap().tiles.pop();
    let saved = &book.save(&files).write["dashboards/dashboard.json"];
    for kept in ["\"glow\": 2", "\"tone\": \"calm\"", "hologram", "slider"] {
        assert_eq!(saved.matches(kept).count(), 1, "{saved}");
    }
    assert_eq!(saved.matches("\"type\"").count(), 2, "{saved}");
}

#[test]
fn a_dashboard_lists_the_cells_it_reads() {
    let book = clean(&folder("harbour-kayaks.sheet"));
    let ranges = book.dashboards["dashboard"].ranges();
    for one in ["Dashboard!B13", "Dashboard!B3", "Trips[Region]", "Dashboard!D16:D27", "Trips"] {
        assert!(ranges.contains(&one), "{one}: {ranges:?}");
    }
    // Only a table tile reads a filter's cell by itself. Everything else goes through formulas.
    let mut board = book.dashboards["dashboard"].clone();
    board.tiles.retain(|t| !matches!(t.known().unwrap().kind, TileKind::Table { .. }));
    assert!(!board.ranges().contains(&"Dashboard!B3"));
    board.title = serde_json::from_str(r#"{ "ref": "Trips!A1" }"#).unwrap();
    assert!(board.ranges().contains(&"Trips!A1"));
}

#[test]
fn a_chart_that_shows_nowhere_is_reported() {
    let mut files = folder("harbour-kayaks.sheet");
    files.remove("dashboards/dashboard.json");
    let (_, found) = Book::read(&files).unwrap();
    let said = "the chart has no `place` and no dashboard shows it";
    assert_eq!(found.iter().filter(|p| p.to_string().ends_with(said)).count(), 2, "{found:?}");
}

#[test]
fn an_unchanged_workbook_saves_nothing_however_it_was_typed() {
    let mut files = example();
    let squeezed = files["charts/revenue-and-cost.json"].replace(['\n', ' '], "");
    files.insert("charts/revenue-and-cost.json".into(), squeezed);
    files.insert("styles.json".into(), "{\"version\":1}".into());
    assert_eq!(clean(&files).save(&files), Default::default());
}

#[test]
fn a_change_touches_only_its_own_file() {
    let files = example();
    let mut book = clean(&files);
    book.sheets
        .get_mut("inputs")
        .unwrap()
        .cells
        .cells
        .insert("B2".parse().unwrap(), CellLine::new(Content::Number(425.0)));
    book.charts.clear();
    book.sheets.get_mut("summary").unwrap().settings.gridlines = Some(false);
    let changes = book.save(&files);
    let written: Vec<&String> = changes.write.keys().collect();
    assert_eq!(written, ["sheets/inputs.cells", "sheets/summary.json"]);
    // What the file said before stays in it.
    assert_eq!(
        changes.write["sheets/summary.json"],
        files["sheets/summary.json"].replace("}]\n}", "}],\n  \"gridlines\": false\n}")
    );
    assert!(changes.write["sheets/summary.json"].contains("gridlines"));
    assert_eq!(
        changes.remove.into_iter().collect::<Vec<_>>(),
        ["charts/revenue-and-cost.json", "charts/rides-by-month.json"]
    );
}

#[test]
fn removing_a_sheet_removes_both_of_its_files() {
    let files = example();
    let mut book = clean(&files);
    book.sheets.remove("plan");
    book.workbook.sheets.retain(|s| s.id != "plan");
    let changes = book.save(&files);
    assert_eq!(changes.write.keys().collect::<Vec<_>>(), ["workbook.json"]);
    let removed: Vec<String> = changes.remove.into_iter().collect();
    assert_eq!(removed, ["sheets/plan.cells", "sheets/plan.json"]);
}

#[test]
fn what_cannot_be_read_is_reported_and_left_alone() {
    let chart = "charts/other.json";
    assert_eq!(problems(&[(chart, "{\n  \"version\": 1,\n")]).len(), 1);
    assert!(
        problems(&[(chart, "{\n\"version\": 1,\n}")])[0].starts_with("charts/other.json, line 3: ")
    );
    assert!(problems(&[(chart, "{\"version\": 2}")])[0].contains("version 2 is newer"));
    assert!(problems(&[("sketches/p.json", "{}")])[0].contains("does not know this file"));
    assert!(problems(&[("charts/My chart.json", "{}")])[0].contains("does not know this file"));
    assert!(
        problems(&[("sheets/gone.json", "{\"version\": 1}")])[0].contains("no sheets/gone.cells")
    );
    assert!(problems(&[("sheets/new.cells", "# sheet: New\n")])[0].contains("not listed"));
    assert!(problems(&[("sheets/new.cells", "# sheet: PLAN\n")])[1].contains("has the same name"));
    let table = r#"{"version": 1, "name": "bikesstart", "ref": "Plan!A1:A2", "columns": ["Year"]}"#;
    assert!(problems(&[("tables/t.json", table)])[0].contains("used twice"));
    let table = table.replace("bikesstart", "q1");
    assert!(problems(&[("tables/t.json", &table)])[0].contains("does not allow the name `q1`"));

    let mut files = example();
    files.insert("workbook.json".into(), "{".into());
    assert_eq!(Book::read(&files).unwrap_err().file, "workbook.json");
    assert!(Book::read(&Files::new()).unwrap_err().to_string().contains("missing"));
}

#[test]
fn a_change_to_a_file_that_cannot_be_read_is_blocked() {
    let mut files = example();
    files.insert("styles.json".into(), "{ not json".into());
    let (mut book, found) = Book::read(&files).unwrap();
    assert_eq!(found.len(), 1);
    book.styles.formats.insert("wide".into(), "0.0000".into());
    let changes = book.save(&files);
    assert!(changes.write.is_empty());
    assert_eq!(changes.blocked.into_iter().collect::<Vec<_>>(), ["styles.json"]);
}

#[test]
fn fields_from_a_newer_version_survive_an_edit() {
    let mut files = example();
    let edit = |files: &mut Files, file: &str, from: &str, to: &str| {
        let text = files[file].replacen(from, to, 1);
        assert_ne!(text, files[file]);
        files.insert(file.into(), text);
    };
    edit(&mut files, "workbook.json", "\"id\": \"inputs\"", "\"id\": \"inputs\", \"tint\": 3");
    edit(&mut files, "sheets/inputs.json", "\"op\"", "\"strict\": true, \"op\"");
    edit(&mut files, "sheets/plan.json", "\"op\"", "\"stop\": true, \"op\"");
    let mut book = clean(&files);
    book.workbook.name = "Renamed".into();
    for sheet in ["inputs", "plan"] {
        book.sheets.get_mut(sheet).unwrap().settings.gridlines = Some(true);
    }
    let changes = book.save(&files);
    for (file, field) in [
        ("workbook.json", "\"tint\": 3"),
        ("sheets/inputs.json", "\"strict\": true"),
        ("sheets/plan.json", "\"stop\": true"),
    ] {
        assert_eq!(changes.write[file].matches(field).count(), 1, "{}", changes.write[file]);
    }
}

#[test]
fn every_setting_in_the_schema_reads_and_writes_back() {
    let text = r##"{
      "version": 1,
      "rows": [{ "range": "2:9", "hidden": true, "level": 1, "collapsed": true }],
      "merges": ["A1:C1"],
      "validation": [
        { "range": "A1", "type": "list", "values": ["Yes", 2], "allowBlank": false },
        { "range": "A2", "type": "list", "source": "Stations!A2:A5" },
        { "range": "A3", "type": "textLength", "op": "lessOrEqual", "value": 10 },
        { "range": "A4", "type": "date", "op": "between", "value": "=StartDate", "to": "=TODAY()" },
        { "range": "A5", "type": "formula", "formula": "=A5>A4", "message": "Too small." }
      ],
      "conditional": [
        { "range": "B1", "rule": "formula", "formula": "=B1>1", "style": "loss" },
        { "range": "B2", "rule": "colorScale", "stops": [
          { "at": "min", "color": "#ffffff" }, { "at": { "percentile": 50 }, "color": "accent" },
          { "at": 10, "color": "danger" }] },
        { "range": "B3", "rule": "dataBar", "color": "accent" },
        { "range": "B4", "rule": "icons", "set": "arrows3", "reverse": true }
      ]
    }"##;
    let settings: SheetSettings = serde_json::from_str(text).unwrap();
    assert!(matches!(settings.validation[0].known().unwrap().rule, ValidationRule::List { .. }));
    let known =
        |v: &Item<_>| matches!(v, Item::Known(Validation { other, .. }) if other.is_empty());
    assert!(settings.validation.iter().all(known), "{settings:?}");
    let known =
        |c: &Item<_>| matches!(c, Item::Known(Conditional { other, .. }) if other.is_empty());
    assert!(settings.conditional.iter().all(known), "{settings:?}");
    let plain = |v: &serde_json::Value| v.to_string().replace(".0", "");
    let given: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut back = serde_json::to_value(&settings).unwrap();
    back.sort_all_objects();
    let mut sorted = given.clone();
    sorted.sort_all_objects();
    assert_eq!(plain(&back), plain(&sorted));
}

#[test]
fn the_engine_gets_everything_it_needs() {
    let mut book = clean(&example());
    let calc = book.calc();
    let names: Vec<&str> = calc.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Inputs", "Stations", "Plan", "Summary"]);
    let formula = |sheet: usize, a1: &str| {
        let pos = a1.parse().unwrap();
        calc.sheets[sheet].cells.iter().find(|(p, _)| *p == pos).unwrap().1.clone()
    };
    assert_eq!(formula(2, "D8"), CellInput::formula("=D4-D7"));
    assert_eq!(formula(0, "B9"), CellInput::Value(sheet_model::CellValue::Number(46_388.0)));
    assert_eq!(calc.names[0].formula, "=Inputs!$B$2");
    assert_eq!(
        (calc.tables[0].range.sheet, calc.tables[0].range.range.to_string()),
        (1, "A1:D5".into())
    );

    book.workbook
        .sheets
        .insert(0, SheetEntry { id: "z".into(), hidden: false, other: Default::default() });
    book.sheets.insert("z".into(), Sheet::new(""));
    book.workbook.names[0].sheet = Some("plan".into());
    let calc = book.calc();
    assert_eq!((calc.sheets[0].name.as_str(), calc.tables[0].range.sheet), ("z", 2));
    assert_eq!(calc.names[0].sheet, Some(3));
}

#[test]
fn a_rule_that_does_not_read_leaves_the_rest_of_the_settings() {
    let text = r##"{ "version": 1.0, "freeze": { "rows": 1.0 }, "columns": [{ "range": "A:A", "level": 2.0 }],
      "conditional": [{ "range": "A1", "rule": "icons", "set": "arrows4", "weight": 1.0 }] }"##;
    let found = problems(&[("sheets/plan.json", text)]);
    assert_eq!(found, ["sheets/plan.json: rule 1 of `conditional` cannot be read; it is kept"]);
    let mut files = example();
    files.insert("sheets/plan.json".into(), text.into());
    let mut book = Book::read(&files).unwrap().0;
    let settings = &mut book.sheets.get_mut("plan").unwrap().settings;
    assert_eq!(settings.freeze.as_ref().unwrap().rows, 1);
    settings.gridlines = Some(true);
    let changes = book.save(&files);
    assert!(changes.write["sheets/plan.json"].contains("arrows4"));
    files.extend(changes.write);
    assert_eq!(book.save(&files), Default::default());
}

#[test]
fn names_and_tables_without_their_sheet_are_reported_and_left_out() {
    let mut files = example();
    let names = r#""names": [
    { "name": "Rate", "ref": "Inputs!B2", "sheet": "gone" },"#;
    let workbook = files["workbook.json"].replacen("\"names\": [", names, 1);
    files.insert("workbook.json".into(), workbook);
    let table = files["tables/stations.json"].replace("Stations!", "Station!");
    files.insert("tables/stations.json".into(), table);
    let (book, found) = Book::read(&files).unwrap();
    let found: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert_eq!(
        found,
        [
            "workbook.json: the name `Rate` is for a sheet `gone` that is not there",
            "tables/stations.json: there is no sheet named `Station`"
        ]
    );
    let calc = book.calc();
    assert!(calc.tables.is_empty() && calc.names.iter().all(|n| n.name != "Rate"));
}

#[test]
fn a_named_range_stays_on_its_cells_without_dollar_signs() {
    let mut files = example();
    let workbook = files["workbook.json"].replacen("Inputs!$B$2", "Inputs!B2", 1);
    files.insert("workbook.json".into(), workbook);
    let (book, _) = Book::read(&files).unwrap();
    assert_eq!(book.calc().names[0].formula, "=Inputs!$B$2");
}

#[test]
fn a_table_must_fit_its_range() {
    let table = example()["tables/stations.json"].clone();
    for (range, why) in [
        ("Stations!A1:D1", "needs a row between"),
        ("Stations!A1:C5", "names 4 columns, and its range has 3"),
    ] {
        let text = table.replace("Stations!A1:D5", range);
        assert_ne!(text, table);
        let mut files = example();
        files.insert("tables/stations.json".into(), text);
        let (book, found) = Book::read(&files).unwrap();
        assert!(found.len() == 1 && found[0].message.contains(why), "{found:?}");
        assert!(book.calc().tables.is_empty());
    }
}

#[test]
fn the_first_of_two_sheets_with_one_name_has_its_table() {
    let mut files = example();
    files.insert("sheets/a-copy.cells".into(), files["sheets/stations.cells"].clone());
    let calc = Book::read(&files).unwrap().0.calc();
    assert_eq!((calc.sheets.len(), calc.tables[0].range.sheet), (5, 1));
}

#[test]
fn runs_past_the_limit_are_unknown_to_the_engine() {
    let mut book = Book::new("A");
    let text = "# sheet: A\nA1   1  fill:A1:C1000000\n";
    book.add_sheet("a", "A").unwrap().cells = sheet_model::cells::SheetCells::read(text).0;
    let calc = book.calc();
    assert_eq!(calc.sheets[0].unknown, ["A1:C1000000".parse().unwrap()]);
    assert_eq!(calc.sheets[0].cells.len(), 1);
}

#[test]
fn settings_without_their_sheet_wait_for_it() {
    let mut files = example();
    files.remove("sheets/plan.cells");
    let mut book = Book::read(&files).unwrap().0;
    let mut other = book.clone();
    book.add_sheet("plan", "Plan").unwrap();
    let changes = book.save(&files);
    assert_eq!(changes.write.keys().collect::<Vec<_>>(), ["sheets/plan.cells"]);
    assert!(changes.remove.is_empty() && changes.blocked.is_empty());
    other.sheets.insert("plan".into(), Sheet::new("Plan"));
    let blocked = other.save(&files).blocked;
    assert_eq!(blocked.into_iter().collect::<Vec<_>>(), ["sheets/plan.json"]);
}

#[test]
fn saving_twice_changes_nothing_the_second_time() {
    let mut book = Book::new("A");
    let sheet = book.add_sheet("a", "A").unwrap();
    sheet.cells.set("B2".parse().unwrap(), Some(CellLine::new(Content::Number(1.0))));
    let files = book.save(&Files::new()).write;
    assert_eq!(files.keys().collect::<Vec<_>>(), ["sheets/a.cells", "workbook.json"]);
    assert_eq!(book.save(&files), Default::default());
}

#[test]
fn numbers_and_nested_fields_are_kept_exactly() {
    let mut files = example();
    let file = files.keys().find(|f| f.starts_with("scenarios/")).unwrap().clone();
    let text = r#"{ "version": 1, "name": "A", "overrides": [
      { "ref": "Inputs!B3", "value": 0.12345678901234568 },
      { "ref": "StartDate", "value": { "date": "2027-01-01", "zone": "UTC" } }] }"#;
    files.insert(file.clone(), text.into());
    let mut book = clean(&files);
    let id = file["scenarios/".len()..].trim_end_matches(".json").to_string();
    book.scenarios.get_mut(&id).unwrap().name = "B".into();
    let saved = &book.save(&files).write[&file];
    assert!(
        saved.contains("0.12345678901234568") && saved.contains("\"zone\": \"UTC\""),
        "{saved}"
    );

    // A number that is not one never reaches a file as an empty value.
    book.scenarios.get_mut(&id).unwrap().overrides[0].value = InputValue::Number(f64::NAN);
    assert!(book.save(&files).blocked.contains(&file));
    let value = serde_json::to_value(PublishedValue::Number(f64::INFINITY)).unwrap();
    assert_eq!(value, serde_json::json!({ "error": "#NUM!" }));
}

#[test]
fn what_a_file_cannot_hold_is_not_saved() {
    let files = example();
    let mut book = clean(&files);
    let settings = &mut book.sheets.get_mut("inputs").unwrap().settings;
    settings.columns[0].size = Some(f64::NAN);
    assert!(book.add_sheet("../x", "X").is_none());
    book.sheets.insert("../x".into(), Sheet::new("X"));
    let changes = book.save(&files);
    assert_eq!(
        changes.blocked.into_iter().collect::<Vec<_>>(),
        ["sheets/../x.cells", "sheets/inputs.json"]
    );
    assert!(changes.write.is_empty() && changes.remove.is_empty());
}

#[test]
fn a_field_that_is_there_twice_is_reported() {
    let text = r#"{ "version": 1, "validation": [
      { "range": "A1:A9", "range": "B1:B9", "type": "list", "values": ["Yes"] }] }"#;
    let found = problems(&[("sheets/plan.json", text)]);
    assert_eq!(found, ["sheets/plan.json, line 2: the field `range` is there twice"]);
}

#[test]
fn a_pivot_or_a_linked_source_that_does_not_fit_is_reported() {
    let data = r#"{"version": 1, "name": "rides", "at": "Nowhere!A1", "source":
        {"path": "a.csv", "format": "csv"}, "columns": [
            {"name": "Day", "type": "date"}, {"name": "DAY", "type": "text"}]}"#;
    let pivot = r#"{"version": 1, "name": "Q", "source": "RIDES", "at": "Summary!D1:E2",
        "rows": [{"column": "Weather"}, {"column": "station"}], "values": [{"as": "count"}]}"#;
    let gone = pivot.replace("RIDES", "Trips").replace("D1:E2", "D9").replace("Q", "Busiest");
    assert_eq!(
        problems(
            &[("data/spare.json", data), ("pivots/q.json", pivot), ("pivots/q2.json", &gone),]
        ),
        [
            "data/spare.json: there is no sheet named `Nowhere`",
            "data/spare.json: two columns have the name `DAY`",
            "pivots/q.json: `Summary!D1:E2` is not one cell",
            "pivots/q.json: `RIDES` has no column `Weather`",
            "pivots/q2.json: there is no table or linked source named `Trips`",
            "data/spare.json: the name `rides` is used twice",
        ]
    );
}

#[test]
fn rows_that_do_not_show_become_one_list() {
    use sheet_model::calc::hidden_lines;
    use sheet_model::files::Band;
    let hidden = |rows: &str| {
        let bands: Vec<Band> = serde_json::from_str(&format!("[{rows}]")).unwrap();
        hidden_lines(&bands.iter().filter_map(Band::rows).collect::<Vec<_>>())
    };
    let ranges = ["7:5", "2", "3", "x", "0", "6:9", "1048570:2000000"];
    let bands = ranges.map(|range| format!(r#"{{"range": "{range}", "hidden": true}}"#));
    assert_eq!(hidden(&bands.join(",")), [(2, 3), (5, 9)]);
    // Closing the inner group hides its rows alone. Closing the outer one hides both.
    let groups = |outer: bool, inner: bool| {
        hidden(&format!(
            r#"{{"range": "2:3", "level": 1, "collapsed": {outer}}},
               {{"range": "4:5", "level": 2, "collapsed": {inner}}}, {{"range": "9", "level": 1}}"#
        ))
    };
    assert_eq!(groups(false, true), [(4, 5)]);
    assert_eq!(groups(true, false), [(2, 5)]);
    assert_eq!(hidden(r#"{"range": "2:3", "collapsed": true}"#), []);
}
