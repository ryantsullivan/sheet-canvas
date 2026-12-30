//! The workbook for a file of its own, such as an .xlsx, where nothing can be linked: what linked
//! sources and pivots show becomes ordinary tables, and pivots become formulas over their source where
//! the file has its rows.

use std::collections::BTreeSet;

use sheet_data::{Formulas, Grid, Keys, Known, formulas, is_unclear, plan};
use sheet_model::book::Book;
use sheet_model::calc::{CalcEngine, CellRef, RangeRef};
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{
    self, Aggregate, Comparison, ConditionalRule, Operand, SeriesName, V1, ValidationRule,
};
use sheet_model::formula::shift;
use sheet_model::reference::is_name;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS};
use sheet_trace::{Filled, Graph, Kind};

use crate::aside;
use crate::blocks::{self, Block};
use crate::chart;
use crate::session::{Session, Table};
use crate::target;

/// The most cells that the formulas of all pivots read, together. They are worked out here to check
/// them, and by Excel when it opens the file.
const MOST_READ: u64 = 20_000_000;

const UNCHECKED: &str = "The workbook could not be calculated, so its formulas were not checked.";

/// The longest name that Excel takes for a column of a table.
const LONGEST_COLUMN: usize = 255;

/// The workbook as a file can hold it, and what is different there, as sentences for the person. Its
/// values are those of the session.
pub fn for_file(session: &Session) -> (Book, Vec<String>) {
    let made = for_file_with(session, &BTreeSet::new());
    (made.book, made.notes)
}

/// A workbook for a file that holds some pivots in a way of its own.
pub struct ForFile {
    pub book: Book,
    pub notes: Vec<String>,
    /// What those pivots show.
    pub results: Vec<Filled>,
}

/// [`for_file`], where the pivots with the ids in `native` stay pivots: they are no table there and have
/// no formulas. Nothing may read them.
pub fn for_file_with(session: &Session, native: &BTreeSet<String>) -> ForFile {
    let is_native =
        |block: &Block| block.id.strip_prefix("pivots/").is_some_and(|id| native.contains(id));
    let mut book = session.book().clone();
    let mut notes = Vec::new();
    let mut unread: Vec<String> =
        session.unread().iter().map(|problem| problem.to_string()).collect();
    for (id, sheet) in &session.files().sheets {
        let broken = sheet.broken().into_iter().map(|(pos, _)| CellRange::cell(pos));
        let cells = broken.chain(sheet.unused_runs().into_values());
        unread.extend(cells.map(|range| session.address(id, range)));
    }
    if !unread.is_empty() {
        notes.push(format!(
            "The file can lack what does not read in the workbook: {}.",
            some(unread)
        ));
    }
    hold_comments(session, &mut book);
    let mut tables = Vec::new();
    let mut refused = Vec::new();
    for block in session.blocks().iter().filter(|block| !is_native(block)) {
        if let Some(table) = block.table() {
            match no_table(session, &book, &table) {
                Some(why) => {
                    notes.push(format!(
                        "The cells of {} at {} are not a table in the file, because {why}.",
                        block.name,
                        session.address(&block.at.sheet, block.at.range)
                    ));
                    refused.push((block.name.to_lowercase(), why));
                }
                None => {
                    let id = free_id(&book, &block.id);
                    book.tables.insert(id, file_table(session, &table));
                    tables.push((block.id.as_str(), table));
                }
            }
        }
        if !block.id.starts_with("pivots/") {
            notes.push(linked_note(session, block));
        }
    }
    // Every table has to be there before a formula can read it.
    let mut made = Vec::new();
    let mut left = MOST_READ;
    let pivots = session.blocks().iter().filter(|block| block.id.starts_with("pivots/"));
    for block in pivots.filter(|block| !is_native(block)) {
        match pivot_formulas(session, block, &tables, &refused, &mut left) {
            Ok((formulas, amounts)) => {
                put(&mut book, block, &formulas, &|_| true);
                made.push((block, formulas, amounts));
            }
            Err(why) => notes.push(numbers_note(session, block, &why)),
        }
    }
    let mut missing = Missing::find(session, &book);
    for block in session.blocks().iter().filter(|block| is_native(block)) {
        missing.tables.remove(&block.name.to_lowercase());
    }
    place_charts(session, &mut book, &missing.tables, &mut notes);
    if !missing.is_empty() {
        missing.leave_out(session, &mut book, &mut notes);
    }
    // The formulas of a pivot can read cells that keep their value.
    let kept = keep_errors(session, &missing, &mut book, &mut notes);
    // The day can be another one than when the workbook was last calculated.
    let now = session.at_this_moment();
    let moment = now.as_ref().unwrap_or(session);
    let calc = (!made.is_empty()).then(|| session.calculated(&book)).flatten();
    for (block, formulas, amounts) in &made {
        let wrong = differing(moment, calc.as_deref(), block, formulas, amounts);
        put(&mut book, block, formulas, &|column| !wrong.contains(&column));
        notes.push(pivot_note(session, block, formulas, &wrong));
    }
    keep_changed((session, moment), &missing, &mut book, kept, !made.is_empty(), &mut notes);
    book.pivots.retain(|id, _| native.contains(id));
    for data in book.data.values_mut() {
        data.at = None;
    }
    let results = session.blocks().iter().filter(|block| is_native(block));
    let results = results.filter_map(|block| session.result(block)).collect();
    ForFile { book, notes, results }
}

