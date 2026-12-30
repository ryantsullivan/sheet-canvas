//! The calculation itself: IronCalc behind [`Calc`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use ironcalc_base::Model;
use ironcalc_base::expressions::parser::static_analysis::StaticResult;
use ironcalc_base::expressions::parser::stringify::{to_english_string, to_rc_format};
use ironcalc_base::expressions::parser::{Node, Parser, new_parser_english};
use ironcalc_base::expressions::token::Error;
use ironcalc_base::expressions::types::CellReferenceRC;
use ironcalc_base::expressions::utils::number_to_column;
use ironcalc_base::types::{
    Cell as Stored, DefinedName, FormulaValue, SpillValue, Table as StoredTable, TableColumn,
    TableStyleInfo,
};

use crate::alike::{self, Alike};
use crate::partly::{MANY, MOST_TOUCHED, Resting, year_now};
use crate::refs::{self, Index, NameDef, Names, Place, Problem, Reads, name_key};
use crate::rewrite::{Hidden, Rewrite, UNSURE_NOTE, own_functions};
use crate::text;
use crate::types::*;

/// A workbook that calculates.
///
/// Load it whole, change cells with [`set_cells`](Calc::set_cells), then
/// [`recalculate`](Calc::recalculate). Values read between the two are those of the last
/// recalculation, blank for a formula that has not run yet. Sheets, names, tables and hidden rows are
/// fixed when it loads: to change one, load again.
///
/// IronCalc's own reading of formula text is not relied on beyond parsing it once: the text it writes
/// back drops some brackets, so `=(2&3)*2` would return as `=2&3*2`. The parsed formulas are kept, and
/// copied as they are into a [`fork`](Calc::fork).
pub struct Calc {
    pub(crate) model: Model<'static>,
    parser: Parser<'static>,
    /// One that knows no names or tables, for the formulas of [`Rewrite`].
    own: Parser<'static>,
    templates: HashMap<String, Node>,
    tables: Vec<(Range, String)>,
    pub(crate) sheets: u32,
    names: Arc<Names>,
    pub(crate) unknown: Vec<Range>,
    /// The formulas installed in the model: by sheet and IronCalc's text for them, each position among
    /// the model's formulas with that text, and whether it can give an array.
    installed: HashMap<(u32, String), Vec<(i32, bool)>>,
    /// What the formulas installed so far look like, by sheet, for others that are alike.
    alike: HashMap<(u32, String), Alike>,
    /// The formulas that use names, as written. The model runs them with the names replaced.
    written: HashMap<Cell, Arc<Node>>,
    /// The formulas whose whole columns were cut to `rows`, a power of two past the last row in use.
    cut: HashSet<Cell>,
    rows: u32,
    hidden: Arc<Hidden>,
    /// How many ranges went in for those of each formula with a `SUBTOTAL` over hidden rows.
    pieces: HashMap<Cell, usize>,
    /// The formulas refused because there were too many.
    crowded: HashSet<Cell>,
    /// Formulas that cannot be run. The model holds an error in their place.
    pub(crate) blocked: BTreeMap<Cell, Blocked>,
    /// Formulas that failed as they ran, at the last recalculation.
    pub(crate) failed: Vec<Failed>,
    /// Every cell that depends on a formula that cannot be computed, with the error it shows. Without
    /// this, `IFERROR` or `COUNT` in another cell would turn the failure into a number.
    pub(crate) tainted: HashMap<Cell, ErrorKind>,
    /// The value of every formula and spilled cell at the last recalculation, in order.
    pub(crate) computed: Vec<(Cell, Value)>,
    /// What each cell edited since the last recalculation held then.
    pub(crate) touched: HashMap<Cell, Value>,
    pub(crate) index: OnceLock<Arc<Index>>,
    /// Which formulas rest, once a change was calculated without running all of them.
    pub(crate) resting: Option<Resting>,
    /// The size of every array at the last recalculation, by the cell of its formula.
    pub(crate) arrays: BTreeMap<Cell, (i32, i32)>,
    /// Whether every value of the last recalculation is one to go on from.
    pub(crate) settled: bool,
    /// The year at the last recalculation of everything, when it was the same everywhere.
    pub(crate) year: Option<i64>,
    /// The formulas that have to run, when only some values count. The others keep theirs.
    pub(crate) needed: Option<QuickSet<Cell>>,
    /// How many formulas there have to be for a change to run only those that it reaches.
    pub(crate) many: usize,
    /// Set when IronCalc failed part way through a change, so its state cannot be trusted.
    broken: bool,
}

#[derive(Clone)]
pub(crate) struct Blocked {
    /// The formula as written; `None` when it could not be read.
    node: Option<Arc<Node>>,
    problem: Problem,
}

impl Calc {
    /// Load a workbook. Nothing is computed until [`recalculate`](Calc::recalculate).
    ///
    /// A formula that cannot be read or computed never stops a load: its cell holds an error. A
    /// workbook that makes no sense (two sheets with one name, a cell off the sheet) does.
    pub fn load(book: &Workbook) -> Result<Self, CalcError> {
        guard(|| Self::load_inner(book))
    }

