//! Linked sources and pivots on the sheets. Their files say what to show, and the cells they fill are
//! results: never written to a sheet's file, and worked out again whenever what they read changes.
//!
//! A pivot over a table is worked out here, from the values its cells have. What reads a data file is
//! worked out by the engine, which puts its [`Answer`] into the document's `results` map. An answer to
//! anything but the question asked now is an old one, and the block waits for the next.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_data::pivot::{MOST_COLUMNS, Unsummed};
use sheet_data::{Answer, Datum, Got, Grid, Keys, Known, Plan, Query, Reads, Tally, plan};
use sheet_model::calc::RangeRef;
use sheet_model::cells::{CellLine, Cells, Content};
use sheet_model::files::{DataSource, Pivot};
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS, Role};

use crate::circles::{self, Node};
use crate::merges;
use crate::session::{Refused, Session, State, Table};
use crate::suggest::{Open, Pick, same_author, with_needed};
use crate::target::{self, Target};
use crate::wire::{self, PARTS, RESULTS, Wire};
use yrs::{Any, Map as _, Out, ReadTxn, TransactionMut};

/// The rows of a source that a sheet shows when its file does not say.
pub const ROWS: u32 = 5_000;
const MOST_SHOWN: u32 = 50_000;
const MOST_CELLS: u32 = 200_000;

/// The cells of a block. There can be many, and most changes leave them as they are.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lines(Arc<Cells>);

impl PartialEq for Lines {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl Deref for Lines {
    type Target = Cells;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<Cells> for Lines {
    fn from(cells: Cells) -> Self {
        Self(Arc::new(cells))
    }
}

/// A linked source or a pivot and the cells it fills.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// Its file without the ending, such as `pivots/rides-by-month`.
    pub id: String,
    pub name: String,
    /// The cells it fills; one cell when there is a problem.
    pub at: Target,
    pub columns: Vec<String>,
    pub totals: bool,
    /// How many rows the source has, when only the first of them are shown.
    pub cut_from: Option<u64>,
    /// Why it has no result, and the error its first cell shows.
    pub problem: Option<(ErrorCode, String)>,
    /// What a person should know about the data behind it.
    pub notes: Vec<String>,
    pub(crate) cells: Lines,
    /// The answer the cells were made from.
    pub(crate) made_from: Option<Read>,
    /// Cells that a formula must not take for blank or for all there is.
    pub(crate) unknown: Vec<CellRange>,
}

impl Block {
    /// Whether it still waits for the engine to read the data file.
    pub fn waits(&self) -> bool {
        matches!(self.problem, Some((ErrorCode::GettingData, _)))
    }

    /// The table that formulas can use, when all of it is there.
    pub(crate) fn table(&self) -> Option<Table> {
        let whole = self.problem.is_none() && self.cut_from.is_none();
        whole.then(|| Table {
            name: self.name.clone(),
            at: self.at.clone(),
            columns: self.columns.clone(),
            totals: self.totals,
        })
    }
}

/// An answer from the document. Comparing one with itself costs nothing.
#[derive(Clone, Debug)]
pub(crate) struct Read(pub Arc<Answer>);

impl PartialEq for Read {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

/// A linked source or a pivot, as its file says.
enum Asked {
    Data(DataSource),
    Pivot(Pivot),
}

impl Asked {
    fn read(path: &str, value: &Value) -> Option<Self> {
        let value = || value.clone();
        match path.split_once('/')?.0 {
            "data" => serde_json::from_value(value()).ok().map(Self::Data),
            "pivots" => serde_json::from_value(value()).ok().map(Self::Pivot),
            _ => None,
        }
    }

