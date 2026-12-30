//! Recalculating only what a change can reach.
//!
//! IronCalc runs every formula at each recalculation. To run a few of them, the others rest: each is
//! stored as the value it had, which reads the same to a formula that uses it, and its formula is kept
//! aside until a change reaches it. Where that is not certain to give what running everything gives, or
//! would hardly be faster, everything runs.

use std::collections::BTreeMap;

use ironcalc_base::expressions::token::Error;
use ironcalc_base::get_milliseconds_since_epoch;
use ironcalc_base::types::{ArrayKind, Cell as Stored, FormulaValue, Worksheet};

use crate::calc::Calc;
use crate::refs;
use crate::types::*;

/// With fewer formulas than this, all of them run.
pub(crate) const MANY: usize = 2000;
/// With more cells changed than this, everything runs.
pub(crate) const MOST_TOUCHED: usize = 1000;

/// How a formula is stored: its place among the sheet's, its style, and whether it can give an array.
#[derive(Clone, Copy)]
pub(crate) struct Formula {
    pub f: i32,
    s: i32,
    array: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Resting {
    /// The formulas that are stored as their value.
    pub formulas: QuickMap<Cell, Formula>,
    /// The other formulas, which run at each recalculation.
    pub awake: QuickSet<Cell>,
}

/// Whether a formula that could give an array gave one value, for which it needs no other cell.
fn is_single(stored: &Stored) -> bool {
    match stored {
        Stored::ArrayFormula { r: (1, 1), kind: ArrayKind::Dynamic, v, .. } => {
            !matches!(v, FormulaValue::Error { ei: Error::SPILL, .. })
        }
        _ => false,
    }
}

/// The year it is, or none within a day of its turn, when it is not the same everywhere on Earth.
pub(crate) fn year_now() -> Option<i64> {
    year_at(get_milliseconds_since_epoch())
}

fn year_at(milliseconds: i64) -> Option<i64> {
    const HOUR: i64 = 3_600_000;
    let year = |time: i64| {
        // Years counted from March, in turns of 400 of them.
        let days = time.div_euclid(24 * HOUR) + 719_468;
        let day = days.rem_euclid(146_097);
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        days.div_euclid(146_097) * 400 + year + i64::from(day >= 306)
    };
    let (first, last) = (year(milliseconds + 14 * HOUR), year(milliseconds - 12 * HOUR));
    (first == last).then_some(first)
}

impl Calc {
    /// Recalculate only what the changes since the last time can reach. None when everything has to run.
    pub(crate) fn recalculate_reached(&mut self) -> Result<Option<Recalc>, CalcError> {
        let ready = self.settled
            // A criterion that is a date without a year means one of this year.
            && self.year.is_some()
            && self.year == year_now()
            && self.computed.len() >= self.many
            && self.touched.len() <= MOST_TOUCHED
            && self.blocked.is_empty();
        let Some(reached) = ready.then(|| self.reached()).flatten() else { return Ok(None) };
        self.rest_except(&reached)?;
        self.evaluate_awake();
        // An array of another size leaves or takes cells that others read.
        if self.arrays_now() != self.arrays {
            return Ok(None);
        }
        let mut cells: Vec<Cell> = self.touched.keys().copied().collect();
        cells.extend(self.resting.iter().flat_map(|resting| &resting.awake));
        for (at, (width, height)) in &self.arrays {
            let rows = at.row..at.row + *height as u32;
            let cols = |row| (at.col..at.col + *width as u32).map(move |col| (row, col));
            cells.extend(rows.flat_map(cols).map(|(row, col)| Cell::new(at.sheet, row, col)));
        }
        cells.sort_unstable();
        cells.dedup();
        let mut changed = Vec::new();
        let mut now = Vec::new();
        for cell in cells {
            let after = self.value(cell);
            // Where such an error comes from is only looked for among all formulas.
            let is_failure = matches!(
                after,
                Value::Error(ErrorKind::Unsupported | ErrorKind::Unreadable | ErrorKind::Circular)
            );
            let made = self.is_made(cell);
            if is_failure && made {
                return Ok(None);
            }
            let known = self.computed.binary_search_by(|(other, _)| other.cmp(&cell));
            let before = match known {
                Ok(at) => &self.computed[at].1,
                Err(_) => self.touched.get(&cell).unwrap_or(&Value::Blank),
            };
            if *before != after {
                changed.push(Change { cell, before: before.clone(), after: after.clone() });
            }
            now.push((cell, made.then_some(after), known));
        }
        // Backwards, so that the places stay right.
        for (cell, after, known) in now.into_iter().rev() {
            match (after, known) {
                (Some(after), Ok(at)) => self.computed[at].1 = after,
                (Some(after), Err(at)) => self.computed.insert(at, (cell, after)),
                (None, Ok(at)) => drop(self.computed.remove(at)),
                (None, Err(_)) => {}
            }
        }
        self.touched.clear();
        self.failed.clear();
        Ok(Some(Recalc { changed, failed: Vec::new() }))
    }

