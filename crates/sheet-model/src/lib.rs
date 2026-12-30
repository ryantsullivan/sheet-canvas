//! The sheet-canvas workbook model: addresses, values and the interface every calculation engine
//! implements. No I/O and no async, so the same code runs in the engine and, as WebAssembly, in the
//! page. `docs/FORMAT.md` describes the files a workbook is made of.

pub mod address;
pub mod book;
pub mod calc;
pub mod cells;
pub mod date;
pub mod edit;
pub mod entry;
pub mod files;
pub mod filter;
pub mod formula;
pub mod functions;
pub mod ids;
pub mod json;
pub mod link;
pub mod numfmt;
pub mod reference;
pub mod shared;
pub mod spark;
pub mod style;
pub mod value;
pub mod words;

pub use address::{AddressError, CellPos, CellRange, MAX_COLS, MAX_ROWS};
pub use date::Date;
pub use shared::{SharedMap, Sought};
pub use spark::Spark;
pub use style::{BUILTIN_FORMATS, CellStyle, Color, Role};
pub use value::{CellValue, ErrorCode};
pub use words::{Mark, Run, Words};
