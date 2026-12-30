//! Which cells each formula reads, and which formulas read a cell. Built from the formulas alone, so it
//! is the same whichever library calculates them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use sheet_model::address::col_name;
use sheet_model::calc::{CalcBook, CalcTable, CellInput, CellRef, RangeRef};
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, CellValue, MAX_COLS, MAX_ROWS};

use crate::parse::{Area, Expr, Kind, Op, ParseError, Sheets, TableRef, TableRows, parse};

/// Something a formula reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub range: RangeRef,
    /// The defined name it was reached through.
    pub via: Option<Arc<str>>,
    /// Where the formula says so, in bytes.
    pub span: Range<usize>,
    /// The formula only asks where the range is or how large, as `ROWS(A1:A9)` does, so its values
    /// do not matter.
    pub place_only: bool,
}

/// A formula and what it reads directly.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub text: String,
    /// In the order the formula names them, each range once.
    pub reads: Vec<Read>,
    /// It also picks cells as it runs (`INDIRECT`, `OFFSET`, `A1:INDEX(…)`), so `reads` may not be all.
    pub dynamic: bool,
    /// Names, tables and sheets it uses that are not there or cannot be read, and other workbooks.
    pub unknown: Vec<String>,
    /// Why it could not be read.
    pub problem: Option<ParseError>,
}

/// A defined name.
struct Name {
    name: Arc<str>,
    /// Read as if in A1: in another cell, what `$` does not hold moves along, as in Excel.
    expr: Option<Expr>,
}

type NameKey = (Option<u32>, String);

/// The cells of a workbook and how they depend on each other.
#[derive(Default)]
pub struct Graph {
    sheets: Vec<String>,
    sheet_at: HashMap<String, u32>,
    names: HashMap<NameKey, Name>,
    named: HashMap<RangeRef, Arc<str>>,
    tables: Vec<CalcTable>,
    table_at: HashMap<String, usize>,
    formulas: BTreeMap<CellRef, Formula>,
    /// The rows that hold something, for each column that does.
    filled: BTreeMap<(u32, u32), Vec<u32>>,
    unknown: Vec<RangeRef>,
    readers: Readers,
}

impl Graph {
    pub fn build(book: &CalcBook) -> Self {
        let mut graph = Self::default();
        for (i, sheet) in (0..).zip(&book.sheets) {
            graph.sheets.push(sheet.name.clone());
            graph.sheet_at.entry(sheet.name.to_lowercase()).or_insert(i);
        }
        for name in &book.names {
            let key = (name.sheet, name.name.to_lowercase());
            let name = Name { name: name.name.as_str().into(), expr: parse(&name.formula).ok() };
            graph.names.entry(key).or_insert(name);
        }
        for table in &book.tables {
            graph.table_at.entry(table.name.to_lowercase()).or_insert(graph.tables.len());
            graph.tables.push(table.clone());
        }
        graph.named = graph.named();
        let mut formulas = BTreeMap::new();
        for (sheet, cells) in (0..).zip(&book.sheets) {
            let unknown = cells.unknown.iter().map(|&range| RangeRef { sheet, range });
            graph.unknown.extend(unknown);
            for (cell, input) in &cells.cells {
                let at = CellRef { sheet, cell: *cell };
                match input {
                    CellInput::Value(CellValue::Blank) => continue,
                    CellInput::Value(_) => {}
                    CellInput::Formula { formula } => {
                        formulas.insert(at, graph.read(formula, at));
                    }
                }
                graph.filled.entry((sheet, cell.col)).or_default().push(cell.row);
            }
        }
        for rows in graph.filled.values_mut() {
            rows.sort_unstable();
            rows.dedup();
        }
        for (at, formula) in &formulas {
            let reads = formula.reads.iter().filter(|read| !read.place_only);
            reads.for_each(|read| graph.readers.add(read.range, *at));
        }
        graph.formulas = formulas;
        graph
    }

    /// Reads one formula as if it stood in a cell.
    pub fn read(&self, text: &str, at: CellRef) -> Formula {
        let mut found = Formula {
            text: text.into(),
            reads: vec![],
            dynamic: false,
            unknown: vec![],
            problem: None,
        };
        match parse(text) {
            Ok(expr) => {
                let mut walk = Walk {
                    graph: self,
                    at,
                    found: &mut found,
                    seen: HashMap::new(),
                    names: HashSet::new(),
                };
                walk.expr(&expr, &Within::default());
            }
            Err(problem) => found.problem = Some(problem),
        }
        found
    }