    fn load_inner(book: &Workbook) -> Result<Self, CalcError> {
        let sheets = book.sheets.len() as u32;
        let first =
            book.sheets.first().ok_or_else(|| CalcError::new("A workbook needs a sheet."))?;
        let timezone = book.timezone.as_deref().unwrap_or("UTC");
        // `Model` borrows the names it is made with, so they have to be constants; the real time zone
        // goes into the workbook, which is what the model is then built from.
        let mut model = Model::new_empty("workbook", "en", "UTC", "en").map_err(CalcError)?;
        model
            .rename_sheet_by_index(0, &first.name)
            .map_err(|e| CalcError(format!("Sheet \"{}\": {e}.", first.name)))?;
        for sheet in &book.sheets[1..] {
            model
                .add_sheet(&sheet.name)
                .map_err(|e| CalcError(format!("Sheet \"{}\": {e}.", sheet.name)))?;
        }
        let mut workbook = model.workbook;
        workbook.settings.tz = timezone.to_string();
        for table in &book.tables {
            let stored = store_table(table, book)?;
            if workbook.tables.insert(table.name.clone(), stored).is_some() {
                return Err(CalcError(format!("Two tables are called \"{}\".", table.name)));
            }
        }

        for (name, formula) in own_functions() {
            workbook.defined_names.push(DefinedName { name, formula, sheet_id: None });
        }
        for range in &book.unknown {
            let rows = 1 <= range.top && range.top <= range.bottom && range.bottom <= LAST_ROW;
            let cols = 1 <= range.left && range.left <= range.right && range.right <= LAST_COLUMN;
            if range.sheet >= sheets || !rows || !cols {
                return Err(CalcError::new("A range of unknown values is outside the workbook."));
            }
        }
        let names = read_names(book, &workbook.tables)?;
        let sheet_names: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).collect();
        let own = new_parser_english(sheet_names.clone(), Vec::new(), HashMap::new());
        let known = known_names(book);
        let parser = new_parser_english(sheet_names, known, workbook.tables.clone());
        let cells = book.sheets.iter().flat_map(|sheet| &sheet.cells);
        let last = cells.map(|(row, ..)| *row).max().unwrap_or(0);
        let in_order = |rows: fn(&Sheet) -> &Vec<u32>| {
            let sorted = |sheet| {
                let mut rows = rows(sheet).clone();
                rows.sort_unstable();
                rows
            };
            book.sheets.iter().map(sorted).collect()
        };
        let hidden = Hidden {
            by_hand: in_order(|sheet| &sheet.hidden_rows),
            filtered: in_order(|sheet| &sheet.filtered_rows),
        };
        let mut calc = Self {
            model: Model::from_workbook(workbook, "en").map_err(CalcError)?,
            parser,
            own,
            templates: HashMap::new(),
            tables: book.tables.iter().map(|t| (t.range, t.name.clone())).collect(),
            sheets,
            names: Arc::new(names),
            unknown: book.unknown.clone(),
            installed: HashMap::new(),
            alike: HashMap::new(),
            written: HashMap::new(),
            cut: HashSet::new(),
            rows: rows_for(last),
            hidden: Arc::new(hidden),
            pieces: HashMap::new(),
            crowded: HashSet::new(),
            blocked: BTreeMap::new(),
            failed: Vec::new(),
            tainted: HashMap::new(),
            computed: Vec::new(),
            touched: HashMap::new(),
            index: OnceLock::new(),
            resting: None,
            arrays: BTreeMap::new(),
            settled: false,
            year: None,
            needed: None,
            many: MANY,
            broken: false,
        };
        for (at, sheet) in book.sheets.iter().enumerate() {
            for (row, col, input) in &sheet.cells {
                let cell = Cell::new(at as u32, *row, *col);
                calc.check(cell)?;
                calc.put(cell, input)?;
            }
        }
        Ok(calc)
    }

    /// Change cells. Nothing is computed until [`recalculate`](Calc::recalculate). When any edit names
    /// a cell that does not exist, none is made.
    pub fn set_cells(&mut self, edits: &[Edit]) -> Result<(), CalcError> {
        self.sound()?;
        for edit in edits {
            self.check(edit.cell)?;
        }
        if edits.len() > MOST_TOUCHED {
            self.index = OnceLock::new();
        }
        if edits.iter().any(|edit| matches!(edit.input, Input::Formula(_))) && self.needed.is_some()
        {
            // It can read what has not run for a while.
            (self.needed, self.settled) = (None, false);
        }
        self.guarded(|calc| {
            let pieces = calc.pieces.len();
            for Edit { cell, input } in edits {
                if !calc.touched.contains_key(cell) {
                    let before = calc.value(*cell);
                    calc.touched.insert(*cell, before);
                }
                calc.reindex(*cell, Index::remove);
                calc.clear(*cell)?;
                calc.put(*cell, input)?;
                calc.reindex(*cell, Index::add);
            }
            let last = edits.iter().map(|edit| edit.cell.row).max().unwrap_or(0);
            calc.make_room(last)?;
            if calc.pieces.len() < pieces {
                // There may be room now for those that were refused.
                let crowded = std::mem::take(&mut calc.crowded);
                calc.put_again(crowded.into_iter().collect())?;
            }
            Ok(())
        })
    }

    /// Compute every formula, and say what moved since the last time. After a load that is every
    /// computed cell.
    pub fn recalculate(&mut self) -> Result<Recalc, CalcError> {
        self.sound()?;
        self.guarded(|calc| {
            if let Some(done) = calc.recalculate_reached()? {
                return Ok(done);
            }
            calc.wake_all();
            calc.tainted.clear();
            // Before anything runs, which can take it into the next one.
            calc.year = year_now();
            let mut now = loop {
                calc.model.evaluate();
                let now = calc.compute_list();
                // An array may have spilled past the rows that whole columns were cut to.
                let last = now.iter().map(|(cell, _)| cell.row).max().unwrap_or(0);
                if !calc.make_room(last)? {
                    break now;
                }
            };
            calc.find_failures(&now);
            if !calc.tainted.is_empty() {
                for (cell, value) in &mut now {
                    if let Some(error) = calc.tainted.get(cell) {
                        *value = Value::Error(*error);
                    }
                }
            }
            let changed = calc.changes(&now);
            calc.computed = now;
            calc.touched.clear();
            calc.arrays = calc.arrays_now();
            calc.settled =
                calc.tainted.is_empty() && calc.blocked.is_empty() && calc.unknown.is_empty();
            Ok(Recalc { changed, failed: calc.failed() })
        })
    }

    /// What would move if these edits were made, computed on a copy: this workbook stays as it is.
    pub fn preview(&self, edits: &[Edit]) -> Result<Recalc, CalcError> {
        let mut copy = self.fork()?;
        if !copy.touched.is_empty() || copy.computed.is_empty() {
            copy.recalculate()?;
        }
        copy.set_cells(edits)?;
        copy.recalculate()
    }

    /// An independent copy, for work that must not touch this one: a preview, a scenario, a worker
    /// thread.
    pub fn fork(&self) -> Result<Self, CalcError> {
        self.sound()?;
        if self.settled && self.computed.len() >= self.many {
            // Each copy would work out for itself which formulas a change reaches.
            self.index();
        }
        let model = guard(|| {
            let mut model =
                Model::from_workbook(self.model.workbook.clone(), "en").map_err(CalcError)?;
            // It has read its formulas back from text. Give it the ones that were installed.
            for (to, from) in model.parsed_formulas.iter_mut().zip(&self.model.parsed_formulas) {
                for (to, from) in to.iter_mut().zip(from) {
                    to.0 = from.0.clone();
                }
            }
            Ok(model)
        })?;
        Ok(Self {
            model,
            parser: self.parser.clone(),
            own: self.own.clone(),
            templates: self.templates.clone(),
            tables: self.tables.clone(),
            sheets: self.sheets,
            names: self.names.clone(),
            unknown: self.unknown.clone(),
            // Only a shortcut, and rebuilt as formulas are installed.
            installed: HashMap::new(),
            alike: HashMap::new(),
            written: self.written.clone(),
            cut: self.cut.clone(),
            rows: self.rows,
            hidden: self.hidden.clone(),
            pieces: self.pieces.clone(),
            crowded: self.crowded.clone(),
            blocked: self.blocked.clone(),
            failed: self.failed.clone(),
            tainted: self.tainted.clone(),
            computed: self.computed.clone(),
            touched: self.touched.clone(),
            index: self.index.clone(),
            resting: self.resting.clone(),
            arrays: self.arrays.clone(),
            settled: self.settled,
            year: self.year,
            needed: self.needed.clone(),
            many: self.many,
            broken: false,
        })
    }

    /// The value of a cell; blank for one that does not exist.
    pub fn value(&self, cell: Cell) -> Value {
        if cell.sheet >= self.sheets {
            return Value::Blank;
        }
        self.stored(cell).map_or(Value::Blank, |stored| self.value_of(cell, &stored))
    }

    /// The cells of a range that are not blank, in order.
    pub fn read(&self, range: Range) -> Vec<(Cell, Value)> {
        let Some(sheet) = self.sheet_data(range.sheet) else { return Vec::new() };
        if range.top > range.bottom || range.top > LAST_ROW || range.left > LAST_COLUMN {
            return Vec::new();
        }
        let (left, right) = (range.left as i32, range.right.min(LAST_COLUMN) as i32);
        let bottom = range.bottom.min(LAST_ROW);
        // A whole column names a million rows; ask the sheet which exist.
        let rows: Vec<i32> = if bottom.saturating_sub(range.top) < 1000 {
            (range.top as i32..=bottom as i32).collect()
        } else {
            let mut rows = sheet.rows();
            rows.retain(|r| (range.top..=bottom).contains(&(*r as u32)));
            rows
        };
        let mut found = Vec::new();
        for row in rows {
            for (col, stored) in sheet.cells_in_row_between(row, left, right) {
                let cell = Cell::new(range.sheet, row as u32, col as u32);
                let value = self.value_of(cell, &stored);
                if value != Value::Blank {
                    found.push((cell, value));
                }
            }
        }
        found
    }

    /// The formulas that cannot be computed, and why, in order. Cells that depend on one show the same
    /// error, and are not listed.
    pub fn failed(&self) -> Vec<Failed> {
        let blocked = self.blocked.iter().map(|(cell, Blocked { problem, .. })| Failed {
            cell: *cell,
            error: problem.error,
            uses: problem.uses.clone(),
            why: problem.why.clone(),
        });
        let mut found: Vec<Failed> = blocked.chain(self.failed.iter().cloned()).collect();
        found.sort_by_key(|failed| failed.cell);
        found
    }

    /// What a cell reads directly. A cell an array spilled into reads the array's formula cell.
    pub fn precedents(&self, cell: Cell) -> Precedents {
        if cell.sheet >= self.sheets {
            return Precedents::default();
        }
        if let Some(Stored::SpillCell { a, .. }) = self.stored(cell) {
            let anchor = Cell::new(cell.sheet, a.0 as u32, a.1 as u32);
            let references = vec![Reference { range: anchor.into(), name: None }];
            return Precedents { references, dynamic: false };
        }
        let Some(node) = self.node(cell) else { return Precedents::default() };
        let Reads { references, dynamic, .. } = refs::reads(&node, cell, &self.names);
        Precedents { references, dynamic }
    }

    /// The formulas that read a cell directly, in order. For the formula cell of an array, also those
    /// that read what it spilled. A formula that picks its cells as it runs (`INDIRECT`, `OFFSET`) is
    /// listed only for the cells it names.
    pub fn dependents(&self, cell: Cell) -> Vec<Cell> {
        if self.check(cell).is_err() {
            return Vec::new();
        }
        self.index().readers(self.area(cell))
    }

    /// How many formulas there have to be for a change to run only those that it reaches. The values are
    /// the same either way. For tests, which compare the two on small workbooks.
    #[doc(hidden)]
    pub fn run_reached_from(&mut self, formulas: usize) {
        self.many = formulas;
    }

    /// Whether the last recalculation ran only the formulas that the changes reached.
    #[doc(hidden)]
    pub fn ran_reached(&self) -> bool {
        self.resting.is_some()
    }

    /// Whether the year is about to turn or just did, when everything runs each time.
    #[doc(hidden)]
    pub fn year_turns() -> bool {
        year_now().is_none()
    }

    // ---- inside ----

    /// Takes the formula of a cell into the index, or out of it.
    fn reindex(&mut self, cell: Cell, change: impl Fn(&mut Index, Cell, &Reads)) {
        if self.index.get().is_none() {
            return;
        }
        let Some(node) = self.node(cell) else { return };
        let reads = refs::reads(&node, cell, &self.names);
        if let Some(index) = self.index.get_mut() {
            change(Arc::make_mut(index), cell, &reads);
        }
    }

    pub(crate) fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            Arc::new(Index::build(self.formula_cells().into_iter().filter_map(|at| {
                let node = self.node(at)?;
                Some((at, refs::reads(&node, at, &self.names)))
            })))
        })
    }

    /// The cells a formula's value fills: more than its own when it gives an array.
    pub(crate) fn area(&self, cell: Cell) -> Range {
        let mut area = Range::from(cell);
        if let Some(Stored::ArrayFormula { r: (width, height), .. }) = self.stored(cell) {
            area.right += (width.max(1) - 1) as u32;
            area.bottom += (height.max(1) - 1) as u32;
        }
        area
    }

    /// Find the formulas that ran and still have no value we can stand by, such as one with the wrong
    /// number of arguments, and mark every cell that depends on a failure.
    fn find_failures(&mut self, now: &[(Cell, Value)]) {
        self.failed.clear();
        let mut bad: Vec<(Cell, ErrorKind)> = now
            .iter()
            .filter_map(|(cell, value)| match value {
                Value::Error(
                    e @ (ErrorKind::Unsupported | ErrorKind::Unreadable | ErrorKind::Circular),
                ) => Some((*cell, *e)),
                _ => None,
            })
            .collect();
        if bad.is_empty() && self.blocked.is_empty() && self.unknown.is_empty() {
            return;
        }
        let mut marked = HashMap::new();
        for &range in &self.unknown {
            for reader in self.index().readers(range) {
                self.mark(reader, ErrorKind::Unreadable, &mut marked);
            }
        }
        for (cell, blocked) in &self.blocked {
            self.mark(*cell, blocked.problem.error, &mut marked);
        }
        let circles = self.circles(&bad);
        for &cell in &circles {
            self.mark(cell, ErrorKind::Circular, &mut marked);
            let why = "The formula depends on its own value.".into();
            self.failed.push(Failed { cell, error: ErrorKind::Circular, uses: Vec::new(), why });
        }
        // IronCalc notes the cell where an error began, or nothing when it does not know.
        let mut unsure = Vec::new();
        bad.retain(|(cell, _)| !self.blocked.contains_key(cell));
        for &(cell, error) in bad.iter().filter(|(_, error)| *error != ErrorKind::Circular) {
            let Some(
                Stored::CellFormula { v: FormulaValue::Error { d, .. }, .. }
                | Stored::ArrayFormula { v: FormulaValue::Error { d, .. }, .. },
            ) = self.stored(cell)
            else {
                continue;
            };
            let why = match &d.m[..] {
                "" => "The formula failed.".into(),
                UNSURE_NOTE => {
                    "A criterion looks like a date that Excel may read in another way. Write \
                    it as 7/31/2023, or use DATE."
                        .into()
                }
                _ => d.m,
            };
            let failed = Failed { cell, error, uses: Vec::new(), why };
            let sheet = &self.model.workbook.worksheets[cell.sheet as usize].name;
            if d.o == format!("{sheet}!{}", a1(cell.row, cell.col)) {
                self.mark(cell, error, &mut marked);
                self.failed.push(failed);
            } else if d.o.is_empty() {
                unsure.push(failed);
            }
        }
        // Without a note, it began here if nothing the formula reads has failed.
        unsure.retain(|f| !marked.contains_key(&f.cell) && !self.index().dynamic.contains(&f.cell));
        let readers: HashSet<Cell> =
            unsure.iter().flat_map(|f| self.index().readers(self.area(f.cell))).collect();
        for failed in unsure {
            if !readers.contains(&failed.cell) {
                self.mark(failed.cell, failed.error, &mut marked);
                self.failed.push(failed);
            }
        }
        // The rest picked a failed cell as they ran.
        for (cell, error) in bad {
            self.mark(cell, error, &mut marked);
        }
        // So may these have, without a sign of it. Better to say so than to show a wrong number.
        for &cell in &self.index().hides {
            self.mark(cell, ErrorKind::Unsupported, &mut marked);
        }
        // Nothing at all shows when a cell picked was an unknown one.
        if !self.unknown.is_empty() {
            for &cell in &self.index().dynamic {
                self.mark(cell, ErrorKind::Unreadable, &mut marked);
            }
        }
        self.tainted = marked;
    }

    /// The cells that go round in a circle, out of those that show it: the rest only read one.
    fn circles(&self, bad: &[(Cell, ErrorKind)]) -> Vec<Cell> {
        let mut left: HashSet<Cell> =
            bad.iter().filter(|(_, e)| *e == ErrorKind::Circular).map(|(cell, _)| *cell).collect();
        let readers = |cell: Cell, left: &HashSet<Cell>| -> Vec<Cell> {
            let mut readers = self.index().readers(self.area(cell));
            readers.retain(|reader| left.contains(reader));
            readers
        };
        // Take away the cells that no other reads, until each left is read by another.
        let mut sources: HashMap<Cell, Vec<Cell>> = HashMap::new();
        let mut counts: HashMap<Cell, usize> = HashMap::new();
        for &cell in &left {
            let readers = readers(cell, &left);
            counts.insert(cell, readers.len());
            for reader in readers {
                sources.entry(reader).or_default().push(cell);
            }
        }
        let mut idle: Vec<Cell> =
            counts.iter().filter(|(_, count)| **count == 0).map(|(cell, _)| *cell).collect();
        while let Some(cell) = idle.pop() {
            left.remove(&cell);
            for source in sources.remove(&cell).unwrap_or_default() {
                if let Some(count) = counts.get_mut(&source) {
                    *count -= 1;
                    if *count == 0 {
                        idle.push(source);
                    }
                }
            }
        }
        let mut found: Vec<Cell> = left.into_iter().collect();
        found.sort_unstable();
        found
    }

    /// Mark a cell with an error, and everything downstream of it.
    fn mark(&self, cell: Cell, error: ErrorKind, marked: &mut HashMap<Cell, ErrorKind>) {
        let mut next = vec![cell];
        while let Some(cell) = next.pop() {
            if marked.contains_key(&cell) {
                continue;
            }
            let area = self.area(cell);
            for row in area.top..=area.bottom {
                for col in area.left..=area.right {
                    marked.insert(Cell::new(cell.sheet, row, col), error);
                }
            }
            next.extend(self.index().readers(area));
        }
    }

    /// Empty a cell. This also takes back whatever an array in it had spilled, and makes an array that
    /// had spilled over it spill again.
    fn clear(&mut self, cell: Cell) -> Result<(), CalcError> {
        if let Some(resting) = &mut self.resting {
            resting.formulas.remove(&cell);
            resting.awake.remove(&cell);
        }
        self.model
            .set_user_input(cell.sheet, cell.row as i32, cell.col as i32, String::new())
            .map_err(CalcError)
    }

    /// Put an input in an empty cell.
    fn put(&mut self, cell: Cell, input: &Input) -> Result<(), CalcError> {
        self.blocked.remove(&cell);
        self.written.remove(&cell);
        self.cut.remove(&cell);
        self.pieces.remove(&cell);
        self.crowded.remove(&cell);
        self.tainted.remove(&cell);
        let (sheet, row, col) = (cell.sheet, cell.row as i32, cell.col as i32);
        let done = match input {
            Input::Blank => self.model.set_user_input(sheet, row, col, String::new()),
            Input::Number(n) if n.is_finite() => {
                self.model.update_cell_with_number(sheet, row, col, *n)
            }
            Input::Number(_) => return self.put_error(cell, Error::NUM),
            Input::Text(t) => self.model.update_cell_with_text(sheet, row, col, t),
            Input::Bool(b) => self.model.update_cell_with_bool(sheet, row, col, *b),
            Input::Error(kind) => return self.put_error(cell, error_from(*kind)),
            Input::Formula(text) => return self.put_formula(cell, text),
        };
        done.map_err(CalcError)
    }

    fn put_error(&mut self, cell: Cell, error: Error) -> Result<(), CalcError> {
        let sheet = self.model.workbook.worksheet_mut(cell.sheet).map_err(CalcError)?;
        sheet.set_cell_with_error(cell.row as i32, cell.col as i32, error, 0).map_err(CalcError)
    }

    fn put_formula(&mut self, cell: Cell, text: &str) -> Result<(), CalcError> {
        let Some(shape) = alike::shape(text, cell) else { return self.read_formula(cell, text) };
        let key = (cell.sheet, shape);
        match self.alike.get(&key).cloned() {
            Some(Alike { node, replaced, stored: Some((formula, array)) }) => {
                self.place(cell, formula, array)?;
                if replaced {
                    self.written.insert(cell, node);
                }
                #[cfg(debug_assertions)]
                self.check_alike(cell, text)?;
                Ok(())
            }
            Some(Alike { node, .. }) => {
                let sheet = self.model.workbook.worksheets[cell.sheet as usize].name.clone();
                let at = CellReferenceRC { sheet, row: cell.row as i32, column: cell.col as i32 };
                self.put_node(cell, node, &at)
            }
            None => {
                self.read_formula(cell, text)?;
                if self.blocked.contains_key(&cell) {
                    return Ok(());
                }
                let Some(node) = self.node(cell) else { return Ok(()) };
                let stored = self.stored(cell).and_then(|stored| {
                    let array = matches!(stored, Stored::ArrayFormula { .. });
                    let formula = stored.get_formula()?;
                    let run = &self.model.parsed_formulas[cell.sheet as usize][formula as usize].0;
                    let same = !self.cut.contains(&cell)
                        && alike::runs_alike(&node, run, cell.sheet, &self.names);
                    same.then_some((formula, array))
                });
                let replaced = self.written.contains_key(&cell);
                self.alike.insert(key, Alike { node, replaced, stored });
                Ok(())
            }
        }
    }

    /// Checks that a formula is stored as it is when it is read by itself.
    #[cfg(debug_assertions)]
    fn check_alike(&mut self, cell: Cell, text: &str) -> Result<(), CalcError> {
        let now = |calc: &Self| (calc.stored(cell), calc.node(cell), calc.cut.contains(&cell));
        let quick = now(self);
        self.read_formula(cell, text)?;
        assert!(quick == now(self), "{text} in {cell:?}");
        Ok(())
    }

    /// Reads a formula, and puts it in an empty cell.
    fn read_formula(&mut self, cell: Cell, text: &str) -> Result<(), CalcError> {
        let sheet = &self.model.workbook.worksheets[cell.sheet as usize].name;
        let at =
            CellReferenceRC { sheet: sheet.clone(), row: cell.row as i32, column: cell.col as i32 };
        let here = self.tables.iter().find(|(range, _)| range.contains(cell)).map(|(_, name)| name);
        let workbook = &self.model.workbook;
        let here = here.and_then(|name| workbook.tables.get(name));
        let sheets = workbook.worksheets.iter().map(|s| &s.name[..]);
        let node = parse(&mut self.parser, text, &at, sheets, &workbook.tables, here);
        match node {
            Ok(node) => self.put_node(cell, Arc::new(node), &at),
            Err(problem) => self.block(cell, None, problem),
        }
    }

    /// Work out what to run for a formula, and put it in an empty cell.
    fn put_node(
        &mut self,
        cell: Cell,
        node: Arc<Node>,
        at: &CellReferenceRC,
    ) -> Result<(), CalcError> {
        let mut rewrite =
            Rewrite::new(&mut self.own, &mut self.templates, at, cell, self.rows, &self.hidden);
        let run = refs::resolve(&node, cell.sheet, &self.names, Place::Cell).and_then(|named| {
            if let Some(named) = &named {
                refs::runnable(named)?;
            }
            let changed = rewrite.run(named.as_ref().unwrap_or(&node))?.or(named);
            if let Some(run) = &changed {
                refs::runnable(run)?;
            }
            Ok(changed)
        });
        let (cut, pieces) = (rewrite.cut, rewrite.pieces);
        let run = run.and_then(|run| {
            self.pieces.remove(&cell);
            if pieces > 0 {
                if pieces + self.pieces.values().sum::<usize>() > MOST_PIECES {
                    self.crowded.insert(cell);
                    return Err(Problem::unsupported(
                        "SUBTOTAL is used over too many separate stretches of visible rows.",
                    ));
                }
                self.pieces.insert(cell, pieces);
            }
            Ok(run)
        });
        match run {
            Ok(None) => self.install(cell, node, at),
            Ok(Some(run)) => {
                self.written.insert(cell, node);
                if cut {
                    self.cut.insert(cell);
                }
                self.install(cell, Arc::new(run), at)
            }
            Err(problem) => self.block(cell, Some(node), problem),
        }
    }

    fn block(
        &mut self,
        cell: Cell,
        node: Option<Arc<Node>>,
        problem: Problem,
    ) -> Result<(), CalcError> {
        self.put_error(cell, error_from(problem.error))?;
        self.blocked.insert(cell, Blocked { node, problem });
        Ok(())
    }

    /// Let whole columns reach a row, and say whether any formula had to change for it.
    fn make_room(&mut self, row: u32) -> Result<bool, CalcError> {
        if row <= self.rows {
            return Ok(false);
        }
        self.rows = rows_for(row);
        let cells: Vec<Cell> = std::mem::take(&mut self.cut).into_iter().collect();
        let any = !cells.is_empty();
        self.put_again(cells)?;
        Ok(any)
    }

    /// Work out again what to run for formulas that were changed or refused.
    fn put_again(&mut self, mut cells: Vec<Cell>) -> Result<(), CalcError> {
        cells.sort_unstable();
        for cell in cells {
            let refused = self.blocked.remove(&cell).and_then(|blocked| blocked.node);
            let Some(node) = self.written.remove(&cell).or(refused) else { continue };
            let sheet = self.model.workbook.worksheets[cell.sheet as usize].name.clone();
            let at = CellReferenceRC { sheet, row: cell.row as i32, column: cell.col as i32 };
            self.clear(cell)?;
            self.put_node(cell, node, &at)?;
        }
        Ok(())
    }

    /// Put a parsed formula in the model.
    fn install(
        &mut self,
        cell: Cell,
        run: Arc<Node>,
        at: &CellReferenceRC,
    ) -> Result<(), CalcError> {
        let sheet = cell.sheet as usize;
        let key = (cell.sheet, to_rc_format(&run));
        let same = self.installed.get(&key).and_then(|list| {
            let formulas = &self.model.parsed_formulas[sheet];
            list.iter().find(|(formula, _)| *formulas[*formula as usize].0 == *run).copied()
        });
        if let Some((formula, array)) = same {
            return self.place(cell, formula, array);
        }
        // IronCalc keeps to itself how it tells a formula that can give an array, which has to be
        // stored as one. So it is given the text, and what it makes of it is then put right.
        let text = format!("={}", to_english_string(&run, at));
        let before = self.model.parsed_formulas[sheet].len();
        self.model
            .update_cell_with_formula(cell.sheet, at.row, at.column, text)
            .map_err(CalcError)?;
        let stored = self.stored(cell);
        let missing = || CalcError::new("The formula could not be stored.");
        let mut formula = stored.as_ref().and_then(Stored::get_formula).ok_or_else(missing)?;
        let read = &self.model.parsed_formulas[sheet][formula as usize].0;
        let unread = matches!(**read, Node::ParseErrorKind { .. });
        let array = unread || matches!(stored, Some(Stored::ArrayFormula { .. }));
        if **read != *run {
            // The text lost something.
            let formulas = &mut self.model.parsed_formulas[sheet];
            if formulas.len() > before {
                formulas[formula as usize].0 = run;
            } else {
                // And another formula has the same. This one gets a place of its own, under a text that
                // no formula has.
                let worksheet = self.model.workbook.worksheet_mut(cell.sheet).map_err(CalcError)?;
                formula = worksheet.shared_formulas.len() as i32;
                worksheet.shared_formulas.push(format!("\u{0}{formula}"));
                formulas.push((run, StaticResult::Unknown));
            }
            self.place(cell, formula, array)?;
        }
        if let Some(resting) = &mut self.resting {
            resting.awake.insert(cell);
        }
        self.installed.entry(key).or_default().push((formula, array));
        Ok(())
    }

    fn place(&mut self, cell: Cell, formula: i32, array: bool) -> Result<(), CalcError> {
        if let Some(resting) = &mut self.resting {
            resting.awake.insert(cell);
        }
        let sheet = self.model.workbook.worksheet_mut(cell.sheet).map_err(CalcError)?;
        let (row, col) = (cell.row as i32, cell.col as i32);
        if array {
            sheet.set_cell_with_dynamic_formula(row, col, formula, 0, 1, 1).map_err(CalcError)
        } else {
            sheet.set_cell_with_formula(row, col, formula, 0).map_err(CalcError)
        }
    }

    /// The parsed formula of a cell, as written, if it has one that could be read.
    fn node(&self, cell: Cell) -> Option<Arc<Node>> {
        if let Some(blocked) = self.blocked.get(&cell) {
            return blocked.node.clone();
        }
        if let Some(written) = self.written.get(&cell) {
            return Some(written.clone());
        }
        let resting = self.resting.as_ref().and_then(|resting| resting.formulas.get(&cell));
        let formula = match resting {
            Some(formula) => formula.f,
            None => self.stored(cell)?.get_formula()?,
        };
        let (node, _) =
            self.model.parsed_formulas.get(cell.sheet as usize)?.get(formula as usize)?;
        Some(node.clone())
    }

    pub(crate) fn stored(&self, cell: Cell) -> Option<Stored> {
        let sheet = self.model.workbook.worksheets.get(cell.sheet as usize)?;
        let stored = sheet.sheet_data.cell(i32::try_from(cell.row).ok()?, cell.col as i32)?;
        Some(stored.into_owned())
    }

    pub(crate) fn sheet_data(&self, sheet: u32) -> Option<&ironcalc_base::types::SheetData> {
        Some(&self.model.workbook.worksheets.get(sheet as usize)?.sheet_data)
    }

    fn value_of(&self, cell: Cell, stored: &Stored) -> Value {
        if let Some(error) = self.tainted.get(&cell) {
            return Value::Error(*error);
        }
        match stored {
            Stored::EmptyCell { .. } => Value::Blank,
            Stored::BooleanCell { v, .. } => Value::Bool(*v),
            Stored::NumberCell { v, .. } => Value::Number(*v),
            Stored::ErrorCell { ei, .. } => Value::Error(kind_from(ei)),
            Stored::SharedString { si, .. } => self
                .model
                .workbook
                .shared_strings
                .get(*si as usize)
                .map_or(Value::Blank, |s| Value::Text(s.clone())),
            Stored::CellFormula { v, .. } | Stored::ArrayFormula { v, .. } => match v {
                FormulaValue::Unevaluated => Value::Blank,
                FormulaValue::Boolean(b) => Value::Bool(*b),
                FormulaValue::Number(n) => Value::Number(*n),
                FormulaValue::Text(t) => Value::Text(t.clone()),
                FormulaValue::Error { ei, .. } => Value::Error(kind_from(ei)),
            },
            Stored::SpillCell { v, .. } => match v {
                SpillValue::Boolean(b) => Value::Bool(*b),
                SpillValue::Number(n) => Value::Number(*n),
                SpillValue::Text(t) => Value::Text(t.clone()),
                SpillValue::Error(ei) => Value::Error(kind_from(ei)),
            },
        }
    }

    /// Every cell with a formula, blocked ones included. Not in order.
    pub(crate) fn formula_cells(&self) -> Vec<Cell> {
        let mut found: Vec<Cell> = self.blocked.keys().copied().collect();
        found.extend(self.resting.iter().flat_map(|resting| resting.formulas.keys()));
        for sheet in 0..self.sheets {
            let cells = self.sheet_data(sheet).into_iter().flat_map(|data| data.cells());
            for (row, col, stored) in cells {
                if stored.has_formula() {
                    found.push(Cell::new(sheet, row as u32, col as u32));
                }
            }
        }
        found
    }

    /// Every cell whose value a formula makes, in order, with that value.
    fn compute_list(&self) -> Vec<(Cell, Value)> {
        let mut found = Vec::with_capacity(self.computed.len());
        for sheet in 0..self.sheets {
            let cells = self.sheet_data(sheet).into_iter().flat_map(|data| data.cells());
            for (row, col, stored) in cells {
                let cell = Cell::new(sheet, row as u32, col as u32);
                let made = match &*stored {
                    Stored::CellFormula { .. }
                    | Stored::ArrayFormula { .. }
                    | Stored::SpillCell { .. } => true,
                    Stored::ErrorCell { .. } => self.blocked.contains_key(&cell),
                    _ => false,
                };
                if made {
                    found.push((cell, self.value_of(cell, &stored)));
                }
            }
        }
        found
    }

    /// Compare the last recalculation with this one. Both lists are in order.
    fn changes(&self, now: &[(Cell, Value)]) -> Vec<Change> {
        let mut changed = Vec::new();
        let mut note = |cell: Cell, before: &Value, after: &Value| {
            if before != after {
                changed.push(Change { cell, before: before.clone(), after: after.clone() });
            }
        };
        let mut old = self.computed.iter().peekable();
        let mut new = now.iter().peekable();
        loop {
            match (old.peek(), new.peek()) {
                (Some((a, before)), Some((b, after))) if a == b => {
                    note(*a, before, after);
                    old.next();
                    new.next();
                }
                // No formula makes this cell any more: it was overwritten, or a spill shrank.
                (Some((a, before)), b) if b.is_none_or(|(b, _)| a < b) => {
                    note(*a, before, &self.value(*a));
                    old.next();
                }
                (_, Some((b, after))) => {
                    note(*b, self.touched.get(b).unwrap_or(&Value::Blank), after);
                    new.next();
                }
                (_, None) => break,
            }
        }
        let made = |list: &[(Cell, Value)], cell: &Cell| {
            list.binary_search_by(|(other, _)| other.cmp(cell)).is_ok()
        };
        for (cell, before) in &self.touched {
            if !made(&self.computed, cell) && !made(now, cell) {
                note(*cell, before, &self.value(*cell));
            }
        }
        changed.sort_unstable_by_key(|change| change.cell);
        changed
    }

    fn check(&self, cell: Cell) -> Result<(), CalcError> {
        if cell.sheet >= self.sheets {
            return Err(CalcError(format!(
                "There is no sheet {}: the workbook has {}.",
                cell.sheet, self.sheets
            )));
        }
        if !(1..=LAST_ROW).contains(&cell.row) || !(1..=LAST_COLUMN).contains(&cell.col) {
            return Err(CalcError(format!(
                "Row {}, column {} is outside the sheet.",
                cell.row, cell.col
            )));
        }
        Ok(())
    }

    fn sound(&self) -> Result<(), CalcError> {
        if self.broken {
            return Err(CalcError::new(
                "The calculation failed earlier. Load the workbook again to go on.",
            ));
        }
        Ok(())
    }

    /// Run a change; when it fails part way, refuse to go on from what it left behind.
    fn guarded<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<T, CalcError>,
    ) -> Result<T, CalcError> {
        let done = guard(|| work(self));
        self.broken = done.is_err();
        done
    }
}

