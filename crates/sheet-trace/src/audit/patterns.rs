//! Cells that differ from the formula filled around them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::formula::shift;
use sheet_model::{CellPos, CellRange, Role};

use super::Audit;
use crate::graph::whole;
use crate::model::{plain, rectangles};
use crate::parse::parse;

/// How many cells in a row must share a formula before one after them that does something close to it
/// looks like a slip.
const LONG_RUN: u32 = 3;

impl Audit<'_, '_> {
    /// Adds the findings, and gives the cells where a value stands in a formula's place.
    pub(super) fn broken_patterns(&mut self) -> BTreeSet<CellRef> {
        let found = self.out_of_line();
        let is_gap =
            |at: &CellRef| self.model.line(*at).is_none_or(|line| line.content == Content::Blank);
        let kind = |at: &CellRef| match self.patterns.get(at) {
            Some(pattern) => pattern.to_string(),
            None if is_gap(at) => "gap".into(),
            None => "typed".into(),
        };
        let ranges = rectangles(found.keys().map(|at| (*at, kind(at))));
        for range in ranges {
            let first = CellRef { sheet: range.sheet, cell: range.range.start };
            let like = &found[&first];
            let expected = self.filled_from(*like, first);
            let holds = match self.model.line(first).map(|line| &line.content) {
                Some(Content::Formula(_)) => {
                    "It uses another formula than the cells beside it".to_string()
                }
                Some(Content::Blank) | None => {
                    "It is empty between cells with a formula".to_string()
                }
                _ if range.range.start != range.range.end => {
                    "They hold typed values among cells with a formula".to_string()
                }
                _ => format!(
                    "It holds the value {} among cells with a formula",
                    plain(&self.model.value(first))
                ),
            };
            let message = format!(
                "{holds}. Filled from {}, {} would be {expected}.",
                self.model.graph.cell_address(*like),
                if range.range.start == range.range.end { "it" } else { "the first" }
            );
            self.add("broken-pattern", range, message);
        }
        found.into_keys().filter(|at| !self.patterns.contains_key(at)).collect()
    }

    /// The cells that differ from the formula around them, each with a cell that has it.
    pub(super) fn out_of_line(&self) -> BTreeMap<CellRef, CellRef> {
        let overrides = self.overrides();
        let mut found: BTreeMap<CellRef, CellRef> = BTreeMap::new();
        for (at, line) in self.model.lines() {
            let like = match &line.content {
                // A gap or a text is certain to be out of place only inside a fill run.
                Content::Blank | Content::Text(_) | Content::Error(_) => {
                    overrides.get(&at).copied()
                }
                _ => overrides.get(&at).copied().or_else(|| self.beside(at, line.role)),
            };
            found.extend(like.map(|like| (at, like)));
        }
        found
    }

    /// What the formula of `like` is once it is filled to `at`.
    pub(super) fn filled_from(&self, like: CellRef, at: CellRef) -> String {
        let formula = &self.model.graph.formula(like).expect("it is like a formula").text;
        let by = |to: u32, from: u32| i64::from(to) - i64::from(from);
        shift(formula, by(at.cell.row, like.cell.row), by(at.cell.col, like.cell.col))
    }

    /// The cells inside fill runs that have a line of their own and say something else, with the start
    /// of their run. Where runs overlap, the later one counts.
    fn overrides(&self) -> BTreeMap<CellRef, CellRef> {
        let mut out = BTreeMap::new();
        for sheet in 0..self.model.graph.sheets().len() as u32 {
            let lines = &self.model.book.sheets[self.model.sheet_id(sheet)].cells.cells;
            for run in self.model.runs(sheet) {
                let start = CellRef { sheet, cell: run.start };
                let Some(pattern) = self.patterns.get(&start) else { continue };
                for row in run.start.row..=run.end.row {
                    let row = CellPos::new(row, run.start.col)..=CellPos::new(row, run.end.col);
                    for (cell, _) in lines.range(row).filter(|(cell, _)| **cell != run.start) {
                        let at = CellRef { sheet, cell: *cell };
                        if self.patterns.get(&at) != Some(pattern) {
                            out.insert(at, start);
                        } else {
                            out.remove(&at);
                        }
                    }
                }
            }
        }
        out
    }

    fn pattern_at(&self, at: CellRef, rows: i64, cols: i64) -> Option<(CellRef, &Arc<str>)> {
        let row = u32::try_from(i64::from(at.cell.row) + rows).ok()?;
        let col = u32::try_from(i64::from(at.cell.col) + cols).ok()?;
        let there = CellRef { sheet: at.sheet, cell: CellPos::new(row, col) };
        Some((there, self.patterns.get(&there)?))
    }

    /// A cell beside this one whose formula it should have, when the cells around it agree on that.
    fn beside(&self, at: CellRef, role: Option<Role>) -> Option<CellRef> {
        let own = self.patterns.get(&at);
        for (rows, cols) in [(0, 1), (1, 0)] {
            let near = |by: i64| self.pattern_at(at, rows * by, cols * by);
            let Some((before, pattern)) = near(-1) else { continue };
            if own == Some(pattern) {
                continue;
            }
            // It fits the other way: a column of its own in a row, or a row of its own in a column.
            let across = |by: i64| self.pattern_at(at, cols * by, rows * by).map(|(_, p)| p);
            let fits_across = own.is_some() && (across(-1) == own || across(1) == own);
            if fits_across || self.sums_up(at, before) {
                continue;
            }
            let after = near(1).map(|(_, pattern)| pattern);
            if after == Some(pattern) {
                return Some(before);
            }
            // At the end of a run, only a value typed over the last cells or a formula of the same shape
            // looks like a slip. A new formula there is most often a total.
            let run = (1i64..)
                .take_while(|by| near(-by).is_some_and(|(_, p)| p == pattern))
                .take(3)
                .count();
            let is_end = after.is_none() && self.is_edge(at, rows, cols);
            let slip = match own {
                None => run >= 2 && role != Some(Role::Input),
                Some(_) => run as u32 >= LONG_RUN && self.shape(at) == self.shape(before),
            };
            if is_end && slip {
                return Some(before);
            }
        }
        None
    }

    /// Whether nothing with a number follows a cell in this direction.
    fn is_edge(&self, at: CellRef, rows: i64, cols: i64) -> bool {
        let next = |n: u32, by: i64| n + by as u32;
        let cell = CellPos::new(next(at.cell.row, rows), next(at.cell.col, cols));
        self.model
            .line(CellRef { sheet: at.sheet, cell })
            .is_none_or(|line| matches!(line.content, Content::Blank | Content::Text(_)))
    }

    fn shape(&self, at: CellRef) -> Option<String> {
        Some(parse(&self.model.graph.formula(at)?.text).ok()?.shape())
    }

    /// Whether a formula reads a range that holds the cell before it, as a total does.
    fn sums_up(&self, at: CellRef, before: CellRef) -> bool {
        self.model.role(at) == Some(Role::Total) && self.patterns.contains_key(&at)
            || self.model.graph.formula(at).is_some_and(|formula| {
                formula.reads.iter().any(|read| {
                    let RangeRef { sheet, range: CellRange { start, end } } = read.range;
                    read.range != whole(before)
                        && start != end
                        && sheet == before.sheet
                        && read.range.range.contains(before.cell)
                })
            })
    }
}
