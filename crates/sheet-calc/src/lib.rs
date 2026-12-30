//! The calculation engine of sheet-canvas: the shared `canvas-calc`, which holds IronCalc, behind
//! [`CalcEngine`]. It has no I/O, so it also builds to WebAssembly.
//!
//! Build a binary that uses it with `panic = "unwind"`: a failure inside IronCalc is then an error,
//! and not the end of the process.

use std::collections::{BTreeMap, BTreeSet};

use canvas_calc::{Calc, Cell, Edit, ErrorKind, Input, Name, Range, Sheet, Table, Value, Workbook};
use sheet_model::calc::{
    CalcBook, CalcEngine, CalcError, CellEdit, CellInput, CellRef, Failed, RangeRef, Recalculation,
};
use sheet_model::spark::calculated;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS};

/// One workbook being calculated. New, it has no sheets.
#[derive(Default)]
pub struct Engine {
    /// None for a workbook without sheets, which the shared engine does not take.
    calc: Option<Calc>,
    sheets: u32,
    /// Errors given to cells that the shared engine does not take as they are. It is given another in
    /// their place, and the cell still shows its own. See [`input`].
    typed: BTreeMap<Cell, ErrorCode>,
    /// What `typed` held at the last recalculation, for the cells edited since.
    typed_before: BTreeMap<Cell, Option<ErrorCode>>,
    /// The cells given a value by a load that has not been calculated yet.
    loaded: BTreeSet<Cell>,
    /// Why the library failed part way through a change. Its values cannot be trusted any more.
    broken: Option<CalcError>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the engine has a time zone, by its IANA name such as `Europe/Paris`. A workbook with
    /// another one is calculated in UTC, so a caller can tell the person.
    pub fn knows_timezone(name: &str) -> bool {
        let sheets = vec![Sheet { name: "A".into(), ..Sheet::default() }];
        let timezone = Some(name.to_string());
        Calc::load(&Workbook { sheets, timezone, ..Workbook::default() }).is_ok()
    }

    fn sound(&self) -> Result<(), CalcError> {
        self.broken.clone().map_or(Ok(()), Err)
    }

    /// The workbook, when it has the sheet.
    fn sheet(&self, sheet: u32) -> Result<&Calc, CalcError> {
        self.sound()?;
        self.calc.as_ref().filter(|_| sheet < self.sheets).ok_or(CalcError::NoSheet(sheet))
    }

    fn shown(&self, cell: Cell, value: Value) -> CellValue {
        match (value, self.typed.get(&cell)) {
            (Value::Error(_), Some(typed)) => CellValue::error(*typed),
            (value, _) => cell_value(value),
        }
    }
}

impl CalcEngine for Engine {
    fn load(&mut self, book: &CalcBook) -> Result<(), CalcError> {
        let mut next = Self { sheets: book.sheets.len() as u32, ..Self::default() };
        let timezone = book.timezone.clone().filter(|name| Self::knows_timezone(name));
        let mut workbook = Workbook { timezone, ..Workbook::default() };
        for (at, sheet) in (0..).zip(&book.sheets) {
            let mut cells = Vec::with_capacity(sheet.cells.len());
            for (pos, given) in &sheet.cells {
                let cell = Cell::new(at, pos.row, pos.col);
                let input = input(given);
                // The last entry for a cell counts.
                match typed(given) {
                    Some(code) => next.typed.insert(cell, code),
                    None => next.typed.remove(&cell),
                };
                match input {
                    Input::Blank | Input::Formula(_) => next.loaded.remove(&cell),
                    _ => next.loaded.insert(cell),
                };
                cells.push((cell.row, cell.col, input));
            }
            workbook.sheets.push(Sheet {
                name: sheet.name.clone(),
                cells,
                hidden_rows: rows(&sheet.hidden_rows),
                filtered_rows: rows(&sheet.filtered_rows),
            });
            workbook.unknown.extend(sheet.unknown.iter().map(|r| range(at, *r)));
        }
        workbook.names.extend(book.names.iter().map(|n| Name {
            name: n.name.clone(),
            refers_to: n.formula.clone(),
            sheet: n.sheet,
        }));
        workbook.tables.extend(book.tables.iter().map(|t| Table {
            name: t.name.clone(),
            range: range(t.range.sheet, t.range.range),
            columns: t.columns.clone(),
            header_row: true,
            totals_row: t.totals,
        }));
        if next.sheets > 0 {
            next.calc = Some(Calc::load(&workbook).map_err(failure)?);
        }
        *self = next;
        Ok(())
    }

