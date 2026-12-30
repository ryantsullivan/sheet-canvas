//! What feeds a cell, or what it feeds, step by step. Cells filled from one formula are one step, so a
//! row of a model reads as one line and not as sixty.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use sheet_model::CellPos;
use sheet_model::calc::{CellRef, RangeRef};

use crate::graph::whole;
use crate::model::Filled;
use crate::model::{Cited, Model, rectangles};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// The cells it reads, back to the inputs.
    Precedents,
    /// The formulas that read it, on to the outputs.
    Dependents,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trace {
    pub from: Cited,
    pub direction: Direction,
    /// Nearest first.
    pub steps: Vec<Step>,
    /// Whether there is more than these steps: further away, or past the limit.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    /// How many steps away, from 1.
    pub level: u32,
    #[serde(flatten)]
    pub cited: Cited,
    /// The formula of its first cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// The steps before it that lead here directly: the readers of a precedent, or what a dependent
    /// reads. In [`Trace::from`] and [`Trace::steps`], by address.
    pub via: Vec<String>,
}

/// How many links between cells one trace looks at.
const MOST_LINKS: usize = 1_000_000;

/// Follows a range `depth` steps in one direction, and gives at most `limit` steps.
pub fn trace(
    model: &Model,
    from: RangeRef,
    direction: Direction,
    depth: u32,
    limit: usize,
) -> Trace {
    let graph = &model.graph;
    let mut out = Trace { from: model.cite(from), direction, steps: Vec::new(), more: false };
    // The step each cell is in. The first is where the trace begins.
    let mut step_of: HashMap<CellRef, usize> = HashMap::new();
    let mut names = vec![out.from.address.clone()];
    let mut edge: Vec<CellRef> = graph.filled(from).collect();
    edge.extend(model.spilled(from).map(|(_, by)| by));
    edge.dedup();
    step_of.extend(edge.iter().map(|cell| (*cell, 0)));
    let mut links_left = MOST_LINKS;

    for level in 1.. {
        let mut links: Vec<(usize, CellRef)> = Vec::new();
        let mut follow = |from: usize, to: CellRef| {
            links_left = links_left.saturating_sub(1);
            if links_left > 0 {
                links.push((from, to));
            }
            links_left > 0
        };
        match direction {
            Direction::Precedents => {
                // All cells of a pivot come from the same ones, which are followed once.
                let mut results: BTreeMap<&str, (usize, &Filled)> = BTreeMap::new();
                for cell in &edge {
                    if let Some(filled) = model.result(*cell) {
                        results.entry(&filled.name).or_insert((step_of[cell], filled));
                    }
                }
                'results: for (step, filled) in results.into_values() {
                    for cell in filled.reads.iter().flat_map(|read| graph.filled(*read)) {
                        if !follow(step, cell) {
                            break 'results;
                        }
                    }
                }
                'cells: for cell in &edge {
                    let step = step_of[cell];
                    let reads = graph.formula(*cell).map(|f| &f.reads[..]).unwrap_or_default();
                    for read in reads.iter().filter(|read| !read.place_only) {
                        let mut found = graph.filled(read.range).peekable();
                        // An empty cell that a formula names is part of the answer.
                        if found.peek().is_none()
                            && read.range.range.start == read.range.range.end
                            && model.spilled(read.range).next().is_none()
                        {
                            let cell =
                                CellRef { sheet: read.range.sheet, cell: read.range.range.start };
                            follow(step, cell);
                        }
                        for cell in found.chain(model.spilled(read.range).map(|(_, by)| by)) {
                            if !follow(step, cell) {
                                break 'cells;
                            }
                        }
                    }
                }
            }
            // Empty cells of the range can have readers too.
            Direction::Dependents if level == 1 => {
                let arrays = edge.iter().filter(|cell| model.is_array(**cell));
                let arrays = arrays.flat_map(|cell| model.used_by(*cell));
                for reader in model.readers(from).into_iter().chain(arrays) {
                    if !follow(0, reader) {
                        break;
                    }
                }
            }
            Direction::Dependents => {
                'cells: for cell in &edge {
                    let step = step_of[cell];
                    for reader in model.used_by(*cell) {
                        if !follow(step, reader) {
                            break 'cells;
                        }
                    }
                }
            }
        }
        let mut new: BTreeSet<CellRef> =
            links.iter().map(|(_, to)| *to).filter(|to| !step_of.contains_key(to)).collect();
        if new.is_empty() || level > depth {
            add_links(&mut out.steps, &names, &links, &step_of);
            out.more = !new.is_empty();
            break;
        }
        // A row where each cell reads the one before it is one step too, however long it is.
        let mut grown: Vec<CellRef> = new.iter().copied().collect();
        while let Some(cell) = grown.pop() {
            for next in along(model, cell, direction) {
                if !step_of.contains_key(&next) && new.insert(next) {
                    grown.push(next);
                }
            }
        }
        let ranges = rectangles(new.iter().map(|&cell| (cell, model.kinship(cell))));
        for range in ranges {
            if out.steps.len() == limit {
                out.more = true;
                break;
            }
            let first = CellRef { sheet: range.sheet, cell: range.range.start };
            let cited = model.cite(range);
            names.push(cited.address.clone());
            let formula = graph.formula(first).map(|f| f.text.clone());
            out.steps.push(Step { level, cited, formula, via: Vec::new() });
            let cells = range.range.cells().map(|cell| CellRef { sheet: range.sheet, cell });
            step_of.extend(cells.map(|cell| (cell, out.steps.len())));
        }
        add_links(&mut out.steps, &names, &links, &step_of);
        edge = new.into_iter().filter(|cell| step_of.contains_key(cell)).collect();
        if out.steps.len() == limit {
            // Whatever lies behind the last steps is more than was asked for.
            out.more |= edge.iter().any(|cell| match direction {
                Direction::Precedents => graph.formula(*cell).is_some_and(|f| !f.reads.is_empty()),
                Direction::Dependents => !model.used_by(*cell).is_empty(),
            });
            break;
        }
    }
    out.more |= links_left == 0;
    out
}

