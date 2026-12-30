//! What-if on an open workbook: scenarios side by side, the input that reaches a goal, and how outputs
//! react to inputs. Everything is calculated on shadow copies, so nothing here changes the workbook,
//! and every answer is a small table and not the workbook. No I/O, so the engine and the page both
//! run it.

mod compare;
mod goal;
mod job;
mod overview;
mod probe;
mod seek;
mod sensitivity;

pub use compare::compare;
pub use goal::goal_seek;
pub use job::Job;
pub use overview::{figure, inputs_in, outcome, overview};
pub use sensitivity::sensitivity;

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_live::suggest::{Impact, Named};
use sheet_live::target::Target;
use sheet_live::{Refused, Session, read, target};
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::{CellRange, CellValue, Role};
use sheet_trace::Model;

/// The output cells one answer holds.
const MOST_OUTPUTS: usize = 40;
/// The cells with the output role that stand in when nothing is watched.
const USUAL_OUTPUTS: usize = 12;
/// How many results the page looks at where nobody chose any.
const LIKELY_OUTPUTS: usize = 5;
const MOST_FORMULAS: usize = 5000;

fn refuse<T>(message: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(message.into()))
}

fn read_args<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, Refused> {
    serde_json::from_value(args).map_err(|e| Refused(format!("The arguments do not read: {e}.")))
}

/// The workbook as the scenario a call names has it, or none for the workbook as it stands.
fn on_scenario(session: &Session, name: Option<&str>) -> Result<Option<Session>, Refused> {
    let name = name.filter(|name| !name.trim().eq_ignore_ascii_case(sheet_live::scenario::BASE));
    name.map(|name| session.with_scenario(&session.scenario(name)?)).transpose()
}

/// A workbook with what is needed to name its cells in an answer.
struct Desk<'a> {
    session: &'a Session,
    model: Model<'a>,
    /// For the page, which knows a cell by its key: every cell of an answer has it, and the numbers to
    /// draw come with their texts.
    page: bool,
}

impl<'a> Desk<'a> {
    fn new(session: &'a Session) -> Self {
        let model = Model::with_results(session.book(), session.kit(), session.results(), |at| {
            session.value_at(at)
        });
        Self { session, model, page: false }
    }

    /// Only to name cells and show values, which is much quicker in a large workbook.
    fn to_cite(session: &'a Session) -> Self {
        let model = Model::to_cite(session.book(), session.kit(), session.results(), |at| {
            session.value_at(at)
        });
        Self { session, model, page: false }
    }

    fn for_page(self) -> Self {
        Self { page: true, ..self }
    }

    /// The one cell a text means.
    fn cell(&self, text: &str) -> Result<CellRef, Refused> {
        let at = target::resolve(self.session, text)?;
        if at.range.start != at.range.end {
            let place = self.session.address(&at.sheet, at.range);
            return refuse(format!("`{text}` is {place}. Name one cell."));
        }
        self.place(&at.sheet, at.range).map(|cells| cells[0])
    }

    fn place(&self, sheet: &str, range: CellRange) -> Result<Vec<CellRef>, Refused> {
        let Some(index) = self.session.index(sheet) else {
            return refuse("Its sheet is not in this workbook any more.");
        };
        Ok(range.cells().map(|cell| CellRef { sheet: index, cell }).collect())
    }

    /// The input a text means, and the number it holds now.
    fn number(&self, text: &str) -> Result<(CellRef, f64), Refused> {
        let at = self.session.input(text)?;
        let at = self.place(&at.sheet, at.range)?[0];
        match self.typed(at) {
            Some(n) => Ok((at, n)),
            None => refuse(format!(
                "{} holds no number, so there is nothing to vary.",
                self.model.graph.cell_address(at)
            )),
        }
    }

