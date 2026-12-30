//! A workbook as a reader sees it: its cells with their values, what each is called, and where its
//! inputs come from.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use sheet_kit::SheetKit;
use sheet_model::book::Book;
use sheet_model::calc::{CalcTable, CellRef, RangeRef};
use sheet_model::cells::{CellLine, Cells, Content};
use sheet_model::files::DefinedName;
use sheet_model::numfmt::NumberFormat;
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_ROWS, Role};

use crate::graph::{Graph, whole};
use crate::parse::parse;
use crate::spill::{Spills, can_fill};

/// How many cells of a range are given one by one.
const LISTED: usize = 12;

/// Words at the start of a column's header that say it holds where the figures beside it come from.
const SOURCE_HEADERS: [&str; 7] =
    ["source", "basis", "reference", "note", "comment", "evidence", "rationale"];

/// A cell or a range as an answer names it: where it is, what it is called and what it shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cited {
    /// `Plan!B4`, to select it by.
    pub address: String,
    /// Its defined name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The text beside it, such as `Revenue per ride`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The header above it, such as `2027`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// What it shows, in its number format. For a range, cell by cell while there are few.
    /// Nothing for a blank cell, and an empty text for a value that its format hides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<String>,
    /// For a range, how many of its cells hold something.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filled: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
}

/// The texts of one column of a sheet, for finding what stands above a cell.
#[derive(Default)]
struct Texts {
    headers: Vec<u32>,
    others: Vec<u32>,
    /// The first text that says that sources are below it.
    sources: Option<u32>,
}

/// Cells that a linked source or a pivot fills.
#[derive(Clone, Debug)]
pub struct Filled {
    pub range: RangeRef,
    pub name: String,
    /// What fills them, such as `pivot RidesByMonth`.
    pub by: String,
    /// What that reads: a table, a linked source or a file.
    pub from: String,
    /// The cells it reads: a pivot's table and the cells of its filters.
    pub reads: Vec<RangeRef>,
    /// The table that formulas can use.
    pub table: Option<CalcTable>,
    /// Why there is no such table, as a sentence.
    pub problem: Option<String>,
    /// Whether its first rows are there all the same.
    pub cut: bool,
}

/// A scenario of the workbook, with the cells it changes found.
#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub note: Option<String>,
    pub inputs: Vec<(CellRef, CellValue)>,
    /// Why it cannot be calculated as it is written.
    pub problem: Option<String>,
}

pub struct Model<'a> {
    pub book: &'a Book,
    pub kit: &'a SheetKit,
    pub graph: Graph,
    values: Box<dyn Fn(CellRef) -> CellValue + 'a>,
    /// The ids of the sheets, by their place.
    ids: Vec<String>,
    /// Every cell with a line of its own or in a fill run, by sheet.
    cells: Vec<Cells>,
    texts: BTreeMap<(u32, u32), Texts>,
    /// The fill runs of each sheet that are used.
    runs: Vec<Vec<CellRange>>,
    /// Every cell that shows an error, by sheet and column, looked up once it is needed.
    errors: OnceCell<BTreeMap<(u32, u32), BTreeMap<u32, ErrorCode>>>,
    spills: OnceCell<Spills>,
    results: Vec<Filled>,
    /// The number formats used so far, read.
    formats: RefCell<HashMap<String, Option<NumberFormat>>>,
}

impl<'a> Model<'a> {
    /// `values` gives a cell's calculated value.
    pub fn new(
        book: &'a Book,
        kit: &'a SheetKit,
        values: impl Fn(CellRef) -> CellValue + 'a,
    ) -> Self {
        Self::with_results(book, kit, Vec::new(), values)
    }

    /// The same for a book that also holds the cells of `results`, which nobody typed.
    pub fn with_results(
        book: &'a Book,
        kit: &'a SheetKit,
        results: Vec<Filled>,
        values: impl Fn(CellRef) -> CellValue + 'a,
    ) -> Self {
        let mut calc = book.calc();
        calc.tables.extend(results.iter().filter_map(|filled| filled.table.clone()));
        Self::over(book, kit, results, Box::new(values), Graph::build(&calc))
    }