/// The most ranges that all the `SUBTOTAL`s over hidden rows may be split into. Each takes about 10 µs
/// and 100 bytes, and a running count down a filtered list has as many as half the square of its rows.
const MOST_PIECES: usize = 200_000;

/// How many rows whole columns are cut to when the last row in use is this one.
fn rows_for(last: u32) -> u32 {
    last.saturating_add(1).next_power_of_two().clamp(1024, LAST_ROW)
}

/// Turn a panic inside IronCalc into an error. This needs a build that unwinds: with
/// `panic = "abort"`, and in WebAssembly, a panic ends the process or the instance instead.
fn guard<T>(work: impl FnOnce() -> Result<T, CalcError>) -> Result<T, CalcError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        Err(CalcError::new(
            "The calculation failed on this workbook. Undo the last change and retry.",
        ))
    })
}

/// Parse the formula of a cell or a name, with or without a leading `=`.
fn parse<'a>(
    parser: &mut Parser,
    text: &'a str,
    at: &CellReferenceRC,
    sheets: impl Iterator<Item = &'a str> + Clone,
    tables: &HashMap<String, StoredTable>,
    here: Option<&StoredTable>,
) -> Result<Node, Problem> {
    let body = text.trim();
    let body = body.strip_prefix('=').unwrap_or(body).trim();
    refs::readable(body)?;
    let body = text::canonical(body, sheets, tables, here)?;
    // IronCalc reads one expression and ignores what follows it. In brackets, anything left over is an
    // error.
    let mut node = parser.parse(&format!("({body})"), at);
    // Before anything that goes through it by recursion.
    refs::runnable(&node)?;
    if body.to_lowercase().contains("let") {
        refs::hide_names(&mut node);
    }
    Ok(node)
}