    pub fn formula(&self, at: CellRef) -> Option<&Formula> {
        self.formulas.get(&at)
    }

    /// Every formula, sheet by sheet and in reading order.
    pub fn formulas(&self) -> impl Iterator<Item = (CellRef, &Formula)> {
        self.formulas.iter().map(|(at, formula)| (*at, formula))
    }

    /// The formulas that use the value of any cell in a range directly, in order.
    pub fn readers(&self, range: RangeRef) -> Vec<CellRef> {
        self.readers.of(range)
    }

    /// Whether any formula uses the value of a cell in a range directly.
    pub fn is_read(&self, range: RangeRef) -> bool {
        self.readers.near(range).next().is_some()
    }

    /// The cells of a range that hold something, column by column.
    pub fn filled(&self, at: RangeRef) -> impl Iterator<Item = CellRef> {
        let CellRange { start, end } = at.range;
        let columns = self.filled.range((at.sheet, start.col)..=(at.sheet, end.col));
        columns.flat_map(move |(&(sheet, col), rows)| {
            let from = rows.partition_point(|row| *row < start.row);
            let rows = rows[from..].iter().take_while(move |row| **row <= end.row);
            rows.map(move |&row| CellRef { sheet, cell: CellPos::new(row, col) })
        })
    }

    /// Whether a range holds cells whose content is not known, from fill runs past the limit. What this
    /// graph says about it may then not be all.
    pub fn is_unknown(&self, at: RangeRef) -> bool {
        self.unknown.iter().any(|u| u.sheet == at.sheet && u.range.overlaps(&at.range))
    }

    pub fn sheet(&self, name: &str) -> Option<u32> {
        self.sheet_at.get(&name.to_lowercase()).copied()
    }

    pub fn sheets(&self) -> &[String] {
        &self.sheets
    }

    /// A range as a person writes it, such as `Plan!B4:D4` or `Plan!B:B`.
    pub fn address(&self, at: RangeRef) -> String {
        let CellRange { start, end } = at.range;
        let name = self.sheets.get(at.sheet as usize).cloned().unwrap_or_default();
        let text = SheetRange { sheet: name, range: at.range }.to_string();
        let sheet = &text[..=text.rfind('!').unwrap_or(0)];
        if (start.row, end.row) == (1, MAX_ROWS) {
            format!("{sheet}{}:{}", col_name(start.col), col_name(end.col))
        } else if (start.col, end.col) == (1, MAX_COLS) {
            format!("{sheet}{}:{}", start.row, end.row)
        } else {
            text
        }
    }

    pub fn cell_address(&self, at: CellRef) -> String {
        self.address(whole(at))
    }

    /// The name that stands for exactly this range, wherever it is used.
    pub fn name_of(&self, range: RangeRef) -> Option<&str> {
        self.named.get(&range).map(|name| &**name)
    }

    /// Each range that has a name. Of several names, the first: one for the whole workbook before one
    /// for a sheet, then by the alphabet. A name that moves with the cell using it has no one range.
    fn named(&self) -> HashMap<RangeRef, Arc<str>> {
        let mut names: Vec<_> = self.names.iter().collect();
        names.sort_unstable_by_key(|(key, _)| *key);
        let mut named = HashMap::new();
        for ((sheet, _), name) in names {
            let Some(expr) = &name.expr else { continue };
            let Kind::Area(area) = &expr.kind else { continue };
            let on = CellRef { sheet: sheet.unwrap_or(0), cell: CellPos::new(1, 1) };
            if area.is_held()
                && (area.sheets.is_some() || sheet.is_some())
                && let Some(range) = self.range(expr, on)
            {
                named.entry(range).or_insert_with(|| name.name.clone());
            }
        }
        named
    }

    /// The one range that part of a formula stands for, when that can be told without calculating.
    pub fn range(&self, expr: &Expr, at: CellRef) -> Option<RangeRef> {
        self.range_in(expr, at, &Within::default(), &mut 200)
    }