    /// Only to name and show cells. It knows nothing of what formulas read, which takes most of the
    /// time in a large workbook.
    pub fn to_cite(
        book: &'a Book,
        kit: &'a SheetKit,
        results: Vec<Filled>,
        values: impl Fn(CellRef) -> CellValue + 'a,
    ) -> Self {
        let mut calc = book.calc();
        for sheet in &mut calc.sheets {
            sheet.cells.clear();
        }
        calc.tables.extend(results.iter().filter_map(|filled| filled.table.clone()));
        Self::over(book, kit, results, Box::new(values), Graph::build(&calc))
    }

    fn over(
        book: &'a Book,
        kit: &'a SheetKit,
        results: Vec<Filled>,
        values: Box<dyn Fn(CellRef) -> CellValue + 'a>,
        graph: Graph,
    ) -> Self {
        let ids: Vec<String> = book.sheet_order().into_iter().map(str::to_string).collect();
        let cells: Vec<_> = ids.iter().map(|id| book.sheets[id].cells.expand()).collect();
        let runs = ids.iter().map(|id| {
            let sheet = &book.sheets[id].cells;
            let unused = sheet.unused_runs();
            let runs = sheet.cells.iter().filter(|(pos, _)| !unused.contains_key(pos));
            runs.filter_map(|(pos, line)| Some(line.fill?.range(*pos))).collect()
        });
        let runs = runs.collect();
        let mut texts: BTreeMap<(u32, u32), Texts> = BTreeMap::new();
        for (sheet, cells) in (0..).zip(&cells) {
            for (pos, line) in cells {
                if line.content == Content::Blank {
                    continue;
                }
                if line.role == Some(Role::Header) {
                    texts.entry((sheet, pos.col)).or_default().headers.push(pos.row);
                } else if let Content::Text(text) = &line.content {
                    let texts = texts.entry((sheet, pos.col)).or_default();
                    texts.others.push(pos.row);
                    // `Source: fleet register` is a source itself.
                    if names_sources(text) && !text.contains(':') {
                        texts.sources.get_or_insert(pos.row);
                    }
                }
            }
        }
        Self {
            book,
            kit,
            graph,
            values,
            ids,
            cells,
            texts,
            runs,
            errors: OnceCell::new(),
            spills: OnceCell::new(),
            results,
            formats: RefCell::default(),
        }
    }

    pub fn line(&self, at: CellRef) -> Option<&CellLine> {
        self.cells.get(at.sheet as usize)?.get(&at.cell)
    }

    /// What fills a cell, when that is a linked source or a pivot.
    pub fn result(&self, at: CellRef) -> Option<&Filled> {
        let mut all = self.results.iter();
        all.find(|filled| filled.range.sheet == at.sheet && filled.range.range.contains(at.cell))
    }

    /// All that linked sources and pivots fill.
    pub fn results(&self) -> &[Filled] {
        &self.results
    }

    /// What fills the cells that go by a name in formulas.
    pub fn result_named(&self, name: &str) -> Option<&Filled> {
        self.results.iter().find(|filled| filled.name.to_lowercase() == name.to_lowercase())
    }

    /// Every cell that someone wrote: it has a line or is in a fill run, blank ones included.
    pub fn lines(&self) -> impl Iterator<Item = (CellRef, &CellLine)> {
        self.all_lines().filter(|(at, _)| self.result(*at).is_none())
    }

    /// The same with the cells that linked sources and pivots fill.
    pub fn all_lines(&self) -> impl Iterator<Item = (CellRef, &CellLine)> {
        (0..).zip(&self.cells).flat_map(|(sheet, cells)| {
            cells.iter().map(move |(cell, line)| (CellRef { sheet, cell: *cell }, line))
        })
    }

    /// The cells of a range that show an error, column by column.
    pub fn errors(&self, at: RangeRef) -> impl Iterator<Item = (CellRef, ErrorCode)> {
        let errors = self.errors.get_or_init(|| {
            let mut errors: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
            let filled = self.spills().from.iter().flat_map(|(&(sheet, col), rows)| {
                rows.keys().map(move |&row| CellRef { sheet, cell: CellPos::new(row, col) })
            });
            for at in self.all_lines().map(|(at, _)| at).chain(filled) {
                if let CellValue::Error { error } = self.value(at) {
                    errors.entry((at.sheet, at.cell.col)).or_default().insert(at.cell.row, error);
                }
            }
            errors
        });
        let CellRange { start, end } = at.range;
        let columns = errors.range((at.sheet, start.col)..=(at.sheet, end.col));
        columns.flat_map(move |(&(sheet, col), rows)| {
            let rows = rows.range(start.row..=end.row);
            rows.map(move |(&row, &code)| (CellRef { sheet, cell: CellPos::new(row, col) }, code))
        })
    }

