//! Many values tried on one shadow calculation.

use sheet_live::scenario::Input;
use sheet_live::{Refused, Session};
use sheet_model::calc::{CalcEngine, CellEdit, CellRef};
use sheet_model::cells::Content;
use sheet_model::{CellValue, Date};

/// The threads a table is spread over.
#[cfg(not(target_family = "wasm"))]
const MOST_THREADS: usize = 4;
/// A formula is calculated by recursion, and running out of stack ends the process.
#[cfg(not(target_family = "wasm"))]
const STACK: usize = 16 << 20;

/// Numbers to type into some cells.
pub type Point = Vec<(CellRef, f64)>;

/// What the values are tried on.
enum Bench {
    /// The calculation alone, which is enough and much faster when no pivot is behind the values.
    Calc(Box<dyn CalcEngine>),
    /// The whole workbook, so that pivots follow the inputs too.
    Book(Box<Session>),
}

pub struct Probe {
    bench: Bench,
    /// What each cell to vary holds in the workbook, and what it holds here now.
    inputs: Vec<(CellRef, f64, f64)>,
    outputs: Vec<CellRef>,
}

fn failed(error: impl std::fmt::Display) -> Refused {
    Refused(format!("The calculation failed: {error}"))
}

/// A number typed in a cell, as a date where the cell holds one, which a pivot can group by.
pub fn typed(session: &Session, at: CellRef, n: f64) -> Input {
    let sheet = session.order()[at.sheet as usize].clone();
    let is_date = matches!(
        session.cells(&sheet).get(&at.cell).map(|line| &line.content),
        Some(Content::Date(_))
    );
    let date = Date::from_serial(n).filter(|date| is_date && date.serial() == n);
    Input { sheet, cell: at.cell, content: date.map_or(Content::Number(n), Content::Date) }
}

impl Probe {
    pub fn new(
        session: &Session,
        inputs: &[(CellRef, f64)],
        outputs: &[CellRef],
    ) -> Result<Self, Refused> {
        let cells: Vec<CellRef> = inputs.iter().map(|(at, _)| *at).collect();
        let mut calc = session.calculation()?;
        let bench = match session.reaches_pivots(&cells) {
            true => Bench::Book(Box::new(session.shadow()?)),
            false => {
                calc.only_for(outputs);
                Bench::Calc(calc)
            }
        };
        let inputs = inputs.iter().map(|&(at, n)| (at, n, n)).collect();
        Ok(Self { bench, inputs, outputs: outputs.to_vec() })
    }

    /// The outputs with these numbers in, and the workbook's own in the other inputs.
    pub fn at(&mut self, point: &Point) -> Result<Vec<CellValue>, Refused> {
        let calc = match &mut self.bench {
            Bench::Calc(calc) => calc,
            Bench::Book(book) => {
                let inputs: Vec<Input> = point.iter().map(|&(at, n)| typed(book, at, n)).collect();
                let tried = book.with_inputs(&inputs)?;
                if let Some(problem) = tried.calc_problem() {
                    return Err(failed(problem));
                }
                return Ok(self.outputs.iter().map(|&at| tried.value_at(at)).collect());
            }
        };
        let mut edits = Vec::new();
        for (at, own, now) in &mut self.inputs {
            let next = point.iter().find(|(cell, _)| cell == at).map_or(*own, |(_, n)| *n);
            if next != *now {
                edits.push(CellEdit { at: *at, input: CellValue::number(next).into() });
                *now = next;
            }
        }
        if !edits.is_empty() {
            calc.set_cells(&edits).map_err(failed)?;
            calc.recalculate().map_err(failed)?;
        }
        self.outputs.iter().map(|&at| calc.value(at).map_err(failed)).collect()
    }

    fn all(&mut self, points: &[Point]) -> Result<Vec<Vec<CellValue>>, Refused> {
        points.iter().map(|point| self.at(point)).collect()
    }
}

/// The outputs at every point, in order.
pub fn table(
    session: &Session,
    inputs: &[(CellRef, f64)],
    outputs: &[CellRef],
    points: &[Point],
) -> Result<Vec<Vec<CellValue>>, Refused> {
    #[cfg(not(target_family = "wasm"))]
    {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let threads = cores.min(MOST_THREADS).min(points.len() / 4).max(1);
        if threads > 1 {
            let part = points.len().div_ceil(threads);
            let parts = points
                .chunks(part)
                .map(|points| Ok((Probe::new(session, inputs, outputs)?, points)));
            let parts: Vec<(Probe, &[Point])> = parts.collect::<Result<_, Refused>>()?;
            return std::thread::scope(|scope| {
                let mut running = Vec::new();
                for (mut probe, points) in parts {
                    let builder = std::thread::Builder::new().stack_size(STACK);
                    let work = move || probe.all(points);
                    running.push(builder.spawn_scoped(scope, work).map_err(failed)?);
                }
                let mut out = Vec::with_capacity(points.len());
                for thread in running {
                    out.extend(thread.join().map_err(|_| failed("a thread stopped"))??);
                }
                Ok(out)
            });
        }
    }
    Probe::new(session, inputs, outputs)?.all(points)
}
