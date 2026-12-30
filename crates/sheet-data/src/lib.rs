//! Data for workbooks: reading the texts of a data file as values, telling what its columns hold,
//! and pivots over a workbook's table or a source of any size. Rows go through one at a time, so a
//! source never has to fit in memory. No I/O: whoever has the rows hands them in.

pub mod build;
pub mod formulas;
pub mod grid;
pub mod infer;
pub mod pivot;
pub mod query;
pub mod text;

use sheet_model::ErrorCode;

pub use build::{Known, header, plan};
pub use formulas::{Formulas, formulas, is_unclear};
pub use grid::Grid;
pub use infer::{Column, Inference};
pub use pivot::{Field, Keys, Plan, Tally};
pub use query::{Answer, Got, Query, Reads};
pub use text::Reading;

/// One value of a row. A date is a number, as in a calculation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Datum<'a> {
    Blank,
    Number(f64),
    Bool(bool),
    Text(&'a str),
    /// A value that does not fit its column's type, or an error in a cell.
    Error(ErrorCode),
}