    fn at(&self) -> Option<&str> {
        match self {
            Self::Data(data) => data.at.as_deref(),
            Self::Pivot(pivot) => Some(&pivot.at),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Data(data) => &data.name,
            Self::Pivot(pivot) => &pivot.name,
        }
    }
}

/// What a block gets its rows from.
enum Rows {
    /// A data file, which the engine reads.
    File(Box<Query>),
    Here(Got),
}

fn id_of(path: &str) -> Option<&str> {
    path.strip_suffix(".json")
}

/// The linked source with this name.
pub fn source(session: &Session, name: &str) -> Option<DataSource> {
    let lower = name.to_lowercase();
    all_sources(session).into_iter().find(|data| data.name.to_lowercase() == lower)
}

/// The linked sources of a workbook.
pub fn all_sources(session: &Session) -> Vec<DataSource> {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with("data/"));
    parts
        .filter_map(|(path, value)| match Asked::read(path, value)? {
            Asked::Data(data) => Some(data),
            Asked::Pivot(_) => None,
        })
        .collect()
}

/// What a filter compares with: the value of one cell, by its address or its name.
pub(crate) fn cell(session: &Session, text: &str) -> Result<CellValue, String> {
    let at = target::resolve(session, text).map_err(|Refused(why)| why)?;
    if at.range.start != at.range.end {
        return Err(format!("the filter reads {text}, which is not one cell"));
    }
    known_values(session, &at)?;
    Ok(session.value(&at.sheet, at.range.start))
}

/// Refuses cells whose values are missing, which would read as blank.
fn known_values(session: &Session, at: &Target) -> Result<(), String> {
    match session.is_unknown(at) {
        true => Err(format!(
            "it reads {}, where values are still missing",
            session.address(&at.sheet, at.range)
        )),
        false => Ok(()),
    }
}

/// The columns of a table, and what its first row says about them.
pub(crate) fn known(session: &Session, table: &Table) -> Vec<Known> {
    let first = table.at.range.start;
    let cells = session.cells(&table.at.sheet);
    let columns = (first.col..).zip(&table.columns);
    let known = columns.map(|(col, name)| {
        let line = cells.get(&CellPos::new(first.row + 1, col));
        let format = line.and_then(|line| match (&line.format, &line.content) {
            (Some(format), _) => Some(format.clone()),
            (None, Content::Date(date)) => {
                Some(if date.has_time() { "datetime" } else { "date" }.to_string())
            }
            _ => None,
        });
        Known { name: name.clone(), kind: None, format }
    });
    known.collect()
}

/// The question a block asks, or its rows when the workbook itself has the answer.
fn ask(session: &Session, asked: &Asked) -> Result<Rows, String> {
    let pivot = match asked {
        Asked::Data(data) => {
            let columns = data.columns.len().max(1) as u32;
            let most = data.rows.unwrap_or(ROWS).min(MOST_SHOWN).min(MOST_CELLS / columns);
            return Ok(Rows::File(Box::new(Query::Rows { from: Reads::from(data), most })));
        }
        Asked::Pivot(pivot) => pivot,
    };
    let look = |text: &str| cell(session, text);
    if let Some(data) = source(session, &pivot.source) {
        let plan = plan(pivot, &Known::all(&data), &look)?;
        return Ok(Rows::File(Box::new(Query::Pivot { from: Reads::from(&data), plan })));
    }
    let lower = pivot.source.to_lowercase();
    let tables = session.tables().into_iter().map(|(_, table)| table);
    let Some(table) = tables.into_iter().find(|t| t.name.to_lowercase() == lower) else {
        return Err(format!("there is no table or linked source named `{}`", pivot.source));
    };
    let plan = plan(pivot, &known(session, &table), &look)?;
    Ok(Rows::Here(Got::Grid(tally(session, plan, &table)?.0)))
}

/// Works a pivot out over a table of the workbook.
pub(crate) fn tally(session: &Session, plan: Plan, table: &Table) -> Result<(Grid, Keys), String> {
    known_values(session, &table.at)?;
    let range = table.at.range;
    let place = |name: &String| {
        table.columns.iter().position(|c| c == name).map(|i| range.start.col + i as u32)
    };
    let columns: Option<Vec<u32>> = plan.reads.iter().map(place).collect();
    let columns = columns.ok_or_else(|| format!("{} lacks a column it reads", table.name))?;
    // One that lost its rows can end before it starts.
    let last = (range.end.row - u32::from(table.totals)).max(range.start.row);
    let mut tally = Tally::new(plan);
    if columns.is_empty() {
        tally.count(u64::from(last - range.start.row));
    } else {
        for row in range.start.row + 1..=last {
            let values: Vec<CellValue> = columns
                .iter()
                .map(|col| session.value(&table.at.sheet, CellPos::new(row, *col)))
                .collect();
            if !tally.row(&values.iter().map(Datum::from).collect::<Vec<_>>()) {
                break;
            }
        }
    }
    tally.finish_with_keys().map_err(|Unsummed(why)| why)
}

/// The pivot that a block shows.
pub(crate) fn pivot(session: &Session, id: &str) -> Option<Pivot> {
    let path = format!("{id}.json");
    match Asked::read(&path, session.files().parts.get(&path)?)? {
        Asked::Pivot(pivot) => Some(pivot),
        Asked::Data(_) => None,
    }
}

/// What stands between a block's id and the rest of the key, for an answer about a suggestion.
pub(crate) const SUGGESTED: char = '~';

/// What a block needs from a data file.
pub struct Question {
    /// The answer's key: the block's id, with more behind it for a block as it is suggested.
    pub id: String,
    pub query: Query,
    /// Whether the document has an answer to it. The file may have changed since.
    pub answered: bool,
}

/// What the engine has to read from data files, for the workbook and for what is suggested.
pub fn questions(session: &Session) -> Vec<Question> {
    let mut out = own_questions(session);
    for (id, query) in suggested_questions(session) {
        let is_there = |there: &Question| {
            let of = there.id.split_once(SUGGESTED).map_or(&*there.id, |(id, _)| id);
            of == id && there.query == query
        };
        if out.iter().any(is_there) {
            continue;
        }
        let mut hash = DefaultHasher::new();
        serde_json::to_string(&query).unwrap_or_default().hash(&mut hash);
        let id = format!("{id}{SUGGESTED}{:016x}", hash.finish());
        let answered = session.has_answer(&id, &query);
        out.push(Question { id, query, answered });
    }
    out
}

/// A block's id and what it asks of a data file.
pub(crate) type Asks = (String, Query);

/// What the suggestions ask of data files, as last worked out.
#[derive(Clone)]
pub(crate) struct SuggestedAsks {
    at: State,
    /// What it was worked out from, when that is less than the whole workbook.
    from: Option<u64>,
    asks: Vec<Asks>,
}

/// What the workbook asks with its suggestions on it. Working that out takes copies of the workbook,
/// so it is kept until something changes that it comes from.
fn suggested_questions(session: &Session) -> Vec<Asks> {
    let known = session.suggested_questions.borrow().clone();
    if let Some(known) = known.as_ref().filter(|known| known.at == session.state()) {
        return known.asks.clone();
    }
    let open = session.suggestions();
    let (matter, from) = that_matter(session, &open);
    let asks = match known.filter(|known| from.is_some() && known.from == from) {
        Some(known) => known.asks,
        None => {
            let mut out: Vec<Asks> = Vec::new();
            for picks in sets(session, &open, &matter) {
                let Ok(with) = session.with_open(&open, &picks) else { continue };
                for asked in own_questions(&with) {
                    let asks = (asked.id, asked.query);
                    if !out.contains(&asks) {
                        out.push(asks);
                    }
                }
            }
            out
        }
    };
    let known = SuggestedAsks { at: session.state(), from, asks: asks.clone() };
    session.suggested_questions.replace(Some(known));
    asks
}

/// The suggestions that change what is asked of a data file. With them, a number for all that this
/// comes from, or none when any cell can change it.
fn that_matter(session: &Session, open: &[Open]) -> (Vec<bool>, Option<u64>) {
    let files = |open: &Open| open.changes_files(&["data/", "pivots/", "tables/"]);
    if open.is_empty() {
        return (Vec::new(), Some(0));
    }
    // A filter can take its value from any cell, also through a formula.
    let mut refs = Vec::new();
    let is_asked = |path: &str| ["data/", "pivots/", "tables/"].iter().any(|f| path.starts_with(f));
    for (path, value) in &session.files().parts {
        if path.starts_with("pivots/") {
            refs_in(value.get("filters").unwrap_or(&Value::Null), &mut refs);
        }
    }
    let suggested = open.iter().flat_map(|open| &open.changes);
    for value in suggested.filter_map(|fit| fit.change.new_file("pivots/")) {
        refs_in(value.get("filters").unwrap_or(&Value::Null), &mut refs);
    }
    let at = |text: &&str| {
        let at = target::plain(session, text).ok()?;
        Some(RangeRef { sheet: session.index(&at.sheet)?, range: at.range })
    };
    let cells: Option<Vec<RangeRef>> = refs.iter().map(at).collect();
    let from = match refs.is_empty() {
        true => Some(Default::default()),
        false => cells.clone().and_then(|cells| session.sources_of(cells)),
    };
    let reaches = |open: &Open| match &from {
        Some((from, names)) => !from.is_empty() && open.reaches(session, from, names),
        None => true,
    };
    let reached: Vec<bool> = open.iter().map(reaches).collect();
    let matter = open.iter().zip(&reached).map(|(open, reached)| *reached || files(open)).collect();
    if reached.contains(&true) {
        return (matter, None);
    }
    let mut hash = DefaultHasher::new();
    let mut add = |text: &dyn std::fmt::Display| text.to_string().hash(&mut hash);
    for (path, value) in &session.files().parts {
        if is_asked(path) || path.starts_with("suggestions/") {
            add(path);
            add(value);
        }
    }
    add(session.files().book.get("names").unwrap_or(&Value::Null));
    for id in session.order() {
        add(id);
        add(&session.sheet_name(id));
    }
    for at in cells.into_iter().flatten() {
        let value = session.value(&session.order()[at.sheet as usize], at.range.start);
        add(&json!(value));
    }
    for fit in open.iter().flat_map(|open| &open.changes) {
        add(&fit.stale.is_some());
    }
    (matter, Some(hash.finish()))
}

/// The suggestions that people and Claude look at together: each that matters with what it needs, each
/// batch, those of one author, and all of them.
fn sets(session: &Session, open: &[Open], matter: &[bool]) -> Vec<Vec<Pick>> {
    if !matter.contains(&true) {
        return Vec::new();
    }
    let ids = |of: &dyn Fn(&Open) -> bool| -> BTreeSet<String> {
        open.iter().filter(|open| of(open)).map(|open| open.id.clone()).collect()
    };
    let needed = |ids: BTreeSet<String>| -> BTreeSet<String> {
        with_needed(session, open, ids).into_iter().map(|pick| pick.id).collect()
    };
    let mut sets = BTreeSet::from([ids(&|_| true)]);
    for (one, _) in open.iter().zip(matter).filter(|(_, matters)| **matters) {
        sets.insert(ids(&|other| same_author(&other.author, &one.author)));
        sets.insert(needed(ids(&|other| other.id == one.id)));
        if one.batch.is_some() {
            sets.insert(needed(ids(&|other| other.batch == one.batch)));
        }
    }
    sets.into_iter().map(|ids| ids.into_iter().map(Pick::all).collect()).collect()
}

/// The cells that a pivot's filters take their values from, as they are written.
fn refs_in<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::Object(fields) => {
            out.extend(fields.get("ref").and_then(Value::as_str));
            fields.values().for_each(|value| refs_in(value, out));
        }
        Value::Array(list) => list.iter().for_each(|value| refs_in(value, out)),
        _ => {}
    }
}

