//! The interface between sheet-canvas and whatever calculates its formulas.
//!
//! The local engine and the page both talk to a [`CalcEngine`], so changing the calculation library
//! means writing one adapter. Everything is synchronous: the page paints from it directly, and the
//! local engine runs heavy work on its own threads.
//!
//! Formulas are Excel's, in English with comma separators, starting with `=`, and without the
//! `_xlfn.` prefixes that `.xlsx` files carry. Dates go in and come out as numbers (the 1900 system).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{CellPos, CellRange, CellValue, ErrorCode};

/// One cell of a workbook. `sheet` is the zero-based position in [`CalcBook::sheets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CellRef {
    pub sheet: u32,
    pub cell: CellPos,
}

/// A range on one sheet of a workbook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RangeRef {
    pub sheet: u32,
    pub range: CellRange,
}

/// What a cell is given. In JSON it is a [`CellValue`], or `{"formula": "=B4*2"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CellInput {
    Formula { formula: String },
    Value(CellValue),
}

/// Everything an engine needs to calculate a workbook. Fill runs are already expanded, so each cell
/// has its own formula.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CalcBook {
    pub sheets: Vec<CalcSheet>,
    #[serde(default)]
    pub names: Vec<CalcName>,
    #[serde(default)]
    pub tables: Vec<CalcTable>,
    /// The time zone of `TODAY` and `NOW`, such as `Europe/Paris`. Without one, or with one
    /// that the engine does not have, they use UTC, so the
    /// caller should give the person's own, and the page and the local engine the same one.
    #[serde(default)]
    pub timezone: Option<String>,
}

impl CalcBook {
    /// Leaves out the names and tables that an engine would refuse the whole workbook for: a table
    /// with other columns than its range or without a row of data, and each name or table whose name
    /// an earlier one has.
    pub fn drop_misfits(&mut self) {
        let mut taken = HashSet::new();
        self.names.retain(|n| taken.insert((fold(&n.name), n.sheet)));
        self.tables.retain(|t| {
            t.range.range.cols() as usize == t.columns.len()
                && has_data_row(t.range.range, t.totals)
                && taken.insert((fold(&t.name), None))
        });
    }
}