    fn spills(&self) -> &Spills {
        self.spills.get_or_init(|| {
            Spills::find(&self.graph, |at| {
                self.line(at).is_none_or(|line| line.content == Content::Blank)
                    && self.value(at) != CellValue::Blank
            })
        })
    }

    /// The cell of the array formula elsewhere that fills a cell.
    pub fn filled_by(&self, at: CellRef) -> Option<CellRef> {
        self.spills().from.get(&(at.sheet, at.cell.col))?.get(&at.cell.row).copied()
    }

    /// The cells of a range that an array formula elsewhere fills, each with the cell of that formula.
    pub fn spilled(&self, at: RangeRef) -> impl Iterator<Item = (CellRef, CellRef)> {
        let CellRange { start, end } = at.range;
        let columns = self.spills().from.range((at.sheet, start.col)..=(at.sheet, end.col));
        columns.flat_map(move |(&(sheet, col), rows)| {
            let rows = rows.range(start.row..=end.row);
            rows.map(move |(&row, &from)| (CellRef { sheet, cell: CellPos::new(row, col) }, from))
        })
    }

    /// The cells with content that a formula uses, the formulas of arrays it reads a part of included.
    pub fn uses(&self, at: CellRef) -> impl Iterator<Item = CellRef> {
        let reads = self.graph.formula(at).map(|f| &f.reads[..]).unwrap_or_default();
        reads.iter().filter(|read| !read.place_only).flat_map(|read| {
            let filled = self.graph.filled(read.range);
            filled.chain(self.spilled(read.range).map(|(_, from)| from))
        })
    }

    /// Whether the formula of a cell fills others too.
    pub fn is_array(&self, at: CellRef) -> bool {
        self.spills().arrays.contains_key(&at)
    }

    /// Whether the formula of a cell is one that can fill others, also when it is not known to.
    pub fn can_fill(&self, at: CellRef) -> bool {
        let text = self.graph.formula(at).map(|formula| formula.text.as_str());
        let expr = text.and_then(|text| parse(text).ok());
        expr.is_some_and(|expr| can_fill(&self.graph, &expr, at))
    }

    /// All the cells that the formula of a cell fills, when it fills others too.
    pub fn array(&self, at: CellRef) -> Option<CellRange> {
        Some(self.spills().arrays.get(&at)?.range)
    }

    /// The formulas that use a cell, or any other cell that its array fills.
    pub fn used_by(&self, at: CellRef) -> Vec<CellRef> {
        let array = self.spills().arrays.get(&at).copied();
        self.readers(array.unwrap_or_else(|| whole(at)))
    }

    /// The formulas that read a range, and the cells of the pivots that do.
    pub fn readers(&self, at: RangeRef) -> Vec<CellRef> {
        let mut found = self.graph.readers(at);
        let read = |r: &RangeRef| r.sheet == at.sheet && r.range.overlaps(&at.range);
        for filled in self.results.iter().filter(|filled| filled.reads.iter().any(read)) {
            found.extend(self.graph.filled(filled.range));
        }
        found
    }

    /// The fill runs of a sheet, in reading order of where they start.
    pub fn runs(&self, sheet: u32) -> &[CellRange] {
        &self.runs[sheet as usize]
    }

    /// The id of a sheet by its place, as the file names use it.
    pub fn sheet_id(&self, sheet: u32) -> &str {
        &self.ids[sheet as usize]
    }

    pub fn value(&self, at: CellRef) -> CellValue {
        (self.values)(at)
    }

    pub fn role(&self, at: CellRef) -> Option<Role> {
        self.line(at)?.role
    }

    /// Whether a cell holds nothing, and no array filled it either.
    pub fn is_blank(&self, at: CellRef) -> bool {
        self.line(at).is_none_or(|line| line.content == Content::Blank)
            && self.value(at) == CellValue::Blank
    }

    /// The name of the number format a cell shows its value in.
    pub fn format_name(&self, at: CellRef) -> &str {
        match self.line(at) {
            Some(CellLine { format: Some(name), .. }) => name,
            Some(CellLine { content: Content::Date(date), .. }) if date.has_time() => "datetime",
            Some(CellLine { content: Content::Date(_), .. }) => "date",
            _ => "general",
        }
    }

    /// The Excel code behind a format's name: the workbook's own before the kit's.
    pub fn format_code(&self, name: &str) -> Option<&str> {
        let own = self.book.styles.formats.get(name);
        own.or_else(|| self.kit.formats.get(name)).map(String::as_str)
    }