/// The cells right beside one that hold the same filled formula and are the next step from it.
fn along(model: &Model, at: CellRef, direction: Direction) -> Vec<CellRef> {
    let reads = |reader: CellRef, cell: CellRef| {
        let formula = model.graph.formula(reader);
        formula.is_some_and(|f| {
            f.reads.iter().any(|read| !read.place_only && read.range == whole(cell))
        })
    };
    let CellPos { row, col } = at.cell;
    let beside = [(row, col + 1), (row + 1, col), (row, col - 1), (row - 1, col)];
    let beside = beside.map(|(row, col)| CellRef { sheet: at.sheet, cell: CellPos::new(row, col) });
    let is_next = |cell: &CellRef| {
        let is_linked = match direction {
            Direction::Precedents => reads(at, *cell),
            Direction::Dependents => reads(*cell, at),
        };
        let both = model.graph.formula(at).is_some() && model.graph.formula(*cell).is_some();
        is_linked && both && model.kinship(at) == model.kinship(*cell)
    };
    beside.into_iter().filter(is_next).collect()
}

/// Notes on each step which steps lead to it. A step can be reached again from further away.
fn add_links(
    steps: &mut [Step],
    names: &[String],
    links: &[(usize, CellRef)],
    step_of: &HashMap<CellRef, usize>,
) {
    let pairs: BTreeSet<(usize, usize)> =
        links.iter().filter_map(|(from, to)| Some((*from, *step_of.get(to)?))).collect();
    for (from, to) in pairs {
        // Links back to where the trace began have no step to be on, and a run that reads itself, such
        // as a balance carried forward, is one step.
        if to > 0 && from != to {
            steps[to - 1].via.push(names[from].clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{bike_share, book, model};

    fn steps(trace: &Trace) -> Vec<(u32, &str, String)> {
        let step = |s: &Step| (s.level, s.cited.address.clone(), s.via.join(" "));
        trace
            .steps
            .iter()
            .map(step)
            .map(|(l, a, v)| (l, &*Box::leak(a.into_boxed_str()), v))
            .collect()
    }

    fn run(model: &Model, from: &str, direction: Direction, depth: u32, limit: usize) -> Trace {
        trace(model, model.locate(from, None).unwrap(), direction, depth, limit)
    }

    #[test]
    fn rows_filled_from_one_formula_are_one_step() {
        let book = bike_share();
        let model = model(&book);
        let found = run(&model, "Summary!B2", Direction::Precedents, 2, 50);
        let expected = [
            (1, "Plan!B8:D8", "Summary!B2".to_string()),
            (2, "Plan!B4:D4", "Plan!B8:D8".to_string()),
            (2, "Plan!B7:D7", "Plan!B8:D8".to_string()),
        ];
        assert_eq!(steps(&found), expected);
        assert!(found.more);
        assert_eq!(found.steps[1].formula.as_deref(), Some("=B3*RevenuePerRide"));
        assert_eq!(found.steps[1].cited.label.as_deref(), Some("Revenue"));

        let all = run(&model, "Summary!B2", Direction::Precedents, 20, 50);
        assert!(!all.more);
        let bikes = all.steps.iter().find(|s| s.cited.address == "Plan!C2:D2").unwrap();
        assert_eq!(bikes.via, ["Plan!B3:D3", "Plan!B5:D5"]);
        let inputs = all.steps.iter().filter(|s| s.cited.address.starts_with("Inputs!")).count();
        assert_eq!(inputs, 7);
    }

    #[test]
    fn what_an_input_feeds() {
        let book = bike_share();
        let model = model(&book);
        let found = run(&model, "FixedCost", Direction::Dependents, 9, 50);
        let addresses: Vec<_> = steps(&found).into_iter().map(|s| (s.0, s.1)).collect();
        let expected = [
            (1, "Plan!B6:D6"),
            (2, "Plan!B7:D7"),
            (2, "Plan!B9:D9"),
            (3, "Plan!B8:D8"),
            (4, "Summary!B2"),
            (4, "Summary!B3"),
            (5, "Summary!B4"),
        ];
        assert_eq!(addresses, expected);
        assert!(!found.more);
        assert!(run(&model, "FixedCost", Direction::Dependents, 9, 3).more);
    }

    #[test]
    fn loops_and_empty_cells_end() {
        let book = book(&[("Plan", "A1   =B1+C1\nB1   =A1\nD1   =A1:A9")], &[]);
        let model = model(&book);
        let found = run(&model, "Plan!A1", Direction::Precedents, 9, 50);
        assert_eq!(steps(&found).iter().map(|s| s.1).collect::<Vec<_>>(), ["Plan!B1", "Plan!C1"]);
        let readers = run(&model, "Plan!A5", Direction::Dependents, 9, 50);
        assert_eq!(steps(&readers).iter().map(|s| s.1).collect::<Vec<_>>(), ["Plan!D1"]);
    }

    #[test]
    fn readers_of_empty_cells_and_links_at_the_last_level() {
        let rows = "A1   =B1+C1\nB1   =C1+D1\nC1   1\nD1   2\nF1   5\nG1   =F4+1";
        let book = book(&[("Plan", rows)], &[]);
        let model = model(&book);
        let run =
            |from, direction| trace(&model, model.locate(from, None).unwrap(), direction, 1, 50);
        let found = run("Plan!F1:F5", Direction::Dependents);
        assert_eq!(steps(&found), [(1, "Plan!G1", "Plan!F1:F5".to_string())]);
        let found = run("Plan!A1", Direction::Precedents);
        let c1 = found.steps.iter().find(|s| s.cited.address == "Plan!C1").unwrap();
        assert_eq!(c1.via, ["Plan!A1", "Plan!B1"]);
        assert!(found.more);
    }

    #[test]
    fn an_array_leads_to_readers_of_all_its_cells() {
        // The formulas above the array give one value each, so they fill nothing.
        let rows = "C4   =YEAR(1)\nD4   =YEAR(2)\nC5   =A1:B3*2\nF1   =D7*2";
        let book = book(&[("Plan", rows)], &[]);
        let kit = sheet_kit::SheetKit::neutral();
        let model = Model::new(&book, &kit, |at| match (at.cell.row, at.cell.col) {
            (4..=7, 3..=4) | (1, 6) => sheet_model::CellValue::Number(1.0),
            _ => sheet_model::CellValue::Blank,
        });
        let run = |from| {
            let from = model.locate(from, None).unwrap();
            trace(&model, from, Direction::Dependents, 5, 50)
        };
        assert_eq!(steps(&run("Plan!C5")), [(1, "Plan!F1", "Plan!C5".to_string())]);
        assert_eq!(steps(&run("Plan!D4")), []);
    }

    #[test]
    fn a_row_that_grows_from_the_year_before_is_one_step() {
        let rows = "A1   5\nB1   =A1\nC1   =B1*2\nD1   =C1*2\nE1   =D1*2\nF1   =E1+1";
        let book = book(&[("Plan", rows)], &[]);
        let model = model(&book);
        let run = |from, direction| {
            let found = trace(&model, model.locate(from, None).unwrap(), direction, 9, 50);
            let steps = found.steps.iter().map(|s| (s.level, s.cited.address.clone()));
            steps.collect::<Vec<_>>()
        };
        let step = |level, address: &str| (level, address.to_string());
        let on = [step(1, "Plan!B1"), step(2, "Plan!C1:E1"), step(3, "Plan!F1")];
        assert_eq!(run("Plan!A1", Direction::Dependents), on);
        // Only the years before are behind a year.
        let back = [step(1, "Plan!C1"), step(2, "Plan!B1"), step(3, "Plan!A1")];
        assert_eq!(run("Plan!D1", Direction::Precedents), back);
    }
}
