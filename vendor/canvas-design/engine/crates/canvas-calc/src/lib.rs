//! Spreadsheet calculation for the canvases that need it.
//!
//! [`Calc`] is a small interface over IronCalc: load a workbook, set cells, recalculate, read values,
//! follow precedents and dependents, and try edits on a copy. None of IronCalc's own types show, so it
//! can be replaced. The same code runs natively in the engine and, through [`wire`], as WebAssembly in
//! the page.
//!
//! A canvas gets this only by depending on this crate: `canvas-engine` does not, so the others carry
//! none of it.
//!
//! ```
//! use canvas_calc::{Calc, Cell, Edit, Input, Sheet, Value, Workbook};
//!
//! let mut calc = Calc::load(&Workbook {
//!     sheets: vec![Sheet {
//!         name: "Model".into(),
//!         cells: vec![(1, 1, Input::Number(20.0)), (1, 2, Input::formula("=A1*2"))],
//!         ..Sheet::default()
//!     }],
//!     ..Workbook::default()
//! })?;
//! calc.recalculate()?;
//! assert_eq!(calc.value(Cell::new(0, 1, 2)), Value::Number(40.0));
//!
//! let edit = Edit { cell: Cell::new(0, 1, 1), input: Input::Number(30.0) };
//! let preview = calc.preview(&[edit])?;
//! assert_eq!(preview.changed[1].after, Value::Number(60.0));
//! assert_eq!(calc.value(Cell::new(0, 1, 2)), Value::Number(40.0));
//! # Ok::<(), canvas_calc::CalcError>(())
//! ```

mod alike;
mod calc;
pub mod functions;
mod partly;
mod refs;
mod rewrite;
mod text;
mod types;
pub mod wire;

pub use calc::Calc;
pub use types::*;