fn own_questions(session: &Session) -> Vec<Question> {
    let parts = session.files().parts.iter();
    let each = parts.filter_map(|(path, value)| {
        let asked = Asked::read(path, value)?;
        asked.at()?;
        // A pivot over a table is worked out here, and has no question.
        if let Asked::Pivot(pivot) = &asked {
            source(session, &pivot.source)?;
        }
        match ask(session, &asked) {
            Ok(Rows::File(query)) => {
                let id = id_of(path)?.to_string();
                let answered = session.has_answer(&id, &query);
                Some(Question { id, query: *query, answered })
            }
            _ => None,
        }
    });
    each.collect()
}

/// Puts answers into the document, and takes away those that nothing asks for any more.
pub fn answer(txn: &mut TransactionMut, answers: &[(String, Answer)], asked: &[String]) {
    let mut before = Wire::default();
    if let Some(map) = txn.get_map(RESULTS) {
        for key in map.keys(txn).filter(|key| !asked.iter().any(|id| id == key)) {
            before.set(RESULTS, key, String::new());
        }
    }
    let mut after = Wire::default();
    for (id, answer) in answers {
        let text = serde_json::to_string(answer).expect("an answer is plain JSON");
        after.set(RESULTS, id, text);
    }
    wire::write(txn, &Wire::changes(&before, &after));
}