    /// Whether a formula, a linked source or a pivot gives the value of a cell.
    fn is_calculated(&self, at: CellRef) -> bool {
        match self.model.line(at).map(|line| &line.content) {
            Some(Content::Formula(_)) => true,
            // What shows without being typed comes from an array formula, a source or a pivot.
            None | Some(Content::Blank) => self.session.value_at(at) != CellValue::Blank,
            Some(_) => self.model.result(at).is_some(),
        }
    }

    /// The number or date typed in a cell.
    fn typed(&self, at: CellRef) -> Option<f64> {
        match self.model.line(at)?.content {
            Content::Number(n) => Some(n),
            Content::Date(date) => Some(date.serial()),
            _ => None,
        }
    }

    /// The output cells a call means: those it names, or the watched ones, or those with the role.
    fn outputs(&self, given: Option<&[String]>) -> Result<Vec<CellRef>, Refused> {
        let session = self.session;
        let targets = match given {
            Some(names) => names
                .iter()
                .map(|name| target::resolve(session, name))
                .collect::<Result<Vec<_>, _>>()?,
            None => session.watched().into_iter().map(|(_, at)| at).collect(),
        };
        let mut out = self.cells_of(&targets);
        if out.len() > MOST_OUTPUTS {
            return refuse(format!(
                "That is more than {MOST_OUTPUTS} output cells. Name the few that matter in `outputs`."
            ));
        }
        if out.is_empty() && given.is_none() {
            out = self.by_role();
        }
        match out.is_empty() {
            true => refuse(
                "There is no output to follow: the workbook watches none and no cell has the output \
                 role. Name the cells in `outputs`.",
            ),
            false => Ok(out),
        }
    }

    /// The cells of these ranges that hold a figure, one more than an answer holds at most.
    fn cells_of(&self, targets: &[Target]) -> Vec<CellRef> {
        let mut out: Vec<CellRef> = Vec::new();
        for at in targets {
            let one = at.range.start == at.range.end;
            let Some(sheet) = self.session.index(&at.sheet) else { continue };
            let held = self.session.held(&at.sheet, at.range).into_iter().filter(|(_, line)| {
                !matches!(line.role, Some(Role::Label | Role::Header))
                    && !matches!(line.content, Content::Text(_))
            });
            let cells: Vec<_> = match one {
                true => vec![at.range.start],
                false => held.map(|(pos, _)| pos).collect(),
            };
            for cell in cells {
                let at = CellRef { sheet, cell };
                if !out.contains(&at) {
                    out.push(at);
                }
                if out.len() > MOST_OUTPUTS {
                    return out;
                }
            }
        }
        out
    }

    /// The first formulas with the output role.
    fn by_role(&self) -> Vec<CellRef> {
        let outputs = self.model.lines().filter(|(_, line)| {
            line.role == Some(Role::Output) && matches!(line.content, Content::Formula(_))
        });
        outputs.map(|(at, _)| at).take(USUAL_OUTPUTS).collect()
    }

    /// The last totals, or else the last numbers that no other formula reads. They are most likely the
    /// results of a workbook where nobody chose any. None in a workbook with so many formulas that
    /// finding out takes long, and tells little.
    fn ends(&self) -> Vec<CellRef> {
        let formulas = self.model.lines().filter(|(at, line)| {
            matches!(line.content, Content::Formula(_))
                && matches!(self.session.value_at(*at), CellValue::Number(_))
        });
        let mut cells: Vec<_> = formulas.map(|(at, _)| at).take(MOST_FORMULAS + 1).collect();
        if cells.is_empty() || cells.len() > MOST_FORMULAS {
            return Vec::new();
        }
        let total =
            |at: &&CellRef| self.model.line(**at).is_some_and(sheet_live::session::is_total);
        let totals: Vec<_> = cells.iter().filter(total).copied().collect();
        if !totals.is_empty() {
            return totals[totals.len().saturating_sub(LIKELY_OUTPUTS)..].to_vec();
        }
        // The one for the page does not know who reads what.
        let full = Desk::new(self.session);
        cells.retain(|at| {
            let range = CellRange::cell(at.cell);
            !full.model.graph.is_read(RangeRef { sheet: at.sheet, range })
        });
        cells.split_off(cells.len().saturating_sub(LIKELY_OUTPUTS))
    }