    /// From now on only the values of some cells count, on a copy that is made to try many values on. The
    /// formulas that none of them reads, directly or through others, need not run again, and the values
    /// and changes that this gives for them mean nothing. A formula that is typed in ends it.
    pub fn only_for(&mut self, cells: &[Cell]) {
        if self.needed.take().is_some() {
            // The others have not run for a while, and these cells can be among them.
            self.settled = false;
        }
        self.needed = self.sources(cells);
    }

    /// Some cells, and all the formulas that they read, directly or through others. None when that is
    /// not known before they run.
    fn sources(&self, cells: &[Cell]) -> Option<QuickSet<Cell>> {
        if !self.settled || self.computed.len() < self.many {
            return None;
        }
        let mut effort = self.computed.len() * 20;
        let mut formulas = self.formula_cells();
        formulas.sort_unstable();
        let mut found: QuickSet<Cell> = cells.iter().copied().collect();
        let mut seen = QuickSet::default();
        let mut next: Vec<Cell> = found.iter().copied().collect();
        // An array, also one that has a single value now, can come to fill any cell below it and to its
        // right, so it counts when one of those is read. This is the last row and column read, by sheet.
        let mut arrays = formulas.to_vec();
        arrays.retain(|cell| self.is_array(*cell) && !found.contains(cell));
        let mut last: QuickMap<u32, (u32, u32)> = QuickMap::default();
        let note = |last: &mut QuickMap<u32, (u32, u32)>, sheet, row, col| {
            let last = last.entry(sheet).or_default();
            *last = (last.0.max(row), last.1.max(col));
        };
        loop {
            let Some(cell) = next.pop() else {
                let filling = |cell: &mut Cell| {
                    last.get(&cell.sheet)
                        .is_some_and(|(row, col)| cell.row <= *row && cell.col <= *col)
                };
                next.extend(arrays.extract_if(.., filling));
                if next.is_empty() {
                    break;
                }
                found.extend(&next);
                continue;
            };
            if self.is_array(cell) {
                // Another that fills some of the same cells can keep it from filling them.
                note(&mut last, cell.sheet, LAST_ROW, LAST_COLUMN);
            }
            note(&mut last, cell.sheet, cell.row, cell.col);
            let Precedents { references, dynamic } = self.precedents(cell);
            if dynamic {
                return None;
            }
            for Reference { range, .. } in references {
                note(&mut last, range.sheet, range.bottom, range.right);
                // Many formulas can read the same large range.
                if !range.is_cell() && !seen.insert(range) {
                    continue;
                }
                let from = Cell::new(range.sheet, range.top, range.left);
                let to = Cell::new(range.sheet, range.bottom, range.right);
                let first = formulas.partition_point(|cell| *cell < from);
                let inside = &formulas[first..];
                let inside = &inside[..inside.partition_point(|cell| *cell <= to)];
                effort = effort.checked_sub(inside.len())?;
                let inside =
                    inside.iter().filter(|cell| (range.left..=range.right).contains(&cell.col));
                next.extend(inside.filter(|cell| found.insert(**cell)));
            }
        }
        Some(found)
    }

    /// Whether the formula of a cell can give an array.
    fn is_array(&self, cell: Cell) -> bool {
        let resting = self.resting.as_ref().and_then(|resting| resting.formulas.get(&cell));
        match resting {
            Some(formula) => formula.array,
            None => matches!(self.stored(cell), Some(Stored::ArrayFormula { .. })),
        }
    }

