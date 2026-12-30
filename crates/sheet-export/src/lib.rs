//! Writes a calculated workbook to the files people take away.
//!
//! [`write_xlsx`] turns a [`Book`] into a native Excel workbook: live formulas with their
//! calculated values beside them, named ranges, structured tables, and charts whose series point
//! at the sheet's own cells. The crate does no calculation. The caller gives every formula's
//! result, so the file shows the engine's numbers before Excel recalculates.

mod arrays;
mod book;
mod chart;
mod formula;
mod layout;
mod native;
mod patch;
mod pivots;
mod rules;
mod sparks;
mod threads;
mod waterfall;
mod workbook;
mod xlsx;

pub use book::{
    Align, ArrayFormula, Axis, Band, Bar, Book, Border, Cell, Chart, ChartKind, ChartLook,
    ChartRange, Comment, Conditional, ConditionalRule, End, Full, Legend, Line, Name, PivotLabel,
    PivotShown, PivotTable, ScaleAt, Scenario, Series, SeriesName, Sheet, Sparks, Style, Table,
    Theme, Validation, ValidationRule, Vertical,
};
pub use layout::check_merge;
pub use pivots::check_pivot;
pub use rules::{check_conditional, check_validation};
pub use workbook::{Export, native_pivots, workbook, workbook_with};
pub use xlsx::{ExportError, write_xlsx};
