//! Imports Excel files, calculates them, and says what did not carry over and what differs.
//!
//!     cargo run --release -p sheet-import --example read_xlsx -- book.xlsx [more.xlsx …] [--to folder.sheet]

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let to = args.iter().position(|arg| arg == "--to").map(|at| {
        args.remove(at);
        PathBuf::from(args.remove(at))
    });
    let mut paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    let (mut same, mut different, mut failed) = (0, 0, 0);
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            let mut inside: Vec<_> = std::fs::read_dir(&path)?
                .map(|entry| Ok(entry?.path()))
                .collect::<Result<_, std::io::Error>>()?;
            inside.retain(|path| {
                path.is_dir() || path.extension().is_some_and(|own| own == "xlsx" || own == "xlsm")
            });
            paths.extend(inside);
            continue;
        }
        let start = Instant::now();
        println!("== {}", path.display());
        let import = match support::import(&std::fs::read(&path)?) {
            Ok(import) => import.with_pivots(),
            Err(why) => {
                failed += 1;
                println!("   not read: {why}");
                continue;
            }
        };
        let read = start.elapsed();
        for note in &import.notes {
            println!("   {note}");
        }
        let files = support::files(&import.book);
        if let Some(to) = &to {
            write(to, &files)?;
        }
        let problems = support::problems(&files);
        problems.iter().for_each(|problem| println!("   problem: {problem}"));
        let live = support::open(&files);
        let compared = support::compare(&import, &live);
        same += compared.same;
        different += compared.different.len();
        println!(
            "   {} the same, {} moving, {} different; read in {read:.0?}, all in {:.0?}",
            compared.same,
            compared.moving,
            compared.different.len(),
            start.elapsed()
        );
        for one in compared
            .different
            .iter()
            .filter(|one| !one.follows || std::env::var_os("ALL").is_some())
            .take(if std::env::var_os("ALL").is_some() { usize::MAX } else { 12 })
        {
            let sheet = &live.order()[one.at.sheet as usize];
            let formula = live.cells(sheet).get(&one.at.cell).map(|line| line.text(one.at.cell));
            println!("   {sheet}!{} {:?} -> {:?}  {formula:?}", one.at.cell, one.excel, one.here);
        }
    }
    println!("{same} the same, {different} different, {failed} not read");
    Ok(())
}

fn write(root: &Path, files: &sheet_model::book::Files) -> std::io::Result<()> {
    for (name, text) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(root))?;
        std::fs::write(path, text)?;
    }
    Ok(())
}
