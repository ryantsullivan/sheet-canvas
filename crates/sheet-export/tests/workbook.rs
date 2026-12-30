//! Workbook folders as they come out in Excel's format.

#[path = "support/folder.rs"]
mod folder;

use std::path::Path;

use sheet_calc::Engine;
use sheet_export::{ChartKind, ConditionalRule, End, Export, Full, Legend, workbook, write_xlsx};
use sheet_kit::SheetKit;
use sheet_model::book::{Book, Files};
use sheet_model::calc::CalcEngine;
use sheet_model::{CellPos, CellValue};
use sheet_trace::Model;

fn example(name: &str) -> Files {
    folder::read(&Path::new("../../examples").join(name))
}

fn files(files: &[(&str, &str)]) -> Files {
    files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect()
}

/// Maps the files alone. This also calculates a workbook that the plugin asks to put right first.
fn with(all: &[(&str, &str)]) -> Export {
    let (book, _) = Book::read(&files(all)).unwrap();
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    engine.recalculate().unwrap();
    let kit = SheetKit::neutral();
    let model = Model::new(&book, &kit, |at| engine.value(at).unwrap_or(CellValue::Blank));
    workbook(&model, true, &[])
}

#[test]
fn a_workbook_keeps_its_formulas_looks_names_and_charts() {
    let Export { book, notes } = folder::live(&example("bike-share.sheet"));
    assert!(notes.iter().any(|note| note.starts_with("The pivot RidesByMonth")), "{notes:?}");
    let checks = notes.iter().filter(|note| note.contains("cells that check the workbook")).count();
    assert_eq!((checks, notes.len()), (2, 3), "{notes:?}");
    let names: Vec<_> = book.sheets.iter().map(|sheet| &sheet.name[..]).collect();
    assert_eq!(names, ["Inputs", "Stations", "Plan", "Summary"]);

    let inputs = &book.sheets[0];
    let rides = &inputs.cells[&"B4".parse().unwrap()];
    assert_eq!(rides.value, CellValue::Number(3.5));
    assert!(rides.style.fill.is_some() && rides.style.color.is_some());
    let [own] = &rides.comments[..] else { panic!("{:?}", rides.comments) };
    assert!(own.author == "Sam" && own.text.starts_with("Where does 3.5 come from?"));
    assert_eq!(own.at.as_deref(), Some("2026-12-22T09:30:00Z"));
    assert_eq!((inputs.columns[0].first, inputs.columns[0].size), (1, Some(220.0)));
    assert_eq!(inputs.validation.len(), 1);
    assert_eq!(book.sheets[1].tables[0].name, "Stations");

    let plan = &book.sheets[2];
    assert_eq!(plan.freeze, Some("B2".parse().unwrap()));
    assert_eq!(plan.conditional.len(), 1);
    assert!(plan.cells.values().filter(|cell| cell.formula.is_some()).count() > 5);
    let last = book.names.iter().find(|name| name.name == "LastProfit").unwrap();
    assert_eq!((&last.refers_to[..], last.sheet.as_deref()), ("=Plan!$D$8", Some("Plan")));
    assert_eq!(book.sheets.iter().map(|sheet| sheet.charts.len()).sum::<usize>(), 2);
    // The pivot's rows are there as a table, which its chart reads.
    let summary = &book.sheets[3];
    assert_eq!(summary.tables[0].name, "RidesByMonth");
    assert!(matches!(summary.cells[&"E2".parse().unwrap()].value, CellValue::Number(_)));
    assert_eq!(summary.charts[0].series[0].values.sheet, "Summary");
    write_xlsx(&book).unwrap();
}

#[test]
fn pivots_go_as_formulas_over_their_table() {
    let Export { book, notes } = folder::live(&folder::pivots());
    let sums = book.sheets.iter().find(|sheet| sheet.name == "Sums").unwrap();
    let formula = |at: &str| sums.cells[&at.parse().unwrap()].formula.clone().unwrap_or_default();
    assert!(formula("E2").contains("SUMIFS(Trips[Revenue],Trips[Region],$D2)"), "{notes:?}");
    assert!(formula("F5").contains("AVERAGE(Trips[Trips])"), "{notes:?}");
    assert!(formula("J2").contains("DATE(2026,1,1)"), "{notes:?}");
    assert!(formula("F9").contains("MAXIFS"), "{notes:?}");
    // What reads a pivot by its name still does.
    assert!(formula("B1").contains("ByRegion[Revenue]") && formula("B2").contains("Busy["));
    let mut tables: Vec<_> = sums.tables.iter().map(|table| &table.name[..]).collect();
    tables.sort_unstable();
    assert_eq!(tables, ["Busy", "ByQuarter", "ByRegion"]);
    let told = notes.iter().filter(|note| note.contains("is a table of formulas")).count();
    assert_eq!(told, 3, "{notes:?}");
    write_xlsx(&book).unwrap();
}

#[test]
fn a_dashboards_charts_go_beside_its_cells() {
    let Export { book, notes } = folder::live(&example("harbour-kayaks.sheet"));
    let [note] = &notes[..] else { panic!("{notes:?}") };
    assert!(note.contains("Guided trips in three regions"), "{note}");
    assert!(note.contains("Revenue is counted when"), "{note}");
    let dashboard = book.sheets.iter().find(|sheet| sheet.name == "Dashboard").unwrap();
    let [first, second] = &dashboard.charts[..] else { panic!("{:?}", dashboard.charts) };
    assert_eq!(first.name, "revenue-by-month");
    assert_eq!((first.kind, first.combo.as_ref().unwrap().0), (ChartKind::Column, ChartKind::Line));
    assert_eq!(first.legend, Legend::Bottom);
    let used = dashboard.cells.keys().map(|at| at.col).max().unwrap();
    assert!(first.at.col > used && second.at.col > first.at.col && second.at.row == 1);
    write_xlsx(&book).unwrap();
}

#[test]
fn what_excel_cannot_hold_is_left_out_and_told() {
    let export = with(&[
        (
            "workbook.json",
            r##"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b", "hidden": true }],
                "names": [{ "name": "Rate", "ref": "Plan!B2" }, { "name": "Odd", "ref": "=1+" }] }"##,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 \"Tea\"\nA2 =SEQUENCE(3)*Rate\nB2 2\nC1 =SUM(\nD1 2027-01-31\n",
        ),
        (
            "sheets/a.json",
            r##"{ "version": 1, "merges": ["A1:B1", "A3:B3"], "rows": [{ "range": "2:3", "level": 1 }],
                "validation": [
                    { "range": "B2", "type": "list", "values": ["a, b", "c"] },
                    { "range": "B3", "type": "list", "source": "Rate" }
                ] }"##,
        ),
        ("sheets/b.cells", "# sheet: Lists\n"),
        (
            "charts/loose.json",
            r##"{ "version": 1, "type": "line", "series": [{ "values": "Plan!A2:A4" }] }"##,
        ),
    ]);
    let plan = &export.book.sheets[0];
    assert!(export.book.sheets[1].hidden);
    let array = plan.cells[&"A2".parse().unwrap()].array.unwrap();
    assert_eq!(array.range, "A2:A4".parse().unwrap());
    assert_eq!(plan.cells[&"A4".parse().unwrap()].value, CellValue::Number(6.0));
    assert_eq!(plan.cells[&"C1".parse().unwrap()].formula, None);
    let day = plan.cells[&"D1".parse().unwrap()].style.number_format.as_deref();
    assert_eq!(day, Some("yyyy-mm-dd"));
    assert_eq!(plan.merges, ["A1:B1".parse().unwrap()]);
    assert_eq!(plan.validation.len(), 1);
    assert_eq!(export.book.names[0].refers_to, "=Plan!$B$2");
    let told = export.notes.join("\n");
    for part in ["Plan!C1", "Plan!A3:B3", "The name Odd", "Plan!B2 accepts", "The chart loose"] {
        assert!(told.contains(part), "{part} is not in:\n{told}");
    }
    assert_eq!(export.notes.len(), 5, "{told}");
    write_xlsx(&export.book).unwrap();
}

/// A sheet of numbers with one chart on it.
fn charted(chart: &str) -> Export {
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 }"#;
    with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 3 fmt:currency0\nA2 4\nB1 5\nB2 6\n"),
        ("charts/c.json", &format!("{{ {place}, {chart} }}")),
    ])
}