/// Whether a workbook links any data file, or a suggestion does, without reading the rest of it.
pub fn any_sources<T: ReadTxn>(txn: &T) -> bool {
    let suggests =
        |value: Out| matches!(value, Out::Any(Any::String(text)) if text.contains("\"data/"));
    let parts = txn.get_map(PARTS);
    parts.is_some_and(|parts| {
        let mut all = parts.iter(txn);
        all.any(|(path, value)| {
            path.starts_with("data/") || path.starts_with("suggestions/") && suggests(value)
        })
    })
}

pub(crate) fn content(value: &CellValue) -> Content {
    match value {
        CellValue::Blank => Content::Blank,
        CellValue::Number(n) => Content::Number(*n),
        CellValue::Bool(b) => Content::Bool(*b),
        CellValue::Text(text) => Content::Text(text.as_str().into()),
        CellValue::Error { error } => Content::Error(*error),
    }
}

fn lines(grid: &Grid, start: CellPos, pivot: bool) -> Cells {
    let mut out = Cells::new();
    for (col, name) in (start.col..).zip(&grid.columns) {
        let line = CellLine {
            role: Some(Role::Header),
            ..CellLine::new(Content::Text(name.as_str().into()))
        };
        out.insert(CellPos::new(start.row, col), line);
    }
    let last = grid.rows.len().saturating_sub(1);
    for (i, row) in grid.rows.iter().enumerate() {
        let total = grid.totals && i == last;
        for (at, value) in row.iter().enumerate() {
            let role = match () {
                _ if total => Some(Role::Total),
                _ if at < grid.labels => Some(Role::Label),
                _ => pivot.then_some(Role::Calc),
            };
            let format = grid.formats.get(at).cloned().flatten();
            let line = CellLine { role, format, ..CellLine::new(content(value)) };
            let pos = CellPos::new(start.row + 1 + i as u32, start.col + at as u32);
            out.insert(pos, line);
        }
    }
    out
}

