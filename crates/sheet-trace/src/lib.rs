//! Where the numbers of a workbook come from. [`parse`] reads formulas, and [`Graph`] knows which
//! cells each one reads and which formulas read a cell. On top of them, with a [`Model`] of the whole
//! workbook: [`explain`], [`trace`], [`find`] and [`audit`].
//!
//! None of it depends on the calculation library: the formulas are read here, and calculated values
//! are only ever passed in. No I/O and no async.

pub mod audit;
mod cause;
pub mod explain;
pub mod find;
mod fix;
pub mod graph;
pub mod model;
pub mod parse;
mod spill;
#[cfg(test)]
mod testing;
pub mod trace;

pub use audit::{Finding, Scope, TypedOver, audit, typed_over};
pub use explain::{Explanation, explain};
pub use find::{Find, Found, find};
pub use fix::{Fix, Instead};
pub use graph::{Formula, Graph, Read};
pub use model::{Case, Cited, Filled, Model};
pub use parse::{Expr, Kind, ParseError, parse};
pub use trace::{Direction, Trace, trace};