    /// `steps` is how many more parts to look at, since names can be made of each other without end.
    fn range_in(
        &self,
        expr: &Expr,
        at: CellRef,
        within: &Within,
        steps: &mut u32,
    ) -> Option<RangeRef> {
        *steps = steps.checked_sub(1)?;
        match &expr.kind {
            Kind::Area(area) => match self.area(area, at, within)[..] {
                [range] => Some(range),
                _ => None,
            },
            Kind::Name { sheets, name } => {
                if within.binds(sheets, name) {
                    return None;
                }
                match self.name(sheets.as_ref(), name, within.sheet(at)) {
                    Some((key, name)) => {
                        self.range_in(name.expr.as_ref()?, at, &within.name(&key, None), steps)
                    }
                    None if sheets.is_some() => None,
                    None => self.table(&TableRef::whole(name), at).ok()?,
                }
            }
            Kind::Table(table) => self.table(table, at).ok()?,
            Kind::Binary(Op::Range, a, b) => {
                let a = self.range_in(a, at, within, steps)?;
                let b = self.range_in(b, at, within, steps)?;
                let (x, y) = (a.range, b.range);
                let top = CellRange::new(x.start, y.start).start;
                let end = CellRange::new(x.end, y.end).end;
                (a.sheet == b.sheet)
                    .then(|| RangeRef { sheet: a.sheet, range: CellRange::new(top, end) })
            }
            _ => None,
        }
    }

    /// The ranges a reference stands for: one for each sheet it covers, and none when it is in a place
    /// that does not exist.
    fn area(&self, area: &Area, at: CellRef, within: &Within) -> Vec<RangeRef> {
        let range = if within.in_name { area.seen_from(at.cell) } else { area.range() };
        let sheets = match &area.sheets {
            None => within.sheet(at)..=within.sheet(at),
            Some(Sheets { external: true, .. }) => return Vec::new(),
            Some(Sheets { first, last, .. }) => {
                let last = last.as_ref().unwrap_or(first);
                let (Some(first), Some(last)) = (self.sheet(first), self.sheet(last)) else {
                    return Vec::new();
                };
                first.min(last)..=first.max(last)
            }
        };
        sheets.map(|sheet| RangeRef { sheet, range }).collect()
    }

    /// The name a formula on a sheet means: that sheet's own before the workbook's.
    fn name(&self, sheets: Option<&Sheets>, name: &str, sheet: u32) -> Option<(NameKey, &Name)> {
        let sheet = match sheets {
            Some(sheets) if sheets.external => return None,
            Some(sheets) => self.sheet(&sheets.first)?,
            None => sheet,
        };
        let name = name.to_lowercase();
        [Some(sheet), None].into_iter().find_map(|sheet| {
            let key = (sheet, name.clone());
            let found = self.names.get(&key)?;
            Some((key, found))
        })
    }

    /// The cells of part of a table: none when it has no such cells, as the totals of a table without
    /// them, and an error when there is no such table or column.
    /// The name of a table, its columns, and the one of `part` that it does not have.
    pub(crate) fn missing_column<'a>(
        &'a self,
        part: &'a TableRef,
        at: CellRef,
    ) -> Option<(&'a str, &'a [String], &'a str)> {
        let table = match &part.table {
            Some(name) => &self.tables[*self.table_at.get(&name.to_lowercase())?],
            None => self
                .tables
                .iter()
                .find(|t| whole(at).sheet == t.range.sheet && t.range.range.contains(at.cell))?,
        };
        let (first, last) = part.columns.as_ref()?;
        let is_there =
            |name: &str| table.columns.iter().any(|c| c.to_lowercase() == name.to_lowercase());
        let gone = [first, last].into_iter().find(|name| !is_there(name))?;
        Some((&table.name, &table.columns, gone))
    }

    fn table(&self, part: &TableRef, at: CellRef) -> Result<Option<RangeRef>, NotThere> {
        let table = match &part.table {
            Some(name) => &self.tables[*self.table_at.get(&name.to_lowercase()).ok_or(NotThere)?],
            None => self
                .tables
                .iter()
                .find(|t| t.range.sheet == at.sheet && t.range.range.contains(at.cell))
                .ok_or(NotThere)?,
        };
        let CellRange { start, end } = table.range.range;
        let data = (start.row + 1, end.row - u32::from(table.totals));
        let rows = part.rows.iter().map(|rows| match rows {
            TableRows::All => Some((start.row, end.row)),
            TableRows::Data => Some(data),
            TableRows::Headers => Some((start.row, start.row)),
            TableRows::Totals => table.totals.then_some((end.row, end.row)),
            TableRows::This => {
                (data.0..=data.1).contains(&at.cell.row).then_some((at.cell.row, at.cell.row))
            }
        });
        let Some(rows) = rows.collect::<Option<Vec<_>>>() else { return Ok(None) };
        let top = rows.iter().map(|r| r.0).min().unwrap_or(data.0);
        let bottom = rows.iter().map(|r| r.1).max().unwrap_or(data.1);
        let col = |name: &str| {
            let name = name.to_lowercase();
            let i = table.columns.iter().position(|c| c.to_lowercase() == name);
            i.map(|i| start.col + i as u32).filter(|col| *col <= end.col).ok_or(NotThere)
        };
        let (left, right) = match &part.columns {
            Some((first, last)) => (col(first)?, col(last)?),
            None => (start.col, end.col),
        };
        // A table with only a header has no data to read.
        Ok((top <= bottom).then(|| {
            let range = CellRange::new(CellPos::new(top, left), CellPos::new(bottom, right));
            RangeRef { sheet: table.range.sheet, range }
        }))
    }
}