/// A comment can be known by the formula of its cell alone, which the file may not have there.
fn hold_comments(session: &Session, book: &mut Book) {
    for (id, thread) in &mut book.comments {
        let Some(talk) = session.talk(id) else { continue };
        for (anchor, spot) in thread.anchors.iter_mut().zip(talk.spots) {
            let (Some(_), Some(at)) = (&anchor.formula, spot.at) else { continue };
            let axes = session.wire().axes(&at.sheet);
            let corner = |pos: CellPos| (axes.rows.id(pos.row), axes.cols.id(pos.col));
            (anchor.from, anchor.to) = (corner(at.range.start), corner(at.range.end));
        }
    }
}

/// Why Excel would not take this table beside those that are there.
fn no_table(session: &Session, book: &Book, table: &Table) -> Option<String> {
    let is_it = |name: &str| name.to_lowercase() == table.name.to_lowercase();
    let is_taken = book.tables.values().any(|other| is_it(&other.name))
        || book.workbook.names.iter().any(|name| is_it(&name.name));
    // Formulas mean the first of two results with one name, also where that one is no table.
    let first = session.blocks().iter().filter_map(Block::table).find(|block| is_it(&block.name));
    let is_taken = is_taken || first.is_some_and(|first| first.at != table.at);
    let own: Vec<Table> = session.tables().into_iter().map(|(_, own)| own).collect();
    let is_taken = is_taken || own.iter().any(|own| is_it(&own.name));
    let mut met = own
        .iter()
        .filter(|own| own.at.sheet == table.at.sheet && own.at.range.overlaps(&table.at.range));
    let is_long = |name: &String| name.encode_utf16().count() > LONGEST_COLUMN;
    if !is_name(&table.name) {
        Some("a table is named with the letters A to Z, digits, _ and . alone".into())
    } else if is_taken {
        Some("something else has its name".into())
    } else if let Some(other) = met.next() {
        Some(format!("they stand in the table {}", other.name))
    } else if table.columns.len() != table.at.range.cols() as usize {
        Some("they have no columns".into())
    } else if table.columns.iter().map(|name| name.to_lowercase()).collect::<BTreeSet<_>>().len()
        < table.columns.len()
    {
        Some("two of its columns have one name".into())
    } else if table.columns.iter().any(is_long) {
        Some(format!("a column has a name of more than {LONGEST_COLUMN} characters"))
    } else {
        None
    }
}

/// Finds what reads something that the file does not have.
struct Missing {
    /// The workbook as the file has it, with every name as the person wrote it.
    graph: Graph,
    /// The linked sources, pivots and tables that are no table there, in lowercase.
    tables: BTreeSet<String>,
    /// Linked rows and results that a sheet does not show.
    unknown: Vec<RangeRef>,
}

