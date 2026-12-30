//! Whether functions that take one value run once for each value of a range, as Excel's do. Needs no
//! workbook: `SUM(f(A1:A2))` has to equal `f(A1)+f(A2)`, both worked out by the same engine.

use crate::engine;
use crate::workbook::{Result, Value};

pub struct Case {
    pub name: &'static str,
    /// The formula, with `{}` where the argument goes.
    pub formula: &'static str,
    values: [f64; 2],
    /// What the engine is known to do: "each", "first" or "error".
    pub known: &'static str,
}

impl Case {
    pub fn example(&self) -> String {
        format!("=SUM({})", self.formula.replace("{}", "A1:A2"))
    }

    pub fn observe(&self) -> Result<&'static str> {
        let one_by_one = format!(
            "=({})+({})",
            self.formula.replace("{}", "A1"),
            self.formula.replace("{}", "A2")
        );
        let together = engine::evaluate(&self.values, &self.example())?;
        let separate = engine::evaluate(&self.values, &one_by_one)?;
        match (together, separate) {
            (Value::Number(a), Value::Number(b)) if (a - b).abs() < 1e-9 => Ok("each"),
            (Value::Number(_), Value::Number(_)) => Ok("first"),
            (_, Value::Number(_)) => Ok("error"),
            (_, other) => Err(format!("{one_by_one} gave {other}").into()),
        }
    }
}

pub fn all() -> Result<Vec<Case>> {
    let lines = include_str!("../arrays.tsv").lines();
    lines
        .filter(|line| !line.starts_with('#'))
        .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            [name, formula, a, b, known] => {
                Ok(Case { name, formula, values: [a.parse()?, b.parse()?], known })
            }
            _ => Err(format!("arrays.tsv: {line:?} does not have five fields").into()),
        })
        .collect()
}
