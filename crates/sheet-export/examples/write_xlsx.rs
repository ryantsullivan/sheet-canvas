//! Writes a made-up workbook and, beside it, the values IronCalc calculated for it.
//!
//!     cargo run -p sheet-export --example write_xlsx -- model out/model.xlsx
//!
//! Any other first word is the folder of a workbook to export:
//!
//!     cargo run -p sheet-export --example write_xlsx -- examples/bike-share.sheet out/bikes.xlsx
//!
//! `scripts/fidelity.py` recalculates the workbook in LibreOffice and compares it with the values.

#[path = "../tests/support/folder.rs"]
mod folder;
#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};
use sheet_export::{Book, write_xlsx};
use sheet_model::CellValue;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (book, out) = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["model", out] => (support::model(), PathBuf::from(out)),
        ["edges", out] => (support::edges(), PathBuf::from(out)),
        ["layout", out] => (support::layout(), PathBuf::from(out)),
        [root, out] => {
            let files = match root {
                "pivots" => folder::pivots(),
                _ => folder::read(Path::new(root)),
            };
            let export = folder::live(&files);
            for note in &export.notes {
                println!("{note}");
            }
            (export.book, PathBuf::from(out))
        }
        _ => return Err("usage: write_xlsx model|edges|layout|pivots|<folder> <file.xlsx>".into()),
    };
    if let Some(folder) = out.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&out, write_xlsx(&book)?)?;
    std::fs::write(out.with_extension("json"), serde_json::to_string_pretty(&expected(&book))?)?;
    Ok(())
}

/// Every value by sheet and address, and what the file should hold besides cells.
fn expected(book: &Book) -> Json {
    let mut sheets = Map::new();
    for sheet in &book.sheets {
        let mut cells = Map::new();
        for (at, cell) in &sheet.cells {
            if cell.formula.is_some() || cell.value != CellValue::Blank {
                let formula = cell.formula.is_some() || sheet.is_fixed_total(*at);
                let entry = json!({ "value": cell.value, "formula": formula });
                cells.insert(at.to_string(), entry);
            }
        }
        let tables: Vec<_> = sheet.tables.iter().map(|t| &t.name).collect();
        let charts = sheet.charts.len();
        let pivots: Map<_, _> = sheet
            .pivots
            .iter()
            .map(|pivot| (pivot.name.clone(), json!(pivot.excel_range().to_string())))
            .collect();
        sheets.insert(
            sheet.name.clone(),
            json!({ "cells": cells, "tables": tables, "charts": charts, "pivots": pivots }),
        );
    }
    let names: Vec<_> = book.names.iter().map(|n| &n.name).collect();
    let cells = book.sheets.iter().flat_map(|sheet| sheet.cells.values());
    let comments: usize = cells.map(|cell| cell.comments.len()).sum();
    json!({ "names": names, "sheets": sheets, "comments": comments })
}