#[test]
fn a_chart_follows_the_rules_of_the_page() {
    let two = r#""series": [{ "values": "Plan!A1:A2" }, { "values": "Plan!B1:B2", "axis": "secondary" }]"#;
    for kind in ["bar", "column-stacked"] {
        let book = charted(&format!(r#""type": "{kind}", {two}"#)).book;
        assert!(book.sheets[0].charts[0].series.iter().all(|series| !series.second_axis));
        write_xlsx(&book).unwrap();
    }
    let general = r#""axes": { "value": { "format": "general" } }"#;
    let general = charted(&format!(r#""type": "column", {general}, {two}"#)).book;
    let axis = &general.sheets[0].charts[0].value_axis;
    assert_eq!(axis.format.as_deref(), Some("General"));

    let share = charted(&format!(r#""type": "column-stacked-100", {two}"#)).book;
    assert_eq!(share.sheets[0].charts[0].value_axis.format, None);

    let long = r#""series": [{ "values": "Plan!A1:A1048576", "labels": true }]"#;
    let pie = charted(&format!(r#""type": "pie", {long}"#)).book;
    assert_eq!(pie.sheets[0].charts[0].series[0].points.len(), 2);

    let axes = r#""axes": { "value": { "min": 10, "max": 5 } }"#;
    let line = r#""series": [{ "values": "Plan!A1:A2", "highlight": [2] }]"#;
    let line = charted(&format!(r#""type": "line", {axes}, {line}"#)).book;
    let chart = &line.sheets[0].charts[0];
    assert_eq!((chart.value_axis.min, chart.value_axis.max), (None, None));
    assert!(matches!(chart.series[0].points[..], [None, Some(_)]));
    write_xlsx(&line).unwrap();
}

#[test]
fn names_and_texts_excel_cannot_have_do_not_stop_the_export() {
    let long = "A very long sheet name that people may well type";
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }, { "id": "c" }],
                "names": [{ "name": "FY27", "ref": "Plan!A1" }, { "name": "Rate", "ref": "Plan!A1" },
                    { "name": "rate", "ref": "Plan!A2" }] }"#,
        ),
        (
            "sheets/a.cells",
            &format!("# sheet: Plan\nA1 =REPT(\"x\",32000)&REPT(\"y\",32000)\nA2 ='{long}'!A1\n"),
        ),
        ("sheets/b.cells", "# sheet: plan\nA1 2\n"),
        ("sheets/c.cells", &format!("# sheet: {long}\nA1 3\n")),
    ]);
    let names: Vec<_> = export.book.sheets.iter().map(|sheet| &sheet.name[..]).collect();
    assert_eq!(names, ["Plan", "Sheet 2", "Sheet 3"]);
    assert_eq!(export.book.names.len(), 1);
    assert_eq!(export.book.sheets[0].cells[&"A2".parse().unwrap()].formula, None);
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_dashboards_charts_make_way_for_hidden_rows_and_the_last_column() {
    let mut files = example("harbour-kayaks.sheet");
    let path = "dashboards/dashboard.json";
    let wide = files[path]
        .replace("\"width\": 7", "\"width\": 12")
        .replace("\"width\": 5", "\"width\": 12");
    let one = r#""version": 1, "place": { "sheet": "dashboard", "cell": "T2", "width": 960, "height": 96 }"#;
    let one =
        format!(r#"{{ {one}, "type": "line", "series": [{{ "values": "Dashboard!B2:B9" }}] }}"#);
    files.insert(path.into(), wide);
    let settings = r#"{ "version": 1, "rows": [{ "range": "3:30", "hidden": true }] }"#;
    files.insert("sheets/dashboard.json".into(), settings.into());
    let rows = |files: &Files| -> Vec<u32> {
        let book = folder::live(files).book;
        write_xlsx(&book).unwrap();
        let sheet = book.sheets.iter().find(|sheet| sheet.name == "Dashboard").unwrap();
        sheet.charts.iter().map(|chart| chart.at.row).collect()
    };
    let beside = rows(&files);
    assert!(beside[0] == 1 && beside[1] >= 1 + 400 / 24 + 28, "{beside:?}");
    // One closed line closes the whole group beside it.
    let columns = r#"{ "version": 1, "columns": [{ "range": "J:Z", "level": 1 },
        { "range": "AA", "level": 1, "collapsed": true }] }"#;
    let mut closed = files.clone();
    closed.insert("sheets/dashboard.json".into(), columns.into());
    let book = folder::live(&closed).book;
    let sheet = book.sheets.iter().find(|sheet| sheet.name == "Dashboard").unwrap();
    let used = sheet.cells.keys().map(|at| at.col).max().unwrap();
    assert!(used < 10 && sheet.charts.iter().all(|c| !(10..=27).contains(&c.at.col)));
    let last = files["sheets/dashboard.cells"].len();
    files.get_mut("sheets/dashboard.cells").unwrap().push_str("XFD1 1\n");
    assert!(rows(&files)[0] > 32);
    files.get_mut("sheets/dashboard.cells").unwrap().truncate(last);
    files.insert("charts/placed.json".into(), one);
    let book = folder::live(&files).book;
    let sheet = book.sheets.iter().find(|sheet| sheet.name == "Dashboard").unwrap();
    let from = |name: &str| sheet.charts.iter().find(|chart| chart.name == name).unwrap().at;
    assert!(from("revenue-by-month").col >= from("placed").col + 10);
}

#[test]
fn a_formula_that_reads_what_is_left_out_keeps_its_value() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }],
                "names": [{ "name": "True", "ref": "Plan!A1" }, { "name": "Rate", "ref": "='B2/B3'!A1*1" },
                    { "name": "Fine", "ref": "Plan!A1" }] }"#,
        ),
        ("styles.json", r#"{ "version": 1, "formats": { "units": "0.0\" kg" } }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 5 fmt:units\nA2 =Rate*2\nB1 =B2/B3\nB2 8\nB3 2\n\
             C1 =\"see B2/B3\"\nC2 ='B2/B3'!A1+1\nC3 =SUM(Stations[Bikes])\nC4 =Fine+1\n\
             C5 =INDIRECT(\"Rate\")\n",
        ),
        (
            "sheets/a.json",
            r#"{ "version": 1, "freeze": { "rows": 1, "cols": 20000 },
                "rows": [{ "range": "2000000:2000001", "size": 30 }],
                "validation": [{ "range": "A1", "type": "formula", "formula": "='B2/B3'!A1>1" },
                    { "range": "A2", "type": "list", "source": "'B2/B3'!A1:A2" }],
                "conditional": [{ "range": "B1", "rule": "cell", "op": "greater",
                    "value": "='B2/B3'!$A$1", "style": "odd" }] }"#,
        ),
        ("sheets/b.cells", "# sheet: B2/B3\nA1 3\n"),
        (
            "tables/stations.json",
            r#"{ "version": 1, "name": "Stations", "ref": "Gone!A1:B3", "columns": ["Name", "Bikes"] }"#,
        ),
    ]);
    let plan = &export.book.sheets[0];
    let told = export.notes.join("\n");
    let formulas: Vec<_> = plan
        .cells
        .iter()
        .filter(|(_, cell)| cell.formula.is_some())
        .map(|(at, _)| at.to_string())
        .collect();
    assert_eq!(formulas, ["B1", "C1", "C4"], "{told}");
    assert_eq!(plan.cells[&"B1".parse().unwrap()].value, CellValue::Number(4.0));
    assert_eq!(plan.cells[&"A1".parse().unwrap()].style.number_format, None);
    assert_eq!(export.book.names.len(), 1, "{told}");
    assert!(plan.freeze.is_none() && plan.rows.is_empty() && plan.conditional.is_empty());
    assert_eq!(plan.validation.len(), 1, "{told}");
    for part in [
        "format on Plan!B1 is left out",
        "Plan!A2",
        "Plan!C2",
        "Plan!C3",
        "The table Stations",
        "The name True",
        "The name Rate",
        "units",
    ] {
        assert!(told.contains(part), "{part} is not in:\n{told}");
    }
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_chart_ends_where_its_numbers_do() {
    let line = r#""type": "line", "categories": "Plan!B1:B90", "series": [{ "values": "Plan!A1:A90" }, { "values": "Plan!C1:C90" }]"#;
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 }"#;
    let book = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 3\nA2 4\nA3 5\nA4 6\nC2 7\n"),
        ("charts/c.json", &format!("{{ {place}, {line} }}")),
    ])
    .book;
    let series = &book.sheets[0].charts[0].series;
    for read in [&series[0].values, series[0].categories.as_ref().unwrap(), &series[1].values] {
        assert_eq!(read.range.rows(), 4);
    }
    assert!(series[0].points.is_empty() && matches!(series[1].points[..], [None, Some(_)]));
    write_xlsx(&book).unwrap();
}

#[test]
fn only_what_reads_a_left_out_name_loses_its_formula() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }],
                "names": [{ "name": "Rate", "ref": "Plan!A1" }, { "name": "rate", "ref": "Plan!A2" },
                    { "name": "Tax", "ref": "=1+" }, { "name": "Round", "ref": "=1+" }, { "name": "Rate", "ref": "=1+", "sheet": "b" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 5\nA2 7\nB1 =Rate*2\nB2 =LET(tax,2,tax*3)\nB3 =Tax+1\nB4 =ROUND(A1,0)\n",
        ),
        ("sheets/b.cells", "# sheet: Costs\nA1 =Rate*2\n"),
        (
            "sheets/a.json",
            r#"{ "version": 1, "validation": [
                { "range": "A1", "type": "list", "source": "Gone!A1:A5" },
                { "range": "A2", "type": "list", "source": "Costs!A1:A5" }] }"#,
        ),
    ]);
    let is_live = |sheet: usize, at: &str| {
        export.book.sheets[sheet].cells[&at.parse().unwrap()].formula.is_some()
    };
    let told = export.notes.join("\n");
    assert!(is_live(0, "B1") && is_live(0, "B2") && is_live(0, "B4"), "{told}");
    assert!(!is_live(0, "B3") && !is_live(1, "A1"), "{told}");
    assert_eq!(export.book.sheets[0].validation.len(), 1, "{told}");
    assert!(told.contains("Plan!A1 accepts"), "{told}");
    write_xlsx(&export.book).unwrap();
}

#[test]
fn charts_and_tables_find_a_sheet_that_has_another_name_in_the_file() {
    let place = |sheet: &str| {
        format!(r#""place": {{ "sheet": "{sheet}", "cell": "D1", "width": 400, "height": 300 }}"#)
    };
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
        ),
        ("sheets/a.cells", "# sheet: Plan\nA1 1\n"),
        (
            "sheets/b.cells",
            "# sheet: B2/B3\nA1 \"Name\"\nB1 \"Bikes\"\nA2 \"Quay\"\nB2 8\nA3 \"Hill\"\nB3 2\n",
        ),
        (
            "tables/stations.json",
            r#"{ "version": 1, "name": "Stations", "ref": "'B2/B3'!A1:B3", "columns": ["Name", "Bikes"] }"#,
        ),
        (
            "charts/bikes.json",
            &format!(
                r#"{{ "version": 1, {}, "type": "column", "series": [{{ "values": "'B2/B3'!B2:B3" }}] }}"#,
                place("a")
            ),
        ),
        (
            "charts/dots.json",
            &format!(
                r#"{{ "version": 1, {}, "type": "scatter", "series": [{{ "values": "Plan!A1:A2" }}] }}"#,
                place("a")
            ),
        ),
        (
            "dashboards/a.json",
            r#"{ "version": 1, "tiles": [{ "id": "t", "type": "chart", "chart": "bikes" }] }"#,
        ),
        (
            "dashboards/b.json",
            r#"{ "version": 1, "tiles": [{ "id": "t", "type": "chart", "chart": "bikes" }] }"#,
        ),
    ]);
    let told = export.notes.join("\n");
    let [plan, other] = &export.book.sheets[..] else { panic!() };
    assert_eq!((&other.name[..], other.tables.len()), ("Sheet 2", 1), "{told}");
    // Once where it has a place, and once on the other dashboard.
    assert_eq!((plan.charts.len(), other.charts.len()), (2, 1), "{told}");
    assert_eq!(plan.charts[0].series[0].values.sheet, "Sheet 2");
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_long_chart_keeps_its_last_points() {
    let rows: String = (1..=10_500).map(|row| format!("A{row} {row}\n")).collect();
    let chart = r#"{ "version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 },
        "type": "line", "series": [{ "values": "Plan!A1:A1048576" }] }"#;
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", &format!("# sheet: Plan\n{rows}")),
        ("charts/c.json", chart),
    ]);
    assert!(export.notes[0].contains("all of its 10500 points"), "{:?}", export.notes);
    assert_eq!(export.book.sheets[0].charts[0].series[0].values.range.rows(), 10_500);
}

#[test]
fn a_comment_on_the_whole_workbook_is_told() {
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 1\n"),
        (
            "comments/c1.json",
            r#"{ "version": 1, "status": "open", "anchors": [], "comments": [{ "id": "c-1",
                "author": { "kind": "person", "name": "Sam" }, "body": "Wait for the count",
                "createdAt": "2026-12-22T09:30:00Z" }] }"#,
        ),
    ]);
    let [note] = &export.notes[..] else { panic!("{:?}", export.notes) };
    assert!(note.contains("Sam: Wait for the count"), "{note}");
}

#[test]
fn an_answer_of_claude_s_is_signed_ai_also_from_an_older_file() {
    for name in ["Claude", "AI"] {
        let thread = serde_json::json!({ "version": 1, "status": "open",
            "anchors": [{ "sheet": "a", "from": ["r1", "c1"], "to": ["r1", "c1"], "a1": "A1" }],
            "comments": [{ "id": "c-1", "body": "It is.", "createdAt": "2026-12-22T09:30:00Z",
                "author": { "kind": "claude", "name": name } }] });
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", "# sheet: Plan\nA1 1\n"),
            ("comments/a.json", &thread.to_string()),
        ]);
        let file = std::io::Cursor::new(write_xlsx(&export.book).unwrap());
        let mut package = zip::ZipArchive::new(file).unwrap();
        for part in ["xl/persons/person.xml", "xl/comments1.xml"] {
            let text = std::io::read_to_string(package.by_name(part).unwrap()).unwrap();
            assert!(text.contains("AI") && !text.contains("Claude"), "{part}: {text}");
        }
    }
}

