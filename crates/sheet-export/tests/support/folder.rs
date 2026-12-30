//! Opens a workbook folder, calculates it as the plugin does, and maps it for the writer.

use std::path::Path;

use sheet_calc::Engine;
use sheet_export::{Export, native_pivots, workbook_with};
use sheet_kit::SheetKit;
use sheet_live::export::{ForFile, for_file_with};
use sheet_live::wire::Wire;
use sheet_live::{Session, blocks};
use sheet_model::book::Files;
use sheet_model::cells::SheetCells;
use sheet_trace::Model;
use yrs::{Doc, Transact};

pub fn read(root: &Path) -> Files {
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

/// Opens the files as the plugin does, with the rows of their data files in place, and maps them.
pub fn live(files: &Files) -> Export {
    let mut live = sheet_live::Files::default();
    for (path, text) in files {
        if let Some(id) = path.strip_prefix("sheets/").and_then(|name| name.strip_suffix(".cells"))
        {
            live.sheets.insert(id.to_string(), SheetCells::read(text).0);
        } else if path == "workbook.json" {
            live.book = serde_json::from_str(text).unwrap();
        } else {
            live.parts.insert(path.clone(), serde_json::from_str(text).unwrap());
        }
    }
    let doc = Doc::new();
    let changes = Wire::changes(&Wire::default(), &live.wire());
    sheet_live::wire::write(&mut doc.transact_mut(), &changes);
    let mut session = Session::new("t", SheetKit::neutral(), Box::new(Engine::new()));
    session.sync(&doc);
    let asked = blocks::questions(&session);
    if !asked.is_empty() {
        let ids: Vec<String> = asked.iter().map(|asked| asked.id.clone()).collect();
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let answer = |one: &blocks::Question| sheet_source::answer(root, &one.query);
        let answers: Vec<_> = asked.iter().map(|one| (one.id.clone(), answer(one))).collect();
        let mut txn = doc.transact_mut();
        blocks::answer(&mut txn, &answers, &ids);
        session.sync_in(&mut txn);
    }
    let value = |at| session.value_at(at);
    let model = Model::with_results(session.book(), session.kit(), session.results(), value);
    let native = native_pivots(&model);
    let ForFile { book, mut notes, results } = for_file_with(&session, &native);
    let model = Model::with_results(&book, session.kit(), results, value);
    let export = workbook_with(&model, true, &session.cases(), &native);
    notes.extend(export.notes);
    Export { notes, ..export }
}

/// An example with pivots over its table on a sheet of their own, and formulas that read them.
pub fn pivots() -> Files {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/harbour-kayaks.sheet");
    let mut files = read(Path::new(example));
    let book = files.get_mut("workbook.json").unwrap();
    *book =
        book.replacen("{ \"id\": \"trips\" }", "{ \"id\": \"trips\" }, { \"id\": \"sums\" }", 1);
    let cells = "# sheet: Sums\nA1 \"All revenue\"\nB1 =SUM(ByRegion[Revenue])/2\nA2 \"Best month\"\n\
                 B2 =MAX(Busy[Max of Revenue])\n";
    files.insert("sheets/sums.cells".into(), cells.into());
    let pivot = |name: &str, at: &str, more: &str| {
        format!(
            r#"{{ "version": 1, "name": "{name}", "source": "Trips", "at": "Sums!{at}", {more} }}"#
        )
    };
    let all = [
        (
            "by-region",
            pivot(
                "ByRegion",
                "D1",
                r#""rows": [{ "column": "Region" }], "totals": true, "values": [
                    { "column": "Revenue", "as": "sum" }, { "column": "Trips", "as": "average" }]"#,
            ),
        ),
        (
            "by-quarter",
            pivot(
                "ByQuarter",
                "H1",
                r#""rows": [{ "column": "Month", "by": "quarter" }], "columns": [{ "column": "Region" }],
                    "values": [{ "column": "Revenue", "as": "sum" }], "totals": true"#,
            ),
        ),
        (
            "busy",
            pivot(
                "Busy",
                "D8",
                r#""rows": [{ "column": "Region" }],
                    "filters": [{ "column": "Trips", "op": "greaterOrEqual", "value": 70 }], "values": [
                        { "column": "Trips", "as": "count" }, { "column": "Revenue", "as": "max" }]"#,
            ),
        ),
    ];
    files.extend(all.map(|(id, pivot)| (format!("pivots/{id}.json"), pivot)));
    files
}
