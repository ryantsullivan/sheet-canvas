//! `cargo run --release -p sheet-import --example read_edits -- exported.xlsx edited.xlsx`: what is
//! different in a file that came back.

use sheet_kit::SheetKit;

fn main() {
    let kit = SheetKit::neutral();
    let read = |at: usize| {
        let path = std::env::args().nth(at).expect("give the exported file and the edited one");
        let bytes = std::fs::read(&path).unwrap_or_else(|why| panic!("{path}: {why}"));
        sheet_import::read(&bytes, "Excel", &kit, "2026-01-01T00:00:00Z")
            .unwrap_or_else(|why| panic!("{path}: {why}"))
    };
    let (was, now) = (read(1), read(2));
    println!("export {:?}, saved by {:?}", now.mark, now.saved_by);
    let edits = sheet_import::edits(&was, &now, &kit).unwrap_or_else(|why| panic!("{}", why.0));
    for (sheet, cells) in &edits.cells {
        for (at, edit) in cells {
            println!("{sheet}!{at} {:?} {:?} {:?}", edit.content, edit.format, edit.look);
        }
    }
    for sheet in &edits.sheets {
        println!("new sheet {} with {} cells", sheet.name, sheet.cells.cells.len());
    }
    for name in &edits.names {
        println!("name {} {}", name.name, name.refers_to);
    }
    for added in &edits.added {
        println!(
            "added {} {} before {}: {:?}",
            added.sheet, added.lines, added.before, added.cells
        );
    }
    for remark in &edits.remarks {
        println!("{} by {}: {}", remark.cell, remark.author, remark.text);
    }
    for note in &edits.notes {
        println!("{note}");
    }
}