/// There is no such table, or no such column in it.
struct NotThere;

/// One cell as a range.
pub fn whole(at: CellRef) -> RangeRef {
    RangeRef { sheet: at.sheet, range: CellRange::cell(at.cell) }
}

/// Where a part of a formula stands.
#[derive(Clone, Default)]
struct Within {
    /// It is the definition of a name.
    in_name: bool,
    /// The sheet that name is limited to, which its own references mean.
    sheet: Option<u32>,
    /// The name the formula used to get here, and where it did.
    via: Option<(Arc<str>, Range<usize>)>,
    /// The variables of the `LET`s and `LAMBDA`s around it, in lower case.
    bound: Vec<String>,
    /// How many names were followed to get here.
    names: u8,
}

impl Within {
    fn sheet(&self, at: CellRef) -> u32 {
        self.sheet.unwrap_or(at.sheet)
    }

    /// Whether a name is a variable here. One with a sheet never is.
    fn binds(&self, sheets: &Option<Sheets>, name: &str) -> bool {
        !self.bound.is_empty() && sheets.is_none() && self.bound.contains(&name.to_lowercase())
    }

    fn with(&self, names: impl Iterator<Item = String>) -> Self {
        let mut inner = self.clone();
        inner.bound.extend(names.map(|name| name.to_lowercase()));
        inner
    }

    /// Inside the definition of a name that is used here.
    fn name(&self, key: &NameKey, via: Option<(Arc<str>, Range<usize>)>) -> Self {
        let sheet = key.0.or(self.sheet);
        Self { in_name: true, sheet, via, bound: Vec::new(), names: self.names.saturating_add(1) }
    }
}

/// How many names may follow from one another.
const DEEPEST_NAMES: u8 = 64;

/// Functions that ask where a range is or how large, and never for its values.
pub(crate) const PLACE_ONLY: [&str; 8] =
    ["ROW", "COLUMN", "ROWS", "COLUMNS", "AREAS", "SHEET", "ISREF", "ISFORMULA"];

/// Collects what a formula reads.
struct Walk<'a> {
    graph: &'a Graph,
    at: CellRef,
    found: &'a mut Formula,
    /// The place in `found.reads` of each range so far.
    seen: HashMap<RangeRef, usize>,
    /// The names followed so far. Following one again would find nothing new.
    names: HashSet<NameKey>,
}