impl Missing {
    fn find(session: &Session, book: &Book) -> Self {
        // A file that does not read can still say what it would be called.
        const KINDS: [&str; 3] = ["data/", "pivots/", "tables/"];
        let parts = session.files().parts.iter();
        let blocks = parts.filter(|(path, _)| KINDS.iter().any(|kind| path.starts_with(kind)));
        let mut tables: BTreeSet<String> = blocks
            .filter_map(|(_, part)| Some(part.get("name")?.as_str()?.to_lowercase()))
            .collect();
        for table in book.tables.values() {
            tables.remove(&table.name.to_lowercase());
        }
        let unknown = session.blocks().iter().flat_map(|block| {
            let sheet = session.index(&block.at.sheet);
            let ranges = block.unknown.iter();
            ranges.filter_map(move |&range| Some(RangeRef { sheet: sheet?, range }))
        });
        Self { graph: Graph::build(&book.calc()), tables, unknown: unknown.collect() }
    }

    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.unknown.is_empty()
    }

    fn is_unknown(&self, sheet: u32, range: CellRange) -> bool {
        self.unknown.iter().any(|gone| gone.sheet == sheet && gone.range.overlaps(&range))
    }

    /// Whether a formula names a source or a pivot that has no table.
    fn names_table(&self, formula: &sheet_trace::Formula) -> bool {
        formula.unknown.iter().any(|name| self.tables.contains(&name.to_lowercase()))
    }

    /// Whether a text in a formula names one, as in `INDIRECT("ByRegion[Sales]")`.
    fn is_told(&self, formula: &str) -> bool {
        let mut is_told = false;
        if let Ok(expr) = sheet_trace::parse(formula) {
            expr.each(&mut |part| {
                if let Kind::Text(text) = &part.kind {
                    let name = text.split('[').next().unwrap_or_default().trim();
                    is_told |= self.tables.contains(&name.to_lowercase());
                }
            });
        }
        is_told
    }

    /// Whether what stands for all cells of a range reads something that is not there.
    fn is_read(&self, text: &str, sheet: u32, range: CellRange) -> bool {
        let text = formula_of(text);
        let CellRange { start, end } = range;
        // For the last cell, a reference has moved along.
        let rows = i64::from(end.row) - i64::from(start.row);
        let moved = shift(&text, rows, i64::from(end.col) - i64::from(start.col));
        let first = self.graph.read(&text, CellRef { sheet, cell: start });
        let last = self.graph.read(&moved, CellRef { sheet, cell: end });
        let ranges = |formula: &sheet_trace::Formula| -> Vec<RangeRef> {
            formula.reads.iter().filter(|read| !read.place_only).map(|read| read.range).collect()
        };
        let (a, b) = (ranges(&first), ranges(&last));
        // References to the same cells count once. Where some do, any two can belong together.
        let mut named = 0;
        if let Ok(expr) = sheet_trace::parse(&text) {
            expr.each(&mut |part| {
                named += usize::from(matches!(part.kind, Kind::Area(_) | Kind::Table(_)));
            });
        }
        // One that moves off the sheet is none at the end. It has been everywhere on the way.
        let is_off = moved.contains("#REF!") && !text.contains("#REF!");
        let edge = CellRange::cell(CellPos::new(
            if rows == 0 { 1 } else { MAX_ROWS },
            if start.col == end.col { 1 } else { MAX_COLS },
        ));
        let is_paired = a.len() == named && b.len() == named;
        let between = |a: RangeRef, b: RangeRef| {
            let (x, y) = (a.range, b.range);
            let start = CellPos::new(x.start.row.min(y.start.row), x.start.col.min(y.start.col));
            let end = CellPos::new(x.end.row.max(y.end.row), x.end.col.max(y.end.col));
            a.sheet == b.sheet && self.is_unknown(a.sheet, CellRange { start, end })
        };
        self.names_table(&first)
            || first.dynamic && (!self.unknown.is_empty() || self.is_told(&text))
            || match is_paired {
                true => a.iter().zip(&b).any(|(a, b)| between(*a, *b)),
                false => a.iter().chain(&b).any(|one| {
                    a.iter().chain(&b).any(|other| between(*one, *other))
                        || is_off && between(*one, RangeRef { sheet: one.sheet, range: edge })
                }),
            }
    }

    /// Takes the names and the rules that read such things out of the file. A name stays as an error,
    /// so no formula takes another one with its name for it.
    fn leave_out(&self, session: &Session, book: &mut Book, notes: &mut Vec<String>) {
        let mut left_out = Vec::new();
        for name in &mut book.workbook.names {
            // One for the whole workbook does not see the names of a sheet.
            let sheet = name.sheet.as_deref().and_then(|id| session.index(id)).unwrap_or(u32::MAX);
            // A name for cells is right whatever they hold.
            let is_range = sheet_trace::parse(&formula_of(&name.refers_to))
                .is_ok_and(|expr| matches!(expr.kind, Kind::Area(_)));
            let first = CellRange::cell(CellPos::new(1, 1));
            if !is_range && self.is_read(&name.refers_to, sheet, first) {
                name.refers_to = "=#REF!".into();
                left_out.push(format!("the name {}", name.name));
            }
        }
        for (id, sheet) in &mut book.sheets {
            let Some(index) = session.index(id) else { continue };
            let mut keep = |range: CellRange, texts: Vec<&str>| {
                let is_gone = texts.iter().any(|text| self.is_read(text, index, range));
                if is_gone {
                    left_out.push(format!("a rule on {}", session.address(id, range)));
                }
                !is_gone
            };
            let settings = &mut sheet.settings;
            settings.conditional.retain(|item| {
                item.known().is_none_or(|item| keep(item.range, shown_by(&item.rule)))
            });
            settings.validation.retain(|item| {
                item.known().is_none_or(|item| keep(item.range, accepted_by(&item.rule)))
            });
        }
        if !left_out.is_empty() {
            notes.push(format!(
                "The file does not have {}, because they read rows or a table that the file does not have.",
                some(left_out)
            ));
        }
    }
}