/// A block's file with its place on a sheet.
struct Placed {
    id: String,
    asked: Asked,
    place: Target,
}

/// Every linked source and pivot that has a place, in the order of their files.
fn placed(session: &Session) -> Vec<Placed> {
    let each = session.files().parts.iter().filter_map(|(path, value)| {
        let (id, asked) = id_of(path).zip(Asked::read(path, value))?;
        let place = target::plain(session, asked.at()?).ok()?;
        let one = place.range.start == place.range.end;
        one.then(|| Placed { id: id.to_string(), asked, place })
    });
    each.collect()
}

/// The first cells of all blocks.
fn starts(placed: &[Placed]) -> Vec<Target> {
    placed.iter().map(|placed| placed.place.clone()).collect()
}

/// The cells that a pivot reads: its table, and those of its filters.
fn pivot_reads(session: &Session, pivot: &Pivot) -> Vec<Target> {
    let lower = pivot.source.to_lowercase();
    let tables = session.tables().into_iter().map(|(_, table)| table);
    let table = tables.filter(|table| table.name.to_lowercase() == lower).map(|table| table.at);
    table.chain(pivot.reads().filter_map(|cell| target::resolve(session, cell).ok())).collect()
}

/// The same for a block that is there.
pub(crate) fn reads(session: &Session, block: &Block) -> Vec<RangeRef> {
    let path = format!("{}.json", block.id);
    let part = session.files().parts.get(&path).and_then(|value| Asked::read(&path, value));
    let Some(Asked::Pivot(pivot)) = part else { return Vec::new() };
    let all = pivot_reads(session, &pivot).into_iter();
    all.filter_map(|at| Some(RangeRef { sheet: session.index(&at.sheet)?, range: at.range }))
        .collect()
}

/// Why formulas cannot use a block as a table.
pub(crate) fn why_no_table(block: &Block) -> Option<String> {
    match (&block.problem, block.cut_from) {
        (Some((_, why)), _) => Some(sentence(why)),
        (None, Some(rows)) => Some(format!(
            "It shows only the first of its {rows} rows. Use a pivot over it, which reads them all."
        )),
        _ => None,
    }
}