#[test]
fn the_comments_of_a_cell_are_one_thread() {
    let thread = |status: &str, cell: &str, own: &[(&str, &str)]| {
        let own = own.iter().enumerate().map(|(i, (name, body))| {
            serde_json::json!({ "id": format!("c-{i}"), "body": body,
                "author": { "kind": "person", "name": name }, "createdAt": "2026-12-22T09:30:00Z" })
        });
        let (row, col) = (format!("r{}", &cell[1..]), "c1");
        serde_json::json!({ "version": 1, "status": status, "comments": own.collect::<Vec<_>>(),
            "anchors": [{ "sheet": "a", "from": [row, col], "to": [row, col], "a1": cell }] })
        .to_string()
    };
    let long = "x".repeat(40_000);
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 1\nA2 2\n"),
        (
            "comments/a.json",
            &thread("open", "A1", &[("Sam", "Why _x000D_?"), ("Kim", "Because <b>")]),
        ),
        ("comments/b.json", &thread("open", "A1", &[("", "And\r\nthis"), ("Sam", "  ")])),
        ("comments/c.json", &thread("resolved", "A2", &[("Sam", "Done with")])),
        ("comments/d.json", &thread("open", "A2", &[("Sam", &long)])),
    ]);
    assert_eq!(export.notes, ["Plan!A2: a comment is cut to what Excel can hold."]);
    let write =
        || zip::ZipArchive::new(std::io::Cursor::new(write_xlsx(&export.book).unwrap())).unwrap();
    // Two exports are the same, but for the time in the file's properties.
    let parts = || {
        let mut package = write();
        let all = 0..package.len();
        all.map(|i| {
            let mut part = package.by_index(i).unwrap();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut part, &mut data).unwrap();
            (part.name().unwrap().to_string(), data)
        })
        .filter(|(name, _)| name != "docProps/core.xml")
        .collect::<Vec<_>>()
    };
    assert_eq!(parts(), parts());
    let mut package = write();
    let mut part = |name: &str| std::io::read_to_string(package.by_name(name).unwrap()).unwrap();

    let threads = part("xl/threadedComments/threadedComment1.xml");
    let own: Vec<&str> = threads.split("<threadedComment ").skip(1).collect();
    let texts = [
        "<text>Why _x005F_x000D_?</text>",
        "<text>Because &lt;b&gt;</text>",
        "<text>And\nthis</text>",
    ];
    assert!(texts.iter().zip(&own).all(|(text, own)| own.contains(text)), "{:?}", &own[..3]);
    assert!(own.len() == 4 && !threads.contains("Done with"));
    let of = |own: &str, name: &str| {
        let from = own.split_once(&format!(" {name}=\""))?.1;
        Some(from.split('"').next().unwrap().to_string())
    };
    let first = of(own[0], "id").unwrap();
    assert_eq!((of(own[0], "parentId"), of(own[3], "parentId")), (None, None));
    assert!(own[1..3].iter().all(|own| of(own, "parentId").as_ref() == Some(&first)));
    assert_eq!(of(own[0], "dT").as_deref(), Some("2026-12-22T09:30:00.00"));

    let people = part("xl/persons/person.xml");
    assert_eq!(people.matches("<person ").count(), 3);
    assert!(own.iter().all(|own| people.contains(&of(own, "personId").unwrap())));
    assert!(people.contains("displayName=\"Somebody\""));

    // What Excel goes by to show the thread and not the note.
    let notes = part("xl/comments1.xml");
    assert!(notes.contains(&format!("<author>tc={first}</author>")), "{first}");
    assert!(notes.contains(&format!("xr:uid=\"{first}\"")) && notes.contains("Kim: Because"));
    assert!(notes.contains("[Threaded comment]"));
}

#[test]
fn a_dashboards_charts_never_overlap() {
    let tile =
        |id: u32| format!(r#"{{ "id": "t{id}", "width": 12, "type": "chart", "chart": "c{id}" }}"#);
    let tiles = [1, 2, 3].map(tile).join(",");
    let chart = r#"{ "version": 1, "type": "line", "series": [{ "values": "Plan!A1:A2" }] }"#;
    let book = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 1\nA2 2\n"),
        ("sheets/a.json", r#"{ "version": 1, "rows": [{ "range": "17:17", "size": 64 }] }"#),
        ("charts/c1.json", chart),
        ("charts/c2.json", chart),
        ("charts/c3.json", chart),
        ("dashboards/a.json", &format!(r#"{{ "version": 1, "tiles": [{tiles}] }}"#)),
    ])
    .book;
    let mut rows: Vec<_> = book.sheets[0].charts.iter().map(|c| (c.at.row, c.size.1)).collect();
    rows.sort_unstable();
    let top = |row: u32| (row - 1) * 24 + if row > 17 { 40 } else { 0 };
    for pair in rows.windows(2) {
        assert!(top(pair[0].0) + pair[0].1 <= top(pair[1].0), "{rows:?}");
    }
}

#[test]
fn a_dashboards_charts_are_never_in_hidden_cells() {
    let chart = r#"{ "version": 1, "type": "area", "series": [{ "values": "Plan!A1:A2", "highlight": [1] }] }"#;
    let places = |settings: &str| {
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", "# sheet: Plan\nA1 1\nA2 2\n"),
            ("sheets/a.json", &format!(r#"{{ "version": 1, {settings} }}"#)),
            ("charts/c1.json", chart),
            ("charts/c2.json", chart),
            (
                "dashboards/a.json",
                r#"{ "version": 1, "tiles": [{ "id": "a", "type": "chart", "chart": "c1" },
                    { "id": "b", "type": "chart", "chart": "c2" }] }"#,
            ),
        ]);
        write_xlsx(&export.book).unwrap();
        let charts = &export.book.sheets[0].charts;
        let at: Vec<_> = charts.iter().map(|c| (c.at.to_string(), c.size.0)).collect();
        (at, export.notes)
    };
    // Six columns are seen: too few to go beside the cells, or for two charts in a line.
    let (at, notes) = places(r#""columns": [{ "range": "G:XFD", "hidden": true }]"#);
    assert_eq!(at, [("A4".to_string(), 560), ("A21".to_string(), 560)]);
    assert!(notes[0].contains("no dots on its areas"), "{notes:?}");
    let (at, _) = places(r#""columns": [{ "range": "B:F", "hidden": true }]"#);
    assert_eq!(at[0].0, "G1");
    let hidden = r#""columns": [{ "range": "G:XFD", "hidden": true }], "rows": [{ "range": "9:1048576", "hidden": true }]"#;
    let (at, notes) = places(hidden);
    assert!(at.is_empty() && notes.len() == 2, "{at:?} {notes:?}");
    assert!(notes[0].contains("leave no room"), "{notes:?}");
}

#[test]
fn names_checks_and_errors_stay_what_they_are() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }],
                "names": [{ "name": "Bikes", "ref": "Stations[Bikes]" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 \"Name\"\nB1 \"Bikes\"\nA2 \"Quay\"\nB2 8\nC1 =SUM(Bikes)\n\
             D1 \"Balance\"  @check\nD2 =1=2  @check\nD3 =1=1  @check\n",
        ),
        (
            "tables/stations.json",
            r#"{ "version": 1, "name": "Stations", "ref": "Plan!A1:B2", "columns": ["Name", "Bikes"] }"#,
        ),
    ]);
    assert_eq!(export.book.names[0].refers_to, "=Stations[Bikes]");
    let plan = &export.book.sheets[0];
    let style = |at: &str| &plan.cells[&at.parse().unwrap()].style;
    assert_eq!(style("D1"), style("D3"));
    assert_ne!(style("D2"), style("D3"));
    assert!(export.notes[0].contains("cells that check the workbook keep the color"));
    assert_eq!(plan.cells[&"C1".parse().unwrap()].value, CellValue::Number(8.0));
    write_xlsx(&export.book).unwrap();
}

#[test]
fn the_axis_and_labels_of_stacks_follow_the_page() {
    let two = r#""series": [{ "values": "Plan!A1:A2", "axis": "secondary", "labels": true }, { "values": "Plan!B1:B2" }]"#;
    let bar = charted(&format!(r#""type": "bar", {two}"#)).book;
    assert!(bar.sheets[0].charts[0].value_axis.format.is_some());
    let share = charted(&format!(r#""type": "bar-stacked-100", {two}"#));
    assert!(share.book.sheets[0].charts[0].series.iter().all(|one| !one.labels));
    assert!(share.notes[0].contains("has no labels"), "{:?}", share.notes);
}

#[test]
fn a_chart_that_would_mislead_is_left_out_or_told() {
    let tell = |kind: &str, cells: &str| {
        let series = r#"{ "values": "Plan!A1:A3" }"#;
        let chart = format!(
            r#"{{ "version": 1, "place": {{ "sheet": "a", "cell": "D1", "width": 400, "height": 300 }},
                "type": "{kind}", "series": [{series}] }}"#
        );
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", &format!("# sheet: Plan\n{cells}")),
            ("charts/c.json", &chart),
            ("charts/d.json", &chart),
        ]);
        let file = write_xlsx(&export.book).unwrap();
        let parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let drawn =
            parts.file_names().flatten().filter(|name| name.starts_with("xl/charts/chart")).count();
        (drawn, export.notes.join("\n"))
    };
    // Two charts in one place are both there.
    assert_eq!(tell("pie", "A1 3\nA2 4\nA3 7\n"), (2, String::new()));
    for cells in ["A1 3\nA2 =1/0\nA3 7\n", "A1 3\nA2 -4\nA3 7\n"] {
        let (drawn, told) = tell("pie", cells);
        assert!(drawn == 0 && told.contains("The chart c is left out"), "{told}");
    }
    let (drawn, told) = tell("line", "A1 3\nA2 =IF(1=1,\"\",\"\")\nA3 7\n");
    assert!(drawn == 2 && told.contains("as zero"), "{told}");
    let (drawn, told) = tell("line", "A1 3\nA2 =NA()\nA3 7\n");
    assert!(drawn == 2 && told.contains("hold an error (1)"), "{told}");
    let (drawn, told) = tell("column-stacked", "A1 3\nA2 =1/0\nA3 7\n");
    assert!(drawn == 2 && told.contains("without that part"), "{told}");
}

#[test]
fn a_sheet_called_history_is_read_by_its_new_name() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }],
                "names": [{ "name": "Past", "ref": "History!A1" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 =History!A1+'history'!A2*Past&\"History!A1\"\nB1 \"Name\"\nC1 \"Rank\"\n\
             B2 \"Quay\"\nC2 =SEQUENCE(2)\nB3 \"Hill\"\n",
        ),
        (
            "sheets/a.json",
            r#"{ "version": 1, "merges": ["A5:J5"], "validation": [
                { "range": "A1", "type": "formula", "formula": "=History!A1>1" }],
                "conditional": [{ "range": "A1", "rule": "formula", "formula": "=History!$A$1>1",
                    "style": "light" }] }"#,
        ),
        ("styles.json", r#"{ "version": 1, "styles": { "light": { "bold": false } } }"#),
        ("sheets/b.cells", "# sheet: History\nA1 3\nA2 4\n"),
        (
            "tables/ranks.json",
            r#"{ "version": 1, "name": "Ranks", "ref": "Plan!B1:C3", "columns": ["Name", "Rank"] }"#,
        ),
        (
            "charts/c.json",
            r#"{ "version": 1, "type": "line", "series": [{ "values": "History!A1:A2" }] }"#,
        ),
        (
            "dashboards/a.json",
            r#"{ "version": 1, "tiles": [{ "id": "a", "type": "chart", "chart": "c" }] }"#,
        ),
    ]);
    let told = export.notes.join("\n");
    let [plan, history] = &export.book.sheets[..] else { panic!() };
    assert_eq!(history.name, "History 2");
    let cell = |at: &str| &plan.cells[&at.parse().unwrap()];
    let formula = "='History 2'!A1+'History 2'!A2*Past&\"History!A1\"";
    assert_eq!(cell("A1").formula.as_deref(), Some(formula), "{told}");
    assert_eq!(export.book.names[0].refers_to, "='History 2'!$A$1");
    assert_eq!((plan.validation.len(), plan.conditional.len()), (1, 1), "{told}");
    // A formula cannot fill the cells of a table, and a merge is as wide as it is.
    assert!(cell("C2").formula.is_none() && told.contains("fills cells of a table"), "{told}");
    assert_eq!(cell("C3").value, CellValue::Number(2.0));
    assert!(plan.charts[0].at.col > 10 && told.contains("does not turn off bold"), "{told}");
    write_xlsx(&export.book).unwrap();
}