/// The names as IronCalc's parser takes them: name, sheet, and a formula it only passes on.
fn known_names(book: &Workbook) -> Vec<(String, Option<u32>, String)> {
    book.names.iter().map(|n| (n.name.clone(), n.sheet, String::new())).collect()
}

/// Read the defined names, and replace the names within them.
fn read_names(book: &Workbook, tables: &HashMap<String, StoredTable>) -> Result<Names, CalcError> {
    let sheet_names = book.sheets.iter().map(|s| s.name.clone()).collect();
    let mut parser = new_parser_english(sheet_names, known_names(book), tables.clone());
    let mut names = Names::new();
    // The names that can be settled, and the sheet of each that could be read.
    let mut ready = Vec::new();
    let mut homes = HashMap::new();
    for Name { name, refers_to, sheet } in &book.names {
        let home = sheet.unwrap_or(0);
        let Some(home) = book.sheets.get(home as usize) else {
            return Err(CalcError(format!(
                "The name \"{name}\" belongs to a sheet that is missing."
            )));
        };
        let at = CellReferenceRC { sheet: home.name.clone(), row: 1, column: 1 };
        let key = name_key(*sheet, name);
        let row = "It means the table row of the formula that uses it.";
        let sheets = book.sheets.iter().map(|s| &s.name[..]);
        let read = parse(&mut parser, refers_to, &at, sheets, tables, None);
        let (written, run) = match read {
            Ok(_) if names_a_table_row(refers_to) => {
                (Node::EmptyArgKind, Err(Problem::unsupported(row)))
            }
            Ok(node) => {
                homes.insert(key.clone(), sheet.unwrap_or(0));
                (node, Err(Problem::unsupported("It refers to itself, or to a name that does.")))
            }
            Err(problem) => (Node::EmptyArgKind, Err(problem)),
        };
        let def = NameDef { name: name.clone(), written, run, size: 0 };
        if names.insert(key, def).is_some() {
            return Err(CalcError(format!("The name \"{name}\" is defined twice.")));
        }
    }
    // Names can use names, in any order. Settle each once those it uses are; the ones that go round in a
    // circle never are.
    let mut waits = HashMap::new();
    let mut users: HashMap<_, Vec<_>> = HashMap::new();
    for (key, home) in &homes {
        let mut used = refs::names_used(&names[key].written, *home, &names);
        used.retain(|used| homes.contains_key(used));
        if used.is_empty() {
            ready.push(key.clone());
        }
        waits.insert(key.clone(), used.len());
        for used in used {
            users.entry(used).or_default().push(key.clone());
        }
    }
    while let Some(key) = ready.pop() {
        let written = &names[&key].written;
        let settled = refs::resolve(written, homes[&key], &names, Place::Name).and_then(|run| {
            let run = run.unwrap_or_else(|| written.clone());
            refs::runnable(&run).map(|size| (run, size))
        });
        if let Some(def) = names.get_mut(&key) {
            match settled {
                Ok((run, size)) => (def.run, def.size) = (Ok(run), size),
                Err(problem) => def.run = Err(problem),
            }
        }
        for user in users.remove(&key).unwrap_or_default() {
            if let Some(left) = waits.get_mut(&user) {
                *left -= 1;
                if *left == 0 {
                    ready.push(user);
                }
            }
        }
    }
    Ok(names)
}