impl Walk<'_> {
    fn note(&mut self, range: RangeRef, expr: &Expr, within: &Within, place_only: bool) {
        if let Some(&at) = self.seen.get(&range) {
            self.found.reads[at].place_only &= place_only;
            return;
        }
        let (via, span) = match (&within.via, &expr.kind) {
            (Some((name, span)), _) => (Some(name.clone()), span.clone()),
            (None, Kind::Name { sheets, name }) => {
                let name = self.graph.name(sheets.as_ref(), name, within.sheet(self.at));
                (name.map(|(_, name)| name.name.clone()), expr.span.clone())
            }
            _ => (None, expr.span.clone()),
        };
        self.seen.insert(range, self.found.reads.len());
        self.found.reads.push(Read { range, via, span, place_only });
    }

    fn unknown(&mut self, what: &str) {
        if !self.found.unknown.iter().any(|known| known == what) {
            self.found.unknown.push(what.to_string());
        }
    }

    /// Notes the sheet or workbook of a reference when this workbook does not have it.
    fn check(&mut self, sheets: &Option<Sheets>) -> bool {
        let Some(sheets) = sheets else { return true };
        let mut names = std::iter::once(&sheets.first).chain(&sheets.last);
        let gone = names.find(|name| sheets.external || self.graph.sheet(name).is_none());
        gone.inspect(|name| self.unknown(name)).is_none()
    }

    fn expr(&mut self, expr: &Expr, within: &Within) {
        match &expr.kind {
            Kind::Area(area) => {
                self.check(&area.sheets);
                for range in self.graph.area(area, self.at, within) {
                    self.note(range, expr, within, false);
                }
            }
            Kind::Table(table) => self.table(table, expr, within),
            Kind::Name { sheets, name } => {
                if within.binds(sheets, name)
                    || !self.check(sheets)
                    || self.name(sheets.as_ref(), name, expr, within)
                {
                    return;
                }
                match sheets {
                    Some(_) => self.unknown(name),
                    None => self.table(&TableRef::whole(name), expr, within),
                }
            }
            Kind::Binary(Op::Range, ..) => {
                match self.graph.range_in(expr, self.at, within, &mut 200) {
                    Some(range) => self.note(range, expr, within, false),
                    None => {
                        self.found.dynamic = true;
                        self.children(expr, within);
                    }
                }
            }
            Kind::Call { name, args } => self.call(expr, name, args, within),
            // How far it fills is only known once it is calculated.
            Kind::Spill(_) => {
                self.found.dynamic = true;
                self.children(expr, within);
            }
            _ => self.children(expr, within),
        }
    }

    fn children(&mut self, expr: &Expr, within: &Within) {
        for child in expr.children() {
            self.expr(child, within);
        }
    }

    fn table(&mut self, table: &TableRef, expr: &Expr, within: &Within) {
        match self.graph.table(table, self.at) {
            Ok(Some(range)) => self.note(range, expr, within, false),
            Ok(None) => {}
            Err(NotThere) => self.unknown(table.table.as_deref().unwrap_or("this table")),
        }
    }

    /// Reads what a defined name stands for, and says whether there is one.
    fn name(&mut self, sheets: Option<&Sheets>, name: &str, expr: &Expr, within: &Within) -> bool {
        let graph = self.graph;
        let Some((key, def)) = graph.name(sheets, name, within.sheet(self.at)) else {
            return false;
        };
        let Some(stands_for) = &def.expr else {
            self.unknown(name);
            return true;
        };
        if within.names == DEEPEST_NAMES {
            self.found.dynamic = true;
        } else if self.names.insert(key.clone()) {
            let via = within.via.clone().or_else(|| Some((def.name.clone(), expr.span.clone())));
            self.expr(stands_for, &within.name(&key, via));
        }
        true
    }

    fn call(&mut self, expr: &Expr, name: &str, args: &[Expr], within: &Within) {
        match (name, args) {
            ("LAMBDA", [parameters @ .., body]) => {
                self.expr(body, &within.with(parameters.iter().filter_map(variable)));
            }
            // Name, value, name, value and so on, then the result. A value sees the names before it.
            ("LET", [pairs @ .., result]) => {
                let mut inner = within.clone();
                for pair in pairs.chunks(2) {
                    if let [name, value] = pair {
                        self.expr(value, &inner);
                        inner = inner.with(variable(name).into_iter());
                    }
                }
                self.expr(result, &inner);
            }
            // The third range counts from its first cell, and is as large as the first range.
            ("SUMIF" | "AVERAGEIF", [tested, test, added]) => {
                self.expr(tested, within);
                self.expr(test, within);
                let size = self.graph.range_in(tested, self.at, within, &mut 200);
                let from = self.graph.range_in(added, self.at, within, &mut 200);
                match (size, from) {
                    (Some(size), Some(RangeRef { sheet, range })) => {
                        let row = (range.start.row + size.range.rows() - 1).min(MAX_ROWS);
                        let col = (range.start.col + size.range.cols() - 1).min(MAX_COLS);
                        let range = CellRange::new(range.start, CellPos::new(row, col));
                        self.note(RangeRef { sheet, range }, added, within, false);
                    }
                    _ => {
                        self.found.dynamic = true;
                        self.expr(added, within);
                    }
                }
            }
            _ if PLACE_ONLY.contains(&name) => {
                for arg in args {
                    match self.graph.range_in(arg, self.at, within, &mut 200) {
                        Some(range) => self.note(range, arg, within, true),
                        None => self.expr(arg, within),
                    }
                }
            }
            _ => {
                self.found.dynamic |= matches!(name, "INDIRECT" | "OFFSET");
                // A LAMBDA with a name is called like a function.
                if !within.binds(&None, name) {
                    self.name(None, name, expr, within);
                }
                self.children(expr, within);
            }
        }
    }
}