/// Names that Excel takes for the same one, whatever their case, give the same text.
pub(crate) fn fold(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether a table's range has a row between its header and its totals.
pub(crate) fn has_data_row(range: CellRange, totals: bool) -> bool {
    range.rows() >= 2 + u32::from(totals)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CalcSheet {
    /// The name formulas use, such as `Inputs` in `=Inputs!B7`.
    pub name: String,
    pub cells: Vec<(CellPos, CellInput)>,
    /// Ranges whose values are not known, from fill runs past the limit. A formula that depends on
    /// any cell in one is [`crate::ErrorCode::Unreadable`], even where `cells` has that cell.
    #[serde(default)]
    pub unknown: Vec<CellRange>,
    /// The rows a person hid, as first and last row, such as from [`hidden_lines`]. `SUBTOTAL(109,…)` leaves them out, and
    /// `SUBTOTAL(9,…)` does not. A change to them needs a new load.
    #[serde(default)]
    pub hidden_rows: Vec<(u32, u32)>,
    /// The rows a filter hides, as first and last row. Every `SUBTOTAL` leaves them out.
    #[serde(default)]
    pub filtered_rows: Vec<(u32, u32)>,
}

/// Neighbouring rows or columns that a sheet's settings say something about.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lines {
    pub first: u32,
    pub last: u32,
    pub hidden: bool,
    /// Whether the filters of a table hide them.
    pub filtered: bool,
    /// The outline level, or 0 outside every group.
    pub level: u8,
    pub collapsed: bool,
}

/// The rows or columns that do not show, as first and last: hidden ones and those of a closed outline
/// group, which Excel hides too. They are in order and joined where they meet, so the same ones
/// always give the same list. Each of the given bands is in it whole or not at all.
pub fn hidden_lines(bands: &[Lines]) -> Vec<(u32, u32)> {
    let hidden = bands.iter().filter(|band| band.hidden).map(|band| (band.first, band.last));
    joined(hidden.chain(closed_groups(bands)).collect())
}

/// The rows that filters hide, in the same way.
pub fn filtered_lines(bands: &[Lines]) -> Vec<(u32, u32)> {
    let hidden = bands.iter().filter(|band| band.filtered);
    joined(hidden.map(|band| (band.first, band.last)).collect())
}

/// The rows or columns of each closed outline group. Lines side by side are one group of every level
/// they reach.
pub fn closed_groups(bands: &[Lines]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for level in 1..=7 {
        // A group is closed when any band of its own level is.
        let closed = |rows: &(u32, u32)| {
            let mut own = bands.iter().filter(|band| band.level == level && band.collapsed);
            own.any(|band| (rows.0..=rows.1).contains(&band.first))
        };
        let inside = bands.iter().filter(|band| band.level >= level);
        let inside = joined(inside.map(|band| (band.first, band.last)).collect());
        out.extend(inside.into_iter().filter(closed));
    }
    out
}

fn joined(mut spans: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    spans.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (first, last) in spans {
        match out.last_mut() {
            Some(before) if first <= before.1 + 1 => before.1 = before.1.max(last),
            _ => out.push((first, last)),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalcName {
    pub name: String,
    /// What the name stands for, as a formula: `=Inputs!$B$7`.
    pub formula: String,
    /// The sheet the name is limited to, or none for the whole workbook.
    #[serde(default)]
    pub sheet: Option<u32>,
}

/// A structured table, so formulas can say `Stations[Bikes]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalcTable {
    pub name: String,
    /// The whole table, with its header row and its totals row if it has one.
    pub range: RangeRef,
    pub columns: Vec<String>,
    #[serde(default)]
    pub totals: bool,
}

/// One change to one cell. [`CellValue::Blank`] clears it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellEdit {
    pub at: CellRef,
    pub input: CellInput,
}

/// What a recalculation did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recalculation {
    /// The cells whose value is not what it was after the last recalculation, spilled cells
    /// included. After a load, every cell with a value.
    pub changed: Vec<CellRef>,
    /// Every cell the engine cannot calculate, changed or not. Each holds
    /// [`ErrorCode::Unsupported`], [`ErrorCode::Unreadable`] or [`ErrorCode::Circular`], never a guess.
    pub failed: Vec<Failed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub at: CellRef,
    /// Why, such as the name of the function that is missing.
    pub why: String,
}

/// How one watched cell moves when a change is tried out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Impact {
    pub at: CellRef,
    pub before: CellValue,
    pub after: CellValue,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CalcError {
    #[error("the workbook has no sheet at position {0}")]
    NoSheet(u32),
    #[error("{0}")]
    Engine(String),
}

/// A calculation engine holding one workbook.
///
/// Edits only count once [`recalculate`](Self::recalculate) runs, so several cost one calculation.
/// Until then the values are partly old and partly new: recalculate before reading any.
pub trait CalcEngine: Send {
    /// Replace the whole workbook. Also the way to change sheets, names and tables, and to insert
    /// or delete rows and columns.
    fn load(&mut self, book: &CalcBook) -> Result<(), CalcError>;

    /// Change cells. A formula that cannot be read is not an error here: its cell holds
    /// [`ErrorCode::Unreadable`] once calculated, so one bad cell never keeps a workbook from
    /// opening. When this does fail, no edit is made.
    fn set_cells(&mut self, edits: &[CellEdit]) -> Result<(), CalcError>;

    /// Bring every value up to date.
    fn recalculate(&mut self) -> Result<Recalculation, CalcError>;

    /// The value of one cell, once recalculated.
    fn value(&self, at: CellRef) -> Result<CellValue, CalcError>;

    /// The values of a range, row by row. Every row has the range's full width.
    fn values(&self, at: RangeRef) -> Result<Vec<Vec<CellValue>>, CalcError> {
        (at.range.start.row..=at.range.end.row)
            .map(|row| {
                (at.range.start.col..=at.range.end.col)
                    .map(|col| {
                        self.value(CellRef { sheet: at.sheet, cell: CellPos::new(row, col) })
                    })
                    .collect()
            })
            .collect()
    }

    /// The ranges a cell's formula reads directly, in the order it names them, with names and
    /// table references resolved. Empty for a cell without a formula.
    fn precedents(&self, at: CellRef) -> Result<Vec<RangeRef>, CalcError>;

    /// The cells whose formulas read this cell directly, in reading order.
    fn dependents(&self, at: CellRef) -> Result<Vec<CellRef>, CalcError>;

    /// An independent copy to try changes on. Nothing done to it reaches this workbook. When this
    /// one failed and has to be loaded again, so does the copy.
    fn shadow(&self) -> Result<Box<dyn CalcEngine>, CalcError>;

    /// From now on only the values of some cells count, on a copy to try many numbers on. The others
    /// may not be brought up to date any more, so nothing may read them.
    fn only_for(&mut self, _cells: &[CellRef]) {}

    /// Another one of the same kind, without a workbook.
    fn another(&self) -> Box<dyn CalcEngine>;

    /// Try edits on a copy and report each watched cell before and after, moved or not.
    fn preview(&self, edits: &[CellEdit], watched: &[CellRef]) -> Result<Vec<Impact>, CalcError> {
        let mut copy = self.shadow()?;
        // Edits already made but not calculated yet belong to `before`.
        copy.recalculate()?;
        let before = watched.iter().map(|&at| copy.value(at)).collect::<Result<Vec<_>, _>>()?;
        copy.set_cells(edits)?;
        copy.recalculate()?;
        watched
            .iter()
            .zip(before)
            .map(|(&at, before)| Ok(Impact { at, before, after: copy.value(at)? }))
            .collect()
    }
}

impl CellInput {
    pub fn formula(text: impl Into<String>) -> Self {
        Self::Formula { formula: text.into() }
    }
}

impl From<CellValue> for CellInput {
    fn from(value: CellValue) -> Self {
        Self::Value(value)
    }
}

impl From<ErrorCode> for CellInput {
    fn from(error: ErrorCode) -> Self {
        Self::Value(CellValue::error(error))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// The smallest engine that honours the interface. Its only formula doubles a cell: `=2*A1`.
    #[derive(Clone, Default)]
    struct Doubler {
        inputs: BTreeMap<CellRef, CellInput>,
        values: BTreeMap<CellRef, CellValue>,
    }

    impl Doubler {
        fn source(&self, at: CellRef) -> Option<CellRef> {
            match self.inputs.get(&at)? {
                CellInput::Formula { formula } => {
                    let cell = formula.strip_prefix("=2*")?.parse().ok()?;
                    Some(CellRef { sheet: at.sheet, cell })
                }
                CellInput::Value(_) => None,
            }
        }
    }

    impl CalcEngine for Doubler {
        fn load(&mut self, book: &CalcBook) -> Result<(), CalcError> {
            *self = Self::default();
            for (sheet, s) in (0..).zip(&book.sheets) {
                for (cell, input) in &s.cells {
                    self.inputs.insert(CellRef { sheet, cell: *cell }, input.clone());
                }
            }
            Ok(())
        }

        fn set_cells(&mut self, edits: &[CellEdit]) -> Result<(), CalcError> {
            self.inputs.extend(edits.iter().map(|e| (e.at, e.input.clone())));
            Ok(())
        }

        fn recalculate(&mut self) -> Result<Recalculation, CalcError> {
            let mut out = Recalculation::default();
            for (&at, input) in &self.inputs {
                let value = match (input, self.source(at).map(|s| self.inputs.get(&s))) {
                    (CellInput::Value(v), _) => v.clone(),
                    (_, Some(Some(CellInput::Value(CellValue::Number(n))))) => {
                        CellValue::Number(n * 2.0)
                    }
                    _ => CellValue::error(ErrorCode::Unsupported),
                };
                if self.values.insert(at, value.clone()) != Some(value) {
                    out.changed.push(at);
                }
            }
            Ok(out)
        }

        fn value(&self, at: CellRef) -> Result<CellValue, CalcError> {
            Ok(self.values.get(&at).cloned().unwrap_or_default())
        }

        fn precedents(&self, at: CellRef) -> Result<Vec<RangeRef>, CalcError> {
            let read = self.source(at);
            Ok(read
                .map(|r| RangeRef { sheet: r.sheet, range: CellRange::cell(r.cell) })
                .into_iter()
                .collect())
        }

        fn dependents(&self, at: CellRef) -> Result<Vec<CellRef>, CalcError> {
            Ok(self.inputs.keys().copied().filter(|&c| self.source(c) == Some(at)).collect())
        }

        fn shadow(&self) -> Result<Box<dyn CalcEngine>, CalcError> {
            Ok(Box::new(self.clone()))
        }

        fn another(&self) -> Box<dyn CalcEngine> {
            Box::new(Self::default())
        }
    }

    fn at(a1: &str) -> CellRef {
        CellRef { sheet: 0, cell: a1.parse().unwrap() }
    }

    fn engine() -> Box<dyn CalcEngine> {
        let book: CalcBook = serde_json::from_str(
            r#"{"sheets": [{"name": "Inputs", "cells": [["A1", 21], ["B1", {"formula": "=2*A1"}]]}]}"#,
        )
        .unwrap();
        let mut engine: Box<dyn CalcEngine> = Box::new(Doubler::default());
        engine.load(&book).unwrap();
        engine.recalculate().unwrap();
        engine
    }

    #[test]
    fn a_preview_leaves_the_workbook_alone() {
        let mut engine = engine();
        let edit = CellEdit { at: at("A1"), input: CellValue::Number(5.0).into() };
        let impact = engine.preview(std::slice::from_ref(&edit), &[at("B1")]).unwrap();
        let (before, after) = (CellValue::Number(42.0), CellValue::Number(10.0));
        assert_eq!(impact, [Impact { at: at("B1"), before: before.clone(), after: after.clone() }]);
        assert_eq!(engine.value(at("B1")).unwrap(), before);

        engine.set_cells(&[edit]).unwrap();
        assert_eq!(engine.recalculate().unwrap().changed, [at("A1"), at("B1")]);
        assert_eq!(engine.value(at("B1")).unwrap(), after);
    }

    #[test]
    fn a_preview_shows_only_what_its_own_edits_do() {
        let mut engine = engine();
        engine
            .set_cells(&[CellEdit { at: at("A1"), input: CellValue::Number(5.0).into() }])
            .unwrap();
        let other = CellEdit { at: at("C1"), input: CellValue::Number(1.0).into() };
        let impact = engine.preview(&[other], &[at("B1")]).unwrap();
        assert_eq!(impact[0].before, CellValue::Number(10.0));
        assert_eq!(impact[0].before, impact[0].after);
    }

    #[test]
    fn ranges_read_at_full_width() {
        let range = RangeRef { sheet: 0, range: "A1:C2".parse().unwrap() };
        let rows = engine().values(range).unwrap();
        assert_eq!(rows[0], [CellValue::Number(21.0), CellValue::Number(42.0), CellValue::Blank]);
        assert_eq!(rows[1], vec![CellValue::Blank; 3]);
    }

    #[test]
    fn precedents_and_dependents_mirror_each_other() {
        let engine = engine();
        let a1 = RangeRef { sheet: 0, range: "A1".parse().unwrap() };
        assert_eq!(engine.precedents(at("B1")).unwrap(), [a1]);
        assert_eq!(engine.dependents(at("A1")).unwrap(), [at("B1")]);
    }

    #[test]
    fn inputs_tell_a_formula_from_text_that_looks_like_one() {
        let inputs = [CellInput::formula("=2*A1"), CellValue::Text("=2*A1".into()).into()];
        let json = serde_json::to_string(&inputs).unwrap();
        assert_eq!(json, r#"[{"formula":"=2*A1"},"=2*A1"]"#);
        assert_eq!(serde_json::from_str::<[CellInput; 2]>(&json).unwrap(), inputs);
    }
}