/// A chart can read a result by its name. Where that is no table in the file, it reads the cells, and
/// what has no cells either is left out.
fn place_charts(
    session: &Session,
    book: &mut Book,
    missing: &BTreeSet<String>,
    notes: &mut Vec<String>,
) {
    let named = |text: &str| text.split('[').next().unwrap_or_default().trim().to_lowercase();
    // Whether there are such cells.
    let place = |text: &mut String| {
        if missing.contains(&named(text)) {
            let Ok(at) = chart::cells(session, text) else { return false };
            *text = session.address(&at.sheet, at.range);
        }
        true
    };
    let mut cut = Vec::new();
    book.charts.retain(|id, chart| {
        let before = chart.series.len();
        chart.series.retain_mut(|series| {
            if let Some(SeriesName::Cell { range, .. }) = &mut series.name
                && missing.contains(&named(range))
            {
                // The words are in its first cell.
                match target::resolve(session, range) {
                    Ok(at) => {
                        let first = CellRange::cell(at.range.start);
                        *range = session.address(&at.sheet, first);
                    }
                    Err(_) => series.name = None,
                }
            }
            series.totals.retain_mut(&place);
            place(&mut series.values) && series.x.as_mut().is_none_or(place)
        });
        let has_categories = chart.categories.as_mut().is_none_or(place);
        if !has_categories {
            chart.categories = None;
        }
        if chart.series.len() < before || !has_categories {
            cut.push(chart.title.clone().unwrap_or_else(|| id.clone()));
        }
        before == 0 || !chart.series.is_empty()
    });
    if !cut.is_empty() {
        notes.push(format!(
            "Charts that show linked rows which are not all there have less in the file, or are not in \
             it: {}.",
            some(cut)
        ));
    }
}

/// A reference as a formula.
fn formula_of(text: &str) -> String {
    if text.starts_with('=') { text.into() } else { format!("={text}") }
}

fn operands(when: &Comparison) -> Vec<&str> {
    let texts = std::iter::once(&when.value).chain(&when.to).filter_map(|operand| match operand {
        Operand::Text(text) => Some(text.as_str()),
        Operand::Number(_) => None,
    });
    texts.filter(|text| text.starts_with('=')).collect()
}

/// The formulas of a rule about how cells look.
fn shown_by(rule: &ConditionalRule) -> Vec<&str> {
    match rule {
        ConditionalRule::Cell { when, .. } => operands(when),
        ConditionalRule::Formula { formula, .. } => vec![formula],
        _ => Vec::new(),
    }
}

/// The formulas and references of a rule about what cells accept.
fn accepted_by(rule: &ValidationRule) -> Vec<&str> {
    match rule {
        ValidationRule::List { source, .. } => source.iter().map(String::as_str).collect(),
        ValidationRule::Checkbox {} => Vec::new(),
        ValidationRule::Integer(when)
        | ValidationRule::Decimal(when)
        | ValidationRule::Date(when)
        | ValidationRule::TextLength(when) => operands(when),
        ValidationRule::Formula { formula } => vec![formula],
    }
}

/// The first five, each cut to what reads well, and how many more there are.
fn some(mut all: Vec<String>) -> String {
    let more = all.len().saturating_sub(5);
    all.truncate(5);
    for one in &mut all {
        if let Some((end, _)) = one.char_indices().nth(60) {
            one.replace_range(end.., "…");
        }
    }
    match more {
        0 => all.join(", "),
        more => format!("{} and {more} more", all.join(", ")),
    }
}

pub(crate) fn file_table(session: &Session, table: &Table) -> files::Table {
    files::Table {
        version: V1,
        name: table.name.clone(),
        range: session.address(&table.at.sheet, table.at.range),
        columns: table.columns.clone(),
        totals: table.totals,
        banded: None,
        filters: Vec::new(),
        other: Default::default(),
    }
}

fn free_id(book: &Book, block: &str) -> String {
    let id = block.replace('/', "-");
    let mut all = std::iter::once(id.clone()).chain((2..).map(|n| format!("{id}-{n}")));
    all.find(|id| !book.tables.contains_key(id)).expect("numbers never run out")
}