    /// Whether a formula makes the value of a cell, itself or as a part of an array.
    fn is_made(&self, cell: Cell) -> bool {
        matches!(
            self.stored(cell),
            Some(
                Stored::CellFormula { .. } | Stored::ArrayFormula { .. } | Stored::SpillCell { .. }
            )
        )
    }

    /// The cells whose value may be another one now: what was changed, what never keeps its value, and
    /// all that reads them. None when they are so many, or so hard to find, that running everything is
    /// about as fast.
    fn reached(&self) -> Option<QuickSet<Cell>> {
        let index = self.index();
        if !index.peeks.is_empty() {
            return None;
        }
        let most = self.computed.len() / 4 * 3;
        let mut effort = self.computed.len() * 4;
        let mut found = QuickSet::default();
        let arrays = self.arrays.keys().filter(|at| self.stored(**at).is_some());
        let mut next: Vec<Cell> = self.touched.keys().chain(arrays).copied().collect();
        next.extend(index.dynamic.iter().chain(&index.restless));
        while let Some(cell) = next.pop() {
            if !found.insert(cell) {
                continue;
            }
            if self.needed.as_ref().is_some_and(|needed| !needed.contains(&cell)) {
                // It is not needed itself, unless it was only typed in. Then its readers can be.
                if !self.touched.contains_key(&cell) {
                    found.remove(&cell);
                    continue;
                }
            }
            let mut area = self.area(cell);
            if let Some((width, height)) = self.arrays.get(&cell) {
                // An array that was put again has not filled its cells yet, and others read those.
                area.right = area.right.max(cell.col + (*width).max(1) as u32 - 1);
                area.bottom = area.bottom.max(cell.row + (*height).max(1) as u32 - 1);
            }
            let work = (area.left..=area.right).map(|col| index.effort(area.sheet, col)).sum();
            effort = effort.checked_sub(work)?;
            if found.len() > most.max(MOST_TOUCHED) {
                return None;
            }
            let readers = index.readers(area);
            effort = effort.checked_sub(readers.len())?;
            next.extend(readers.into_iter().filter(|reader| !found.contains(reader)));
        }
        Some(found)
    }

    /// Lets every formula rest that was not reached, and wakes the others.
    fn rest_except(&mut self, reached: &QuickSet<Cell>) -> Result<(), CalcError> {
        let mut resting = self.resting.take().unwrap_or_else(|| Resting {
            formulas: QuickMap::default(),
            awake: self.formula_cells().into_iter().collect(),
        });
        let mut subtotals = QuickMap::default();
        let mut tired = Vec::new();
        // `A1#` has a value only where a formula is stored.
        let named = self.index().spills.iter().flat_map(|cell| self.precedents(*cell).references);
        let named: QuickSet<Cell> = named
            .filter(|reference| reference.range.is_cell())
            .map(|Reference { range, .. }| Cell::new(range.sheet, range.top, range.left))
            .collect();
        for &cell in
            resting.awake.iter().filter(|cell| !reached.contains(cell) && !named.contains(cell))
        {
            let Some(stored) = self.stored(cell) else { continue };
            let array = is_single(&stored);
            let (f, s, v) = match stored {
                Stored::CellFormula { f, s, v } => (f, s, v),
                Stored::ArrayFormula { f, s, v, .. } if array => (f, s, v),
                _ => continue,
            };
            // `SUBTOTAL` leaves out the cells that are one themselves.
            let is_subtotal = *subtotals.entry((cell.sheet, f)).or_insert_with(|| {
                let node = &self.model.parsed_formulas[cell.sheet as usize][f as usize].0;
                refs::called(node).is_some_and(|name| name == "Subtotal")
            });
            // One that was only put again has not run yet.
            if !is_subtotal && !matches!(v, FormulaValue::Unevaluated) {
                tired.push((cell, Formula { f, s, array }, v));
            }
        }
        for (cell, formula, value) in tired {
            resting.awake.remove(&cell);
            resting.formulas.insert(cell, formula);
            self.store_value(cell, formula.s, value)?;
        }
        for &cell in reached.iter().chain(&named) {
            if let Some(formula) = resting.formulas.remove(&cell) {
                self.wake(cell, formula);
                resting.awake.insert(cell);
            }
        }
        self.resting = Some(resting);
        Ok(())
    }