#[test]
fn columns_grow_from_zero_and_scattered_points_stay_where_they_are() {
    let ends = |kind: &str, cells: &str| {
        let chart = format!(
            r#"{{ "version": 1, "place": {{ "sheet": "a", "cell": "D1", "width": 400, "height": 300 }},
                "type": "{kind}", "series": [{{ "values": "Plan!A1:A3", "x": "Plan!B1:B3" }}] }}"#
        );
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", &format!("# sheet: Plan\n{cells}")),
            ("charts/c.json", &chart),
        ]);
        write_xlsx(&export.book).unwrap();
        let axis = export.book.sheets[0].charts.first().map(|c| c.value_axis.clone());
        (axis.map(|axis| (axis.min, axis.max)), export.notes.join("\n"))
    };
    let close = "A1 95\nA2 97\nA3 99\nB1 1\nB2 2\nB3 3\n";
    assert_eq!(ends("column", close).0, Some((Some(0.0), None)));
    assert_eq!(ends("line", close).0, Some((None, None)));
    assert_eq!(ends("scatter", close).0, Some((None, None)));
    assert_eq!(ends("bar", "A1 -95\nA2 -97\nA3 -99\n").0, Some((None, Some(0.0))));
    assert_eq!(ends("column", "A1 5\nA2 97\nA3 99\n").0, Some((None, None)));
    let (axis, told) = ends("scatter", "A1 95\nA2 97\nA3 99\nB1 1\nB2 \"n/a\"\nB3 3\n");
    assert!(axis.is_none() && told.contains("no number along the bottom"), "{told}");
}

#[test]
fn a_formula_that_grows_too_long_keeps_its_value() {
    // Two that grow past the limit: one deeper than what is read here, and one that is only long.
    let deep = "+History!A1".repeat(720);
    let part = format!("SUM({})", vec!["History!A1"; 180].join(","));
    let wide = vec![part; 4].join("+");
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
        ),
        ("sheets/a.cells", &format!("# sheet: Plan\nA1 ={}\nA2 ={wide}\n", &deep[1..])),
        ("sheets/b.cells", "# sheet: History\nA1 3\n"),
    ]);
    let plan = &export.book.sheets[0];
    assert!(plan.cells.values().all(|cell| cell.formula.is_none()));
    assert_eq!(plan.cells[&"A2".parse().unwrap()].value, CellValue::Number(2160.0));
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_table_excel_cannot_hold_is_left_out() {
    let told = |table: &str| {
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            (
                "sheets/a.cells",
                "# sheet: Plan\nA1 \"Name\"\nB1 2027\nC1 \"Bikes\"\nA2 \"Quay\"\nB2 8\nC2 9\nD2 =SUM(One[Bikes])\n",
            ),
            ("tables/a.json", &format!(r#"{{ "version": 1, "name": "One", {table} }}"#)),
            (
                "tables/b.json",
                r#"{ "version": 1, "name": "one", "ref": "Plan!A1:A2", "columns": ["Name"] }"#,
            ),
        ]);
        write_xlsx(&export.book).unwrap();
        export.notes.join("\n")
    };
    assert!(
        told(r#""ref": "Plan!C1:C2", "columns": ["Bikes"]"#).contains("another table has its name")
    );
    for (table, why) in [
        (r#""ref": "Plan!B1:C2", "columns": ["2027", "Bikes"]"#, "header cell B1"),
        (r#""ref": "Plan!A1:C2", "columns": ["Name", "Bikes"]"#, "one column for each"),
        (r#""ref": "Plan!C1:C1", "columns": ["Bikes"]"#, "no row under"),
    ] {
        let told = told(table);
        assert!(told.contains(why) && told.contains("Plan!D2"), "{told}");
    }
}

#[test]
fn a_range_that_names_its_sheet_twice_follows_the_new_name() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 =SUM('History'!A1:'History'!B5)\nA3 =SUM(History!A1:B5)\n",
        ),
        ("sheets/b.cells", "# sheet: History\nA1 3\n"),
    ]);
    let formula =
        |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].formula.clone().unwrap();
    assert_eq!(formula("A1"), "=SUM('History 2'!A1:'History 2'!B5)");
    assert_eq!(formula("A3"), "=SUM('History 2'!A1:B5)");
}

#[test]
fn no_value_is_lost_where_two_arrays_meet() {
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nB1 =LET(x,5,x*2)\nA2 =SEQUENCE(1,3)\nF1 =SEQUENCE(2)\n"),
    ]);
    let plan = &export.book.sheets[0];
    let cell = |at: &str| &plan.cells[&at.parse().unwrap()];
    for (at, n) in [("B1", 10.0), ("A2", 1.0), ("B2", 2.0), ("C2", 3.0), ("F2", 2.0)] {
        assert_eq!(cell(at).value, CellValue::Number(n), "{at}");
    }
    assert!(cell("A2").formula.is_none() && cell("F1").formula.is_some());
    assert!(export.notes[0].contains("not clear which formula fills B2, C2"), "{:?}", export.notes);
    write_xlsx(&export.book).unwrap();
}

#[test]
fn arrays_side_by_side_never_take_a_cell_with_its_own_formula() {
    let one = |cells: &str| {
        with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", &format!("# sheet: Plan\n{cells}")),
        ])
    };
    let export = one("B1 =SEQUENCE(1,3)\nA2 =SEQUENCE(1,3)\nD2 =1+41\n");
    let cell = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].clone();
    assert_eq!(cell("D2").formula.as_deref(), Some("=1+41"));
    assert_eq!(cell("C2").value, CellValue::Number(3.0));
    assert!(export.notes[0].contains("not clear which formula"), "{:?}", export.notes);

    // Formulas beside one another fill their own cells.
    let export = one("A1 3\nA2 1\nD1 =SORT(A1:A2)\nE1 =SEQUENCE(2)\n");
    let cell = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].clone();
    let range = |at: &str| cell(at).array.unwrap().range.to_string();
    assert_eq!((range("D1"), range("E1")), ("D1:D2".into(), "E1:E2".into()));
    assert!(export.notes.is_empty(), "{:?}", export.notes);

    // Where the end of one meets the end of another, neither is sure.
    let export = one("C1 =SEQUENCE(2)\nA3 =SEQUENCE(1,3)\n");
    assert!(export.book.sheets[0].cells.values().all(|cell| cell.formula.is_none()));
    assert!(!export.notes.is_empty());

    let export = one("A1 =HSTACK(1,2)\nA3 =VSTACK(1,2)\nC1 =SEQUENCE(9)\nD5 =SEQUENCE(9)\n");
    let cell = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].clone();
    let range = |at: &str| cell(at).array.unwrap().range.to_string();
    let ranges = ["A1", "A3", "C1", "D5"].map(range);
    assert_eq!(ranges, ["A1:B1", "A3:A4", "C1:C9", "D5:D13"], "{:?}", export.notes);

    // One value over a block takes none of its cells.
    let export = one("B1 =LET(x,5,x*2)\nA2 =SEQUENCE(3,2)\n");
    let cell = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].clone();
    assert!(cell("B1").array.is_none() && cell("A2").array.is_none());
    assert_eq!(cell("B4").value, CellValue::Number(6.0));
    assert!(export.notes[0].contains("the values of"), "{:?}", export.notes);

    // An array to the right of cells nobody claims cannot have filled them.
    let export = one("B1 =LET(x,5,x*2)\nA2 =SEQUENCE(1,3)\nD2 =SEQUENCE(1,2)\n");
    let cell = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].clone();
    assert_eq!(cell("D2").formula.as_deref(), Some("=SEQUENCE(1,2)"), "{:?}", export.notes);
    assert_eq!(cell("C2").value, CellValue::Number(3.0));
    write_xlsx(&export.book).unwrap();
}

#[test]
fn columns_on_two_axes_all_show_and_categories_have_no_ends() {
    let chart = r#"{ "version": 1, "place": { "sheet": "a", "cell": "E1", "width": 400, "height": 300 },
        "type": "column", "axes": { "category": { "min": 0, "max": 10 } }, "categories": "Plan!A1:A2",
        "series": [{ "values": "Plan!B1:B2" }, { "values": "Plan!C1:C2", "axis": "secondary" }] }"#;
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 2027-01-01\nB1 1000\nC1 5\nA2 2027-01-05\nB2 2000\nC2 6\n",
        ),
        ("charts/c.json", chart),
    ]);
    let told = export.notes.join("\n");
    assert!(told.contains("in front of the others"), "{told}");
    let across = &export.book.sheets[0].charts[0].category_axis;
    assert_eq!((across.min, across.max), (None, None));
    let file = write_xlsx(&export.book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/charts/chart1.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    let gaps: Vec<f64> = xml
        .split("<c:gapWidth val=\"")
        .skip(1)
        .map(|after| after.split('"').next().unwrap().parse().unwrap())
        .collect();
    let [first, second] = gaps[..] else { panic!("{gaps:?}") };
    assert_eq!(1.0 + second / 100.0, 2.0 * (1.0 + first / 100.0));
}

