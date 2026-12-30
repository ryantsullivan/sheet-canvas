//! Brand kits for sheets. A kit is a separate plugin, found by the shared engine
//! (`canvas_engine::kits`); this crate turns one into what a workbook needs: a style for every role,
//! number formats, a chart style and audit rules. `docs/KITS.md` describes the sheet add-on.
//!
//! [`SheetKit::load`] always gives a complete kit. A kit without a sheet add-on gets styles worked
//! out from its colours, and [`SheetKit::neutral`] is the one that ships with sheet-canvas.

mod addon;
pub mod color;
mod kit;

pub use addon::{Legend, RULES, Severity, TitleStyle};
pub use kit::{CellFont, ChartStyle, ExcelTheme, KitSource, SheetKit, Theme, neutral_reviewer};