/// Whether a formula has a reference to its own table row, `[@Amount]` or `[#This Row]`, outside text.
fn names_a_table_row(formula: &str) -> bool {
    formula.split('"').step_by(2).any(|part| {
        let part = part.to_lowercase();
        part.contains("[@") || part.contains("#this row")
    })
}

/// A cell's address, such as `B7`.
fn a1(row: u32, col: u32) -> String {
    format!("{}{row}", number_to_column(col as i32).unwrap_or_default())
}

fn store_table(table: &Table, book: &Workbook) -> Result<StoredTable, CalcError> {
    let name = &table.name;
    let r = table.range;
    let sheet = book
        .sheets
        .get(r.sheet as usize)
        .ok_or_else(|| CalcError(format!("The table \"{name}\" is on a sheet that is missing.")))?;
    let inside = 1 <= r.top
        && r.top <= r.bottom
        && r.bottom <= LAST_ROW
        && 1 <= r.left
        && r.left <= r.right
        && r.right <= LAST_COLUMN;
    if !inside {
        return Err(CalcError(format!("The table \"{name}\" has a range outside the sheet.")));
    }
    if r.bottom - r.top < u32::from(table.header_row) + u32::from(table.totals_row) {
        return Err(CalcError(format!("The table \"{name}\" has no rows of data.")));
    }
    if table.columns.len() as u32 != r.right - r.left + 1 {
        return Err(CalcError(format!(
            "The table \"{name}\" names {} columns but its range has {}.",
            table.columns.len(),
            r.right - r.left + 1
        )));
    }
    let columns = table.columns.iter().enumerate().map(|(at, column)| TableColumn {
        id: at as u32 + 1,
        name: column.clone(),
        ..TableColumn::default()
    });
    Ok(StoredTable {
        name: name.clone(),
        display_name: name.clone(),
        sheet_name: sheet.name.clone(),
        reference: format!("{}:{}", a1(r.top, r.left), a1(r.bottom, r.right)),
        totals_row_count: u32::from(table.totals_row),
        header_row_count: u32::from(table.header_row),
        header_row_dxf_id: None,
        data_dxf_id: None,
        totals_row_dxf_id: None,
        columns: columns.collect(),
        style_info: TableStyleInfo::default(),
        has_filters: false,
    })
}