fn linked_note(session: &Session, block: &Block) -> String {
    let (name, at) = (&block.name, session.address(&block.at.sheet, block.at.range));
    match (&block.problem, block.cut_from) {
        (Some((_, why)), _) => format!("The linked rows of {name} at {at} are missing: {why}."),
        (None, Some(rows)) => format!(
            "The file holds the rows of {name} that {at} shows, of {rows}, and does not follow the data \
             file."
        ),
        (None, None) => format!(
            "The linked rows of {name} at {at} are as they were when the file was made. They do not \
             follow the data file."
        ),
    }
}

/// Puts the formulas of the wanted columns into a pivot's cells, and its numbers into the others.
fn put(book: &mut Book, block: &Block, formulas: &Formulas, wanted: &dyn Fn(usize) -> bool) {
    let Some(sheet) = book.sheets.get_mut(&block.at.sheet) else { return };
    let start = block.at.range.start;
    for (row, cells) in (start.row + 1..).zip(&formulas.cells) {
        for (column, formula) in cells.iter().enumerate() {
            let pos = CellPos::new(row, start.col + column as u32);
            let Some(line) = sheet.cells.cells.get_mut(&pos) else { continue };
            match formula {
                Some(formula) if wanted(column) => line.content = Content::Formula(formula.clone()),
                Some(_) => line.content = block.cells[&pos].content.clone(),
                None => {}
            }
        }
    }
}

/// The columns of a pivot's formulas.
fn columns(formulas: &Formulas) -> Vec<usize> {
    let width = formulas.cells.first().map_or(0, Vec::len);
    let has_formula = |column: &usize| formulas.cells.iter().any(|row| row[*column].is_some());
    (0..width).filter(has_formula).collect()
}

/// The columns with a formula that calculates to another number than the pivot has.
fn differing(
    session: &Session,
    calc: Option<&dyn CalcEngine>,
    block: &Block,
    formulas: &Formulas,
    amounts: &[f64],
) -> Vec<usize> {
    let start = block.at.range.start;
    let sheet = session.index(&block.at.sheet).unwrap_or_default();
    let place = |row: usize, column: usize| {
        CellPos::new(start.row + 1 + row as u32, start.col + column as u32)
    };
    let is_right = |row: usize, column: usize, most: f64| {
        let cell = place(row, column);
        let now = calc.and_then(|calc| calc.value(CellRef { sheet, cell }).ok());
        formulas.cells[row][column].is_none()
            || now.is_some_and(|now| is_close(&now, &session.value(&block.at.sheet, cell), most))
    };
    let wrong = |column: &usize| {
        let rows = 0..formulas.cells.len();
        let shown = rows.clone().map(|row| session.value(&block.at.sheet, place(row, *column)));
        let most = shown.fold(amounts[*column], |most: f64, value| match value {
            CellValue::Number(n) => most.max(n.abs()),
            _ => most,
        });
        rows.into_iter().any(|row| !is_right(row, *column, most))
    };
    columns(formulas).into_iter().filter(wrong).collect()
}

/// A formula that reads rows which are not all there shows an error. In the file it would add up those
/// that are, so it keeps the error. One that names what the file does not have keeps its value.
fn keep_errors(
    session: &Session,
    missing: &Missing,
    book: &mut Book,
    notes: &mut Vec<String>,
) -> BTreeSet<CellRef> {
    if session.calc_problem().is_some() {
        notes.push(UNCHECKED.into());
    }
    let can_calculate = session.calc_problem().is_none();
    let mut kept = BTreeSet::new();
    keep(session, book, &mut kept, &|formula, at, value| {
        if !can_calculate {
            return missing.is_read(formula, at.sheet, CellRange::cell(at.cell));
        }
        // No file can hold an unreadable one for a formula. That goes for all that follows from it:
        // left live, `IFERROR(B6,0)` would show a 0 that the workbook does not.
        let read = missing.graph.read(formula, at);
        *value == CellValue::Error { error: ErrorCode::Unreadable }
            || missing.names_table(&read)
            || read.dynamic && missing.is_told(formula)
    });
    if can_calculate && !kept.is_empty() {
        keep_filled(session, book, &kept, notes);
    }
    kept
}