/// A reason with a capital and a full stop. One that starts with an address or a name stays as it is.
fn sentence(why: &str) -> String {
    let mut chars = why.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// The blocks that have no one result.
struct Unsettled {
    /// They depend on themselves.
    circles: BTreeSet<String>,
    /// They read what is another number each time.
    moving: BTreeSet<String>,
}

/// Finds them from the formulas.
fn circles(session: &Session, placed: &[Placed]) -> Unsettled {
    let at = |at: &Target| Some(RangeRef { sheet: session.index(&at.sheet)?, range: at.range });
    let starts = starts(placed);
    let nodes = placed.iter().filter_map(|Placed { asked, place, .. }| {
        let mut reads = Vec::new();
        if let Asked::Pivot(pivot) = asked {
            reads.extend(pivot_reads(session, pivot).iter().filter_map(at));
        }
        let sheet = session.index(&place.sheet)?;
        let room = room(session, asked, place, &starts);
        Some(Node { name: asked.name().to_lowercase(), sheet, room, reads })
    });
    let nodes: Vec<Node> = nodes.collect();
    let circles::Found { circles, moving } = circles::find(session, &nodes);
    let ids = |found: BTreeSet<usize>| found.into_iter().map(|at| placed[at].id.clone()).collect();
    Unsettled { circles: ids(circles), moving: ids(moving) }
}

/// Every block as it is with the values the cells have now.
fn work_out(
    session: &Session,
    placed: &[Placed],
    unsettled: &Unsettled,
    before: &[Block],
) -> Vec<Block> {
    let starts = starts(placed);
    let mut out: Vec<Block> = Vec::new();
    for Placed { id, asked, place } in placed {
        let was = before.iter().find(|block| block.id == *id && block.at.sheet == place.sheet);
        let mut made_from = None;
        let (got, notes) = match ask(session, asked) {
            _ if unsettled.circles.contains(id) => (circle(), Vec::new()),
            _ if unsettled.moving.contains(id) => (moving(), Vec::new()),
            Err(why) => (Got::Problem { error: ErrorCode::Calc, why }, Vec::new()),
            Ok(Rows::Here(got)) => (got, Vec::new()),
            Ok(Rows::File(query)) => match session.answer(id, &query) {
                Some(read) => {
                    if let Some(was) =
                        was.filter(|was| stands(session, was, read, place, (&out, &starts)))
                    {
                        out.push(Block { name: asked.name().to_string(), ..was.clone() });
                        continue;
                    }
                    made_from = Some(read.clone());
                    (read.0.got.clone(), read.0.notes.clone())
                }
                None => {
                    let why = "its data file is being read".to_string();
                    (Got::Problem { error: ErrorCode::GettingData, why }, Vec::new())
                }
            },
        };
        let block = lay(session, id, asked, place.clone(), got, notes, (&out, &starts));
        out.push(Block { made_from, ..block });
    }
    out
}

fn moving() -> Got {
    let why =
        "it reads a formula with RAND or NOW, whose result changes each time the workbook is \
               calculated. Use a typed number, or TODAY for the date"
            .to_string();
    Got::Problem { error: ErrorCode::Calc, why }
}

fn circle() -> Got {
    let why = "it reads cells that depend on it".to_string();
    Got::Problem { error: ErrorCode::Circular, why }
}

/// Whether a block that was made from this answer can stay as it is.
fn stands(
    session: &Session,
    was: &Block,
    read: &Read,
    place: &Target,
    (others, starts): (&[Block], &[Target]),
) -> bool {
    let (sheet, range) = (&was.at.sheet, was.at.range);
    was.made_from.as_ref() == Some(read)
        && was.problem.is_none()
        && range.start == place.range.start
        && !starts.iter().any(|other| {
            other.sheet == *sheet
                && other.range.start != range.start
                && range.contains(other.range.start)
        })
        && !others.iter().any(|b| b.at.sheet == *sheet && b.at.range.overlaps(&range))
        && session.typed_in(sheet, range).is_none()
        && !merged(session, sheet).any(|merged| merged.overlaps(&range))
}

/// Puts a result in its place, or an error there when something is in the way.
fn lay(
    session: &Session,
    id: &str,
    asked: &Asked,
    place: Target,
    got: Got,
    notes: Vec<String>,
    (others, starts): (&[Block], &[Target]),
) -> Block {
    let start = place.range.start;
    let mut block = Block {
        id: id.to_string(),
        name: asked.name().to_string(),
        at: place,
        columns: Vec::new(),
        totals: false,
        cut_from: None,
        problem: None,
        notes,
        cells: Lines::default(),
        made_from: None,
        unknown: Vec::new(),
    };
    let sheet = block.at.sheet.clone();
    let got = match got {
        Got::Grid(mut grid) => {
            // A table needs a row, and one with nothing in it adds up to nothing.
            if grid.rows.len() == usize::from(grid.totals) {
                grid.rows.insert(0, vec![CellValue::Blank; grid.columns.len()]);
            }
            let end = CellPos::new(
                start.row.saturating_add(grid.rows.len() as u32),
                start.col.saturating_add(grid.columns.len().max(1) as u32 - 1),
            );
            let range = CellRange { start, end };
            let covers = |other: &&Target| {
                other.sheet == sheet
                    && other.range.start != start
                    && range.contains(other.range.start)
            };
            let meets = |b: &&Block| b.at.sheet == sheet && b.at.range.overlaps(&range);
            if end.row > MAX_ROWS || end.col > MAX_COLS {
                Err((ErrorCode::Spill, "it does not fit between here and the sheet's edge".into()))
            } else if let Some(other) = others.iter().find(meets) {
                Err((ErrorCode::Spill, format!("{} is in the way", other.name)))
            } else if let Some(other) = starts.iter().find(covers) {
                let at = session.address(&sheet, other.range);
                Err((
                    ErrorCode::Spill,
                    format!("another result starts at {at}, and it needs {range}"),
                ))
            } else if let Some(merged) = merged(session, &sheet).find(|m| m.overlaps(&range)) {
                Err((
                    ErrorCode::Spill,
                    format!("{merged} is one merged cell, and it needs {range}"),
                ))
            } else if let Some(taken) = session.typed_in(&sheet, range) {
                let at = session.address(&sheet, CellRange::cell(taken));
                Err((ErrorCode::Spill, format!("{at} holds something, and it needs {range}")))
            } else {
                block.at.range = range;
                Ok(grid)
            }
        }
        Got::Problem { error, why } => Err((error, why)),
    };
    match got {
        Ok(grid) => {
            block.cells = lines(&grid, start, matches!(asked, Asked::Pivot(_))).into();
            // The rows that are not shown would be missing from a sum without a sign.
            if grid.cut_from.is_some() {
                block.unknown = vec![block.at.range];
            }
            block.cut_from = grid.cut_from;
            block.totals = grid.totals;
            block.columns = grid.columns;
        }
        Err((error, why)) => {
            if session.typed_in(&sheet, CellRange::cell(start)).is_none() {
                let line = CellLine::new(Content::Error(error));
                block.cells = Cells::from([(start, line)]).into();
            }
            block.unknown = room(session, asked, &block.at, starts);
            block.problem = Some((error, why));
        }
    }
    block
}

/// The merged cells of a sheet. One would show the first of several results and hide the others.
fn merged(session: &Session, sheet: &str) -> impl Iterator<Item = CellRange> {
    merges::listed(session.files().parts.get(&format!("sheets/{sheet}.json"))).into_iter()
}

/// Every cell that a block may fill. A result is a rectangle that starts in its first cell and covers
/// nothing that is typed and no other block's first cell, so further down there is room for fewer
/// columns. While its result is missing, nothing may read these cells as blank.
fn room(session: &Session, asked: &Asked, place: &Target, starts: &[Target]) -> Vec<CellRange> {
    let wide = match asked {
        Asked::Data(data) => data.columns.len().max(1) as u32,
        Asked::Pivot(pivot) if pivot.columns.is_empty() => {
            (pivot.rows.len() + pivot.values.len()).max(1) as u32
        }
        // The limit is on the values that are spread out; labels and totals come on top.
        Asked::Pivot(pivot) => (MOST_COLUMNS + pivot.rows.len() + pivot.values.len()) as u32,
    };
    let (sheet, start) = (&place.sheet, place.range.start);
    let last = start.col.saturating_add(wide - 1).min(MAX_COLS);
    let all = CellRange { start, end: CellPos::new(MAX_ROWS, last) };
    let mut starts: Vec<CellPos> = starts
        .iter()
        .filter(|other| other.sheet == *sheet && all.contains(other.range.start))
        .map(|other| other.range.start)
        .collect();
    starts.sort_unstable();
    let mut starts = starts.into_iter().peekable();
    let mut typed = session.typed(sheet, all).peekable();
    let (mut out, mut from, mut end) = (Vec::new(), start.row, last);
    loop {
        // Both lists are in reading order.
        let next = match (typed.peek(), starts.peek()) {
            (Some(a), Some(b)) if b < a => starts.next(),
            (None, _) => starts.next(),
            _ => typed.next(),
        };
        let Some(next) = next else { break };
        if next == start || next.col > end {
            continue;
        }
        if next.row > from {
            out.push(CellRange {
                start: CellPos::new(from, start.col),
                end: CellPos::new(next.row - 1, end),
            });
            from = next.row;
        }
        if next.col == start.col {
            return out;
        }
        end = next.col - 1;
    }
    out.push(CellRange { start: CellPos::new(from, start.col), end: CellPos::new(MAX_ROWS, end) });
    out
}

/// Works the blocks out until none of them changes any more, handing each state to `put`, which
/// calculates with it.
pub(crate) fn settle(session: &mut Session, put: impl Fn(&mut Session, Vec<Block>)) {
    let placed = placed(session);
    if placed.is_empty() && session.blocks().is_empty() {
        return;
    }
    let mut unsettled = circles(session, &placed);
    // Each round can only bring news to blocks that read others, so there are no more than blocks.
    for _ in 0..placed.len() + 2 {
        let next = work_out(session, &placed, &unsettled, session.blocks());
        if next == session.blocks() {
            return;
        }
        put(session, next);
    }
    // What a formula finds as it runs, with INDIRECT, is not seen beforehand.
    for _ in 0..placed.len() {
        let next = work_out(session, &placed, &unsettled, session.blocks());
        let before = session.blocks();
        let moving: Vec<String> = next
            .iter()
            .filter(|block| !before.contains(block))
            .map(|block| block.id.clone())
            .collect();
        if moving.is_empty() {
            return;
        }
        unsettled.circles.extend(moving);
        let next = work_out(session, &placed, &unsettled, session.blocks());
        put(session, next);
    }
}

/// The linked sources, as Claude reads about them.
pub fn sources(session: &Session) -> Vec<Value> {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with("data/"));
    let each = parts.filter_map(|(path, value)| match serde_json::from_value(value.clone()) {
        Err(e) => Some(unread(path, value, &e)),
        Ok(data) => {
            let data: DataSource = data;
            let columns = data.columns.iter().map(|c| json!({ "name": c.name, "type": c.kind }));
            let mut out = json!({
                "name": data.name,
                "file": data.source.path,
                "columns": columns.collect::<Vec<_>>(),
                "confirmed": data.confirmed,
            });
            shown(session, id_of(path)?, &mut out);
            Some(out)
        }
    });
    each.collect()
}

