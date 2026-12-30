//! Reads an Excel workbook into a workbook of our own. It is pure and does no I/O: the bytes of a file
//! come in, and a [`Book`] comes out, with what of the file could not come along.
//!
//! [`package`] opens the file, [`cells`] reads the cells of a sheet and [`formula`] their formulas,
//! [`looks`] turns formatting into the roles of a brand kit where it can, and [`workbook`] puts it all
//! together.

mod align;
mod cells;
mod chart;
mod check;
mod edits;
mod filters;
mod formula;
mod layout;
mod looks;
mod package;
mod pivots;
mod remarks;
mod rules;
mod runs;
mod scenarios;
mod sparks;
mod suggest;
mod takes;
mod waterfall;
mod workbook;
mod xml;

use std::collections::BTreeMap;

use sheet_live::Files;
use sheet_model::book::Book;
use sheet_model::cells::SheetCells;
use sheet_model::{CellPos, CellRange, CellValue};

pub use check::{Compared, Different, compare};
pub use edits::{Added, Edit, Edits, NewSheet, Remark, edits};
pub use remarks::Note as CellNote;
pub use scenarios::Listed;
pub use suggest::{Exported, Suggestion, put_in, suggest};
pub use workbook::read;

/// The most cells a file can have, all sheets together.
pub const MOST_CELLS: usize = 2_000_000;

/// A workbook that was read from an Excel file.
#[derive(Debug)]
pub struct Import {
    pub book: Book,
    /// What did not come along or changed, a sentence each.
    pub notes: Vec<String>,
    /// What Excel had worked out for the cells of formulas when it saved the file, by the sheet's id.
    pub saved: BTreeMap<String, BTreeMap<CellPos, CellValue>>,
    /// The cells that formulas filled beyond their own, which is the first of each range.
    pub arrays: BTreeMap<String, Vec<CellRange>>,
    /// The names of PivotTables and the cells they cover, by the sheet's id. Excel fills those again at
    /// each refresh.
    pub pivots: BTreeMap<String, Vec<(String, CellRange)>>,
    /// The PivotTables of the file, for [`Import::with_pivots`].
    pub(crate) tables: Vec<pivots::Found>,
    /// What became a pivot: the sheet and cells it reads, and those it fills.
    pub(crate) feeds: Vec<(String, CellRange, String, CellRange)>,
    /// The notes of its cells as they are written, by the sheet's id.
    pub cell_notes: BTreeMap<String, BTreeMap<CellPos, remarks::Note>>,
    /// What the file says of the filters of its tables, by the table's name in small letters.
    pub(crate) filters: BTreeMap<String, String>,
    /// The scenarios as the file has them, by the id of the sheet that keeps them.
    pub scenarios: BTreeMap<String, Vec<Listed>>,
    /// The one of the notes that says that cells differ from the scenario with the values as they were.
    pub of_base: Option<String>,
    /// The numbers that Excel tells sheets apart by, which stay when one is renamed, by the sheet's id.
    pub numbers: BTreeMap<String, u32>,
    /// What the export that the file came from left in it, to find that again.
    pub mark: Option<String>,
    /// Who saved the file last.
    pub saved_by: Option<String>,
}

/// Why a file cannot be read at all.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
    #[error(
        "The file has a password. Open it in Excel, take the password off under File, Info, Protect \
         Workbook, save it, and import it again."
    )]
    Locked,
    #[error(
        "This is an old Excel file (.xls). Open it in Excel, save it as an Excel Workbook (.xlsx), and \
         import that."
    )]
    Old,
    #[error(
        "This is a binary Excel workbook (.xlsb). Open it in Excel, save it as an Excel Workbook (.xlsx), \
         and import that."
    )]
    Binary,
    #[error("This is not an Excel workbook.")]
    NotExcel,
    #[error("The workbook is too large to read.")]
    TooLarge,
    #[error(
        "The workbook has more than 2,000,000 cells. Link its largest sheet as data instead, so its rows \
         stay in the file."
    )]
    TooManyCells,
    #[error("The workbook is damaged and cannot be read ({0}). Excel may be able to repair it.")]
    Broken(String),
}

/// The files of a workbook as a live one takes them.
pub fn live(book: &Book) -> Files {
    let mut out = Files::default();
    for (path, text) in book.save(&Default::default()).write {
        let sheet = path.strip_prefix("sheets/").and_then(|name| name.strip_suffix(".cells"));
        if let Some(id) = sheet {
            out.sheets.insert(id.to_string(), SheetCells::read(&text).0);
            continue;
        }
        match serde_json::from_str(&text) {
            Ok(serde_json::Value::Object(book)) if path == "workbook.json" => out.book = book,
            Ok(value) => _ = out.parts.insert(path, value),
            // What a workbook writes, it can read.
            Err(_) => {}
        }
    }
    out
}