/// What reads the formulas that are gone has its value again. Others can still tell, such as `ROWS` of
/// a name, or `IFERROR(SUM(K8#),0)` once K8 fills nothing. Those keep their value too, and so do
/// formulas that ask which cells hold formulas, since `has_new` ones hold some now.
fn keep_changed(
    (session, moment): (&Session, &Session),
    missing: &Missing,
    book: &mut Book,
    mut kept: BTreeSet<CellRef>,
    has_new: bool,
    notes: &mut Vec<String>,
) {
    let is_unread = !session.unread().is_empty();
    let can_differ = has_new || is_unread || !missing.is_empty() || !kept.is_empty();
    // A value in place of a formula can change what reads it, so this goes on until nothing does.
    while session.calc_problem().is_none() && can_differ {
        let before = kept.clone();
        let reads_kept = |formula: &str, at: CellRef| {
            let formula = missing.graph.read(formula, at);
            let is_in = |range: RangeRef| {
                let CellRange { start, end } = range.range;
                let cell = |cell| CellRef { sheet: range.sheet, cell };
                let mut near = before.range(cell(start)..=cell(end));
                near.any(|kept| range.range.contains(kept.cell))
            };
            (formula.dynamic || aside::asks(&formula.text))
                && formula.reads.iter().any(|read| is_in(read.range))
        };
        // A formula that changes by itself says nothing here.
        let restless = session.restless();
        let calc = session.calculated(book);
        if calc.is_none() && !notes.iter().any(|note| note == UNCHECKED) {
            notes.push(UNCHECKED.into());
        }
        keep(session, book, &mut kept, &|formula, at, _| {
            let is_error = |value: &CellValue| matches!(value, CellValue::Error { .. });
            match calc.as_ref().and_then(|calc| calc.value(at).ok()) {
                Some(now) => {
                    let id = &session.order()[at.sheet as usize];
                    let value = &moment.value(id, at.cell);
                    let can_follow = || {
                        is_unread || missing.graph.read(formula, at).dynamic || aside::asks(formula)
                    };
                    let is_changed = is_error(&now) != is_error(value)
                        || !is_close(&now, value, 0.0) && can_follow();
                    is_changed
                        && (!restless.contains(&at)
                            || reads_kept(formula, at)
                            || missing.is_read(formula, at.sheet, CellRange::cell(at.cell)))
                }
                None => missing.is_read(formula, at.sheet, CellRange::cell(at.cell)),
            }
        });
        if kept.len() == before.len() {
            break;
        }
        keep_filled(session, book, &kept, notes);
    }
    if kept.is_empty() {
        return;
    }
    let address = |at: &CellRef| {
        session.address(&session.order()[at.sheet as usize], CellRange::cell(at.cell))
    };
    notes.push(format!(
        "The file has no formula in {}, because it cannot be calculated, or reads rows, a table or \
         a formula that the file does not have as the workbook does. What the cell showed is there instead.",
        some(kept.iter().map(address).collect())
    ));
}

/// Puts the values of some formulas in their place, by the formula, its cell and what that shows.
fn keep(
    session: &Session,
    book: &mut Book,
    kept: &mut BTreeSet<CellRef>,
    is_lost: &dyn Fn(&str, CellRef, &CellValue) -> bool,
) {
    for (sheet, id) in (0..).zip(session.order()) {
        let mut lines = Vec::new();
        for (pos, line) in session.cells(id) {
            let Content::Formula(formula) = &line.content else { continue };
            let (at, value) = (CellRef { sheet, cell: *pos }, session.value(id, *pos));
            if !kept.contains(&at) && is_lost(formula, at, &value) {
                let content = blocks::content(&value);
                lines.push((*pos, CellLine { content, fill: None, ..line.clone() }));
                kept.insert(at);
            }
        }
        write(book, id, lines);
    }
}

/// Gives many cells of a sheet their content and look.
fn write(book: &mut Book, sheet: &str, lines: Vec<(CellPos, CellLine)>) {
    let cells = lines.iter().map(|(pos, _)| CellRange::cell(*pos));
    let around = cells.reduce(|a, b| CellRange {
        start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    });
    let (Some(around), Some(sheet)) = (around, book.sheets.get_mut(sheet)) else { return };
    sheet.cells.open_up(around);
    let mut writer = sheet.cells.writer(around);
    for (pos, line) in lines {
        writer.put(pos, line);
    }
}