fn kind_from(error: &Error) -> ErrorKind {
    match error {
        Error::NULL => ErrorKind::Null,
        Error::DIV => ErrorKind::Div0,
        Error::VALUE => ErrorKind::Value,
        Error::REF => ErrorKind::Ref,
        Error::NAME => ErrorKind::Name,
        Error::NUM => ErrorKind::Num,
        Error::NA => ErrorKind::Na,
        Error::SPILL => ErrorKind::Spill,
        Error::CALC => ErrorKind::Calc,
        Error::CIRC => ErrorKind::Circular,
        Error::NIMPL => ErrorKind::Unsupported,
        Error::ERROR => ErrorKind::Unreadable,
    }
}

fn error_from(kind: ErrorKind) -> Error {
    match kind {
        ErrorKind::Null => Error::NULL,
        ErrorKind::Div0 => Error::DIV,
        ErrorKind::Value => Error::VALUE,
        ErrorKind::Ref => Error::REF,
        ErrorKind::Name => Error::NAME,
        ErrorKind::Num => Error::NUM,
        ErrorKind::Na => Error::NA,
        ErrorKind::Spill => Error::SPILL,
        ErrorKind::Calc => Error::CALC,
        ErrorKind::Circular => Error::CIRC,
        ErrorKind::Unsupported => Error::NIMPL,
        ErrorKind::Unreadable => Error::ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_an_error_and_stops_the_workbook() {
        let sheets = vec![Sheet { name: "S".into(), ..Sheet::default() }];
        let mut calc = Calc::load(&Workbook { sheets, ..Workbook::default() }).unwrap();
        let failed: Result<(), _> = calc.guarded(|_| panic!("as IronCalc might"));
        assert!(failed.unwrap_err().0.contains("failed"));
        assert!(calc.recalculate().unwrap_err().0.contains("Load the workbook again"));
        assert!(calc.fork().is_err());
    }
}
