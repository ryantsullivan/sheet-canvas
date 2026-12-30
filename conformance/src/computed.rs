//! Whether functions that take a range give the same result for a calculated list, as in
//! `COUNT(IF(A1:A9>2,A1:A9))`. Needs no workbook: the engine is compared with itself.

use crate::engine;
use crate::workbook::{Result, Value};

pub struct Case {
    /// The formula, with `{}` where the range goes.
    pub formula: &'static str,
    /// What the engine is known to do: "same", "wrong" or "error".
    pub known: &'static str,
}

impl Case {
    pub fn example(&self) -> String {
        self.formula.replace("{}", "(A1:A3*1)")
    }

    pub fn observe(&self) -> Result<&'static str> {
        let data = [2.0, 5.0, 9.0];
        let range = engine::evaluate(&data, &format!("={}", self.formula.replace("{}", "A1:A3")))?;
        let computed = engine::evaluate(&data, &format!("={}", self.example()))?;
        Ok(match (range, computed) {
            (Value::Error(error), _) => {
                return Err(format!("{} is {error} for a range", self.formula).into());
            }
            (_, Value::Error(_)) => "error",
            (Value::Number(a), Value::Number(b)) if (a - b).abs() < 1e-9 => "same",
            (a, b) if a == b => "same",
            _ => "wrong",
        })
    }
}

pub fn all() -> Result<Vec<Case>> {
    let lines = include_str!("../computed.tsv").lines();
    lines
        .filter(|line| !line.starts_with('#'))
        .map(|line| match line.split_once('\t') {
            Some((formula, known)) => Ok(Case { formula, known }),
            None => Err(format!("computed.tsv: {line:?} does not have two fields").into()),
        })
        .collect()
}