    fn set_cells(&mut self, edits: &[CellEdit]) -> Result<(), CalcError> {
        self.sound()?;
        if let Some(edit) = edits.iter().find(|edit| edit.at.sheet >= self.sheets) {
            return Err(CalcError::NoSheet(edit.at.sheet));
        }
        let limits = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
        if let Some(edit) = edits.iter().find(|edit| !limits.contains(edit.at.cell)) {
            let CellPos { row, col } = edit.at.cell;
            let message = format!("row {row}, column {col} is outside the sheet");
            return Err(CalcError::Engine(message));
        }
        let Some(calc) = &mut self.calc else { return Ok(()) };
        let changes: Vec<Edit> =
            edits.iter().map(|e| Edit { cell: cell(e.at), input: input(&e.input) }).collect();
        // The edits are sound, so an error means that the library failed.
        calc.set_cells(&changes).map_err(failure).inspect_err(|e| self.broken = Some(e.clone()))?;
        for edit in edits {
            let cell = cell(edit.at);
            let old = match typed(&edit.input) {
                Some(code) => self.typed.insert(cell, code),
                None => self.typed.remove(&cell),
            };
            self.typed_before.entry(cell).or_insert(old);
        }
        Ok(())
    }

    fn recalculate(&mut self) -> Result<Recalculation, CalcError> {
        self.sound()?;
        let Some(calc) = &mut self.calc else { return Ok(Recalculation::default()) };
        let done =
            calc.recalculate().map_err(failure).inspect_err(|e| self.broken = Some(e.clone()))?;
        let mut changed: BTreeSet<Cell> = done.changed.iter().map(|change| change.cell).collect();
        // The shared engine counts from the values given, and sees two typed errors as one.
        for cell in std::mem::take(&mut self.loaded) {
            if calc.value(cell) != Value::Blank {
                changed.insert(cell);
            }
        }
        for (cell, before) in std::mem::take(&mut self.typed_before) {
            if self.typed.get(&cell).copied() != before {
                changed.insert(cell);
            }
        }
        // A cell that was given its error is not one that could not be calculated.
        let failed = done.failed.into_iter().filter(|f| !self.typed.contains_key(&f.cell));
        let failed = failed.map(|f| Failed { at: cell_ref(f.cell), why: f.why });
        Ok(Recalculation {
            changed: changed.into_iter().map(cell_ref).collect(),
            failed: failed.collect(),
        })
    }

    fn value(&self, at: CellRef) -> Result<CellValue, CalcError> {
        let at = cell(at);
        Ok(self.shown(at, self.sheet(at.sheet)?.value(at)))
    }

    fn values(&self, at: RangeRef) -> Result<Vec<Vec<CellValue>>, CalcError> {
        let calc = self.sheet(at.sheet)?;
        let (start, width) = (at.range.start, at.range.cols() as usize);
        let mut rows = vec![vec![CellValue::Blank; width]; at.range.rows() as usize];
        for (cell, value) in calc.read(range(at.sheet, at.range)) {
            let (row, col) = ((cell.row - start.row) as usize, (cell.col - start.col) as usize);
            rows[row][col] = self.shown(cell, value);
        }
        Ok(rows)
    }

    fn precedents(&self, at: CellRef) -> Result<Vec<RangeRef>, CalcError> {
        let read = self.sheet(at.sheet)?.precedents(cell(at)).references;
        Ok(read
            .into_iter()
            .map(|reference| {
                let r = reference.range;
                let (start, end) = (CellPos::new(r.top, r.left), CellPos::new(r.bottom, r.right));
                RangeRef { sheet: r.sheet, range: CellRange::new(start, end) }
            })
            .collect())
    }

