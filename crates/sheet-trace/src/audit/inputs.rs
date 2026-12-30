//! Whether inputs look like inputs, say where they come from, have names and are used.

use std::collections::{BTreeMap, BTreeSet};

use sheet_kit::Severity;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::{CellPos, Role};

use super::Audit;
use crate::cause::one_cell;
use crate::graph::whole;
use crate::parse::{Kind, parse};

impl Audit<'_, '_> {
    /// `overwritten` holds the values that stand in a formula's place. What is wrong with those is said
    /// already.
    pub(super) fn inputs(&mut self, overwritten: &BTreeSet<CellRef>) {
        let model = self.model;
        let commented = model.commented();
        let elsewhere = self.shown_elsewhere();
        let within = |ranges: &[RangeRef], at: CellRef| {
            ranges.iter().any(|r| r.sheet == at.sheet && r.range.contains(at.cell))
        };
        // One line such as "Source: fleet register" can stand for everything on its sheet that has no
        // place for a source of its own.
        let sourced: BTreeSet<u32> = model
            .lines()
            .filter(|(_, line)| {
                matches!(&line.content, Content::Text(text) if {
                    let text = text.trim_start().to_lowercase();
                    text.starts_with("source:") || text.starts_with("sources:")
                })
            })
            .map(|(at, _)| at.sheet)
            .collect();
        let marks_inputs = model.lines().any(|(_, line)| line.role == Some(Role::Input));
        let mut says_sources = false;
        let (mut unstyled, mut unsourced, mut unused) = (Vec::new(), Vec::new(), Vec::new());
        for (at, line) in model.lines() {
            let is_figure = matches!(line.content, Content::Number(_) | Content::Date(_));
            if overwritten.contains(&at)
                || matches!(line.content, Content::Formula(_) | Content::Blank)
            {
                continue;
            }
            let is_read = model.graph.is_read(whole(at));
            match line.role {
                Some(Role::Input) => {
                    let has_source = sourced.contains(&at.sheet) || model.source(at).is_some();
                    says_sources |= has_source;
                    if is_figure && !has_source && !within(&commented, at) {
                        unsourced.push((at, String::new(), ()));
                    }
                    if !is_read && !within(&elsewhere, at) {
                        unused.push((at, String::new(), ()));
                    }
                }
                Some(Role::Header | Role::Label) => {}
                _ if is_figure && is_read => unstyled.push((at, String::new(), ())),
                _ => {}
            }
        }
        // Nothing is wrong with a workbook that does neither anywhere, such as a small budget.
        for (rule, does) in
            [("input-not-styled", marks_inputs), ("input-without-source", says_sources)]
        {
            if !does && let Some(severity) = self.severity.get_mut(rule) {
                *severity = (*severity).min(Severity::Note);
            }
        }
        let size = |range: RangeRef| u64::from(range.range.rows()) * u64::from(range.range.cols());
        self.add_groups("input-not-styled", unstyled, |_, range, ()| match size(range) {
            1 => "Formulas read this typed number. Mark it as an input, so that it is easy to find and change.".into(),
            n => format!("Formulas read these {n} typed numbers. Mark them as inputs, so that they are easy to find and change."),
        });
        self.add_groups("input-without-source", unsourced, |_, range, ()| {
            let what = match size(range) {
                1 => "This input does not say where it comes from.".to_string(),
                n => format!("These {n} inputs do not say where they come from."),
            };
            format!("{what} Write the source beside it, or a comment that it needs one.")
        });
        // Such a formula may read any cell, and nothing here can tell.
        let dynamic = model.graph.formulas().find(|(_, formula)| formula.dynamic).map(|(at, _)| at);
        self.add_groups("unused-input", unused, |model, range, ()| {
            let what = match size(range) {
                1 => "No formula reads this input.".to_string(),
                n => format!("No formula reads these {n} inputs."),
            };
            match dynamic {
                Some(at) => format!(
                    "{what} {} picks its cells as it calculates, so check it before taking anything out.",
                    model.graph.cell_address(at)
                ),
                None => format!("{what} Use it, or take it out."),
            }
        });
        self.unnamed();
    }

    /// Inputs that formulas read by address, as `Inputs!$B$7`, where a name would say what they are.
    fn unnamed(&mut self) {
        let rule = "unnamed-input";
        if !self.runs(rule) {
            return;
        }
        let model = self.model;
        let mut found: BTreeMap<CellRef, CellRef> = BTreeMap::new();
        for (at, formula) in model.graph.formulas() {
            let Ok(expr) = parse(&formula.text) else { continue };
            expr.each(&mut |part| {
                let Kind::Area(area) = &part.kind else { return };
                let Some(cell) = one_cell(model, part, at) else { return };
                let is_figure = matches!(
                    model.line(cell),
                    Some(line) if line.role == Some(Role::Input) && !matches!(line.content, Content::Blank)
                );
                // A formula that is filled along reads another input in each cell, unless `$` holds it.
                let is_one = area.is_held() || cell.sheet != at.sheet && !self.is_filled(at);
                if is_figure && is_one {
                    found.entry(cell).or_insert(at);
                }
            });
        }
        for (cell, reader) in found {
            let reader = model.graph.cell_address(reader);
            let message = match model.graph.name_of(whole(cell)) {
                Some(name) => {
                    format!("{reader} reads this input by its address. Write {name} there.")
                }
                None => format!(
                    "{reader} reads this input by its address. Give it a name, so that formulas say what they use."
                ),
            };
            self.add(rule, whole(cell), message);
        }
    }

    /// Whether a cell beside a formula has the same one.
    fn is_filled(&self, at: CellRef) -> bool {
        let CellPos { row, col } = at.cell;
        let beside = [(row, col + 1), (row + 1, col), (row, col - 1), (row - 1, col)];
        beside.into_iter().any(|(row, col)| {
            let there = CellRef { sheet: at.sheet, cell: CellPos::new(row, col) };
            self.patterns.get(&there) == self.patterns.get(&at)
        })
    }
}
