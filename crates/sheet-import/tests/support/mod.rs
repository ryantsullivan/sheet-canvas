//! Reads a file and opens what comes of it as the plugin does.

#![allow(dead_code)]

use sheet_calc::Engine;
use sheet_import::{Compared, Import, Unreadable};
use sheet_kit::SheetKit;
use sheet_live::Session;
use sheet_live::wire::Wire;
use sheet_model::book::{Book, Files};
use sheet_model::cells::SheetCells;
use yrs::{Doc, Transact};

pub const NOW: &str = "2026-12-22T12:00:00Z";

pub fn import(bytes: &[u8]) -> Result<Import, Unreadable> {
    sheet_import::read(bytes, "Imported", &SheetKit::neutral(), NOW)
}

/// The folder of a workbook.
pub fn files(book: &Book) -> Files {
    book.save(&Files::new()).write
}

/// What the workbook says of its own files.
pub fn problems(files: &Files) -> Vec<String> {
    let (_, problems) = Book::read(files).unwrap();
    problems.iter().map(|problem| format!("{}: {}", problem.file, problem.message)).collect()
}

pub fn open(files: &Files) -> Session {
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
    session
}

pub fn compare(import: &Import, live: &Session) -> Compared {
    sheet_import::compare(import, live.order(), &live.book().calc(), |at| live.value_at(at))
}

/// Calculates what was read, and says which cells came out differently than in Excel.
pub fn differing(import: &Import) -> Vec<String> {
    let live = open(&files(&import.book));
    let found = compare(import, &live).different.into_iter();
    found
        .map(|one| {
            let sheet = &live.order()[one.at.sheet as usize];
            format!("{sheet}!{} {:?} -> {:?}", one.at.cell, one.excel, one.here)
        })
        .collect()
}