/// The variable that a `LET` or a `LAMBDA` makes. `[b]` is a parameter that can be left out.
pub(crate) fn variable(arg: &Expr) -> Option<String> {
    match &arg.kind {
        Kind::Name { sheets: None, name } => Some(name.clone()),
        Kind::Table(TableRef { table: None, columns: Some((name, _)), .. }) => Some(name.clone()),
        _ => None,
    }
}

/// Ranges at most this many columns wide are filed under each of their columns.
const NARROW: u32 = 64;

/// The formulas that read each cell and range.
#[derive(Default)]
struct Readers {
    /// Those that name a single cell, by that cell.
    cells: BTreeMap<CellRef, Vec<CellRef>>,
    /// Each larger range, and the formulas that name it.
    ranges: Vec<(RangeRef, Vec<CellRef>)>,
    known: HashMap<RangeRef, usize>,
    /// Places in `ranges` by sheet and column for narrow ranges, and by sheet for wide ones.
    columns: BTreeMap<(u32, u32), Vec<usize>>,
    wide: HashMap<u32, Vec<usize>>,
}

impl Readers {
    fn add(&mut self, read: RangeRef, reader: CellRef) {
        let RangeRef { sheet, range } = read;
        if range.start == range.end {
            self.cells.entry(CellRef { sheet, cell: range.start }).or_default().push(reader);
            return;
        }
        let at = *self.known.entry(read).or_insert_with(|| {
            let at = self.ranges.len();
            self.ranges.push((read, Vec::new()));
            if range.cols() <= NARROW {
                for col in range.start.col..=range.end.col {
                    self.columns.entry((sheet, col)).or_default().push(at);
                }
            } else {
                self.wide.entry(sheet).or_default().push(at);
            }
            at
        });
        self.ranges[at].1.push(reader);
    }

