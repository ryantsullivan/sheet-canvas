//! Stands in where no calculation library is linked: typed values are themselves, and every formula
//! is an error rather than a guess.

use std::collections::BTreeMap;

use sheet_model::calc::{
    CalcBook, CalcEngine, CalcError, CellEdit, CellInput, CellRef, Failed, RangeRef, Recalculation,
};
use sheet_model::{CellValue, ErrorCode};

#[derive(Clone, Default)]
pub struct NoCalc {
    inputs: BTreeMap<CellRef, CellInput>,
    values: BTreeMap<CellRef, CellValue>,
}

impl CalcEngine for NoCalc {
    fn load(&mut self, book: &CalcBook) -> Result<(), CalcError> {
        *self = Self::default();
        for (sheet, cells) in (0..).zip(&book.sheets) {
            let cells = cells.cells.iter();
            self.inputs.extend(cells.map(|(cell, i)| (CellRef { sheet, cell: *cell }, i.clone())));
        }
        Ok(())
    }

    fn set_cells(&mut self, edits: &[CellEdit]) -> Result<(), CalcError> {
        for edit in edits {
            match &edit.input {
                CellInput::Value(CellValue::Blank) => self.inputs.remove(&edit.at),
                input => self.inputs.insert(edit.at, input.clone()),
            };
        }
        Ok(())
    }

    fn recalculate(&mut self) -> Result<Recalculation, CalcError> {
        let mut out = Recalculation::default();
        let mut values = BTreeMap::new();
        for (at, input) in &self.inputs {
            let value = match input {
                CellInput::Value(value) => value.clone(),
                CellInput::Formula { .. } => {
                    let why = "this build has no calculation library".to_string();
                    out.failed.push(Failed { at: *at, why });
                    CellValue::error(ErrorCode::Unsupported)
                }
            };
            values.insert(*at, value);
        }
        let old = std::mem::replace(&mut self.values, values);
        let mut touched: Vec<CellRef> = old.keys().chain(self.values.keys()).copied().collect();
        touched.sort();
        touched.dedup();
        out.changed = touched.into_iter().filter(|at| old.get(at) != self.values.get(at)).collect();
        Ok(out)
    }

    fn value(&self, at: CellRef) -> Result<CellValue, CalcError> {
        Ok(self.values.get(&at).cloned().unwrap_or_default())
    }

    fn precedents(&self, _at: CellRef) -> Result<Vec<RangeRef>, CalcError> {
        Ok(Vec::new())
    }

    fn dependents(&self, _at: CellRef) -> Result<Vec<CellRef>, CalcError> {
        Ok(Vec::new())
    }

    fn shadow(&self) -> Result<Box<dyn CalcEngine>, CalcError> {
        Ok(Box::new(self.clone()))
    }

    fn another(&self) -> Box<dyn CalcEngine> {
        Box::new(Self::default())
    }
}