    /// Gives the number format of a cell, when its code can be read.
    fn with_format<T>(&self, at: CellRef, then: impl FnOnce(Option<&NumberFormat>) -> T) -> T {
        let name = self.format_name(at);
        let mut formats = self.formats.borrow_mut();
        let format = formats.entry(name.to_string()).or_insert_with(|| {
            NumberFormat::parse(self.format_code(name).unwrap_or("General")).ok()
        });
        then(format.as_ref())
    }

    /// What a cell shows.
    pub fn shown(&self, at: CellRef) -> String {
        let value = self.value(at);
        self.with_format(at, |format| match format {
            Some(format) => format.show(&value).text,
            None => plain(&value),
        })
    }

    pub fn is_date(&self, at: CellRef) -> bool {
        self.with_format(at, |format| format.is_some_and(NumberFormat::is_date))
    }

    /// The text beside a cell that says what it is: the nearest on its left, with the texts right
    /// before that one.
    pub fn label(&self, at: CellRef) -> Option<String> {
        let cells = self.cells.get(at.sheet as usize)?;
        let row = CellPos::new(at.cell.row, 1)..at.cell;
        let text = |line: &CellLine| match &line.content {
            Content::Text(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
            _ => None,
        };
        let left = cells.range(row).rev().skip_while(|(_, line)| text(line).is_none());
        let mut beside: Vec<String> = Vec::new();
        let mut next = None;
        for (pos, line) in left.take(3) {
            let Some(text) = text(line).filter(|_| next.is_none_or(|col| col == pos.col)) else {
                break;
            };
            beside.push(text);
            next = pos.col.checked_sub(1);
        }
        beside.reverse();
        (!beside.is_empty()).then(|| beside.join(", "))
    }

    /// The header above a cell, or the nearest text above when no cell there is a header.
    pub fn header(&self, at: CellRef) -> Option<String> {
        self.header_at(at).map(|(_, text)| text)
    }

    /// The same with its cell.
    fn header_at(&self, at: CellRef) -> Option<(CellRef, String)> {
        let texts = self.texts.get(&(at.sheet, at.cell.col))?;
        let above = |rows: &[u32]| {
            let count = rows.partition_point(|row| *row < at.cell.row);
            rows[..count].last().copied()
        };
        let row = above(&texts.headers).or_else(|| above(&texts.others))?;
        let above = CellRef { cell: CellPos::new(row, at.cell.col), ..at };
        let shown = self.shown(above).trim().to_string();
        (!shown.is_empty()).then_some((above, shown))
    }

    pub fn cite(&self, range: RangeRef) -> Cited {
        let first = CellRef { sheet: range.sheet, cell: range.range.start };
        let one = range.range.start == range.range.end;
        let is_text =
            one && self.role(first).is_some_and(|r| matches!(r, Role::Label | Role::Header));
        let mut cited = Cited {
            address: self.graph.address(range),
            name: self.graph.name_of(range).map(str::to_string),
            ..Cited::default()
        };
        if one {
            if !self.is_blank(first) {
                cited.shows = vec![self.shown(first)];
            }
            cited.role = self.role(first).map(Role::name);
        } else {
            cited.filled = Some(self.graph.filled(range).count());
            let size = u64::from(range.range.rows()) * u64::from(range.range.cols());
            if size <= LISTED as u64 {
                let cells = range.range.cells().map(|cell| CellRef { sheet: range.sheet, cell });
                cited.shows = cells.map(|at| self.shown(at)).collect();
            }
        }
        // One label or header for a range only when all of it is on that row or in that column.
        let is_whole = (range.range.start.row, range.range.end.row) == (1, MAX_ROWS);
        if !is_text && !is_whole {
            let CellRange { start, end } = range.range;
            cited.label = (start.row == end.row).then(|| self.label(first)).flatten();
            // A cell with a label of its own is not also named by the label or input above it.
            let is_header = |text: CellRef| {
                cited.label.is_none() || !matches!(self.role(text), Some(Role::Label | Role::Input))
            };
            let header = match self.role(first) {
                // The range has its header in it.
                Some(Role::Header) if !one => Some((first, self.shown(first))),
                _ => self.header_at(first),
            };
            let header = header.filter(|_| start.col == end.col);
            cited.column = header.filter(|(at, _)| !one || is_header(*at)).map(|(_, text)| text);
        }
        cited
    }

    pub fn cite_cell(&self, at: CellRef) -> Cited {
        self.cite(whole(at))
    }

    /// The cells a text of the workbook file stands for, such as an entry of `watched`. `sheet` is the
    /// sheet the text belongs to, by its place. Without one, a name that belongs to a sheet counts too.
    pub fn locate(&self, text: &str, sheet: Option<u32>) -> Option<RangeRef> {
        if let Ok(SheetRange { sheet, range }) = text.parse() {
            return Some(RangeRef { sheet: self.graph.sheet(&sheet)?, range });
        }
        let expr = parse(text).ok()?;
        let on = |sheet| self.graph.range(&expr, CellRef { sheet, cell: CellPos::new(1, 1) });
        match sheet {
            Some(sheet) => on(sheet),
            None => (0..self.ids.len() as u32).find_map(on),
        }
    }

    /// What a defined name of the workbook file stands for.
    pub fn named(&self, name: &DefinedName) -> Option<RangeRef> {
        let on = name.sheet.as_ref().and_then(|id| self.ids.iter().position(|i| i == id));
        self.locate(&name.refers_to, on.map(|on| on as u32))
    }

    /// The outputs the workbook is watched by, in their order.
    pub fn watched(&self) -> Vec<RangeRef> {
        self.book.workbook.watched.iter().filter_map(|text| self.locate(text, None)).collect()
    }

    /// Where an input comes from, as the workbook says it: a text in a column for sources, or the note
    /// of its name.
    pub fn source(&self, at: CellRef) -> Option<String> {
        self.source_beside(at).or_else(|| {
            let name = self.graph.name_of(whole(at))?;
            let mut names = self.book.workbook.names.iter();
            let names = names.by_ref().filter(|n| n.name.eq_ignore_ascii_case(name));
            let note =
                names.filter(|n| self.named(n) == Some(whole(at))).find_map(|n| n.note.clone());
            note.filter(|note| !note.trim().is_empty())
        })
    }

    fn source_beside(&self, at: CellRef) -> Option<String> {
        let cells = self.cells.get(at.sheet as usize)?;
        let row = CellPos::new(at.cell.row, 1)..=CellPos::new(at.cell.row, u32::MAX);
        cells.range(row).find_map(|(pos, line)| {
            let Content::Text(text) = &line.content else { return None };
            let there = CellRef { sheet: at.sheet, cell: *pos };
            let is_source = *pos != at.cell && self.is_source_column(there);
            (is_source && !text.trim().is_empty()).then(|| text.trim().to_string())
        })
    }

    /// Whether the header above a cell says that sources are below it. In a column without headers, any
    /// text above can say so.
    fn is_source_column(&self, at: CellRef) -> bool {
        let Some(texts) = self.texts.get(&(at.sheet, at.cell.col)) else { return false };
        if texts.headers.first().is_some_and(|row| *row < at.cell.row) {
            return self.header(at).is_some_and(|text| names_sources(&text));
        }
        texts.sources.is_some_and(|row| row < at.cell.row)
    }

    /// The cells that a comment thread is on now, or where it began when its row or column is gone.
    pub fn commented(&self) -> Vec<RangeRef> {
        let anchors = self.book.comments.values().flat_map(|thread| &thread.anchors);
        let places = anchors.filter_map(|anchor| {
            let sheet = self.ids.iter().position(|id| *id == anchor.sheet)?;
            let cells = &self.book.sheets[&anchor.sheet].cells;
            let corner = |(row, col): &(String, String)| {
                Some(CellPos::new(cells.rows.position(row)?, cells.cols.position(col)?))
            };
            let range = match (corner(&anchor.from), corner(&anchor.to)) {
                (Some(from), Some(to)) => CellRange::new(from, to),
                _ => anchor.a1,
            };
            Some(RangeRef { sheet: sheet as u32, range })
        });
        places.collect()
    }

    /// What makes cells beside each other one step: formulas filled from one another, or values that
    /// are used in the same way, such as a column of a table. A named cell stands alone.
    pub fn kinship(&self, at: CellRef) -> String {
        if let Some(filled) = self.result(at) {
            return format!("result {}", filled.name);
        }
        let pattern = |cell: CellRef, text: &str| match parse(text) {
            Ok(expr) => expr.pattern(cell.cell),
            Err(_) => text.to_string(),
        };
        if let Some(formula) = self.graph.formula(at) {
            return pattern(at, &formula.text);
        }
        if self.graph.name_of(whole(at)).is_some() {
            return self.graph.cell_address(at);
        }
        let used = self.graph.readers(whole(at)).into_iter().next().and_then(|reader| {
            let formula = self.graph.formula(reader)?;
            let covers = |range: RangeRef| range.sheet == at.sheet && range.range.contains(at.cell);
            let read = formula.reads.iter().find(|read| !read.place_only && covers(read.range))?;
            // A range is one place for every cell in it. A single cell is as far from its reader as
            // its neighbour is from the next one.
            let start = read.range.range.start;
            let from = if read.range == whole(at) { reader.cell } else { CellPos::new(1, 1) };
            let rows = i64::from(start.row) - i64::from(from.row);
            let cols = i64::from(start.col) - i64::from(from.col);
            Some(format!("{rows} {cols} {}", pattern(reader, &formula.text)))
        });
        let line = self.line(at);
        let is_text = line.is_none_or(|l| matches!(l.content, Content::Text(_) | Content::Blank));
        format!("{:?} {is_text} {used:?}", line.and_then(|l| l.role))
    }
}

fn names_sources(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    SOURCE_HEADERS.iter().any(|word| text.starts_with(word))
}

/// Whether a text reads as a number, such as `12`, `$1,200` or `4%`.
pub(crate) fn is_number(text: &str) -> bool {
    let bare = text.trim().trim_start_matches(['$', '€', '£']).replace(',', "");
    bare.trim_end_matches('%').parse::<f64>().is_ok_and(f64::is_finite)
}

/// A value without a number format, as a formula would hold it.
pub fn plain(value: &CellValue) -> String {
    match value {
        CellValue::Blank => String::new(),
        CellValue::Number(n) => n.to_string(),
        CellValue::Bool(b) => b.to_string().to_uppercase(),
        CellValue::Text(text) => text.clone(),
        CellValue::Error { error } => error.to_string(),
    }
}

/// Puts cells together into the largest rectangles whose cells all have the same key, in reading order
/// of their first cells.
pub fn rectangles(cells: impl IntoIterator<Item = (CellRef, String)>) -> Vec<RangeRef> {
    let mut cells: Vec<_> = cells.into_iter().collect();
    cells.sort_unstable();
    cells.dedup();
    let mut runs: Vec<(RangeRef, String)> = Vec::new();
    for (at, key) in cells {
        match runs.last_mut() {
            Some((run, of))
                if run.sheet == at.sheet
                    && run.range.start.row == at.cell.row
                    && run.range.end.col + 1 == at.cell.col
                    && *of == key =>
            {
                run.range.end = at.cell;
            }
            _ => runs.push((whole(at), key)),
        }
    }
    // Rows of the same width below each other. `open` holds, by columns, the last one that can grow.
    let mut out: Vec<(RangeRef, String)> = Vec::new();
    let mut open: HashMap<(u32, u32, u32), usize> = HashMap::new();
    for (run, key) in runs {
        let CellRange { start, end } = run.range;
        let place = (run.sheet, start.col, end.col);
        if let Some(&i) = open.get(&place)
            && out[i].0.range.end.row + 1 == start.row
            && out[i].1 == key
        {
            out[i].0.range.end.row = start.row;
            continue;
        }
        open.insert(place, out.len());
        out.push((run, key));
    }
    out.into_iter().map(|(range, _)| range).collect()
}

/// Everything that can be reached from some cells, nearest first, each cell once. `next` gives the
/// cells one step on. It stops at `most` cells and says whether that was all.
pub(crate) fn reach(
    from: &[CellRef],
    most: usize,
    mut next: impl FnMut(CellRef, &mut dyn FnMut(CellRef)),
) -> (Vec<CellRef>, bool) {
    let mut seen: HashSet<CellRef> = from.iter().copied().collect();
    let mut found: Vec<CellRef> = from.to_vec();
    let mut at = 0;
    // Ranges can overlap so much that looking costs far more than finding.
    let mut looks = most.saturating_mul(20);
    while at < found.len() {
        let here = found[at];
        at += 1;
        let mut full = false;
        next(here, &mut |cell| {
            if looks == 0 || found.len() >= most {
                full |= !seen.contains(&cell);
                return;
            }
            looks -= 1;
            if seen.insert(cell) {
                found.push(cell);
            }
        });
        if full {
            return (found, false);
        }
    }
    (found, true)
}