    fn of(&self, range: RangeRef) -> Vec<CellRef> {
        let mut found: Vec<CellRef> = self.near(range).flatten().copied().collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The readers of each cell and range that overlaps this one.
    fn near(&self, RangeRef { sheet, range }: RangeRef) -> impl Iterator<Item = &Vec<CellRef>> {
        let CellRange { start, end } = range;
        let on = |cell| CellRef { sheet, cell };
        let cells = self.cells.range(on(start)..=on(end));
        let cells = cells.filter(move |(at, _)| range.contains(at.cell)).map(|(_, r)| r);
        let narrow = self.columns.range((sheet, start.col)..=(sheet, end.col)).map(|(_, at)| at);
        let ranges = narrow.chain(self.wide.get(&sheet)).flatten().map(|&at| &self.ranges[at]);
        cells.chain(ranges.filter(move |(read, _)| read.range.overlaps(&range)).map(|(_, r)| r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two sheets, names of every kind and a table with totals.
    fn graph(cells: &[(&str, &str)]) -> Graph {
        let plan: Vec<_> = cells
            .iter()
            .map(|(at, formula)| serde_json::json!([at, { "formula": formula }]))
            .collect();
        let book = serde_json::json!({
            "sheets": [
                { "name": "Plan", "cells": plan },
                { "name": "Unit costs", "cells": [["A1", "Bikes"], ["B2", 2], ["B3", 3], ["B4", null]] },
                { "name": "Extra", "cells": [["B2", 1]] },
            ],
            "names": [
                { "name": "Rate", "formula": "='Unit costs'!$B$2" },
                { "name": "Rates", "formula": "='Unit costs'!$B$2:$B$3" },
                { "name": "Above", "formula": "=Plan!A1048576" },
                { "name": "LeftOne", "formula": "=$A1" },
                { "name": "Both", "formula": "=Rate+Extra!$B$2" },
                { "name": "Own", "formula": "=$B$2+Base", "sheet": 2 },
                { "name": "Base", "formula": "=$C$9", "sheet": 2 },
                { "name": "Base", "formula": "=Plan!$C$9" },
                { "name": "Größe", "formula": "=LAMBDA(x,x*Extra!$B$7)" },
                { "name": "Bad", "formula": "=SUM(" },
                { "name": "Twice", "formula": "=LAMBDA(x,x*Rate)" },
                { "name": "Loop", "formula": "=Loop+Rate" },
                { "name": "Rate", "formula": "=Extra!$B$2", "sheet": 2 },
            ],
            "tables": [{
                "name": "Stations", "range": { "sheet": 0, "range": "H1:J5" },
                "columns": ["Name", "Bikes", "Rides per day"], "totals": true,
            }, {
                "name": "None", "range": { "sheet": 0, "range": "M1:N1" }, "columns": ["P", "Q"],
            }],
        });
        Graph::build(&serde_json::from_value(book).unwrap())
    }

    fn reads(formula: &str) -> Vec<String> {
        let graph = graph(&[("C3", formula)]);
        let formula = graph.formulas.values().next().unwrap();
        assert_eq!(formula.problem, None, "{}", formula.text);
        formula.reads.iter().map(|read| graph.address(read.range)).collect()
    }

    #[test]
    fn what_a_formula_reads() {
        for (formula, expected) in [
            ("=B3*$A$1+B3", vec!["Plan!B3", "Plan!A1"]),
            ("=SUM(B:B)+SUM(2:3)", vec!["Plan!B:B", "Plan!2:3"]),
            ("='unit costs'!B2", vec!["'Unit costs'!B2"]),
            ("=SUM(Plan:Extra!B2)", vec!["Plan!B2", "'Unit costs'!B2", "Extra!B2"]),
            ("=A1:B2:C4", vec!["Plan!A1:C4"]),
            ("=rate*2", vec!["'Unit costs'!B2"]),
            ("=Both", vec!["'Unit costs'!B2", "Extra!B2"]),
            ("=Extra!Rate", vec!["Extra!B2"]),
            ("=LeftOne", vec!["Plan!A3"]),
            ("=Above", vec!["Plan!C2"]),
            ("=Extra!Own", vec!["Extra!B2", "Extra!C9"]),
            ("=LET(Rate,2,Rate*Extra!Rate)", vec!["Extra!B2"]),
            ("=LAMBDA(a,[rate],a+rate)(A1)", vec!["Plan!A1"]),
            ("=Größe(A1)", vec!["Extra!B7", "Plan!A1"]),
            ("=#REF!B2+A1", vec!["Plan!A1"]),
            ("=[Other.xlsx]Plan:Extra!B2", vec![]),
            ("=SUM(Stations[#Totals])", vec!["Plan!H5:J5"]),
            ("=Loop", vec!["'Unit costs'!B2"]),
            ("=Twice(B1)", vec!["'Unit costs'!B2", "Plan!B1"]),
            ("=LET(Rate,A1,x,B1,Rate+x)", vec!["Plan!A1", "Plan!B1"]),
            ("=LET(x,Rate,x)+Rate", vec!["'Unit costs'!B2"]),
            ("=MAP(A1:A3,LAMBDA(rate,rate+B1))", vec!["Plan!A1:A3", "Plan!B1"]),
            ("=SUMIF(A1:A9,\">1\",B1)", vec!["Plan!A1:A9", "Plan!B1:B9"]),
            ("=SUM(Stations[Bikes])", vec!["Plan!I2:I4"]),
            ("=SUM(Stations)+Stations[[#Totals],[Bikes]]", vec!["Plan!H2:J4", "Plan!I5"]),
            ("=Stations[[#This Row],[Bikes]:[Rides per day]]", vec!["Plan!I3:J3"]),
            ("=\"A1\"&1", vec![]),
        ] {
            assert_eq!(reads(formula), expected, "{formula}");
        }
    }

    #[test]
    fn what_cannot_be_followed_is_said() {
        let graph = graph(&[
            ("A1", "=OFFSET(B1,1,0)"),
            ("A2", "=SUM(B1:INDEX(B:B,3))"),
            ("A3", "=Missing+Gone!A1+[Other.xlsx]Plan!A1"),
            ("A4", "=SUM("),
            ("A5", "=B1"),
            ("A6", "=Bad+Gone!Stations+[Other.xlsx]Plan!Stations+Plan!Nope+Stations[Nope]"),
            ("A7", "=SUM(B1#)"),
            ("A8", "=ROWS(A$1:A8)+ROW(C1)+C1"),
            ("A9", "=SUM(None[P])+ROWS(None)+None[#Totals]"),
        ]);
        let at = |a1: &str| graph.formula(cell(0, a1)).unwrap();
        assert!(at("A1").dynamic && at("A2").dynamic && !at("A5").dynamic);
        assert_eq!(at("A3").unknown, ["Missing", "Gone", "[Other.xlsx]Plan"]);
        assert!(at("A4").problem.is_some());
        assert_eq!(at("A6").unknown, ["Bad", "Gone", "[Other.xlsx]Plan", "Nope", "Stations"]);
        assert!(at("A6").reads.is_empty() && at("A7").dynamic);
        let places: Vec<_> = at("A8").reads.iter().map(|read| read.place_only).collect();
        assert_eq!(places, [true, false]);
        assert!(at("A9").unknown.is_empty() && at("A9").reads.is_empty());
        assert_eq!(
            graph.readers(whole(cell(0, "B1"))),
            [cell(0, "A1"), cell(0, "A2"), cell(0, "A5"), cell(0, "A7")]
        );
    }

    fn cell(sheet: u32, a1: &str) -> CellRef {
        CellRef { sheet, cell: a1.parse().unwrap() }
    }

    #[test]
    fn readers_mirror_reads() {
        let graph = graph(&[
            ("A1", "=SUM(C1:C9)"),
            ("A2", "=C5"),
            ("A3", "=SUM(5:5)"),
            ("B1", "=SUM(C:C)"),
            ("B2", "=C6"),
        ]);
        let of = |a1: &str| graph.readers(RangeRef { sheet: 0, range: a1.parse().unwrap() });
        let on = |cells: &[&str]| cells.iter().map(|a1| cell(0, a1)).collect::<Vec<_>>();
        assert_eq!(of("C5"), on(&["A1", "B1", "A2", "A3"]));
        assert_eq!(of("C6:C7"), on(&["A1", "B1", "B2"]));
        assert_eq!(of("D5"), on(&["A3"]));
        assert!(of("D6").is_empty());
    }

    #[test]
    fn names_and_filled_cells() {
        let graph = graph(&[("A1", "=1"), ("C2", "=1"), ("C9", "=1")]);
        let range = |sheet, a1: &str| RangeRef { sheet, range: a1.parse().unwrap() };
        assert_eq!(graph.name_of(range(1, "B2")), Some("Rate"));
        assert_eq!(graph.name_of(range(1, "B2:B3")), Some("Rates"));
        assert_eq!(graph.name_of(range(1, "B3")), None);
        assert_eq!(graph.name_of(range(0, "A1")), None);
        let filled: Vec<_> =
            graph.filled(range(0, "B1:D8")).map(|at| at.cell.to_string()).collect();
        assert_eq!(filled, ["C2"]);
        assert_eq!(graph.filled(range(1, "A1:XFD1048576")).count(), 3);
    }

    #[test]
    fn names_made_of_names_end() {
        let mut names = vec![serde_json::json!({ "name": "Up_1", "formula": "=Plan!$A$1" })];
        for i in 2..=5000 {
            let formula = format!("=Up_{0}+Up_{0}", i - 1);
            names.push(serde_json::json!({ "name": format!("Up_{i}"), "formula": formula }));
        }
        let cells = [["B1", "=Up_40"], ["B2", "=Up_5000"], ["B3", "=Up_40:Up_40"]];
        let cells = cells.map(|[at, formula]| serde_json::json!([at, { "formula": formula }]));
        let book = serde_json::json!({
            "sheets": [{ "name": "Plan", "cells": cells, "unknown": ["D1:D9"] }], "names": names,
        });
        let graph = Graph::build(&serde_json::from_value(book).unwrap());
        assert_eq!(graph.formula(cell(0, "B1")).unwrap().reads.len(), 1);
        assert!(graph.formula(cell(0, "B2")).unwrap().dynamic);
        assert!(graph.is_unknown(whole(cell(0, "D5"))) && !graph.is_unknown(whole(cell(0, "C5"))));
    }

    #[test]
    fn a_read_knows_its_name_and_place() {
        let graph = graph(&[("C3", "=B3*Both")]);
        let formula = graph.formula(cell(0, "C3")).unwrap();
        let read = &formula.reads[2];
        assert_eq!(read.via.as_deref(), Some("Both"));
        assert_eq!(&formula.text[read.span.clone()], "Both");
        let sum = graph.read("=SUMIF(A1:A2,1,Rates)", cell(0, "C3"));
        assert_eq!(sum.reads[1].via.as_deref(), Some("Rates"));
    }
}