    fn dependents(&self, at: CellRef) -> Result<Vec<CellRef>, CalcError> {
        Ok(self.sheet(at.sheet)?.dependents(cell(at)).into_iter().map(cell_ref).collect())
    }

    fn shadow(&self) -> Result<Box<dyn CalcEngine>, CalcError> {
        // What failed cannot be copied. A load still gives the copy numbers.
        let sound = self.calc.as_ref().filter(|_| self.broken.is_none());
        let calc = sound.map(Calc::fork).transpose().map_err(failure)?;
        Ok(Box::new(Self {
            calc,
            sheets: self.sheets,
            typed: self.typed.clone(),
            typed_before: self.typed_before.clone(),
            loaded: self.loaded.clone(),
            broken: self.broken.clone(),
        }))
    }

    fn only_for(&mut self, cells: &[CellRef]) {
        if let Some(calc) = &mut self.calc {
            calc.only_for(&cells.iter().map(|&at| cell(at)).collect::<Vec<_>>());
        }
    }

    fn another(&self) -> Box<dyn CalcEngine> {
        Box::new(Self::new())
    }
}

/// Every row of some ranges of rows.
fn rows(spans: &[(u32, u32)]) -> Vec<u32> {
    spans.iter().flat_map(|(first, last)| *first..=*last).collect()
}

fn failure(error: canvas_calc::CalcError) -> CalcError {
    CalcError::Engine(error.0)
}

fn cell(at: CellRef) -> Cell {
    Cell::new(at.sheet, at.cell.row, at.cell.col)
}

fn cell_ref(cell: Cell) -> CellRef {
    CellRef { sheet: cell.sheet, cell: CellPos::new(cell.row, cell.col) }
}

fn range(sheet: u32, r: CellRange) -> Range {
    Range::new(sheet, (r.start.row, r.start.col), (r.end.row, r.end.col))
}

/// What the shared engine is given for a cell.
///
/// A cell given one of our own errors, such as `#ERROR!` for a line that could not be read, has a value
/// that nobody knows. It becomes a formula that fails, because the engine then keeps `IFERROR`
/// or `COUNT` in another cell from turning it into a number. An error of Excel's that the engine has no
/// name for, such as `#FIELD!`, becomes a plain error, which `IFERROR` may catch.
fn input(given: &CellInput) -> Input {
    match given {
        CellInput::Formula { formula } => Input::Formula(calculated(formula).into_owned()),
        CellInput::Value(value) => match value {
            CellValue::Blank => Input::Blank,
            CellValue::Number(n) if !n.is_finite() => Input::Error(ErrorKind::Num),
            CellValue::Number(n) => Input::Number(*n),
            CellValue::Bool(b) => Input::Bool(*b),
            CellValue::Text(text) => Input::Text(text.clone()),
            CellValue::Error { error: ErrorCode::Unsupported } => Input::formula("=CUBEVALUE()"),
            CellValue::Error { error } if is_ours(*error) => Input::formula("=("),
            CellValue::Error { error } => {
                Input::Error(error_kind(*error).unwrap_or(ErrorKind::Unreadable))
            }
        },
    }
}

fn is_ours(error: ErrorCode) -> bool {
    matches!(error, ErrorCode::Circular | ErrorCode::Unsupported | ErrorCode::Unreadable)
}

/// The error a cell is given, when the shared engine is given another.
fn typed(given: &CellInput) -> Option<ErrorCode> {
    match given {
        CellInput::Value(CellValue::Error { error })
            if is_ours(*error) || error_kind(*error).is_none() =>
        {
            Some(*error)
        }
        _ => None,
    }
}

fn cell_value(value: Value) -> CellValue {
    match value {
        Value::Blank => CellValue::Blank,
        Value::Number(n) => CellValue::number(n),
        Value::Text(text) => CellValue::Text(text),
        Value::Bool(b) => CellValue::Bool(b),
        Value::Error(kind) => {
            CellValue::error(ErrorCode::parse(kind.code()).unwrap_or(ErrorCode::Unreadable))
        }
    }
}

/// Both sides write errors the same way.
fn error_kind(error: ErrorCode) -> Option<ErrorKind> {
    ErrorKind::from_code(error.as_str())
}