    /// A cell for an answer: its name or address, and the texts beside and above it.
    fn cite(&self, at: CellRef) -> Json<String, Value> {
        let cited = self.model.cite_cell(at);
        let mut out = Json::new();
        out.insert("cell".into(), cited.name.as_ref().unwrap_or(&cited.address).as_str().into());
        if cited.name.is_some() {
            out.insert("at".into(), cited.address.into());
        }
        if let Some(label) = cited.label {
            out.insert("label".into(), label.into());
        }
        if let Some(column) = cited.column {
            out.insert("column".into(), column.into());
        }
        if self.page {
            out.insert("key".into(), self.key(at).into());
        }
        out
    }

    fn key(&self, at: CellRef) -> String {
        self.session.cell_key(&self.session.order()[at.sheet as usize], at.cell)
    }

    /// How a value shows in the number format of a cell.
    fn show(&self, at: CellRef, value: &CellValue) -> String {
        self.session.show(self.model.line(at), value).text
    }

    /// How an input shows, with all its digits where the format would round some off: a table that says
    /// 3.2 for 3.15 misleads.
    fn exact(&self, at: CellRef, n: f64) -> String {
        let shown = self.show(at, &CellValue::Number(n));
        if self.model.is_date(at) {
            return shown;
        }
        let percent = self.is_percent(at);
        let digits: String = shown.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
        let size = if percent { n.abs() * 100.0 } else { n.abs() };
        let same = |read: f64| (read - size).abs() <= 1e-9 * size;
        if digits.parse().is_ok_and(same) {
            return shown;
        }
        match percent {
            true => format!("{}%", read::plain(&CellValue::Number(n * 100.0))),
            false => read::plain(&CellValue::Number(n)),
        }
    }

    fn is_percent(&self, at: CellRef) -> bool {
        self.model.format_code(self.model.format_name(at)).is_some_and(|code| code.contains('%'))
    }

    /// How far a number moved, in its own format and in percent. None when it did not move, or when
    /// the difference of the two says nothing.
    fn change(
        &self,
        at: CellRef,
        from: &CellValue,
        to: &CellValue,
    ) -> Option<(String, Option<String>)> {
        let (CellValue::Number(from), CellValue::Number(to)) = (from, to) else { return None };
        let by = to - from;
        // Sums end in noise beyond the digits that anyone sees.
        if by.abs() <= 1e-12 * from.abs().max(to.abs()) {
            return None;
        }
        let shown = match self.model.is_date(at) {
            true => format!("{by} days"),
            // As "-5%" it would read as a share of what it was.
            false if self.is_percent(at) => {
                self.show(at, &CellValue::Number(by)).replace('%', " points")
            }
            false => self.show(at, &CellValue::Number(by)),
        };
        let shown = if by > 0.0 { format!("+{shown}") } else { shown };
        // A share of a negative number, of a date or of a percentage misleads.
        let relative = *from > 0.0 && !self.model.is_date(at) && !self.is_percent(at);
        Some((shown, relative.then(|| format!("{:+.1}%", by / from * 100.0))))
    }
}

fn is_error(value: &CellValue) -> bool {
    matches!(value, CellValue::Error { .. })
}

fn named(cells: &Named) -> Value {
    let mut out = json!({ "cells": cells.first });
    if cells.count > cells.first.len() {
        out["more"] = (cells.count - cells.first.len()).into();
    }
    out
}

/// The checks that begin to fail and the cells that begin to show an error, when there are any.
fn trouble(out: &mut Json<String, Value>, impact: &Impact) {
    if impact.checks.count > 0 {
        out.insert("checksFailing".into(), named(&impact.checks));
    }
    if impact.errors.count > 0 {
        out.insert("errors".into(), named(&impact.errors));
    }
}
