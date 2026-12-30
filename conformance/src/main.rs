//! `cargo run` checks every workbook, prints what is new since `known.json` and rewrites REPORT.md.
//! `cargo run -- --update` also brings the values in `known.json` up to date after an engine change.
//! `cargo run -- FILE.xlsx...` lists every difference in the given workbooks.

use std::path::PathBuf;

use conformance::{check_all, fixtures, report, workbook::Result};

fn main() -> Result<()> {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let update = files == [PathBuf::from("--update")];
    if !files.is_empty() && !update {
        for (file, outcome) in files.iter().zip(check_all(&files)) {
            let (compared, different) = (outcome.compared, outcome.mismatches.len());
            println!("{}: {different} of {compared} formula cells differ", file.display());
            if let Some(failure) = outcome.failure {
                println!("  could not be checked: {failure}");
            }
            for m in outcome.mismatches {
                println!("  {}!{} ={}", m.sheet, m.cell, m.formula);
                println!("    Excel {}, engine {}", m.excel, m.engine);
            }
        }
        return Ok(());
    }
    let names = fixtures::list()?;
    let paths: Vec<PathBuf> = names.iter().map(|n| fixtures::root().join(n)).collect();
    let outcomes = check_all(&paths);
    let mut causes = fixtures::causes()?;
    if update {
        fixtures::update(&names, &outcomes, &mut causes)?;
    }
    std::fs::write(
        fixtures::root().join("../REPORT.md"),
        report::render(&names, &outcomes, &causes)?,
    )?;
    let surprises = fixtures::surprises(&names, &outcomes, &causes);
    surprises.iter().for_each(|s| println!("{s}"));
    println!("{} workbooks checked, {} surprises", names.len(), surprises.len());
    Ok(())
}
