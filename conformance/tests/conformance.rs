//! The suite. Fails on a difference from Excel that `known.json` does not explain, and on a listed
//! one that is gone, so the list only ever describes the engine as it is.

use std::collections::BTreeSet;
use std::path::PathBuf;

use conformance::{
    arrays, blanks, check_all, computed, engine, fixtures, functions, report, workbook,
};

fn show(lines: &[String]) -> String {
    let more = lines.len().saturating_sub(40);
    let mut text = lines.iter().take(40).cloned().collect::<Vec<_>>().join("\n");
    if more > 0 {
        text += &format!("\n... and {more} more");
    }
    text
}

#[test]
fn every_formula_cell_matches_excel_or_is_explained() {
    let names = fixtures::list().unwrap();
    let paths: Vec<PathBuf> = names.iter().map(|n| fixtures::root().join(n)).collect();
    let outcomes = check_all(&paths);
    let causes = fixtures::causes().unwrap();
    let surprises = fixtures::surprises(&names, &outcomes, &causes);
    assert!(surprises.is_empty(), "{} surprises:\n{}", surprises.len(), show(&surprises));
    let compared: usize = outcomes.iter().map(|o| o.compared).sum();
    assert!(compared > 80_000, "only {compared} cells were compared");

    let written = std::fs::read_to_string(fixtures::root().join("../REPORT.md")).unwrap();
    let now = report::render(&names, &outcomes, &causes).unwrap();
    assert!(written == now, "REPORT.md is out of date. Run `cargo run` here and commit it.");
}

#[test]
fn functions_given_a_range_behave_as_listed() {
    let mut changed = Vec::new();
    for case in arrays::all().unwrap() {
        let result = case.observe().unwrap();
        if result != case.known {
            changed.push(format!("{} is {result}, arrays.tsv says {}", case.example(), case.known));
        }
    }
    assert!(changed.is_empty(), "{}", show(&changed));
}

#[test]
fn blank_cells_below_the_data_behave_as_listed() {
    let mut changed = Vec::new();
    for case in blanks::all().unwrap() {
        let result = case.observe().unwrap();
        if result != case.known {
            changed.push(format!("{}: {result}, listed as {}", case.example(), case.known));
        }
    }
    assert!(changed.is_empty(), "{}", show(&changed));
}

#[test]
fn calculated_lists_behave_as_listed() {
    let mut changed = Vec::new();
    for case in computed::all().unwrap() {
        let result = case.observe().unwrap();
        if result != case.known {
            changed.push(format!("{}: {result}, listed as {}", case.example(), case.known));
        }
    }
    assert!(changed.is_empty(), "{}", show(&changed));
}

#[test]
fn every_workbook_was_saved_by_excel_and_is_unchanged() {
    let mut listed = fixtures::index().unwrap();
    for name in fixtures::list().unwrap() {
        let entry = listed.remove(&name).unwrap_or_else(|| panic!("{name} is not in index.tsv"));
        let path = fixtures::root().join(&name);
        assert_eq!(fixtures::sha256(&path).unwrap(), entry.sha256, "{name} has changed");
        assert!(entry.program.contains("Excel"), "{name} was saved by {}", entry.program);
        assert!(!entry.calc_id.is_empty(), "{name} does not say which Excel calculated it");
        if !name.starts_with("poi-from-xls/") {
            let origin = workbook::read(&path).unwrap().origin;
            assert_eq!(origin.application, entry.program, "{name}");
            assert_eq!(origin.app_version, entry.version, "{name}");
            assert_eq!(origin.calc_id, entry.calc_id, "{name}");
        }
    }
    assert!(listed.is_empty(), "index.tsv lists workbooks that are gone: {:?}", listed.keys());
}

#[test]
fn the_engine_is_the_version_that_was_reviewed() {
    let lock = include_str!("../Cargo.lock");
    let version = engine::LIBRARY.rsplit(' ').next().unwrap();
    assert!(lock.contains(&format!("name = \"ironcalc_base\"\nversion = \"{version}\"")));
}

#[test]
fn unsupported_functions_are_found() {
    let names = ["SUM", "XLOOKUP", "AGGREGATE", "NOT.A.FUNCTION"];
    let missing = engine::unsupported(names).unwrap();
    assert_eq!(missing, BTreeSet::from(["AGGREGATE", "NOT.A.FUNCTION"]));
    assert!(functions::all().len() > 500);
}