/// Gives the cells that a formula filled their values, where that formula is gone.
fn keep_filled(
    session: &Session,
    book: &mut Book,
    kept: &BTreeSet<CellRef>,
    notes: &mut Vec<String>,
) {
    let restless = session.restless();
    let whole = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
    let mut filled = Vec::new();
    for (sheet, id) in (0..).zip(session.order()) {
        let cells = session.cells(id).iter();
        let blank = cells.filter(|(_, line)| line.content == Content::Blank).map(|(pos, _)| *pos);
        let mut all: BTreeSet<CellPos> = session.spills(id, whole).chain(blank).collect();
        all.retain(|pos| session.value(id, *pos) != CellValue::Blank);
        // What a formula can have filled: the cells below and beside it that something did.
        let room = |from: CellPos| {
            let down = |row: &u32| all.contains(&CellPos::new(*row, from.col));
            let right = |col: &u32| all.contains(&CellPos::new(from.row, *col));
            let row = (from.row + 1..).take_while(down).last().unwrap_or(from.row);
            let col = (from.col + 1..).take_while(right).last().unwrap_or(from.col);
            CellRange { start: from, end: CellPos::new(row, col) }
        };
        let is_formula = |at: &&CellRef| {
            let line = session.cells(id).get(&at.cell);
            at.sheet == sheet
                && line.is_some_and(|line| matches!(line.content, Content::Formula(_)))
        };
        // A live formula of another size each time needs those cells empty, unless they come from one
        // that is gone.
        let gone: Vec<CellRange> = kept
            .iter()
            .filter(is_formula)
            .map(|at| room(at.cell))
            .filter(|room| room.start != room.end)
            .collect();
        let live = restless.iter().filter(|at| !kept.contains(at)).filter(is_formula);
        let live: Vec<CellRange> =
            live.map(|at| room(at.cell)).filter(|room| room.start != room.end).collect();
        if !live.is_empty() {
            all.retain(|pos| {
                let is_in = |rooms: &[CellRange]| rooms.iter().any(|room| room.contains(*pos));
                is_in(&gone) || !is_in(&live)
            });
        }
        filled.push((sheet, id, all));
    }
    if filled.iter().all(|(_, _, cells)| cells.is_empty()) {
        return;
    }
    let Some(calc) = session.calculated(book) else {
        let note = "Cells that a formula filled can be empty in the file, because it could not be \
                    calculated.";
        if notes.iter().all(|other| other != note) {
            notes.push(note.into());
        }
        return;
    };
    for (sheet, id, cells) in filled {
        let is_gone = |cell: &CellPos| {
            let now = calc.value(CellRef { sheet, cell: *cell });
            now.is_ok_and(|now| now == CellValue::Blank)
        };
        let lines = cells.into_iter().filter(is_gone).map(|cell| {
            let content = blocks::content(&session.value(id, cell));
            let line = match session.cells(id).get(&cell) {
                Some(line) => CellLine { content, fill: None, ..line.clone() },
                None => CellLine::new(content),
            };
            (cell, line)
        });
        write(book, id, lines.collect());
    }
}

fn pivot_note(session: &Session, block: &Block, formulas: &Formulas, wrong: &[usize]) -> String {
    if columns(formulas).len() == wrong.len() {
        return numbers_note(session, block, "its formulas could not be checked");
    }
    let at = session.address(&block.at.sheet, block.at.range);
    let mut note = format!(
        "The pivot {} at {at} is a table of formulas. Its rows, and what it filters by, are those of \
         when the file was made.",
        block.name
    );
    let is_fixed =
        |(at, name): &(usize, &String)| wrong.contains(at) || formulas.fixed.contains(name);
    let fixed = block.columns.iter().enumerate().filter(is_fixed);
    let fixed: Vec<String> = fixed.map(|(_, name)| name.clone()).collect();
    if !fixed.is_empty() {
        note +=
            &format!(" Some numbers in {} are values, because no formula gives them.", some(fixed));
    }
    if !formulas.empty.is_empty() {
        note += &format!(
            " Empty cells in {} stay empty when their rows change.",
            some(formulas.empty.clone())
        );
    }
    note
}

fn numbers_note(session: &Session, block: &Block, why: &str) -> String {
    let shows =
        if block.problem.is_some() { "shows an error" } else { "is plain numbers in the file" };
    format!(
        "The pivot {} at {} {shows}, because {why}.",
        block.name,
        session.address(&block.at.sheet, block.at.range)
    )
}

