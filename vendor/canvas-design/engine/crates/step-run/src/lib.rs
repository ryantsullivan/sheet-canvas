//! Runs a plan of SQL steps on DuckDB, keeps the rows of each step, and runs again only what changed.
//!
//! It knows steps, files and results, and nothing about where the steps come from. `docs/STEP-RUN.md` says how to use it.

// Errors are for people and rare. A box around each would only be in the way.
#![allow(clippy::result_large_err)]

mod blame;
mod compare;
mod duck;
mod lineage;
mod query;
mod results;
mod run;
mod save;
mod side;
mod store;
mod trace;
mod workbook;

pub use blame::StepError;
pub use compare::{Comparison, Moved, StepMoves, Total};
pub use duck::{DUCKDB, DuckDb, Options};
pub use results::{
    Handed, Kind, Missing, Note, NoteColumn, NoteInput, NoteStep, State as ResultState,
};
pub use run::{Answer, FailedCheck, Outcome, Runner, State, StepState};
pub use save::Saved;
pub use store::{Column, Input};
pub use trace::{Followed, LeftOut, Trace, TraceFile, TraceRow, Where, Why};
