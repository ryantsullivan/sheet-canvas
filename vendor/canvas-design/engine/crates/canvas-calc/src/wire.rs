//! The JSON a canvas page speaks to the WebAssembly build. One [`Session`] holds one workbook.
//!
//! A request is `{ "op": …, … }`; the answer is `{ "ok": … }` or `{ "error": "…" }`.
//!
//! | `op`          | Request    | Answer                                                      |
//! | ------------- | ---------- | ----------------------------------------------------------- |
//! | `load`        | `workbook` | [`Recalc`]: the workbook is loaded and computed              |
//! | `apply`       | `edits`    | [`Recalc`]: the edits are made and everything is computed     |
//! | `recalculate` |            | [`Recalc`], for `NOW()`, `RAND()` and the like               |
//! | `preview`     | `edits`    | [`Recalc`], as if the edits were made                        |
//! | `read`        | `range`    | `[row, col, value]` for each cell that is not blank          |
//! | `precedents`  | `cell`     | [`Precedents`]                                              |
//! | `dependents`  | `cell`     | the cells                                                   |

use serde::{Deserialize, Serialize};

#[allow(unused_imports)] // Named in the documentation above.
use crate::types::{Precedents, Recalc};
use crate::{Calc, CalcError, Cell, Edit, Range, Workbook};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Load { workbook: Workbook },
    Apply { edits: Vec<Edit> },
    Recalculate,
    Preview { edits: Vec<Edit> },
    Read { range: Range },
    Precedents { cell: Cell },
    Dependents { cell: Cell },
}

/// One workbook, spoken to in JSON.
#[derive(Default)]
pub struct Session {
    calc: Option<Calc>,
}

impl Session {
    /// Answer one request.
    pub fn answer(&mut self, request: &str) -> String {
        let answer = serde_json::from_str(request)
            .map_err(|e| CalcError(format!("The request cannot be read: {e}.")))
            .and_then(|request| self.run(request));
        match answer {
            Ok(ok) => format!("{{\"ok\":{ok}}}"),
            Err(e) => serde_json::json!({ "error": e.0 }).to_string(),
        }
    }

    fn run(&mut self, request: Request) -> Result<String, CalcError> {
        if let Request::Load { workbook } = request {
            // A failed load leaves the workbook that was there.
            let mut calc = Calc::load(&workbook)?;
            let first = calc.recalculate()?;
            self.calc = Some(calc);
            return json(&first);
        }
        let calc = self.calc.as_mut().ok_or_else(|| CalcError::new("Load a workbook first."))?;
        match request {
            Request::Load { .. } => unreachable!("handled above"),
            Request::Apply { edits } => {
                calc.set_cells(&edits)?;
                json(&calc.recalculate()?)
            }
            Request::Recalculate => json(&calc.recalculate()?),
            Request::Preview { edits } => json(&calc.preview(&edits)?),
            Request::Read { range } => {
                let cells = calc.read(range);
                json(&cells.iter().map(|(c, v)| (c.row, c.col, v)).collect::<Vec<_>>())
            }
            Request::Precedents { cell } => json(&calc.precedents(cell)),
            Request::Dependents { cell } => json(&calc.dependents(cell)),
        }
    }
}

fn json(value: &impl Serialize) -> Result<String, CalcError> {
    serde_json::to_string(value)
        .map_err(|e| CalcError(format!("The answer cannot be written: {e}.")))
}