#[test]
fn names_and_codes_excel_refuses_are_left_out() {
    let long = "x".repeat(300);
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }],
                "names": [{ "name": "Print_Titles", "ref": "Plan!A1", "sheet": "a" }] }"#,
        ),
        ("styles.json", &format!(r#"{{ "version": 1, "formats": {{ "wide": "0\"{long}\"" }} }}"#)),
        ("sheets/a.cells", &format!("# sheet: Plan\nA1 \"{long}\"\nA2 1  fmt:wide\nA3 2\n")),
        (
            "tables/t.json",
            &format!(
                r#"{{ "version": 1, "name": "Tab", "ref": "Plan!A1:A3",
                    "columns": ["{long}"] }}"#
            ),
        ),
    ]);
    let told = export.notes.join("\n");
    for said in ["The name Print_Titles is left out", "number format wide", "too long for Excel"] {
        assert!(told.contains(said), "{said}: {told}");
    }
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_typed_total_is_told_where_something_asks_for_formulas() {
    let told_with = |names: &str, more: &str| {
        let cells =
            format!("# sheet: Plan\nA1 \"Tins\"\nA2 5\nA3 7\nA4 12\nC1 =SUM(Tea[Tins])\n{more}");
        let book = format!(
            r#"{{ "version": 1, "name": "Tea", "names": [{names}], "sheets": [{{ "id": "a" }}] }}"#
        );
        let export = with(&[
            ("workbook.json", &book),
            ("sheets/a.cells", &cells),
            (
                "tables/t.json",
                r#"{ "version": 1, "name": "Tea", "ref": "Plan!A1:A4", "columns": ["Tins"], "totals": true }"#,
            ),
        ]);
        export.notes.iter().any(|note| note.contains("Plan!A4"))
    };
    assert!(told_with("", "C2 =ISFORMULA(A4)\n"));
    assert!(told_with(r#"{ "name": "IsCalc", "ref": "=ISFORMULA(Plan!$A$4)" }"#, ""));
    assert!(!told_with("", ""));
}

#[test]
fn a_pivot_keeps_its_rows_and_what_is_beside_it() {
    let export = folder::live(&files(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 \"Kind\"\nB1 \"Tins\"\nA2 \"Green\"\nB2 5\nA3 \"Black\"\nB3 7\n\
             D1 =SEQUENCE(1)\nF1 =SUM(D2:E9)\n",
        ),
        (
            "tables/t.json",
            r#"{ "version": 1, "name": "Tea", "ref": "Plan!A1:B3", "columns": ["Kind", "Tins"] }"#,
        ),
        (
            "pivots/p.json",
            r#"{ "version": 1, "name": "ByKind", "source": "Tea", "at": "Plan!D2",
                "rows": [{ "column": "Kind" }], "values": [{ "column": "Tins", "as": "sum" }] }"#,
        ),
        (
            "pivots/q.json",
            r#"{ "version": 1, "name": "Lost", "source": "Gone", "at": "Plan!H1",
                "rows": [{ "column": "Kind" }], "values": [{ "column": "Tins", "as": "sum" }] }"#,
        ),
    ]));
    let plan = &export.book.sheets[0];
    let cell = |at: &str| &plan.cells[&at.parse().unwrap()];
    assert_eq!(cell("F1").value, CellValue::Number(12.0));
    assert!(cell("D1").formula.is_some() && cell("F1").formula.is_some());
    assert_eq!(cell("E4").value, CellValue::Number(5.0));
    let tables: Vec<_> = plan.tables.iter().map(|table| &table.name[..]).collect();
    assert_eq!(tables, ["ByKind", "Tea"]);
    assert_eq!(cell("E4").formula.as_deref(), Some("=SUMIFS(Tea[Tins],Tea[Kind],$D4)"));
    let [_, lost, kept] = &export.notes[..] else { panic!("{:?}", export.notes) };
    assert!(kept.contains("ByKind at Plan!D2:E4 is a table of formulas"), "{kept}");
    assert!(lost.contains("Lost at Plan!H1 shows an error, because there is no table"), "{lost}");
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_chart_on_two_axes_keeps_lines_and_uneven_dates_with_its_columns() {
    let chart = r#"{ "version": 1, "place": { "sheet": "a", "cell": "F1", "width": 400, "height": 300 },
        "type": "combo", "categories": "Plan!A2:A4", "series": [
            { "values": "Plan!B2:B4", "name": { "ref": "Plan!B1:C1" } },
            { "values": "Plan!C2:C4", "axis": "secondary" },
            { "values": "Plan!D2:D4", "axis": "secondary", "as": "line" },
            { "values": "Plan!E2:E4", "axis": "secondary", "as": "line" }] }"#;
    let chart = chart.replace("Plan!B1:C1", "Plan!B1:C2");
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }],
                "names": [{ "name": "Bare", "ref": "=$B$2*2" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nB1 \"Tins\"\nA2 2026-01-01\nB2 1\nC2 5\nD2 1\nE2 2\nA3 2026-01-02\nB3 2\nC3 6\n\
             D3 1\nE3 2\nA4 2026-12-01\nB4 3\nC4 7\nD4 1\nE4 2\n",
        ),
        ("charts/c.json", &chart),
    ]);
    let told = export.notes.join("\n");
    assert!(told.contains("The name Bare is left out, because it reads cells"), "{told}");
    let file = write_xlsx(&export.book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/charts/chart1.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    assert!(xml.contains("<c:gapWidth val=\"60\"/>") && xml.contains("<c:gapWidth val=\"220\"/>"));
    assert!(!xml.contains("<c:auto val=\"1\"/>"), "{xml}");
}

#[test]
fn a_chart_that_waits_for_its_numbers_keeps_its_ranges() {
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "E1", "width": 400, "height": 300 }"#;
    let empty =
        format!(r#"{{ {place}, "type": "column", "series": [{{ "values": "Plan!B1:B3" }}] }}"#);
    let ring = format!(
        r#"{{ {place}, "type": "doughnut", "series": [{{ "values": "Plan!A2:A3", "labels": true }}] }}"#
    );
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 =HYPERLINK(\"#History!A1\",\"go\")\nA2 1\nA3 2\n\
             A4 =HYPERLINK(\"https://tea.example\",\"see\")\n",
        ),
        ("sheets/b.cells", "# sheet: History\nA1 3\n"),
        ("charts/empty.json", &empty),
        ("charts/ring.json", &ring),
    ]);
    let plan = &export.book.sheets[0];
    let chart = &plan.charts[0];
    assert_eq!((chart.series[0].values.range.rows(), chart.value_axis.min), (3, None));
    let has_formula = |at: &str| plan.cells[&at.parse().unwrap()].formula.is_some();
    assert!(!has_formula("A1") && has_formula("A4"), "{:?}", export.notes);
    let file = write_xlsx(&export.book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/charts/chart2.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    let labels = xml.split("<c:dLbls>").nth(1).unwrap();
    assert!(labels.matches("<c:dLbl>").count() == 2 && labels.contains("FFFFFF"), "{xml}");
}

#[test]
fn dots_without_x_are_numbered_and_a_text_among_them_is_told() {
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "E1", "width": 400, "height": 300 }"#;
    let dots = |x: &str| {
        format!(
            r#"{{ {place}, "type": "scatter", "series": [{{ "values": "Plan!B1:B3" {x} }},
                {{ "values": "Plan!B1:B3", "x": "Plan!C1:C3" }}] }}"#
        )
    };
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 100\nB1 4\nC1 1\nA2 \"none\"\nC2 2\nA3 250\nB3 5\nC3 3\n",
        ),
        ("charts/bare.json", &dots("")),
        ("charts/text.json", &dots(r#", "x": "Plan!A1:A3""#)),
    ]);
    let [note] = &export.notes[..] else { panic!("{:?}", export.notes) };
    assert!(note.contains("The chart text is left out"), "{note}");
    let file = write_xlsx(&export.book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/charts/chart1.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    assert_eq!((xml.matches("<c:xVal>").count(), xml.matches("<c:yVal>").count()), (1, 2));
}

#[test]
fn everything_left_out_is_told() {
    let comment = r#"{ "version": 1, "status": "open", "anchors": [
        { "sheet": "gone", "from": ["r1", "c1"], "to": ["r1", "c1"], "a1": "A1" },
        { "sheet": "a", "from": ["r1", "c1"], "to": ["r1", "c1"], "a1": "A1" },
        { "sheet": "a", "from": ["r2", "c1"], "to": ["r2", "c1"], "a1": "A2" }],
        "comments": [{ "id": "c-1", "author": { "kind": "person", "name": "Sam" },
            "body": "Both of these", "createdAt": "2026-12-22T09:30:00Z" }] }"#;
    let chart = r#"{ "version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 },
        "type": "column-stacked-100", "axes": { "value": { "max": 0 } },
        "series": [{ "values": "Plan!A1:A2" }, { "values": "Plan!B1:B2" }] }"#;
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 -5\nB1 -6\nA2 -2\nB2 -3\nC1 \"Region\"\n"),
        (
            "sheets/a.json",
            r#"{ "version": 1, "validation": [{ "range": "A1", "type": "future" },
                    { "range": "D9", "type": "list", "source": "Plan!A1:B2" }],
                "conditional": [{ "range": "A1", "rule": "future" },
                    { "range": "A1:A2", "rule": "cell", "op": "less", "value": 0, "style": "big" }] }"#,
        ),
        ("styles.json", r#"{ "version": 1, "styles": { "big": { "size": 16 } } }"#),
        ("comments/c1.json", comment),
        ("charts/c.json", chart),
        (
            "dashboards/a.json",
            r#"{ "version": 1, "filters": [
                    { "cell": "C1", "control": "choice", "label": "Region" },
                    { "cell": "C1", "control": "choice", "label": "Pick a harbour" }],
                "tiles": [{ "id": "t", "type": "kpi", "value": "A1", "title": "Money",
                    "compare": { "to": "A2", "label": "last year" } }] }"#,
        ),
    ]);
    let told = export.notes.join("\n");
    for part in [
        "(2)",
        "Plan!D9 accepts is not checked",
        "size of the text",
        ": Pick a harbour / Money / last year",
    ] {
        assert!(told.contains(part), "{part} is not in:\n{told}");
    }
    let plan = &export.book.sheets[0];
    let noted = |at: &str| plan.cells[&at.parse().unwrap()].comments.len() == 1;
    assert!(noted("A1") && noted("A2") && !told.contains("no cell is not"), "{told}");
    assert_eq!(plan.charts[0].value_axis.max, Some(0.0));
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_comment_on_a_deleted_row_and_a_colour_nobody_has_are_told() {
    let anchor = |row: &str, more: &str| {
        format!(
            r#"{{ "version": 1, "status": "open", "anchors": [{{ "sheet": "a", "from": ["{row}", "c1"],
                "to": ["{row}", "c1"], "a1": "A2" {more} }}], "comments": [{{ "id": "c-1",
                "author": {{ "kind": "person", "name": "Sam" }}, "body": "On {row}",
                "createdAt": "2026-12-22T09:30:00Z" }}] }}"#
        )
    };
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\n# rows: r1 r3..r5 next=r6\nA1 1\nA2 2  style:odd\nA3 =A1+A2\n",
        ),
        ("styles.json", r#"{ "version": 1, "styles": { "odd": { "fill": "nothing-like-it" } } }"#),
        ("comments/c1.json", &anchor("r2", "")),
        ("comments/c2.json", &anchor("r3", "")),
        ("comments/c3.json", &anchor("r2", r#", "formula": "=A1+A2""#)),
        ("comments/c4.json", &anchor("r9", "")),
    ]);
    let plan = &export.book.sheets[0];
    let cell = |at: &str| &plan.cells[&at.parse().unwrap()];
    let told = export.notes.join("\n");
    assert_eq!(cell("A2").comments[0].text, "On r3", "{told}");
    assert_eq!(cell("A3").comments[0].text, "On r2", "{told}");
    assert_eq!(cell("A8").comments[0].text, "On r9", "{told}");
    assert_eq!(cell("A2").style.fill, None);
    assert!(told.contains("no cell is not in the file") && told.contains("style odd"), "{told}");
}

#[test]
fn text_stays_readable_on_a_fill_of_its_own() {
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 1  style:dark\nA2 2  style:light\nA3 3  style:own\n"),
        (
            "styles.json",
            r##"{ "version": 1, "styles": { "dark": { "fill": "#2456a6" }, "light": { "fill": "#f5e6b3" },
                "own": { "fill": "#2456a6", "color": "#101010" } } }"##,
        ),
    ]);
    let color = |at: &str| export.book.sheets[0].cells[&at.parse().unwrap()].style.color.unwrap();
    assert!(color("A1") > 0xf00000 && color("A2") < 0x404040, "{:x}", color("A1"));
    assert_eq!(color("A3"), 0x101010);
}

