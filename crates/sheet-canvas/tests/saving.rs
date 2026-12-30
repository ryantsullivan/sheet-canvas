//! A workbook is many files. Wherever a save of several of them stops, the workbook opens again and
//! nothing that was there is lost.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use canvas_engine::Persist;
use canvas_engine::testing::{Saving, Stopped};
use canvas_engine::yrs::{Doc, Transact};
use sheet_canvas::store::SheetStore;
use sheet_live::{Wire, wire};

const BOOK: &str = "bike-share.sheet";

/// Changes what the document holds, as the page and the tools do.
fn change(doc: &Doc, change: impl FnOnce(&mut Wire)) {
    let before = Wire::read(&doc.transact());
    let mut after = before.clone();
    change(&mut after);
    wire::write(&mut doc.transact_mut(), &Wire::changes(&before, &after));
}

/// Stops the save of an edit at every step. Each time the workbook has to open with every file read.
async fn stop(edit: &dyn Fn(&mut Wire), check: &dyn Fn(&Stopped, &Wire)) -> Vec<String> {
    let project = tempfile::tempdir().unwrap();
    copy(&Path::new("../../examples").join(BOOK), &project.path().join(BOOK));
    let files = Saving {
        project: project.path(),
        key: &format!("sheet:{BOOK}"),
        persist: &|root| Arc::new(SheetStore::new(root.to_path_buf())),
        edit: &|doc| change(doc, edit),
        check: &|stopped| {
            let store = SheetStore::new(stopped.root.to_path_buf());
            store.load(BOOK, &Doc::new()).unwrap();
            let (done, next) = (stopped.done, stopped.next.display());
            assert_eq!(store.problems(BOOK), [""; 0], "after {done} steps, before {next}");
            check(stopped, &Wire::read(&stopped.doc.transact()));
        },
    }
    .stop_everywhere()
    .await;
    let name =
        |file: &PathBuf| file.strip_prefix(BOOK).unwrap().to_string_lossy().replace('\\', "/");
    files.iter().map(name).collect()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// Cuts every cell of one sheet and puts it far below another sheet's own.
fn cut(wire: &mut Wire, from: &str, to: &str) {
    let cells = wire.0.remove(&wire::cells_map(from)).unwrap();
    wire.set(wire::SHEETS, &format!("{from}/rows"), "r1..r1".into());
    wire.set(wire::SHEETS, &format!("{to}/rows"), "r1..r99".into());
    // A formula that fills a range names its last cell, which would have to move too.
    for (key, cell) in cells.iter().filter(|(_, cell)| !cell.contains(r#""to""#)) {
        let (row, col) = key[1..].split_once('/').unwrap();
        let row = row.parse::<u32>().unwrap() + 50;
        wire.set(&wire::cells_map(to), &format!("r{row}/{col}"), cell.clone());
    }
}

/// Every text that is typed in a cell.
fn texts(wire: &Wire) -> BTreeSet<&str> {
    let cells = wire.0.iter().filter(|(map, _)| wire::sheet_of(map).is_some());
    let cells = cells.flat_map(|(_, cells)| cells.iter());
    cells.filter_map(|(_, cell)| cell.split_once(r#""v":""#)?.1.split('"').next()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workbook_opens_wherever_the_save_of_many_files_stops() {
    let edit = |wire: &mut Wire| {
        for field in ["name", "rows", "cols"] {
            wire.0.get_mut(wire::SHEETS).unwrap().remove(&format!("stations/{field}"));
        }
        wire.0.remove("cells:stations");
        for part in ["sheets/stations.json", "tables/stations.json"] {
            wire.0.get_mut(wire::PARTS).unwrap().remove(part);
        }
        wire.set(wire::SHEETS, "costs/name", "Costs".into());
        wire.set(wire::SHEETS, "costs/rows", "r1..r9".into());
        wire.set(wire::SHEETS, "costs/cols", "c1..c3".into());
        wire.set("cells:costs", "r1/c1", r#"{"v":"Paint"}"#.into());
        wire.set(wire::PARTS, "sheets/costs.json", r#"{"version":1}"#.into());
        let sheets = r#"[{"id":"inputs"},{"id":"costs"},{"id":"plan"},{"id":"summary"}]"#;
        wire.set(wire::BOOK, "sheets", sheets.into());
    };
    let files = stop(&edit, &|_, wire| {
        // Every sheet that the workbook names is there.
        let sheets = wire.get(wire::BOOK, "sheets").unwrap();
        for id in ["inputs", "stations", "costs", "plan", "summary"] {
            let named = sheets.contains(&format!(r#""{id}""#));
            assert!(!named || wire.get(wire::SHEETS, &format!("{id}/name")).is_some(), "{id}");
        }
    })
    .await;
    assert_eq!(
        files,
        [
            "sheets/costs.cells",
            "sheets/costs.json",
            "workbook.json",
            "sheets/stations.cells",
            "sheets/stations.json",
            "tables/stations.json"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cells_moved_to_another_sheet_are_in_one_of_the_two_wherever_the_save_stops() {
    for (from, to) in [("inputs", "stations"), ("stations", "inputs")] {
        let files = stop(&|wire| cut(wire, from, to), &|stopped, wire| {
            let texts = texts(wire);
            for text in ["Fleet register", "Station"] {
                let (done, next) = (stopped.done, stopped.next.display());
                assert!(texts.contains(text), "{text} is lost after {done} steps, before {next}");
            }
        })
        .await;
        assert_eq!(files, [format!("sheets/{to}.cells"), format!("sheets/{from}.cells")]);
    }
}

/// What else changed in the two sheets does not hide which one gave the cells.
#[tokio::test(flavor = "multi_thread")]
async fn moved_cells_are_kept_when_both_sheets_change_in_other_ways_too() {
    for (from, to) in [("inputs", "stations"), ("stations", "inputs")] {
        let edit = |wire: &mut Wire| {
            // The sheet that gets the cells loses more than it gets, and the other one gains as many.
            wire.0.remove(&wire::cells_map(to));
            cut(wire, from, to);
            wire.set(wire::SHEETS, &format!("{from}/rows"), "r1..r99".into());
            for row in 1..100 {
                let cell = format!(r#"{{"v":"New {row}"}}"#);
                wire.set(&wire::cells_map(from), &format!("r{row}/c1"), cell);
            }
        };
        let moved = if from == "inputs" { "Fleet register" } else { "Station" };
        let files = stop(&edit, &|stopped, wire| {
            let (done, next) = (stopped.done, stopped.next.display());
            assert!(texts(wire).contains(moved), "lost after {done} steps, before {next}");
        })
        .await;
        assert_eq!(files, [format!("sheets/{to}.cells"), format!("sheets/{from}.cells")]);
    }
}