    /// Stores a value in the place of the formula that gave it.
    fn store_value(&mut self, cell: Cell, s: i32, value: FormulaValue) -> Result<(), CalcError> {
        let (row, col) = (cell.row as i32, cell.col as i32);
        let stored = match value {
            FormulaValue::Number(v) => Stored::NumberCell { v, s },
            FormulaValue::Boolean(v) => Stored::BooleanCell { v, s },
            FormulaValue::Error { ei, .. } => Stored::ErrorCell { ei, s },
            FormulaValue::Text(text) => {
                // It keeps each text once.
                return self
                    .model
                    .update_cell_with_text(cell.sheet, row, col, &text)
                    .map_err(CalcError);
            }
            FormulaValue::Unevaluated => return Ok(()),
        };
        self.model.workbook.worksheets[cell.sheet as usize].sheet_data.set_cell(row, col, stored);
        Ok(())
    }

    fn wake(&mut self, cell: Cell, Formula { f, s, array }: Formula) {
        let v = FormulaValue::Unevaluated;
        let stored = match array {
            true => Stored::ArrayFormula { f, s, r: (1, 1), kind: ArrayKind::Dynamic, v },
            false => Stored::CellFormula { f, s, v },
        };
        let sheet = &mut self.model.workbook.worksheets[cell.sheet as usize];
        sheet.sheet_data.set_cell(cell.row as i32, cell.col as i32, stored);
    }

    /// Wakes every formula, for a recalculation of everything.
    pub(crate) fn wake_all(&mut self) {
        let formulas = self.resting.take().map(|resting| resting.formulas);
        for (cell, formula) in formulas.into_iter().flatten() {
            self.wake(cell, formula);
        }
    }

    /// Runs the formulas that are awake.
    fn evaluate_awake(&mut self) {
        let awake = self.resting.iter().flat_map(|resting| &resting.awake);
        let used: QuickSet<u32> = awake.map(|cell| cell.sheet).collect();
        // IronCalc looks for formulas at every cell of a sheet, unless the sheet has none.
        let idle = |(at, sheet): (usize, &mut Worksheet)| {
            let texts = std::mem::take(&mut sheet.shared_formulas);
            (at, texts)
        };
        let sheets = self.model.workbook.worksheets.iter_mut().enumerate();
        let idle: Vec<_> =
            sheets.filter(|(at, _)| !used.contains(&(*at as u32))).map(idle).collect();
        self.model.evaluate();
        for (at, texts) in idle {
            self.model.workbook.worksheets[at].shared_formulas = texts;
        }
    }

    /// The size of every array that is not one cell alone, which is like any other formula.
    pub(crate) fn arrays_now(&self) -> BTreeMap<Cell, (i32, i32)> {
        let size = |cell: Cell, stored: &Stored| match stored {
            Stored::ArrayFormula { r, .. } if !is_single(stored) => Some((cell, *r)),
            _ => None,
        };
        if let Some(resting) = &self.resting {
            let awake = resting.awake.iter();
            return awake.filter_map(|cell| size(*cell, &self.stored(*cell)?)).collect();
        }
        let sheets = 0..self.sheets;
        let cells = sheets.filter_map(|sheet| Some((sheet, self.sheet_data(sheet)?)));
        let cells = cells.flat_map(|(sheet, data)| {
            data.cells()
                .map(move |(row, col, stored)| (Cell::new(sheet, row as u32, col as u32), stored))
        });
        cells.filter_map(|(cell, stored)| size(cell, &stored)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_year_is_only_known_when_it_is_the_same_everywhere() {
        let at = |seconds: i64| year_at(seconds * 1000);
        assert_eq!(at(0), None);
        assert_eq!(at(1_709_164_800), Some(2024)); // 29 February 2024
        assert_eq!(at(1_767_225_600 - 14 * 3600 - 1), Some(2025));
        assert_eq!(at(1_767_225_600 - 14 * 3600), None);
        assert_eq!(at(1_767_225_600 + 12 * 3600 - 1), None);
        assert_eq!(at(1_767_225_600 + 12 * 3600), Some(2026));
    }
}