#[test]
fn text_stays_readable_where_a_rule_changes_the_fill() {
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 1  style:dark\nA2 \"x\"  style:dark\nB1 1  style:dark\nC1 1\n",
        ),
        (
            "sheets/a.json",
            r##"{ "version": 1, "conditional": [
                { "range": "A1:A2", "rule": "colorScale",
                  "stops": [{ "at": "min", "color": "#ffffff" }, { "at": "max", "color": "#f5e6b3" }] },
                { "range": "B1:B2", "rule": "cell", "op": "greater", "value": 0, "style": "light" },
                { "range": "C1:C2", "rule": "cell", "op": "greater", "value": 0, "style": "light" }
            ] }"##,
        ),
        (
            "styles.json",
            r##"{ "version": 1, "styles": { "dark": { "fill": "#2456a6" }, "light": { "fill": "#f5e6b3" } } }"##,
        ),
    ]);
    let sheet = &export.book.sheets[0];
    let color = |at: &str| sheet.cells[&at.parse().unwrap()].style.color.unwrap();
    // The scale is for numbers, so the word keeps its dark fill.
    assert!(color("A1") < 0x404040 && color("A2") > 0xf00000, "{:x}", color("A1"));
    let rule = |at: usize| match &sheet.conditional[at].rule {
        ConditionalRule::Cell(_, style) => style.color,
        other => panic!("{other:?}"),
    };
    assert!(color("B1") > 0xf00000 && rule(1).is_some_and(|ink| ink < 0x404040));
    assert_eq!(rule(2), None);
}

#[test]
fn columns_beside_an_area_keep_their_whole_width() {
    for axis in ["primary", "secondary"] {
        let chart = format!(
            r#"{{ "version": 1, "place": {{ "sheet": "a", "cell": "E1", "width": 400, "height": 300 }},
                "type": "combo", "series": [{{ "values": "Plan!A1:A2", "as": "area" }},
                    {{ "values": "Plan!B1:B2", "axis": "{axis}" }}] }}"#
        );
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", "# sheet: Plan\nA1 1\nB1 3\nA2 2\nB2 4\n"),
            ("charts/c.json", &chart),
        ]);
        let file = write_xlsx(&export.book).unwrap();
        let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let part = parts.by_name("xl/charts/chart1.xml").unwrap();
        let xml = std::io::read_to_string(part).unwrap();
        assert!(xml.contains("<c:areaChart>") && xml.contains("<c:barChart>"), "{xml}");
        assert!(!xml.contains("midCat"), "{axis}: {xml}");
        assert!(export.notes.is_empty(), "{:?}", export.notes);
        let lined = chart.replace("\"area\"", "\"line\"");
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", "# sheet: Plan\nA1 1\nB1 3\nA2 2\nB2 4\n"),
            ("charts/c.json", &lined),
        ]);
        assert_eq!(export.notes.len(), usize::from(axis == "secondary"), "{:?}", export.notes);
    }
}

#[test]
fn what_reads_all_of_an_array_goes_with_it() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }],
                "names": [{ "name": "Kinds", "ref": "=Plan!$A$5#" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nB4 =LET(x,5,x*2)\nA5 =SEQUENCE(1,3)\nE1 =SUM(A5#)\nE2 =SUM(F1#)\nF1 =SEQUENCE(2)\n",
        ),
        ("sheets/b.cells", "# sheet: More\nA1 =SUM(Plan!A5#)\nC1 =SUM(Kinds)\nE1 =1+1\n"),
    ]);
    let left: Vec<String> = export
        .book
        .sheets
        .iter()
        .flat_map(|sheet| sheet.cells.iter())
        .filter(|(_, cell)| cell.formula.is_some())
        .map(|(at, _)| at.to_string())
        .collect();
    assert_eq!(left, ["F1", "E2", "E1"], "{:?}", export.notes);
    assert_eq!(export.book.sheets[0].cells[&"E1".parse().unwrap()].value, CellValue::Number(6.0));
    assert!(export.book.names.is_empty(), "{:?}", export.notes);
    write_xlsx(&export.book).unwrap();
}

#[test]
fn dates_with_a_blank_and_stacks_follow_the_page() {
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "E1", "width": 400, "height": 300 }"#;
    let gap = format!(
        r#"{{ {place}, "type": "line", "categories": "Plan!A1:A3", "series": [{{ "values": "Plan!B1:B3" }}] }}"#
    );
    let dots = format!(
        r#"{{ {place}, "type": "scatter", "series": [{{ "values": "Plan!B1:B3", "x": "Plan!C1:C3" }}] }}"#
    );
    let counted = format!(
        r#"{{ {place}, "type": "scatter", "series": [{{ "values": "Plan!B1:B3" }},
            {{ "values": "Plan!B1:B3", "x": "Plan!C1:C3" }}] }}"#
    );
    let stack = format!(
        r#"{{ {place}, "type": "area-stacked", "categories": "Plan!C1:C3",
            "series": [{{ "values": "Plan!B1:B3", "axis": "secondary" }}] }}"#
    );
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 2026-01-01\nB1 1\nC1 2026-01-01\nB2 2\nC2 2026-01-02\n\
             A3 2026-12-01\nB3 3\nC3 2026-12-01\n",
        ),
        ("charts/a.json", &gap),
        ("charts/b.json", &stack),
        ("charts/c.json", &dots),
        ("charts/d.json", &counted),
    ]);
    let by_date = |at: usize| export.book.sheets[0].charts[at].category_axis.by_date;
    assert_eq!((by_date(0), by_date(1)), (Some(false), Some(true)), "{:?}", export.notes);
    let format = |at: usize| export.book.sheets[0].charts[at].category_axis.format.as_deref();
    assert_eq!((format(0), format(2)), (Some("yyyy-mm-dd"), Some("yyyy-mm-dd")));
    // The points of its first series are counted, and the page shows no dates either.
    assert_eq!(format(3), None);
    assert!(export.notes.is_empty(), "{:?}", export.notes);
}

#[test]
fn a_chart_never_reaches_past_the_end_of_the_sheet() {
    let chart = |cell: &str| {
        format!(
            r#"{{ "version": 1, "place": {{ "sheet": "a", "cell": "{cell}", "width": 400, "height": 300 }},
                "type": "line", "series": [{{ "values": "Plan!A1:A2" }}] }}"#
        )
    };
    let export = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 1\nA2 2\n"),
        ("sheets/a.json", r#"{ "version": 1, "columns": [{ "range": "F:XFD", "hidden": true }] }"#),
        ("charts/b.json", &chart("B2")),
        ("charts/d.json", &chart("D2")),
        ("charts/f.json", &chart("F2")),
    ]);
    let widths: Vec<_> = export.book.sheets[0].charts.iter().map(|chart| chart.size.0).collect();
    assert_eq!((widths.len(), widths[1]), (2, 2 * 96 - 2), "{:?}", export.notes);
    let told = export.notes.join("\n");
    assert!(told.contains("chart d is smaller") && told.contains("chart f is not on"), "{told}");
    let file = write_xlsx(&export.book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/drawings/drawing1.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    for col in xml.split("<xdr:col>").skip(1) {
        assert!(col.split('<').next().unwrap().parse::<u32>().unwrap() < 16_384, "{xml}");
    }
}

#[test]
fn stacks_with_gaps_and_hidden_axes_follow_the_page() {
    let chart = r#""type": "column-stacked", "axes": { "value": { "title": "Unseen", "hidden": true } },
        "series": [{ "values": "Plan!A1:A3" }, { "values": "Plan!B1:B3" }]"#;
    let place =
        r#""version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 }"#;
    let book = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA2 100\nA3 100\nB1 100\nB2 5\nB3 5\n"),
        ("charts/c.json", &format!("{{ {place}, {chart} }}")),
    ])
    .book;
    assert_eq!(book.sheets[0].charts[0].value_axis.min, Some(0.0));
    let file = write_xlsx(&book).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let part = parts.by_name("xl/charts/chart1.xml").unwrap();
    let xml = std::io::read_to_string(part).unwrap();
    assert!(!xml.contains("Unseen"), "{xml}");
}

