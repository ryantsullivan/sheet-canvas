//! Whether blank cells below the data change a result. People select whole columns and leave room to
//! grow, and Excel gives the same answer. Needs no workbook: the engine is compared with itself.

use crate::engine;
use crate::workbook::{Result, Value};

pub struct Case {
    /// The formula, with `{}` where the range goes.
    pub formula: &'static str,
    /// What the engine is known to do: "same" or "changes".
    pub known: &'static str,
}

impl Case {
    pub fn example(&self) -> String {
        self.formula.replace("{}", "A1:A8")
    }

    pub fn observe(&self) -> Result<&'static str> {
        let data = [2.0, 5.0, 9.0];
        let exact = format!("={}", self.formula.replace("{}", "A1:A3"));
        let with_room = format!("={}", self.example());
        let (exact, with_room) =
            (engine::evaluate(&data, &exact)?, engine::evaluate(&data, &with_room)?);
        if let Value::Error(error) = &exact {
            return Err(format!("{} is {error} without blanks", self.example()).into());
        }
        Ok(if exact == with_room { "same" } else { "changes" })
    }
}

pub fn all() -> Result<Vec<Case>> {
    let lines = include_str!("../blanks.tsv").lines();
    lines
        .filter(|line| !line.starts_with('#'))
        .map(|line| match line.split_once('\t') {
            Some((formula, known)) => Ok(Case { formula, known }),
            None => Err(format!("blanks.tsv: {line:?} does not have two fields").into()),
        })
        .collect()
}