/// The pivots, as Claude reads about them.
pub fn pivots(session: &Session) -> Vec<Value> {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with("pivots/"));
    let each = parts.filter_map(|(path, value)| match serde_json::from_value(value.clone()) {
        Err(e) => Some(unread(path, value, &e)),
        Ok(pivot) => {
            let pivot: Pivot = pivot;
            let mut out = json!({ "name": pivot.name, "source": pivot.source });
            shown(session, id_of(path)?, &mut out);
            Some(out)
        }
    });
    each.collect()
}

fn unread(path: &str, value: &Value, why: &serde_json::Error) -> Value {
    json!({ "name": value.get("name"), "problem": format!("{path} does not read: {why}.") })
}

/// Adds where a block is and what is to know about it.
fn shown(session: &Session, id: &str, out: &mut Value) {
    let Some(block) = session.blocks().iter().find(|block| block.id == id) else {
        // A linked source needs no place, but one that is given has to be there.
        let part = session.files().parts.get(&format!("{id}.json"));
        if let Some(at) = part.and_then(|part| part.get("at")?.as_str()) {
            out["problem"] = match target::plain(session, at) {
                Err(Refused(why)) => format!("It has no place on a sheet. {why}"),
                Ok(_) => format!("`at` is {at}, and it takes one cell."),
            }
            .into();
        }
        return;
    };
    out["ref"] = session.address(&block.at.sheet, block.at.range).into();
    match &block.problem {
        Some((error, why)) => out["problem"] = format!("{}: {why}.", error.as_str()).into(),
        None => {
            if let Some(rows) = block.cut_from {
                out["rows"] = rows.into();
                out["shows"] = "only the first rows; a pivot reads them all".into();
            }
        }
    }
    if !block.notes.is_empty() {
        out["notes"] = block.notes.clone().into();
    }
}

/// Why a pivot could not be worked out, before it is put on a sheet.
pub(crate) fn check(session: &Session, pivot: &Pivot) -> Result<(), String> {
    match ask(session, &Asked::Pivot(pivot.clone()))? {
        Rows::Here(Got::Problem { why, .. }) => Err(why),
        _ => Ok(()),
    }
}

/// What Claude reads about one block.
pub(crate) fn entry(session: &Session, block: &Block) -> Value {
    let mut out = json!({ "name": block.name });
    shown(session, &block.id, &mut out);
    out
}

/// Reads an answer as the document holds it.
pub(crate) fn read_answer(text: &str) -> Option<Read> {
    Some(Read(Arc::new(serde_json::from_str(text).ok()?)))
}