#[test]
fn the_ends_of_an_axis_leave_room_for_the_values() {
    let ends = |chart: &str, cells: &str| {
        let place =
            r#""version": 1, "place": { "sheet": "a", "cell": "D1", "width": 400, "height": 300 }"#;
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            ("sheets/a.cells", &format!("# sheet: Plan\n{cells}")),
            ("charts/c.json", &format!("{{ {place}, {chart} }}")),
        ]);
        let axis = &export.book.sheets[0].charts[0].value_axis;
        (axis.min, axis.max)
    };
    let two = r#""series": [{ "values": "Plan!A1:A2" }, { "values": "Plan!B1:B2" }]"#;
    let mixed = "A1 100\nA2 101\nB1 -5\nB2 -5\n";
    assert_eq!(ends(&format!(r#""type": "column-stacked", {two}"#), mixed), (None, None));
    assert_eq!(ends(&format!(r#""type": "area-stacked", {two}"#), mixed), (Some(0.0), None));
    let line = |end: &str| {
        let line = r#""type": "line", "series": [{ "values": "Plan!A1:A2" }]"#;
        ends(&format!(r#"{line}, "axes": {{ "value": {{ {end} }} }}"#), mixed)
    };
    assert_eq!(line(r#""min": 1000"#), (None, None));
    assert_eq!(line(r#""max": 90"#), (None, None));
    assert_eq!(line(r#""min": 50"#), (Some(50.0), None));
}

#[test]
fn a_text_that_names_a_sheet_keeps_only_its_value() {
    let files = |sheet: &str| {
        with(&[
            (
                "workbook.json",
                r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
            ),
            ("sheets/a.cells", &format!("# sheet: Plan\nA1 =INDIRECT(\"{sheet}!A1\")\n")),
            ("sheets/b.cells", &format!("# sheet: {sheet}\nA1 3\n")),
        ])
    };
    let is_live =
        |export: Export| export.book.sheets[0].cells[&"A1".parse().unwrap()].formula.is_some();
    assert!(is_live(files("Past")) && !is_live(files("History")));
}

#[test]
fn columns_coloured_by_their_sign_follow_the_numbers_in_excel() {
    let written = |chart: &str| {
        let bytes = write_xlsx(&charted(chart).book).unwrap();
        let mut parts = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        std::io::read_to_string(parts.by_name("xl/charts/chart1.xml").unwrap()).unwrap()
    };
    let one = r#""series": [{ "values": "Plan!A1:A2", "good": "up", "labels": true }]"#;
    let xml = written(&format!(r#""type": "column", {one}"#));
    assert!(xml.contains(r#"<c:invertIfNegative val="1"/>"#) && !xml.contains("<c:dPt>"), "{xml}");
    assert!(xml.contains("invertSolidFillFmt"), "{xml}");
    assert!(xml.contains(r#"formatCode="+$#,##0;-$#,##0;$#,##0""#), "{xml}");
    // Only the points that step back have a colour that stays.
    let lit = one.replace(r#""good""#, r#""highlight": [1], "good""#);
    let xml = written(&format!(r#""type": "column", {lit}"#));
    assert!(xml.contains("invertSolidFillFmt") && xml.matches("<c:dPt>").count() == 1, "{xml}");
    // A line has nothing below zero to colour.
    assert!(!written(&format!(r#""type": "line", {one}"#)).contains("invert"));
}

#[test]
fn the_line_to_a_marked_point_looks_like_the_rest() {
    let book =
        charted(r#""type": "line", "series": [{ "values": "Plan!A1:A2", "highlight": [2] }]"#).book;
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(write_xlsx(&book).unwrap())).unwrap();
    let xml = std::io::read_to_string(parts.by_name("xl/charts/chart1.xml").unwrap()).unwrap();
    let look = |from: &str| {
        let xml = &xml[xml.find(from).unwrap()..];
        let xml = &xml[xml.find("<c:spPr><a:ln").unwrap()..];
        xml[..xml.find("</c:spPr>").unwrap()].to_string()
    };
    assert_eq!(look("<c:ser>"), look("<c:dPt>"));
}

#[test]
fn dates_and_blanks_along_a_chart_follow_the_page_or_are_told() {
    let draw = |chart: &str, last: &str| {
        let place =
            r#""version": 1, "place": { "sheet": "a", "cell": "E1", "width": 400, "height": 300 }"#;
        let export = with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
            (
                "sheets/a.cells",
                &format!(
                    "# sheet: Plan\nA1 2026-01-01\nA2 2026-01-02\nA3 {last}\nB1 1\nB2 2\nB3 3\nC1 1\nC3 3\n"
                ),
            ),
            ("charts/c.json", &format!(r#"{{ {place}, "categories": "Plan!A1:A3", {chart} }}"#)),
        ]);
        let mut parts =
            zip::ZipArchive::new(std::io::Cursor::new(write_xlsx(&export.book).unwrap())).unwrap();
        let xml = std::io::read_to_string(parts.by_name("xl/charts/chart1.xml").unwrap()).unwrap();
        (xml.contains("<c:dateAx>") && xml.contains("yyyy-mm-dd\" source"), export.notes.join("\n"))
    };
    let one = r#""series": [{ "values": "Plan!B1:B3" }]"#;
    assert_eq!(draw(&format!(r#""type": "line", {one}"#), "2026-12-01"), (true, String::new()));
    assert_eq!(draw(&format!(r#""type": "column", {one}"#), "2026-12-01"), (false, String::new()));
    let (by_date, told) = draw(&format!(r#""type": "line", {one}"#), "2026-12-01T12:00:00");
    assert!(!by_date && told.contains("dates evenly apart"), "{told}");
    let hole = r#""series": [{ "values": "Plan!C1:C3" }]"#;
    let (_, told) = draw(&format!(r#""type": "area", {hole}"#), "2026-01-03");
    assert!(told.contains("blank cells between"), "{told}");
    let (_, told) = draw(&format!(r#""type": "column", {hole}"#), "2026-01-03");
    assert_eq!(told, "");
}

#[test]
fn scenarios_are_in_excels_own_list_with_a_way_back() {
    let many = (1..=33).map(|row| format!(r#"{{ "ref": "Plan!C{row}", "value": 1 }}"#));
    let many = format!(
        r#"{{ "version": 1, "name": "Many", "overrides": [{}] }}"#,
        many.collect::<Vec<_>>().join(", ")
    );
    let both = r#"{ "version": 1, "name": "Slow & \"wet\"", "note": "Rain", "overrides": [
        { "ref": "Plan!A1", "value": 2.5 }, { "ref": "Plan!A2", "value": { "date": "2026-03-01" } },
        { "ref": "Other!A1", "value": false }] }"#;
    let one = |name: &str, more: &str, cell: &str, value: &str| {
        format!(
            r#"{{ "version": 1, "name": "{name}", {more} "overrides": [{{ "ref": "Plan!{cell}", "value": {value} }}] }}"#
        )
    };
    let gone = one("Gone", "", "B1", "2");
    let text = one("Text", "", "A3", r#""007""#);
    let month = one("Month", "", "A3", r#""Mar 2027""#);
    let market = one("Market", r#""note": "a\nb","#, "A3", r#""Market 2""#);
    let export = folder::live(&files(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }, { "id": "b" }] }"#,
        ),
        ("sheets/a.cells", "# sheet: Plan\nA1 3\nB1 =A1*2\nA2 2026-01-01\nA3 \"North\"\n"),
        ("sheets/b.cells", "# sheet: Other\nA1 TRUE\n"),
        ("scenarios/a.json", both),
        ("scenarios/b.json", &gone),
        ("scenarios/c.json", &many),
        ("scenarios/d.json", &text),
        ("scenarios/e.json", &month),
        ("scenarios/f.json", &market),
    ]));
    let told = export.notes.join("\n");
    for part in
        ["Gone is not", "Many is not", "Text is not", "Month is not", "another one: Plan, Other"]
    {
        assert!(told.contains(part), "{part} is not in:\n{told}");
    }
    assert_eq!(export.notes.len(), 5, "{told}");
    let xml = part(&write_xlsx(&export.book).unwrap(), "xl/worksheets/sheet1.xml");
    let list = xml.split_once("<scenarios>").unwrap().1.split_once("</scenarios>").unwrap().0;
    assert!(xml.contains("</sheetData><scenarios>"), "{xml}");
    // Each one sets all the cells, since Excel leaves those of the last one shown as they are.
    let base = r#"<inputCells r="A1" val="3"/><inputCells r="A2" val="46023"/><inputCells r="A3" val="North"/></scenario>"#;
    assert!(list.starts_with(r#"<scenario name="Base" "#) && list.contains(base), "{list}");
    let slow = concat!(
        r#"<scenario name="Slow &amp; &quot;wet&quot;" locked="1" count="3" comment="Rain">"#,
        r#"<inputCells r="A1" val="2.5"/><inputCells r="A2" val="46082"/><inputCells r="A3" val="North"/></scenario>"#
    );
    assert!(list.contains(slow), "{list}");
    let market = concat!(
        r#"count="3" comment="a&#10;b"><inputCells r="A3" val="Market 2"/>"#,
        r#"<inputCells r="A1" val="3"/><inputCells r="A2" val="46023"/></scenario>"#
    );
    assert!(list.ends_with(market), "{list}");
}

fn part(package: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    std::io::read_to_string(zip.by_name(name).unwrap()).unwrap()
}

#[test]
fn a_comment_stays_on_a_formula_that_the_file_does_not_have() {
    let export = folder::live(&files(&[
        ("workbook.json", r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a" }] }"#),
        ("sheets/a.cells", "# sheet: Plan\nA1 5\nB2 =IFERROR(SUM(Lost[Tins]),7)\n"),
        (
            "pivots/lost.json",
            r#"{ "version": 1, "name": "Lost", "source": "Gone", "at": "Plan!H1",
                "rows": [{ "column": "Kind" }], "values": [{ "column": "Tins", "as": "sum" }] }"#,
        ),
        (
            "comments/t-1.json",
            r#"{ "version": 1, "status": "open", "anchors": [{ "sheet": "a", "from": ["r0gone", "c2"],
                "to": ["r0gone", "c2"], "a1": "B9", "formula": "=IFERROR(SUM(Lost[Tins]),7)" }],
                "comments": [{ "id": "c-1", "author": { "kind": "person", "name": "Sam" },
                    "body": "Is this right?", "createdAt": "2026-12-22T09:30:00Z" }] }"#,
        ),
    ]));
    let cell = &export.book.sheets[0].cells[&"B2".parse().unwrap()];
    assert_eq!(cell.formula, None);
    let own = cell.comments.first().map(|own| &own.text[..]);
    assert_eq!(own, Some("Is this right?"), "{:?}", export.notes);
}

#[test]
fn a_tables_filters_are_there_in_excel() {
    let cells = "# sheet: Plan\nA1 \"Kind\"\nB1 \"Tins\"\nC1 \"Day\"\nD1 \"Note\"\n\
                 A2 \"Green\"\nB2 1250 fmt:integer\nC2 2026-02-01\nD2 \"a*b\"\n\
                 A3 \"Black\"\nB3 7 fmt:integer\nC3 2026-02-02\nD3 \"x\"\nB4 8\nC4 2026-02-03\n";
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [{ "id": "a", "name": "Plan" }] }"#,
        ),
        ("sheets/a.cells", cells),
        ("sheets/a.json", r#"{ "version": 1, "rows": [{ "range": "3:4", "filtered": true }] }"#),
        (
            "tables/tea.json",
            r#"{ "version": 1, "name": "Tea", "ref": "Plan!A1:D4",
                "columns": ["Kind", "Tins", "Day", "Note"], "filters": [
                { "column": "tins", "op": "equal", "value": [1250, 9] },
                { "column": "Kind", "op": "equal", "value": ["green", ""] },
                { "column": "Day", "op": "between", "value": { "date": "2026-01-01" },
                  "to": { "date": "2026-02-01" } },
                { "column": "Note", "op": "notEqual", "value": "a*" }] }"#,
        ),
    ]);
    assert_eq!(export.notes, [""; 0]);
    assert!(export.book.sheets[0].rows[0].hidden);
    let xml = part(&write_xlsx(&export.book).unwrap(), "xl/tables/table1.xml");
    let filters = "<autoFilter ref=\"A1:D4\"><filterColumn colId=\"0\"><filters blank=\"1\">\
        <filter val=\"Green\"/></filters></filterColumn><filterColumn colId=\"1\"><filters>\
        <filter val=\"1,250\"/></filters></filterColumn><filterColumn colId=\"2\">\
        <customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"46023\"/>\
        <customFilter operator=\"lessThan\" val=\"46055\"/></customFilters></filterColumn>\
        <filterColumn colId=\"3\"><customFilters><customFilter operator=\"notEqual\" val=\"a~*\"/>\
        </customFilters></filterColumn></autoFilter>";
    assert!(xml.contains(filters), "{xml}");
}

#[test]
fn links_can_be_clicked_in_excel() {
    let export = with(&[
        (
            "workbook.json",
            r#"{ "version": 1, "name": "Tea", "sheets": [
                { "id": "a", "name": "Plan" }, { "id": "b", "name": "History" }] }"#,
        ),
        (
            "sheets/a.cells",
            "# sheet: Plan\nA1 \"Shop\"  link:https://tea.example/a?b=1&c=2\nA2 1250  link:#History!B2\n\
             A3 =A2*2  link:#A1\nA4 \"mail@tea.example\"\nA5 blank  link:https://tea.example\n\
             A6 \"No\"  link:javascript:alert(1)\n",
        ),
        ("sheets/b.cells", "# sheet: History\nB2 1\n"),
    ]);
    assert_eq!(export.notes.len(), 1, "{:?}", export.notes);
    let file = write_xlsx(&export.book).unwrap();
    let sheet = part(&file, "xl/worksheets/sheet1.xml");
    let start = sheet.find("<hyperlinks>").unwrap();
    let links = &sheet[start..sheet.find("</hyperlinks>").unwrap()];
    let other = export.book.sheets[1].name.clone();
    assert!(links.contains("<hyperlink ref=\"A1\" r:id=\"rId1\"/>"), "{links}");
    assert!(links.contains(&format!("ref=\"A2\" location=\"'{other}'!B2\"")), "{links}");
    assert!(links.contains("ref=\"A3\" location=\"'Plan'!A1\""), "{links}");
    assert!(links.contains("ref=\"A4\"") && links.contains("ref=\"A5\""), "{links}");
    assert!(!links.contains("A6"), "{links}");
    // What the cells hold stays what it was.
    assert!(sheet.contains("<v>1250</v>") && sheet.contains("<f>A2*2</f><v>2500</v>"), "{sheet}");
    let to = part(&file, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(to.contains("https://tea.example/a?b=1&amp;c=2"), "{to}");
    assert!(to.contains("mailto:mail@tea.example"), "{to}");
    assert!(export.book.sheets[0].cells[&"A1".parse().unwrap()].style.underline);
}

#[test]
fn sparklines_are_excels_own_and_what_it_cannot_draw_is_told() {
    let cells = "# sheet: Plan\nA1 3\nB1 5\nC1 4\nA2 8\nB2 2\nC2 6\nA3 \"n/a\"\nB3 1\nC3 7\nA9 100\n\
        D1 =SPARKLINE(A1:C1,,$A$1:$C$3)  fill:D1:D3\n\
        E1 =SPARKLINE(A1:C1,{\"charttype\",\"column\"},$A$1:$A$9)  fill:E1:E3\n\
        F1 =SPARKLINE(A1:C3)\n\
        F2 =SPARKLINE(OFFSET(A1,0,0,1,3))\n\
        F3 =SPARKLINE(A1:C1,{\"charttype\",\"pie\"})\n\
        G1 =SPARKLINE(A1/10,{\"charttype\",\"bar\";\"color\",\"danger\"})  fill:G1:G2\n\
        H1 =SPARKLINE(A1,{\"charttype\",\"bar\"},$A$9)\n";
    let Export { book, notes } = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Rides", "sheets": [{ "id": "plan" }] }"#),
        ("sheets/plan.json", r#"{ "version": 1 }"#),
        ("sheets/plan.cells", cells),
    ]);
    let sheet = &book.sheets[0];
    let starts: Vec<_> =
        sheet.sparks.iter().map(|own| (own.cells[0].0.to_string(), own.cells.len())).collect();
    assert_eq!(starts, [("D1".to_string(), 3), ("E1".to_string(), 3)]);
    // All that the scale has is drawn by the first, and the second has a cell more.
    assert_eq!((sheet.sparks[0].min, sheet.sparks[0].max), (End::Shared, End::Shared));
    assert_eq!((sheet.sparks[1].min, sheet.sparks[1].max), (End::Number(0.0), End::Number(100.0)));
    let bars: Vec<_> = sheet.bars.iter().map(|bar| (bar.range.to_string(), bar.full)).collect();
    let end = Full::Cells("A9".parse().unwrap());
    assert_eq!(bars, [("G1:G2".to_string(), Full::Number(1.0)), ("H1".to_string(), end)]);
    let cell = |at: &str| sheet.cells.get(&at.parse().unwrap());
    assert_eq!(cell("G2").unwrap().formula.as_deref(), Some("=A2/10"));
    assert!(cell("D1").is_none_or(|own| own.formula.is_none()));
    let told = notes.join("\n");
    for said in [
        "Plan!F1 is left out, because Excel draws one row",
        "F3 has no sparkline. The option `charttype`",
        "Plan!D3 draws a cell with a text",
        "from E1 on share a scale",
    ] {
        assert!(told.contains(said), "{said}\n{told}");
    }
    let xml = part(&write_xlsx(&book).unwrap(), "xl/worksheets/sheet1.xml");
    assert_eq!(xml.matches("<x14:sparkline>").count(), 6);
    assert!(xml.contains("<xm:f>Plan!A3:C3</xm:f><xm:sqref>D3</xm:sqref>"), "{xml}");
    assert!(xml.contains(r#"<dataBar showValue="0"><cfvo type="num" val="0"/>"#), "{xml}");
}

#[test]
fn a_waterfall_is_stacked_columns_that_follow_its_cells() {
    let cells =
        "# sheet: Plan\nB1 100  fmt:currency0\nB2 -130\nB4 50\nB5 =SUM(B1:B4)\nB6 \"soon\"\nB7 9\n";
    let chart = r#"{ "version": 1, "type": "waterfall", "title": "Year", "legend": "top",
        "place": { "sheet": "plan", "cell": "D1", "width": 480, "height": 300 },
        "series": [{ "values": "Plan!B1:B7", "labels": true, "totals": ["Plan!B1", "Plan!B5"] }] }"#;
    let Export { book, notes } = with(&[
        ("workbook.json", r#"{ "version": 1, "name": "Year", "sheets": [{ "id": "plan" }] }"#),
        ("sheets/plan.json", r#"{ "version": 1 }"#),
        ("sheets/plan.cells", cells),
        ("charts/year.json", chart),
    ]);
    let steps = &book.sheets[1];
    assert!(steps.hidden && steps.name == "Chart steps" && notes[0].contains("Chart steps"));
    let row = |n: u32| {
        let value = |col: &str| {
            let cell = steps.cells.get(&format!("{col}{n}").parse().unwrap());
            cell.map(|cell| cell.value.clone())
        };
        ["B", "C", "D", "G", "I", "J"].map(value)
    };
    let number = |n: f64| Some(CellValue::Number(n));
    // From above zero to below it, a step has a part on either side.
    assert_eq!(row(5), [100.0, -30.0, 0.0, 0.0, 100.0, -30.0].map(number));
    // A cell without anything is no step.
    assert_eq!(row(6)[..2], [-30.0, -30.0].map(number));
    // A total starts from zero again, and after a text nobody knows the level.
    assert_eq!(row(8)[..3], [0.0, 20.0, 0.0].map(number));
    assert_eq!(row(9)[1], Some(CellValue::error(sheet_model::ErrorCode::Value)));
    assert_eq!(row(10)[0], Some(CellValue::error(sheet_model::ErrorCode::Value)));
    let one = &book.sheets[0].charts[0];
    assert_eq!((one.kind, one.series.len()), (ChartKind::ColumnStacked, 7));
    let listed = one.series.iter().filter(|own| own.is_listed);
    assert_eq!(listed.count(), 3);
    let xml = part(&write_xlsx(&book).unwrap(), "xl/charts/chart1.xml");
    assert!(xml.contains("<c15:f>'Chart steps'!$A$4:$A$10</c15:f>"), "{xml}");
    // The Office schemas take one element there, and the other would be an empty table.
    assert!(xml.contains("chart\"><c15:showDataLabelsRange val=\"1\"/></c:ext>"), "{xml}");
    // The two parts below zero of each kind, what they stand on and the labels are not in the legend.
    let legend = &xml[xml.find("<c:legend>").unwrap()..xml.find("</c:legend>").unwrap()];
    assert_eq!(legend.matches("<c:legendEntry>").count(), 5, "{legend}");
    assert!(legend.contains("<c:idx val=\"7\"/><c:delete val=\"1\"/>"), "{legend}");
    assert!(xml.contains("<a:t>+$50</a:t>") || xml.contains("<a:t>+50</a:t>"), "{xml}");
}

#[test]
fn a_chart_leaves_out_what_a_filter_hides() {
    let cells = "# sheet: Plan\nA1 \"Start\"\nA2 \"Rent\"\nA3 \"Sales\"\nA4 \"End\"\n\
                 B1 100\nB2 -130\nB3 50\nB4 =SUM(B1:B3)\n";
    let sheet = r#"{ "version": 1, "rows": [{ "range": "2", "filtered": true }] }"#;
    let chart = |kind: &str, more: &str| {
        format!(
            r#"{{ "version": 1, "type": "{kind}", "title": "Year", "categories": "Plan!A1:A4",
            "place": {{ "sheet": "plan", "cell": "D1", "width": 480, "height": 300 }},
            "series": [{{ "values": "Plan!B1:B4"{more} }}] }}"#
        )
    };
    let (steps, plain) =
        (chart("waterfall", r#", "totals": ["Plan!B1", "Plan!B4"]"#), chart("column", ""));
    let files = |sheet| {
        with(&[
            ("workbook.json", r#"{ "version": 1, "name": "Year", "sheets": [{ "id": "plan" }] }"#),
            ("sheets/plan.json", sheet),
            ("sheets/plan.cells", cells),
            ("charts/steps.json", &steps),
            ("charts/plain.json", &plain),
        ])
    };
    let Export { book, notes } = files(sheet);
    let find = |book: &sheet_export::Book, kind| {
        book.sheets[0].charts.iter().find(|chart| chart.kind == kind).unwrap().clone()
    };
    assert!(find(&book, ChartKind::Column).only_visible);
    assert!(notes.iter().any(|note| note.contains("rows that a filter hides now")), "{notes:?}");
    let steps = &book.sheets[1];
    let text = |at: &str| steps.cells[&at.parse::<CellPos>().unwrap()].value.clone();
    // The step after it goes on from the one before it, and the bars keep their names.
    assert_eq!(["C4", "C5", "C6"].map(text), [100.0, 150.0, 20.0].map(CellValue::Number));
    assert_eq!(
        ["L4", "L5", "L6"].map(text),
        ["Start", "Sales", "End"].map(|t| CellValue::Text(t.into()))
    );
    let bars = &find(&book, ChartKind::ColumnStacked).series[1];
    assert_eq!(bars.values.range.to_string(), "E4:E6");
    assert_eq!(bars.categories.as_ref().unwrap().range.to_string(), "L4:L6");
    let file = write_xlsx(&book).unwrap();
    let xml = [1, 2].map(|n| part(&file, &format!("xl/charts/chart{n}.xml")));
    let hides = |xml: &String| xml.contains("<c:plotVisOnly val=\"1\"/>");
    assert_eq!(xml.iter().filter(|xml| hides(xml)).count(), 1);

    // Its axis goes by the columns that it shows.
    let near = |cells: &str, sheet: &str| {
        let files = [
            ("workbook.json", r#"{ "version": 1, "name": "Year", "sheets": [{ "id": "plan" }] }"#),
            ("sheets/plan.json", sheet),
            ("sheets/plan.cells", cells),
            ("charts/plain.json", &plain),
        ];
        with(&files)
    };
    let low = "# sheet: Plan\nB1 98\nB2 5\nB3 99\nB4 100\n";
    let axis = |sheet: &str| near(low, sheet).book.sheets[0].charts[0].value_axis.min;
    assert_eq!(axis(sheet), Some(0.0));
    // Rows that are hidden twice, and those after the numbers, change nothing.
    for more in [
        r#"{ "range": "2", "filtered": true, "hidden": true }"#,
        r#"{ "range": "2", "filtered": true }, { "range": "5:9", "hidden": true }"#,
    ] {
        let long = plain.replace("B1:B4", "B1:B20");
        let sheet = format!(r#"{{ "version": 1, "rows": [{more}] }}"#);
        let files = [
            ("workbook.json", r#"{ "version": 1, "name": "Year", "sheets": [{ "id": "plan" }] }"#),
            ("sheets/plan.json", &*sheet),
            ("sheets/plan.cells", low),
            ("charts/plain.json", &*long),
        ];
        assert!(with(&files).book.sheets[0].charts[0].only_visible, "{more}");
    }
    // The second place is that of the second row that the page shows.
    let lit = plain.replace(r#""Plan!B1:B4""#, r#""Plan!B1:B4", "highlight": [2]"#);
    let files_lit = [
        ("workbook.json", r#"{ "version": 1, "name": "Year", "sheets": [{ "id": "plan" }] }"#),
        (
            "sheets/plan.json",
            r#"{ "version": 1, "rows": [{ "range": "2", "filtered": true }],
                "columns": [{ "range": "B", "hidden": true }] }"#,
        ),
        ("sheets/plan.cells", low),
        ("charts/plain.json", &*lit),
    ];
    let points = with(&files_lit).book.sheets[0].charts[0].series[0].points.clone();
    assert!(points[2] != points[0] && points[0] == points[3], "{points:?}");
    assert_eq!(points[1], points[0]);
    // What is hidden otherwise is drawn, so Excel cannot leave out the filtered row either.
    for more in [
        r#""columns": [{ "range": "A", "hidden": true }]"#,
        r#""columns": [{ "range": "B", "level": 1, "collapsed": true }]"#,
    ] {
        let sheet = format!(
            r#"{{ "version": 1, "rows": [{{ "range": "2", "filtered": true }}], {more} }}"#
        );
        let Export { book, notes } = near(low, &sheet);
        assert!(!book.sheets[0].charts[0].only_visible, "{more}");
        assert!(notes.iter().any(|note| note.contains("a filter hides too")), "{notes:?}");
    }

    let all = files(r#"{ "version": 1, "rows": [{ "range": "2", "hidden": true }] }"#).book;
    assert!(all.sheets[0].charts.iter().all(|chart| !chart.only_visible));
}