/// The formulas of a pivot, or why it has none. `tables` are the blocks that are tables in the file, and
/// `refused` those that cannot be, with the reason. `left` is how many cells its formulas can still read.
/// With each column goes the largest amount in its sums.
fn pivot_formulas(
    session: &Session,
    block: &Block,
    tables: &[(&str, Table)],
    refused: &[(String, String)],
    left: &mut u64,
) -> Result<(Formulas, Vec<f64>), String> {
    if let Some((_, why)) = &block.problem {
        return Err(why.clone());
    }
    let pivot = blocks::pivot(session, &block.id).ok_or("its file does not read")?;
    let is_source = |name: &str| name.to_lowercase() == pivot.source.to_lowercase();
    // A linked source comes before a table with its name, as it does for the pivot itself.
    let (table, known) = match blocks::source(session, &pivot.source) {
        Some(data) => {
            let mut linked = tables.iter().filter(|(id, _)| !id.starts_with("pivots/"));
            let table = linked.find(|(_, table)| is_source(&table.name));
            (table.map(|(_, table)| table.clone()), Known::all(&data))
        }
        None => {
            let own = session.tables().into_iter().map(|(_, table)| table);
            let mut all = own.chain(tables.iter().map(|(_, table)| table.clone()));
            let table = all.find(|table| is_source(&table.name));
            let known = table.iter().flat_map(|table| blocks::known(session, table)).collect();
            (table, known)
        }
    };
    let table = table.ok_or_else(|| {
        let name = &pivot.source;
        match refused.iter().find(|(source, _)| *source == name.to_lowercase()) {
            Some((_, why)) => format!("{name} is not a table in the file: {why}"),
            None => format!(
                "the file does not have all rows of {name}. Show them on a sheet to have formulas"
            ),
        }
    })?;
    let plan = plan(&pivot, &known, &|text| blocks::cell(session, text))?;
    let range = table.at.range;
    let is_other = |(col, name): (u32, &String)| {
        let rows = range.start.row + 1..=range.end.row - u32::from(table.totals);
        let cell = |row| session.value(&table.at.sheet, CellPos::new(row, col));
        plan.reads.contains(name) && is_unclear(&plan, name, &rows.map(cell).collect::<Vec<_>>())
    };
    if (range.start.col..).zip(&table.columns).any(is_other) {
        return Err("Excel can take some texts of its source for numbers or filled cells".into());
    }
    let (grid, keys) = blocks::tally(session, plan.clone(), &table)?;
    if grid.rows.len() == usize::from(grid.totals) {
        return Err("no row passes its filters".into());
    }
    if !shows(session, block, &grid, &keys) {
        return Err("it was not up to date".into());
    }
    let rows = u64::from(table.at.range.rows());
    let cells = grid.rows.len() as u64 * (grid.columns.len() - grid.labels) as u64;
    let too_long = || Err("its formulas would take Excel too long".into());
    if cells * rows > *left {
        return too_long();
    }
    let formulas = formulas(&plan, &keys, &grid, &table.name, &table.columns, block.at.range.start);
    // Each criterion reads a column of its own.
    let column = format!("{}[", table.name);
    let read = formulas.cells.iter().flatten().flatten().map(|text| text.matches(&column).count());
    let read = read.sum::<usize>() as u64;
    if read == 0 {
        return Err("no formula gives them".into());
    }
    if read * rows > *left {
        return too_long();
    }
    *left -= read * rows;
    // Amounts that cancel out leave the last digits of the largest.
    let largest = |at: usize| {
        let measure = &plan.values[at.checked_sub(grid.labels)? % plan.values.len()];
        let name = &plan.reads[measure.column.filter(|_| measure.how == Aggregate::Sum)?];
        let col = (range.start.col..).zip(&table.columns).find(|(_, column)| *column == name)?.0;
        let values = (range.start.row + 1..=range.end.row)
            .map(|row| session.value(&table.at.sheet, CellPos::new(row, col)));
        Some(values.fold(0.0, |most: f64, value| match value {
            CellValue::Number(n) => most.max(n.abs()),
            _ => most,
        }))
    };
    let amounts = (0..grid.columns.len()).map(|at| largest(at).unwrap_or_default()).collect();
    Ok((formulas, amounts))
}

/// Whether a block shows this grid.
fn shows(session: &Session, block: &Block, grid: &Grid, keys: &Keys) -> bool {
    let start = block.at.range.start;
    let same = |(i, row): (u32, &Vec<CellValue>)| {
        (start.col..).zip(row).all(|(col, value)| {
            let shown = session.value(&block.at.sheet, CellPos::new(start.row + 1 + i, col));
            is_close(&shown, value, 0.0)
        })
    };
    block.columns == grid.columns
        && block.at.range.rows() as usize == grid.rows.len() + 1
        && keys.rows.len() <= grid.rows.len()
        && (0..).zip(&grid.rows).all(same)
}

/// Adding up in another order can change the last digits. `most` is the largest number that they can
/// be what is left of.
fn is_close(a: &CellValue, b: &CellValue, most: f64) -> bool {
    match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => {
            (a - b).abs() <= 1e-9 * a.abs().max(b.abs()) + 1e-13 * most
        }
        (a, b) => a == b,
    }
}
