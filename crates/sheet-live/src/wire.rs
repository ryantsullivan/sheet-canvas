//! How a workbook lives in its yrs document, shared by Claude's tools, every page and the files.
//!
//! The document is a set of root maps from text to text, so two writers collide only when they
//! change the same cell or the same field:
//!
//! | Map          | Key                 | Value                                                          |
//! | ------------ | ------------------- | -------------------------------------------------------------- |
//! | `book`       | a field's name      | that field of `workbook.json`, as JSON                         |
//! | `sheets`     | `<sheet id>/name`   | the sheet's name                                               |
//! |              | `<sheet id>/rows`   | its row ids, as in the file's header, in the shortest form     |
//! |              | `<sheet id>/cols`   | its column ids                                                 |
//! | `cells:<id>` | `<row id>/<col id>` | one cell line, as JSON (see [`cell_json`])                     |
//! | `parts`      | a file's path       | any other JSON file of the folder, such as `sheets/plan.json`  |
//! | `comments`   | `<thread>/<id>`     | its place in the thread and the comment, as a JSON list        |
//! | `moves`      | a page's mark       | a new number after every cut and paste of that page            |
//! | `results`    | `pivots/<id>`       | what the engine read from a data file, never saved             |
//! | `walk`       | `now`               | the walkthrough that Claude shows, never saved                 |
//!
//! Cells are keyed by the hidden ids of their row and column, so putting a row in changes no cell.
//! A thread's file holds its comments, but in the document each is a value of its own, so two people
//! who answer at once both do. A fill run is one entry, and names the cell it ends at. `moves` in `workbook.json` is the sum of
//! its own number and those of all pages, so cuts of two people at once both count.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::{Range, RangeInclusive};

use serde::{Deserialize, Serialize};
use serde_json::{Map as Json, Value, json};
use sheet_model::address::{col_name, col_number};
use sheet_model::cells::{CellLine, Content, Fill, Note, SheetCells};
use sheet_model::formula::{self, Line, shift};
use sheet_model::ids::Ids;
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS, SharedMap, Words};
use yrs::{Any, Map, MapRef, Out, ReadTxn, TransactionMut, WriteTxn};

use crate::axis::{self, Axis};
use crate::follow::{self, How};

/// Everything a workbook's files hold, apart from what could not be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    /// `workbook.json`.
    pub book: Json<String, Value>,
    /// The sheets by id.
    pub sheets: BTreeMap<String, SheetCells>,
    /// Every other JSON file, by its path in the folder.
    pub parts: BTreeMap<String, Value>,
}

/// The document's content: root map, key, value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wire(pub BTreeMap<String, Entries>);

/// What a root map holds, by key.
pub type Entries = SharedMap<String, String>;

/// One value that is not what it was. No `after` means it is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub map: String,
    pub key: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub const BOOK: &str = "book";
pub const SHEETS: &str = "sheets";
pub const PARTS: &str = "parts";
/// The root map of each page's number, and the field of `workbook.json` that stands for all of them.
pub(crate) const MOVES: &str = "moves";
/// Answers from data files, by the block they are for. They are no part of the files.
pub const RESULTS: &str = "results";
/// The root map with Claude's signature under the last change that it made itself, so that a page knows
/// which are Claude's. It is no part of the files.
pub(crate) const CLAUDE: &str = "claude";
pub(crate) const SIGNED: &str = "signed";
/// The root map with the walkthrough that Claude shows now. It is no part of the files.
pub(crate) const WALK: &str = "walk";
const CELLS: &str = "cells:";
/// The root map of the comments, and the field of a thread's file that has them.
pub(crate) const COMMENTS: &str = "comments";
/// `moves` stays below what a page's JavaScript can hold exactly.
const MOVES_END: u64 = 1 << 53;
/// Stands for a value that is not text. It is not JSON, so it never passes for one.
pub const UNKNOWN: &str = "(not text)";

/// The root map of a sheet's cells.
pub fn cells_map(sheet: &str) -> String {
    format!("{CELLS}{sheet}")
}

/// The sheet whose cells a root map holds.
pub fn sheet_of(map: &str) -> Option<&str> {
    map.strip_prefix(CELLS)
}

/// The rows and columns of one sheet.
#[derive(Clone, Debug)]
pub struct Axes {
    pub rows: Axis,
    pub cols: Axis,
}

impl Axes {
    pub fn new(rows: &Ids, cols: &Ids) -> Self {
        Self { rows: Axis::new('r', rows), cols: Axis::new('c', cols) }
    }

    pub fn of(sheet: &SheetCells) -> Self {
        Self::new(&sheet.rows, &sheet.cols)
    }

    pub fn key(&self, pos: CellPos) -> String {
        format!("{}/{}", self.rows.id(pos.row), self.cols.id(pos.col))
    }

    pub fn pos(&self, key: &str) -> Option<CellPos> {
        let (row, col) = key.split_once('/')?;
        let pos = CellPos::new(self.rows.place(row)?, self.cols.place(col)?);
        (pos.row <= MAX_ROWS && pos.col <= MAX_COLS).then_some(pos)
    }
}

/// A cell line as the document holds it: one of `v` (a number, text or boolean), `d` (a date), `e`
/// (an error) or `f` (a formula), none of them for a blank, then `md` (the
/// text of `v` in Markdown, when some of its words have a look of their own), `role`, `format`, `style`, `link`, `to`
/// (the cell a fill run ends at) and `more` (attributes this version does not know). A line of the file that
/// could not be read is `bad` alone.
pub fn cell_json(pos: CellPos, line: &CellLine, axes: &Axes) -> String {
    let mut out = Json::new();
    match &line.content {
        Content::Blank => {}
        Content::Number(n) => {
            out.insert("v".into(), json!(n));
        }
        Content::Text(text) => {
            out.insert("v".into(), json!(text.as_str()));
            if text.is_marked() {
                out.insert("md".into(), json!(text.markdown()));
            }
        }
        Content::Bool(b) => {
            out.insert("v".into(), json!(b));
        }
        Content::Date(date) => {
            out.insert("d".into(), json!(date.to_string()));
        }
        Content::Error(error) => {
            out.insert("e".into(), json!(error.as_str()));
        }
        Content::Formula(formula) => {
            out.insert("f".into(), json!(formula));
        }
    }
    let mut text = |key: &str, value: Option<String>| {
        if let Some(value) = value {
            out.insert(key.into(), value.into());
        }
    };
    text("role", line.role.map(|role| role.name().to_string()));
    text("format", line.format.clone());
    text("style", line.style.clone());
    text("link", line.link.clone());
    text("to", line.fill.map(|fill| axes.key(fill.range(pos).end)));
    if !line.other.is_empty() {
        out.insert("more".into(), json!(line.other));
    }
    Value::Object(out).to_string()
}

/// What the document holds for a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Cell(CellLine),
    /// The cell's line in the file, which could not be read. The cell shows an error.
    Broken(String),
}

/// Reads an entry back. A run whose end is gone, or a cell another writer left
/// in a shape this version does not know is an error, never a blank.
pub fn read_entry(pos: CellPos, text: &str, axes: &Axes) -> Entry {
    let value: Option<Json<String, Value>> = serde_json::from_str(text).ok();
    let bad = value.as_ref().and_then(|value| value.get("bad")).and_then(Value::as_str);
    if let Some(bad) = bad {
        // The line starts with its address, which may have moved.
        let rest = bad.trim_start().split_once([' ', '\t']).map_or("", |(_, rest)| rest);
        return Entry::Broken(format!("{pos} {rest}").trim_end().to_string());
    }
    match value.and_then(|value| read_cell(pos, &value, axes)) {
        Some(line) => Entry::Cell(line),
        None => Entry::Broken(format!("{pos} {text}")),
    }
}

fn read_cell(pos: CellPos, value: &Json<String, Value>, axes: &Axes) -> Option<CellLine> {
    let word = |key: &str| value.get(key).and_then(Value::as_str);
    let content = if let Some(formula) = word("f") {
        Content::Formula(formula.to_string())
    } else if let Some(date) = word("d") {
        Content::Date(date.parse().ok()?)
    } else if let Some(error) = word("e") {
        Content::Error(ErrorCode::parse(error)?)
    } else {
        match value.get("v") {
            None | Some(Value::Null) => Content::Blank,
            Some(Value::Bool(b)) => Content::Bool(*b),
            Some(Value::Number(n)) => Content::Number(n.as_f64().filter(|n| n.is_finite())?),
            Some(Value::String(text)) => {
                // An older version may have changed the text and left the looks of the one before.
                let marked = word("md").and_then(|md| Words::from_markdown(md).ok());
                let marked = marked.filter(|words| words == text);
                Content::Text(marked.unwrap_or_else(|| text.as_str().into()))
            }
            Some(_) => return None,
        }
    };
    let mut line = CellLine::new(content);
    if let Some(role) = word("role") {
        match role.parse() {
            Ok(role) => line.role = Some(role),
            // A newer version's role is kept with what else this one does not know.
            Err(()) => line.other.push(format!("@{role}")),
        }
    }
    line.format = word("format").map(str::to_string);
    line.style = word("style").map(str::to_string);
    line.link = word("link").map(str::to_string);
    if let Some(to) = word("to") {
        // A run that ends nowhere must not pass for a single cell: the rest would go blank unseen.
        let end = axes.pos(to).filter(|end| end.row >= pos.row && end.col >= pos.col)?;
        let range = CellRange::new(pos, end);
        line.fill = (end != pos).then(|| Fill { rows: range.rows(), cols: range.cols() });
    }
    if let Some(Value::Array(more)) = value.get("more") {
        let more = more.iter().filter_map(Value::as_str).map(str::to_string);
        line.other.extend(more);
    }
    Some(line)
}

/// The value a date, number, text, boolean or error stands for before any calculation.
pub fn plain_value(content: &Content) -> Option<CellValue> {
    match content.input() {
        sheet_model::calc::CellInput::Value(value) => Some(value),
        sheet_model::calc::CellInput::Formula { .. } => None,
    }
}

const THREADS: &str = "comments/";

/// The id of the comment thread that a file holds.
pub(crate) fn thread_of(path: &str) -> Option<&str> {
    path.strip_prefix(THREADS)?.strip_suffix(".json")
}

/// A thread without its comments, and each of those under its key. None when there are none, or they do
/// not all have an id of their own; the file stays in one piece then.
///
/// Comments go by their time, so that taking one out writes none of the others. Only where a file has
/// them in another order does each hold its place.
fn take_apart(thread: &str, value: &Value) -> Option<(Value, BTreeMap<String, String>)> {
    let list = value.get(COMMENTS)?.as_array().filter(|list| !list.is_empty())?;
    let in_order = list.is_sorted_by_key(by_time);
    let mut out = BTreeMap::new();
    for (at, comment) in list.iter().enumerate() {
        let id = comment.get("id")?.as_str()?;
        let entry = if in_order { comment.to_string() } else { json!([at, comment]).to_string() };
        out.insert(format!("{thread}/{id}"), entry);
    }
    if out.len() != list.len() {
        return None;
    }
    let mut rest = value.clone();
    rest.as_object_mut()?.shift_remove(COMMENTS);
    Some((rest, out))
}

fn by_time(comment: &Value) -> (&str, &str) {
    let text = |key: &str| comment.get(key).and_then(Value::as_str).unwrap_or_default();
    (text("createdAt"), text("id"))
}

/// A comment as the document has it, with its place where it holds one.
pub(crate) fn read_comment(text: &str) -> Option<(Option<u64>, Value)> {
    match serde_json::from_str(text).ok()? {
        Value::Array(pair) => {
            let [at, comment] = <[Value; 2]>::try_from(pair).ok()?;
            Some((Some(at.as_u64()?), comment)).filter(|(_, comment)| comment.is_object())
        }
        comment => comment.is_object().then_some((None, comment)),
    }
}

/// Whether the document would hold the same for two sheets.
pub fn is_same_sheet(a: &SheetCells, b: &SheetCells) -> bool {
    let broken = |sheet: &SheetCells| -> Vec<(CellPos, String)> {
        let lines = sheet.broken().into_iter();
        // A cell takes the place of a line that could not be read.
        let lines = lines.filter(|(pos, _)| !sheet.cells.contains_key(pos));
        lines.map(|(pos, note)| (pos, sheet.notes[note].text.clone())).collect()
    };
    if a.name != b.name || broken(a) != broken(b) {
        return false;
    }
    let (x, y) = (Axes::of(a), Axes::of(b));
    let ids = |axes: &Axes| (axes.rows.ids().to_string(), axes.cols.ids().to_string());
    ids(&x) == ids(&y)
        && a.cells.differences(&b.cells).into_iter().all(|(pos, a, b)| match (a, b) {
            (Some(a), Some(b)) => cell_json(*pos, a, &x) == cell_json(*pos, b, &y),
            _ => false,
        })
}

impl Files {
    pub fn wire(&self) -> Wire {
        let mut out = Wire::default();
        for (key, value) in &self.book {
            out.set(BOOK, key, value.to_string());
        }
        for (id, sheet) in &self.sheets {
            let axes = Axes::of(sheet);
            out.set(SHEETS, &format!("{id}/name"), sheet.name.clone());
            out.set(SHEETS, &format!("{id}/rows"), axes.rows.ids().to_string());
            out.set(SHEETS, &format!("{id}/cols"), axes.cols.ids().to_string());
            let map = cells_map(id);
            for (pos, note) in sheet.broken() {
                let text = json!({ "bad": sheet.notes[note].text }).to_string();
                out.set(&map, &axes.key(pos), text);
            }
            for (pos, line) in &sheet.cells {
                out.set(&map, &axes.key(*pos), cell_json(*pos, line, &axes));
            }
        }
        for (path, value) in &self.parts {
            match thread_of(path).and_then(|id| take_apart(id, value)) {
                Some((thread, comments)) => {
                    out.set(PARTS, path, thread.to_string());
                    for (key, text) in comments {
                        out.set(COMMENTS, &key, text);
                    }
                }
                None => out.set(PARTS, path, value.to_string()),
            }
        }
        out
    }
}

fn text_of(value: Out) -> String {
    match value {
        Out::Any(Any::String(text)) => text.to_string(),
        // Another writer's shape is something that does not read, never nothing.
        _ => UNKNOWN.to_string(),
    }
}

impl Wire {
    pub fn set(&mut self, map: &str, key: &str, value: String) {
        match self.0.get_mut(map) {
            Some(entries) => {
                entries.insert(key.to_string(), value);
            }
            None => {
                self.0.insert(map.to_string(), Entries::from([(key.to_string(), value)]));
            }
        }
    }

    pub fn get(&self, map: &str, key: &str) -> Option<&String> {
        self.0.get(map)?.get(key)
    }

    /// The ids of the sheets.
    pub fn sheet_ids(&self) -> BTreeSet<&str> {
        let keys = self.0.get(SHEETS).into_iter().flat_map(Entries::keys);
        keys.filter_map(|key| key.strip_suffix("/name")).collect()
    }

    pub fn axes(&self, sheet: &str) -> Axes {
        let ids = |what: &str, prefix, most| {
            let text = self.get(SHEETS, &format!("{sheet}/{what}")).map_or("", String::as_str);
            Ids::parse(prefix, text, most).0
        };
        Axes::new(&ids("rows", 'r', MAX_ROWS), &ids("cols", 'c', MAX_COLS))
    }

    /// One sheet's cells. Of the notes in its file, only lines that could not be read are here. A cell
    /// whose row or column is gone is left
    /// out.
    pub fn sheet(&self, id: &str) -> Option<SheetCells> {
        let mut sheet = SheetCells::new(self.get(SHEETS, &format!("{id}/name"))?.clone());
        let axes = self.axes(id);
        for (key, text) in self.0.get(&cells_map(id)).into_iter().flatten() {
            let Some(pos) = axes.pos(key) else { continue };
            match read_entry(pos, text, &axes) {
                Entry::Cell(line) => {
                    sheet.cells.insert(pos, line);
                }
                Entry::Broken(text) => {
                    sheet.notes.push(Note { before: Some(pos), text });
                }
            }
        }
        sheet.rows = axes.rows.ids().clone();
        sheet.cols = axes.cols.ids().clone();
        Some(sheet)
    }

    pub fn files(&self) -> Files {
        self.files_after(&Self::default(), &Files::default())
    }

    /// The same, given another content with its files. Of its sheets, only what changed is read.
    pub fn files_after(&self, last: &Self, files: &Files) -> Files {
        let sheet = |id: &str| {
            let old = files.sheets.get(id);
            old.and_then(|old| self.sheet_after(last, id, old)).or_else(|| self.sheet(id))
        };
        let read = |map: &str| {
            let entries = self.0.get(map).into_iter().flatten();
            entries.filter_map(|(k, v)| Some((k.clone(), serde_json::from_str(v).ok()?)))
        };
        let sheets = self.sheet_ids().into_iter();
        let mut book: Json<String, Value> = read(BOOK).collect();
        self.sum_moves(&mut book);
        Files {
            book,
            sheets: sheets.filter_map(|id| Some((id.to_string(), sheet(id)?))).collect(),
            parts: {
                let mut parts: BTreeMap<String, Value> =
                    read(PARTS).map(|(path, value)| self.whole_part(path, value)).collect();
                for id in self.threads() {
                    let path = format!("{THREADS}{id}.json");
                    if self.get(PARTS, &path).is_none() {
                        parts.extend(self.thread(id).map(|thread| (path, thread)));
                    }
                }
                parts
            },
        }
    }

    /// A sheet as it is after changes to its cells alone. None when more than that changed.
    fn sheet_after(&self, last: &Self, id: &str, old: &SheetCells) -> Option<SheetCells> {
        let is_same = |what: &str| {
            let key = format!("{id}/{what}");
            self.get(SHEETS, &key) == last.get(SHEETS, &key)
        };
        if !old.notes.is_empty() || !["name", "rows", "cols"].into_iter().all(is_same) {
            return None;
        }
        let (none, map) = (Entries::new(), cells_map(id));
        let [was, is] = [last, self].map(|wire| wire.0.get(&map).unwrap_or(&none));
        let different = was.differences(is);
        let mut sheet = old.clone();
        if different.is_empty() {
            return Some(sheet);
        }
        let axes = Axes::of(old);
        for (key, _, now) in different {
            let Some(pos) = axes.pos(key) else { continue };
            match now.map(|text| read_entry(pos, text, &axes)) {
                Some(Entry::Cell(line)) => sheet.cells.insert(pos, line),
                Some(Entry::Broken(_)) => return None,
                None => sheet.cells.remove(&pos),
            };
        }
        Some(sheet)
    }

    /// A file of the folder, with the comments that the document has beside a thread.
    fn whole_part(&self, path: String, mut value: Value) -> (String, Value) {
        let (Some(id), Some(thread)) = (thread_of(&path), value.as_object_mut()) else {
            return (path, value);
        };
        let prefix = format!("{id}/");
        let all = self.0.get(COMMENTS).into_iter().flat_map(|all| all.range(prefix.clone()..));
        let own = all.take_while(|(key, _)| key.starts_with(&prefix));
        let mut own: Vec<_> = own.filter_map(|(_, text)| read_comment(text)).collect();
        if !own.is_empty() {
            let placed = own.iter().all(|(at, _)| at.is_some());
            own.sort_by(|(a, one), (b, other)| {
                let places = if placed { a.cmp(b) } else { Ordering::Equal };
                places.then_with(|| by_time(one).cmp(&by_time(other)))
            });
            let list = thread.entry(COMMENTS).or_insert_with(|| Value::Array(Vec::new()));
            if let Some(list) = list.as_array_mut() {
                list.extend(own.into_iter().map(|(_, comment)| comment));
            }
        }
        (path, value)
    }

    /// The ids of the comment threads.
    pub(crate) fn threads(&self) -> BTreeSet<&str> {
        let files = self.0.get(PARTS).into_iter().flat_map(Entries::keys);
        let comments = self.0.get(COMMENTS).into_iter().flat_map(Entries::keys);
        let own = comments.filter_map(|key| Some(key.split_once('/')?.0));
        files.filter_map(|path| thread_of(path)).chain(own).collect()
    }

    /// The thread's file with its comments, or none when the document does not have it. A comment that
    /// was written while someone else took the thread away brings it back, on no cells.
    pub(crate) fn thread(&self, id: &str) -> Option<Value> {
        let path = format!("{THREADS}{id}.json");
        let value = match self.get(PARTS, &path) {
            Some(text) => serde_json::from_str(text).ok()?,
            None => json!({ "version": 1, "status": "open", "anchors": [] }),
        };
        let there = self.get(PARTS, &path).is_some();
        let thread = self.whole_part(path, value).1;
        (there || thread.get(COMMENTS).is_some()).then_some(thread)
    }

    /// The comments that do not read: the file of the thread, and the id of the comment.
    pub fn odd_comments(&self) -> Vec<(String, &str)> {
        let comments = self.0.get(COMMENTS).into_iter().flatten();
        let odd = comments.filter(|(_, text)| read_comment(text).is_none());
        let split = odd.map(|(key, _)| key.split_once('/').unwrap_or((key, "")));
        split.map(|(thread, id)| (format!("{THREADS}{thread}.json"), id)).collect()
    }

    /// What the document holds now.
    pub fn read<T: ReadTxn>(txn: &T) -> Self {
        Self::read_where(txn, |_| true)
    }

    /// Some root maps of the document.
    pub(crate) fn read_only<T: ReadTxn>(txn: &T, maps: &[&str]) -> Self {
        Self::read_where(txn, |name| maps.contains(&name))
    }

    /// One entry of a root map.
    pub(crate) fn entry<T: ReadTxn>(map: &MapRef, txn: &T, key: &str) -> Option<String> {
        map.get(txn, key).map(text_of)
    }

    pub(crate) fn read_where<T: ReadTxn>(txn: &T, wanted: impl Fn(&str) -> bool) -> Self {
        let mut out = Self::default();
        for (name, root) in txn.root_refs().filter(|(name, _)| wanted(name)) {
            // A map another writer made reads as undefined until this side asks for it as a map.
            let map = match root {
                Out::YMap(map) => Some(map),
                _ => txn.get_map(name),
            };
            let Some(map) = map else { continue };
            let entries: Entries =
                map.iter(txn).map(|(key, value)| (key.to_string(), text_of(value))).collect();
            if !entries.is_empty() {
                out.0.insert(name.to_string(), entries);
            }
        }
        out
    }

    /// The number that stands for every cut and paste there was, or 0 before the first.
    pub(crate) fn moves(&self) -> u64 {
        let pages = self.0.get(MOVES).into_iter().flat_map(Entries::values);
        let all = self.get(BOOK, MOVES).into_iter().chain(pages);
        let numbers = all.filter_map(|text| text.parse::<u64>().ok());
        numbers.fold(0, |sum, n| (sum + n % MOVES_END) % MOVES_END)
    }

    /// Puts that number in the fields of `workbook.json`, which has none before the first cut.
    pub(crate) fn sum_moves(&self, book: &mut Json<String, Value>) {
        match self.moves() {
            0 => book.shift_remove(MOVES),
            moves => book.insert(MOVES.into(), moves.into()),
        };
    }

    /// Everything that has to change to go from one content to another.
    pub fn changes(from: &Self, to: &Self) -> Vec<Change> {
        let none = Entries::new();
        let names: BTreeSet<&String> = from.0.keys().chain(to.0.keys()).collect();
        let mut out = Vec::new();
        for name in names {
            let before = from.0.get(name).unwrap_or(&none);
            let after = to.0.get(name).unwrap_or(&none);
            let different = before.differences(after).into_iter();
            out.extend(different.map(|(key, before, after)| Change {
                map: name.clone(),
                key: key.clone(),
                before: before.cloned(),
                after: after.cloned(),
            }));
        }
        out
    }

    /// Takes in changes, as another copy of the content already has.
    pub fn apply(&mut self, changes: &[Change]) {
        for change in changes {
            match &change.after {
                Some(value) => self.set(&change.map, &change.key, value.clone()),
                None => {
                    if let Some(entries) = self.0.get_mut(&change.map) {
                        entries.remove(&change.key);
                        if entries.is_empty() {
                            self.0.remove(&change.map);
                        }
                    }
                }
            }
        }
    }
}

/// Writes changes into the document. Values that already read so are left alone.
pub fn write(txn: &mut TransactionMut, changes: &[Change]) {
    let mut maps = HashMap::new();
    for change in changes {
        let map = maps
            .entry(change.map.as_str())
            .or_insert_with(|| txn.get_or_insert_map(change.map.as_str()));
        let now = match map.get(txn, &change.key) {
            Some(Out::Any(Any::String(text))) => Some(text),
            _ => None,
        };
        match &change.after {
            Some(value) if now.as_deref() != Some(value.as_str()) => {
                map.insert(txn, change.key.as_str(), value.as_str());
            }
            None if map.contains_key(txn, &change.key) => {
                map.remove(txn, &change.key);
            }
            _ => {}
        }
    }
}

/// What has to change in the document to bring in what changed on disk since `base`, which is what
/// the two last agreed on. Edits made in the document since then are kept; where both changed the
/// same cell or field, the disk wins.
pub fn merge(base: &Wire, doc: &Wire, disk: &Wire) -> Vec<Change> {
    merge_for(base, doc, disk, Wins::Disk)
}

/// Whose value counts where both sides changed the same field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wins {
    Doc,
    Disk,
}

pub(crate) fn merge_for(base: &Wire, doc: &Wire, disk: &Wire, wins: Wins) -> Vec<Change> {
    let mut ours = doc.clone();
    let (fresh, renumbered) = make_room(base, &mut ours, disk);
    let mut merged = ours.clone();
    let mut parts = Vec::new();
    for mut change in Wire::changes(base, disk) {
        let changed = change.before.as_ref() != ours.get(&change.map, &change.key);
        if change.map == BOOK && change.key == MOVES {
            // The files took this step from what both sides had, and the pages' own numbers stay.
            let read = |text: Option<&String>| text.and_then(|text| text.parse::<u64>().ok());
            let number = |text: Option<&String>| read(text).unwrap_or(0) % MOVES_END;
            let (was, is) = (number(change.before.as_ref()), number(change.after.as_ref()));
            if ours.moves() != is {
                let now = number(ours.get(BOOK, MOVES)) + is + (MOVES_END - was);
                change.after = Some(now % MOVES_END).filter(|n| *n != 0).map(|n| n.to_string());
                merged.apply(&[change]);
            }
            continue;
        }
        if change.map == PARTS && changed && (change.after.is_some() || wins == Wins::Doc) {
            if let Some((before, after)) = renumbered.get(&change.key) {
                change.before = Some(before.clone());
                change.after = Some(after.clone());
            }
            // Once it is known where the rows and columns are.
            parts.push(change);
            continue;
        }
        // Both changed it: an object merges field by field, and a list of ids row by row.
        if let (Some(ours), Some(theirs)) = (ours.get(&change.map, &change.key), &change.after)
            && changed
        {
            let was = change.before.as_deref().unwrap_or_default();
            let both = match change.map.as_str() {
                BOOK if wins == Wins::Doc => merge_list(&change.key, was, theirs, ours),
                BOOK => merge_list(&change.key, was, ours, theirs),
                SHEETS if change.key.ends_with("/rows") || change.key.ends_with("/cols") => {
                    let rows = change.key.ends_with("/rows");
                    let (prefix, most) = if rows { ('r', MAX_ROWS) } else { ('c', MAX_COLS) };
                    let read = |text: &str| Ids::parse(prefix, text, most).0;
                    let fresh = fresh.get(&change.key).cloned().unwrap_or(0..0);
                    let ids = (read(was), read(ours), read(theirs));
                    let ids = axis::merge(prefix, most, &ids.0, &ids.1, &ids.2, fresh);
                    Some(ids.to_string())
                }
                _ => None,
            };
            change.after = both.or(change.after);
        }
        merged.apply(&[change]);
    }
    let sides = [Moves::new(&ours, &merged), Moves::new(disk, &merged)];
    let both: Vec<Change> = match parts.is_empty() {
        true => Vec::new(),
        false => {
            let was = Moves::new(base, &merged);
            let texts = |change: &Change| {
                let before = change.before.clone().map(|text| (&was, text));
                let ours = ours.get(PARTS, &change.key).cloned().map(|text| (&sides[0], text));
                let theirs = change.after.clone().map(|text| (&sides[1], text));
                [before, ours, theirs]
                    .map(|side| side.and_then(|(side, text)| side.follow_part(&change.key, &text)))
            };
            let merge = |change: Change| {
                let after = merge_part(&change.key, texts(&change), wins);
                Change { after: after.map(|after| after.to_string()), ..change }
            };
            parts.into_iter().map(merge).collect()
        }
    };
    settle(base, disk, &mut merged, &sides);
    merged.apply(&both);
    for change in both.iter().filter(|change| change.key.starts_with("tables/")) {
        name_columns(&mut merged, &change.key);
    }
    Wire::changes(doc, &merged)
}

/// Whether what a cell or a sheet's setting has in `now` was written by someone since `base`. A formula
/// that only follows moved cells was not.
pub(crate) fn rewritten<'a>(
    base: &'a Wire,
    now: &'a Wire,
) -> impl Fn(&str, &str) -> bool + use<'a> {
    let moves = Moves::new(base, now);
    move |map, key| {
        let (was, is) = (base.get(map, key), now.get(map, key));
        if was == is {
            return false;
        }
        let Some(sheet) = sheet_of(map) else {
            return map == SHEETS && !key.ends_with("/rows") && !key.ends_with("/cols");
        };
        let (Some(was), Some(is)) = (was, is) else { return true };
        let read = |text: &str| serde_json::from_str::<Json<String, Value>>(text).ok();
        let (Some(mut was), Some(is)) = (read(was), read(is)) else { return true };
        if let Some(formula) = was.get("f").and_then(Value::as_str) {
            let followed = moves.follow(sheet, formula);
            was.insert("f".into(), followed.into());
        }
        was != is
    }
}

/// Whether someone changed a file since `base`. One that only follows moved cells was not.
pub(crate) fn edited<'a>(base: &'a Wire, now: &'a Wire) -> impl Fn(&str) -> bool + use<'a> {
    let moves = Moves::new(base, now);
    move |path| match (base.get(PARTS, path), now.get(PARTS, path)) {
        (was, is) if was == is => false,
        (Some(was), Some(is)) => {
            let is = serde_json::from_str::<Json<String, Value>>(is).ok();
            let mut was = moves.follow_part(path, was);
            // A chart moves with the rows above it, which is not one of its formulas.
            let place = was.as_mut().and_then(|part| part.get_mut("place")?.as_object_mut());
            if let Some(place) = place.filter(|_| !moves.still()) {
                let field = |key: &str| place.get(key).and_then(Value::as_str);
                let cell = field("cell").and_then(|cell| cell.parse().ok());
                let cell = cell.and_then(|cell| moves.cell(field("sheet")?, cell));
                if let Some(cell) = cell {
                    place.insert("cell".into(), cell.to_string().into());
                }
            }
            is.is_none() || was != is
        }
        _ => true,
    }
}

/// Moves the names and the watched cells of `base` to where their cells are in `now`, and those that
/// `then` has just the same. What nobody changed is then the same in all three.
pub(crate) fn bring_lists(base: &mut Wire, then: &mut Wire, now: &Wire) {
    let moves = Moves::new(base, now);
    if moves.still() {
        return;
    }
    let to = |_: Option<&str>, text: &str| moves.follow("", text);
    for key in ["names", "watched"] {
        let read = |wire: &Wire| -> Vec<Value> {
            let text = wire.get(BOOK, key);
            text.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
        };
        let was = read(base);
        for wire in [&mut *then, &mut *base] {
            if wire.get(BOOK, key).is_none() {
                continue;
            }
            let mut list = read(wire);
            // The merge moves the others.
            for item in list.iter_mut().filter(|item| was.contains(item)) {
                if key == "names" {
                    follow::name(item, &to);
                } else {
                    follow::watched(item, &to);
                }
            }
            wire.set(BOOK, key, Value::Array(list).to_string());
        }
    }
}

/// Where the rows and columns of one side went in the merge.
pub(crate) struct Moves {
    /// By sheet: how the side had them, and how they are now.
    axes: BTreeMap<String, (Axes, Axes)>,
    /// The sheets by the name formulas use, in lower case.
    names: HashMap<String, String>,
    /// The sheets with a row or column that is somewhere else now.
    pub(crate) moved: BTreeSet<String>,
    /// How many rows and columns had an id of their own on the side, where that is known. One past
    /// them only had the id that was next, which somebody else can have given to a new row since.
    pub(crate) own: BTreeMap<String, (u32, u32)>,
    /// The sheets that have another name now, by the one they had, in lower case.
    renamed: HashMap<String, String>,
}

impl Moves {
    pub(crate) fn new(side: &Wire, merged: &Wire) -> Self {
        let mut out = Self {
            axes: BTreeMap::new(),
            names: HashMap::new(),
            moved: BTreeSet::new(),
            own: BTreeMap::new(),
            renamed: HashMap::new(),
        };
        for id in side.sheet_ids() {
            let name = side.get(SHEETS, &format!("{id}/name")).filter(|name| !name.is_empty());
            let lower = name.map_or(id, String::as_str).to_lowercase();
            let now = merged.get(SHEETS, &format!("{id}/name")).filter(|name| !name.is_empty());
            if let Some(now) = now.filter(|now| now.to_lowercase() != lower) {
                out.renamed.insert(lower.clone(), now.clone());
            }
            out.names.insert(lower, id.to_string());
            let (then, now) = (side.axes(id), merged.axes(id));
            if then.rows.ids() != now.rows.ids() || then.cols.ids() != now.cols.ids() {
                out.moved.insert(id.to_string());
            }
            out.axes.insert(id.to_string(), (then, now));
        }
        out
    }

    /// Whether nothing went anywhere.
    pub(crate) fn still(&self) -> bool {
        self.moved.is_empty() && self.renamed.is_empty()
    }

    /// Where a row or column of a sheet is now, or none when it is gone.
    pub(crate) fn line(&self, sheet: &str, line: Line, n: u32) -> Option<u32> {
        let Some((then, now)) = self.axes.get(sheet) else { return Some(n) };
        let own = self.own.get(sheet);
        let (then, now, own) = match line {
            Line::Row => (&then.rows, &now.rows, own.map(|own| own.0)),
            Line::Col => (&then.cols, &now.cols, own.map(|own| own.1)),
        };
        let id = then.id(n);
        if own.is_some_and(|own| n > own) && now.lists(&id) {
            return None;
        }
        now.place(&id)
    }

    /// Where a cell of a sheet is now, or none when its row or column is gone.
    pub(crate) fn cell(&self, sheet: &str, pos: CellPos) -> Option<CellPos> {
        if !self.moved.contains(sheet) {
            return Some(pos);
        }
        let row = self.line(sheet, Line::Row, pos.row)?;
        let col = self.line(sheet, Line::Col, pos.col)?;
        (row <= MAX_ROWS && col <= MAX_COLS).then(|| CellPos::new(row, col))
    }

    /// A formula of a sheet, reading the cells it read before the rows and columns moved and sheets got
    /// other names.
    pub(crate) fn follow(&self, own: &str, formula: &str) -> String {
        let formula = formula::follow(formula, |sheet, line, n| {
            let id = match sheet {
                None => own,
                Some(name) => match self.names.get(&name.to_lowercase()) {
                    Some(id) => id,
                    None => return Some(n),
                },
            };
            self.line(id, line, n)
        });
        if self.renamed.is_empty() {
            return formula;
        }
        formula::rename_sheets(&formula, &[], |name| {
            Some(self.renamed.get(&name.to_lowercase()).map_or(name, String::as_str).to_string())
        })
    }

    /// Where a cell was on the side, by its ids.
    fn was_at(&self, sheet: &str, key: &str) -> Option<follow::Place> {
        let name = self.names.iter().find(|(_, id)| *id == sheet)?.0;
        let cell = self.axes.get(sheet)?.0.pos(key)?;
        Some(follow::Place { sheet: name.clone(), cell, lasting: true })
    }

    /// A file of the folder, naming the cells it named. Nothing when they are gone.
    fn follow_part(&self, path: &str, text: &str) -> Option<Json<String, Value>> {
        let mut part: Value = serde_json::from_str(text).ok()?;
        if !self.still() {
            follow::current(path, &mut part, &|sheet, key| self.was_at(sheet, key));
        }
        let to = |own: Option<&str>, text: &str| self.follow(own.unwrap_or_default(), text);
        let new = match self.still() {
            true => None,
            false => follow::part(path, &part, How::Lines, &to),
        };
        match new.unwrap_or(Some(part)) {
            Some(Value::Object(part)) => Some(part),
            _ => None,
        }
    }
}

/// Each side wrote its formulas and runs for its own rows and columns, so what is new since `base` is
/// brought to where they are now. A run keeps to the rows and columns that are left when one side took
/// out its first or last.
fn settle(base: &Wire, disk: &Wire, merged: &mut Wire, sides: &[Moves; 2]) {
    if sides.iter().all(Moves::still) {
        return;
    }
    settle_book(base, disk, merged, sides);
    let sheets: Vec<String> = merged.sheet_ids().into_iter().map(str::to_string).collect();
    for sheet in sheets {
        let now = merged.axes(&sheet);
        let map = cells_map(&sheet);
        let (mut cells, mut runs) = (Vec::new(), Vec::new());
        for (key, text) in merged.0.get(&map).into_iter().flatten() {
            let of_disk = disk.get(&map, key) == Some(text);
            let sides = if of_disk { [&sides[1], &sides[0]] } else { [&sides[0], &sides[1]] };
            let new = base.get(&map, key) != Some(text) && !sides[0].still();
            let formula = new && text.contains("\"f\"");
            if let Some(to) = run_end(text) {
                let torn = now.pos(key).is_none() || now.pos(&to).is_none();
                if torn || formula {
                    runs.push((key.clone(), text.clone(), to, torn, sides));
                }
            } else if formula
                && let Ok(mut cell) = serde_json::from_str::<Json<String, Value>>(text)
                && let Some(formula) = cell.get("f").and_then(Value::as_str)
                && let followed = sides[0].follow(&sheet, formula)
                && followed != formula
            {
                cell.insert("f".into(), followed.into());
                cells.push((key.clone(), Value::Object(cell).to_string()));
            }
        }
        for (key, text) in cells {
            merged.set(&map, &key, text);
        }
        if runs.is_empty() {
            continue;
        }
        let whole = |key: &str, to: &str, sides: [&'_ Moves; 2]| {
            sides.into_iter().position(|side| {
                let then = side.axes.get(&sheet).map(|(then, _)| then);
                then.is_some_and(|then| then.pos(key).is_some() && then.pos(to).is_some())
            })
        };
        // A run that neither side has whole stays as it is, and shows an error.
        runs.retain(|(key, _, to, _, sides)| whole(key, to, *sides).is_some());
        for (key, ..) in runs.iter().filter(|(.., torn, _)| *torn) {
            merged.apply(&[Change {
                map: map.clone(),
                key: key.clone(),
                before: None,
                after: None,
            }]);
        }
        let Some(mut laid) = merged.sheet(&sheet) else { continue };
        let before = laid.cells.clone();
        for (key, text, to, torn, sides) in runs {
            let Some(side) = whole(&key, &to, sides).map(|at| sides[at]) else { continue };
            lay_moved(&mut laid, &sheet, side, (&key, &to, &text), torn);
        }
        for pos in before.keys().filter(|pos| !laid.cells.contains_key(pos)) {
            let change = Change { map: map.clone(), key: now.key(*pos), before: None, after: None };
            merged.apply(&[change]);
        }
        for (pos, line) in laid.cells.iter().filter(|(pos, line)| before.get(pos) != Some(line)) {
            merged.set(&map, &now.key(*pos), cell_json(*pos, line, &now));
        }
    }
}

/// The same for what names cells outside them: each name, watched output and file that one side
/// changed.
fn settle_book(base: &Wire, disk: &Wire, merged: &mut Wire, sides: &[Moves; 2]) {
    let read = |text: Option<&String>| text.and_then(|text| serde_json::from_str(text).ok());
    for key in ["names", "watched"] {
        let list = |wire: &Wire| match read(wire.get(BOOK, key)) {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        let (was, theirs, mut now) = (list(base), list(disk), list(merged));
        let before = now.clone();
        now.retain_mut(|item| {
            if was.contains(item) {
                return true;
            }
            let side = &sides[usize::from(theirs.contains(item))];
            let to = |_: Option<&str>, text: &str| side.follow("", text);
            if key == "names" {
                follow::name(item, &to);
                return true;
            }
            follow::watched(item, &to)
        });
        if now != before {
            merged.set(BOOK, key, Value::Array(now).to_string());
        }
    }
    let mut parts = Vec::new();
    for (path, text) in merged.0.get(PARTS).into_iter().flatten() {
        if base.get(PARTS, path) == Some(text) {
            continue;
        }
        let side = &sides[usize::from(disk.get(PARTS, path) == Some(text))];
        let to = |own: Option<&str>, text: &str| side.follow(own.unwrap_or_default(), text);
        let Some(mut part) = read(Some(text)) else { continue };
        follow::current(path, &mut part, &|sheet, key| side.was_at(sheet, key));
        if let Some(new) = follow::part(path, &part, How::Lines, &to) {
            parts.push(Change {
                map: PARTS.into(),
                key: path.clone(),
                before: None,
                after: new.map(|new| new.to_string()),
            });
        }
    }
    merged.apply(&parts);
}

/// Lays a run again where its rows and columns are now, so that each of its cells reads what it read.
/// `torn` says that it has lost its first or last cell, and is not in the sheet.
fn lay_moved(
    cells: &mut SheetCells,
    sheet: &str,
    side: &Moves,
    (key, to, text): (&str, &str, &str),
    torn: bool,
) {
    let Some((then, now)) = side.axes.get(sheet) else { return };
    let (Some(start), Some(end)) = (then.pos(key), then.pos(to)) else { return };
    let Entry::Cell(line) = read_entry(start, text, then) else { return };
    // The places of the first and the last that are left.
    let left = |range: RangeInclusive<u32>, then: &Axis, now: &Axis| {
        let place = |at: u32| now.place(&then.id(at));
        let first = range.clone().find_map(place)?;
        Some((first, range.rev().find_map(place).unwrap_or(first)))
    };
    let rows = left(start.row..=end.row, &then.rows, &now.rows);
    let cols = left(start.col..=end.col, &then.cols, &now.cols);
    let (Some((top, bottom)), Some((first, last))) = (rows, cols) else { return };
    let over = CellRange::new(CellPos::new(top, first), CellPos::new(bottom, last));
    let parts = if torn { cells.readable(over) } else { cells.lift(over.start) };
    let line = CellLine { fill: None, ..line };
    let Content::Formula(formula) = &line.content else {
        for part in parts {
            cells.lay(part.start, &line, part);
        }
        return;
    };
    // A row that is new inside the run goes on as the one above it did.
    let was = |range: RangeInclusive<u32>, at: u32, then: &Axis, now: &Axis| {
        let place = |at: u32| then.place(&now.id(at)).filter(|was| range.contains(was));
        (0..at).find_map(|up| Some((place(at - up)?, up))).unwrap_or((*range.start(), 0))
    };
    let reads = |pos: CellPos| {
        let (row, down) = was(start.row..=end.row, pos.row, &then.rows, &now.rows);
        let (col, right) = was(start.col..=end.col, pos.col, &then.cols, &now.cols);
        let formula = shift(
            formula,
            i64::from(row) - i64::from(start.row),
            i64::from(col) - i64::from(start.col),
        );
        shift(&side.follow(sheet, &formula), i64::from(down), i64::from(right))
    };
    for part in parts {
        cells.lay_formulas(&line, part, reads);
    }
}

/// The number of an id such as `r12`, or none for one that is a word.
fn number(id: &str) -> Option<u64> {
    id.get(1..)?.parse().ok()
}

/// A suggestion's file as `base` has it and as the disk does, by its path.
type Renumbered = HashMap<String, (String, String)>;

/// Typing below the last row gives a cell the next free number, and so does putting a row in by hand
/// in the file. When both happened, the rows are different ones with the same id, so the document's
/// get the numbers after the disk's. Gives the numbers that are the disk's own then, by the list's key,
/// and the suggestions that changed on disk but still name the rows as they were: what `base` and the
/// disk have, with the new numbers.
fn make_room(
    base: &Wire,
    doc: &mut Wire,
    disk: &Wire,
) -> (HashMap<String, Range<u64>>, Renumbered) {
    let mut fresh = HashMap::new();
    let mut renumbered = Renumbered::new();
    for (what, of_cell) in [("rows", 0), ("cols", 1)] {
        let sheets: Vec<String> = doc.sheet_ids().into_iter().map(str::to_string).collect();
        for sheet in sheets {
            let key = format!("{sheet}/{what}");
            let (was, ours, theirs) =
                (base.get(SHEETS, &key), doc.get(SHEETS, &key), disk.get(SHEETS, &key));
            let (Some(theirs), true) = (theirs, was != theirs && ours != theirs) else { continue };
            let read = |text: Option<&String>| {
                let text = text.map_or("", String::as_str);
                match what {
                    "rows" => Ids::parse('r', text, MAX_ROWS).0,
                    _ => Ids::parse('c', text, MAX_COLS).0,
                }
            };
            let theirs = read(Some(theirs));
            let shared = put_in(&read(ours));
            let new: Vec<u64> =
                put_in(&theirs).into_iter().filter(|n| !shared.contains(n)).collect();
            if new.is_empty() {
                continue;
            }
            // Every number that both had already, in a cell, the list or a comment.
            let part = |key: &str| key.split('/').nth(of_cell).and_then(number);
            let cells = base.0.get(&cells_map(&sheet)).into_iter().flatten();
            let cells =
                cells.flat_map(|(key, text)| [part(key), run_end(text).and_then(|to| part(&to))]);
            let listed = read(was).iter().filter_map(|id| number(&id)).collect::<Vec<_>>();
            let mut used = cells.flatten().chain(listed).chain(shared).max().unwrap_or(0);
            // A row that was taken out had its number before.
            used = used.max(read(was).next() - 1);
            for (path, text) in base.0.get(PARTS).into_iter().flatten() {
                each_anchor(text, &sheet, of_cell, |id| {
                    used = used.max(number(id).unwrap_or(0));
                    None
                });
                framed(path, text, &sheet, what, |list| {
                    used = read(list).iter().filter_map(|id| number(&id)).fold(used, u64::max);
                    list.cloned().unwrap_or_default()
                });
            }
            let first = used + 1;
            if new.iter().all(|n| *n < first) {
                continue;
            }
            let by = theirs.next().saturating_sub(first);
            fresh.insert(key.clone(), first..first + by);
            let moved = |id: &str| match number(id) {
                Some(n) if n >= first => format!("{}{}", &id[..1], n + by),
                _ => id.to_string(),
            };
            let moved_key = |key: &str| match (key.split_once('/'), of_cell) {
                (Some((row, col)), 0) => format!("{}/{col}", moved(row)),
                (Some((row, col)), _) => format!("{row}/{}", moved(col)),
                (None, _) => key.to_string(),
            };
            if let Some(cells) = doc.0.remove(&cells_map(&sheet)) {
                let cells = cells.into_iter().map(|(key, text)| {
                    let text = match run_end(&text) {
                        Some(to) if moved_key(&to) != to => with_end(&text, &moved_key(&to)),
                        _ => text,
                    };
                    (moved_key(&key), text)
                });
                doc.0.insert(cells_map(&sheet), cells.collect());
            }
            let renumber = |list: Option<&String>| {
                let mut ours = read(list);
                let more = u32::try_from(first.saturating_sub(ours.next())).unwrap_or(0);
                ours.extend_to((ours.len() as u32).saturating_add(more));
                let list: Vec<String> = ours.iter().map(|id| moved(&id)).collect();
                let next = ours.next() + by;
                let text = format!("{} next={}{next}", list.join(" "), &what[..1]);
                read(Some(&text)).trimmed().to_string()
            };
            let parts = doc.0.get_mut(PARTS);
            parts.into_iter().for_each(|parts| {
                parts.update::<String>(.., |path, text| {
                    // A comment that came from the disk already names the disk's rows. A suggestion that
                    // was there before them does not: where it is below the last row, no list says so.
                    let of_disk = disk.get(PARTS, path) == Some(text);
                    let framed = match of_disk && base.get(PARTS, path) != Some(text) {
                        true => None,
                        false => framed(path, text, &sheet, what, renumber),
                    };
                    let new = match of_disk {
                        true => None,
                        false => each_anchor(text, &sheet, of_cell, |id| Some(moved(id))),
                    };
                    framed.or(new)
                })
            });
            for (path, was) in base.0.get(PARTS).into_iter().flatten() {
                let Some(is) = disk.get(PARTS, path).filter(|is| *is != was) else { continue };
                let list = |text: &str| framed_list(path, text, &sheet, what);
                if list(was).is_none() || list(was) != list(is) {
                    continue;
                }
                let texts = renumbered.entry(path.clone()).or_insert((was.clone(), is.clone()));
                for text in [&mut texts.0, &mut texts.1] {
                    if let Some(new) = framed(path, text, &sheet, what, renumber) {
                        *text = new;
                    }
                }
            }
            // Long enough to say which place the first new number has.
            let list = renumber(doc.get(SHEETS, &key));
            doc.set(SHEETS, &key, list);
        }
    }
    (fresh, renumbered)
}

/// The numbers in a list that stand above a smaller one: rows or columns put in by hand.
fn put_in(ids: &Ids) -> Vec<u64> {
    let numbers: Vec<u64> = ids.iter().filter_map(|id| number(&id)).collect();
    let mut smallest = u64::MAX;
    let mut out = Vec::new();
    for n in numbers.into_iter().rev() {
        if n > smallest {
            out.push(n);
        }
        smallest = smallest.min(n);
    }
    out
}

/// The rows or columns of a sheet as a suggestion's file has them.
fn framed_list(path: &str, text: &str, sheet: &str, what: &str) -> Option<String> {
    let mut list = None;
    framed(path, text, sheet, what, |was| {
        list = was.cloned();
        was.cloned().unwrap_or_default()
    });
    list
}

/// The new text of a suggestion's file whose rows or columns of a sheet got other numbers.
fn framed(
    path: &str,
    text: &str,
    sheet: &str,
    what: &str,
    renumber: impl FnOnce(Option<&String>) -> String,
) -> Option<String> {
    if !path.starts_with("suggestions/") {
        return None;
    }
    let mut part: Value = serde_json::from_str(text).ok()?;
    let frame = part.get_mut("frame")?.get_mut(sheet)?.as_object_mut()?;
    let was = frame.get(what).and_then(Value::as_str).unwrap_or_default().to_string();
    let now = renumber(Some(&was));
    if now == was {
        return None;
    }
    frame.insert(what.into(), now.into());
    Some(part.to_string())
}

/// Goes through the row or column ids that a comment thread is on in a sheet. Gives the file's new
/// text when `change` gave any of them a new one.
fn each_anchor(
    text: &str,
    sheet: &str,
    of_cell: usize,
    mut change: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    if !text.contains("\"anchors\"") {
        return None;
    }
    let mut part: Value = serde_json::from_str(text).ok()?;
    let mut changed = false;
    let anchors = part.get_mut("anchors")?.as_array_mut()?.iter_mut();
    for anchor in anchors.filter(|a| a.get("sheet").and_then(Value::as_str) == Some(sheet)) {
        for end in ["from", "to"] {
            let Some(id) = anchor.get_mut(end).and_then(|end| end.get_mut(of_cell)) else {
                continue;
            };
            if let Some(new) = id.as_str().and_then(&mut change).filter(|new| id != new.as_str()) {
                *id = new.into();
                changed = true;
            }
        }
    }
    changed.then(|| part.to_string())
}

/// The key of the cell a run ends at.
pub(crate) fn run_end(text: &str) -> Option<String> {
    if !text.contains("\"to\"") {
        return None;
    }
    let cell: Json<String, Value> = serde_json::from_str(text).ok()?;
    Some(cell.get("to")?.as_str()?.to_string())
}

fn with_end(text: &str, to: &str) -> String {
    let mut cell: Json<String, Value> = serde_json::from_str(text).unwrap_or_default();
    cell.insert("to".into(), to.into());
    Value::Object(cell).to_string()
}

/// A file that both sides changed, field by field. Its three versions name the cells where they are now.
fn merge_part(
    path: &str,
    [base, ours, theirs]: [Option<Json<String, Value>>; 3],
    wins: Wins,
) -> Option<Value> {
    let known = base.is_some();
    let base = base.unwrap_or_default();
    // Settings that one side has none of any more, and the other added to.
    let bare = |side: Option<Json<String, Value>>| match side {
        None if known && path.starts_with("sheets/") => {
            Some(base.iter().filter(|(key, _)| *key == "version").map(own).collect())
        }
        side => side,
    };
    let (ours, theirs) = match wins {
        Wins::Disk => (bare(ours)?, bare(theirs)?),
        Wins::Doc => (bare(theirs)?, bare(ours)?),
    };
    let sizes = ["rows", "columns"].into_iter().filter(|_| path.starts_with("sheets/"));
    let sizes = sizes.map(|key| (key, merge_bands(key, &base, &ours, &theirs)));
    let sizes: Vec<_> = sizes.collect();
    // The addresses of a suggestion mean something only with its frame.
    let together: &[&str] = match path.starts_with("suggestions/") {
        true => &["frame", "names", "changes"],
        false => &[],
    };
    let changed = together.iter().any(|key| base.get(*key) != theirs.get(*key));
    let together = together.iter().filter(|_| changed);
    let together: Vec<_> = together.map(|key| (*key, theirs.get(*key).cloned())).collect();
    let mut merged = merge_fields(&base, ours, theirs);
    for (key, value) in together {
        match value {
            Some(value) => drop(merged.insert(key.into(), value)),
            None => drop(merged.shift_remove(key)),
        }
    }
    for (key, bands) in sizes {
        match bands {
            Some(bands) if bands.is_empty() => drop(merged.shift_remove(key)),
            Some(bands) => drop(merged.insert(key.into(), bands.into())),
            None => {}
        }
    }
    Some(Value::Object(merged))
}

fn own<'a>((key, value): (&'a String, &'a Value)) -> (String, Value) {
    (key.clone(), value.clone())
}

/// The sizes of rows or columns, line by line. Nothing when a side's do not read.
fn merge_bands(
    key: &str,
    base: &Json<String, Value>,
    ours: &Json<String, Value>,
    theirs: &Json<String, Value>,
) -> Option<Vec<Value>> {
    type Band = (u32, u32, Json<String, Value>);
    let rows = key == "rows";
    let line = |text: &str| if rows { text.parse().ok() } else { col_number(text) };
    let read = |side: &Json<String, Value>| -> Option<Vec<Band>> {
        let Some(list) = side.get(key) else { return Some(Vec::new()) };
        let bands = list.as_array()?.iter().map(|band| {
            let mut band = band.as_object()?.clone();
            let range = band.shift_remove("range")?;
            let (a, b) =
                range.as_str()?.split_once(':').unwrap_or((range.as_str()?, range.as_str()?));
            let (a, b): (u32, u32) = (line(a)?, line(b)?);
            Some((a.min(b), a.max(b), band))
        });
        bands.collect()
    };
    let sides = [read(base)?, read(ours)?, read(theirs)?];
    // Between two of these, no side has a band that starts or ends.
    let edges = sides.iter().flatten().flat_map(|(from, to, _)| [*from, to + 1]);
    let edges: Vec<u32> = edges.collect::<BTreeSet<_>>().into_iter().collect();
    let mut merged: Vec<Band> = Vec::new();
    for edge in edges.windows(2) {
        let (from, to) = (edge[0], edge[1] - 1);
        let [was, ours, theirs] = sides.each_ref().map(|side| {
            let band = side.iter().find(|band| (band.0..=band.1).contains(&from));
            band.map(|(.., look)| look.clone()).unwrap_or_default()
        });
        let look = merge_fields(&was, ours, theirs);
        if look.is_empty() {
            continue;
        }
        match merged.last_mut() {
            Some(last) if last.1 + 1 == from && last.2 == look => last.1 = to,
            _ => merged.push((from, to, look)),
        }
    }
    let name = |at: u32| if rows { at.to_string() } else { col_name(at) };
    let written = merged.into_iter().map(|(from, to, look)| {
        let range = if from == to { name(from) } else { format!("{}:{}", name(from), name(to)) };
        let mut band = Json::from_iter([("range".to_string(), Value::from(range))]);
        band.extend(look);
        Value::Object(band)
    });
    Some(written.collect())
}

/// Gives a table's columns the names in its header cells, for when both sides changed them.
fn name_columns(merged: &mut Wire, path: &str) {
    let part = merged.get(PARTS, path).and_then(|text| serde_json::from_str::<Value>(text).ok());
    let Some(mut part) = part else { return };
    let at = part.get("ref").and_then(Value::as_str).and_then(|at| at.parse::<SheetRange>().ok());
    let Some(at) = at else { return };
    let named = |id: &&str| {
        let name = merged.get(SHEETS, &format!("{id}/name")).filter(|name| !name.is_empty());
        name.map_or(*id, String::as_str).to_lowercase() == at.sheet.to_lowercase()
    };
    let Some(cells) = merged.sheet_ids().into_iter().find(named).and_then(|id| merged.sheet(id))
    else {
        return;
    };
    let (row, cols) = (at.range.start.row, at.range.start.col..=at.range.end.col);
    let header = |col| match cells.at(CellPos::new(row, col))?.content {
        Content::Text(text) if !text.is_empty() => Some(String::from(text)),
        _ => None,
    };
    let Some(columns) = cols.map(header).collect::<Option<Vec<String>>>() else { return };
    let distinct: BTreeSet<String> = columns.iter().map(|name| name.to_lowercase()).collect();
    if distinct.len() == columns.len() {
        part["columns"] = columns.into();
        merged.set(PARTS, path, part.to_string());
    }
}

/// Item by item, for the lists of `workbook.json`. Both sides' new items are kept, and one that a side
/// took out goes unless the other side changed it.
fn merge_list(key: &str, base: &str, doc: &str, disk: &str) -> Option<String> {
    let id = |item: &Value| -> Option<String> {
        let field = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
        match key {
            "sheets" => Some(field("id").to_string()),
            "names" => Some(format!("{}\n{}", field("name").to_lowercase(), field("sheet"))),
            "watched" => Some(item.as_str()?.to_string()),
            _ => None,
        }
    };
    let read = |text: &str| -> Option<Vec<(String, Value)>> {
        let list: Vec<Value> = serde_json::from_str(text).ok()?;
        list.into_iter().map(|item| Some((id(&item)?, item))).collect()
    };
    let (base, doc, disk) = (read(base).unwrap_or_default(), read(doc)?, read(disk)?);
    let find = |list: &[(String, Value)], id: &str| {
        list.iter().find(|(other, _)| other == id).map(|(_, item)| item.clone())
    };
    // The disk's order counts where it changed it, and the document's otherwise.
    let common = |list: &[(String, Value)], other: &[(String, Value)]| -> Vec<String> {
        let ids = list.iter().map(|(id, _)| id);
        ids.filter(|id| find(other, id).is_some()).cloned().collect()
    };
    let kept = common(&base, &disk) == common(&disk, &base);
    let (first, second) = if kept { (&doc, &disk) } else { (&disk, &doc) };
    let mut order: Vec<String> = first.iter().map(|(id, _)| id.clone()).collect();
    for (at, (id, _)) in second.iter().enumerate() {
        if order.contains(id) {
            continue;
        }
        // After the one it stood behind.
        let before = second[..at].iter().rev();
        let place = before.filter_map(|(id, _)| order.iter().position(|other| other == id)).next();
        order.insert(place.map_or(0, |place| place + 1), id.clone());
    }
    let items = order.into_iter().filter_map(|id| {
        let (was, ours, theirs) = (find(&base, &id), find(&doc, &id), find(&disk, &id));
        match (ours, theirs) {
            (Some(Value::Object(ours)), Some(Value::Object(theirs))) => {
                let was = was.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
                Some(Value::Object(merge_fields(&was, ours, theirs)))
            }
            (Some(_), Some(theirs)) => Some(theirs),
            (one, other) => one.or(other).filter(|item| was.as_ref() != Some(item)),
        }
    });
    Some(Value::Array(items.collect()).to_string())
}

/// Field by field, and inside a field that both sides changed, such as the list of styles, too.
fn merge_fields(
    base: &Json<String, Value>,
    mut doc: Json<String, Value>,
    disk: Json<String, Value>,
) -> Json<String, Value> {
    for key in base.keys().filter(|key| !disk.contains_key(*key)) {
        doc.shift_remove(key);
    }
    for (key, value) in disk {
        let was = base.get(&key);
        if was == Some(&value) {
            continue;
        }
        let value = match (doc.get(&key), value) {
            (Some(Value::Object(ours)), Value::Object(theirs)) => {
                let none = Json::new();
                let was = was.and_then(Value::as_object).unwrap_or(&none);
                Value::Object(merge_fields(was, ours.clone(), theirs))
            }
            (_, value) => value,
        };
        doc.insert(key, value);
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use yrs::{Doc, Transact};

    fn sample() -> Files {
        let read = |text: &str| SheetCells::read(text).0;
        let Value::Object(book) =
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]})
        else {
            unreachable!()
        };
        Files {
            book,
            sheets: BTreeMap::from([(
                "plan".to_string(),
                read(
                    "# sheet: Plan\n# rows: r1..r2 rk3 r3..r4\n# cols: c1..c4\n\
                     A1 \"Bikes\"  @label\nB1 400  @input fmt:integer\nC1 =B1*2  @calc fill:C1:D5 odd:1\n\
                     A2 2027-01-31\nA3 #N/A\nA4 TRUE\nA5 blank  style:loud\n",
                ),
            )]),
            parts: BTreeMap::from([("styles.json".to_string(), json!({"version": 1}))]),
        }
    }

    fn doc_of(files: &Files) -> Doc {
        let doc = Doc::new();
        write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        doc
    }

    #[test]
    fn a_workbook_comes_back_from_its_document() {
        let files = sample();
        let wire = Wire::read(&doc_of(&files).transact());
        assert_eq!(wire, files.wire());
        let mut back = wire.files();
        // The lists of ids come back in their shortest form.
        assert_eq!(back.sheets["plan"].rows.to_string(), "r1..r2 rk3");
        let sheet = back.sheets.get_mut("plan").unwrap();
        sheet.rows.extend_to(5);
        sheet.cols.extend_to(4);
        assert_eq!(back, files);
        assert_eq!(
            wire.get("cells:plan", "r1/c3").unwrap(),
            r#"{"f":"=B1*2","role":"calc","to":"r4/c4","more":["odd:1"]}"#
        );
    }

    #[test]
    fn words_with_a_look_travel_beside_the_plain_text() {
        let (pos, axes) = (CellPos::new(1, 1), sample().wire().axes("plan"));
        let words = Words::from_markdown("**a** b").unwrap();
        let line = CellLine::new(Content::Text(words));
        let text = cell_json(pos, &line, &axes);
        assert_eq!(text, r#"{"v":"a b","md":"**a** b"}"#);
        assert_eq!(read_entry(pos, &text, &axes), Entry::Cell(line));
        // One who knows nothing of looks changed the text.
        let plain = CellLine::new(Content::Text("a c".into()));
        let text = r#"{"v":"a c","md":"**a** b"}"#;
        assert_eq!(read_entry(pos, text, &axes), Entry::Cell(plain));
    }

    #[test]
    fn a_row_put_in_moves_cells_without_rewriting_them() {
        let mut wire = sample().wire();
        wire.set(SHEETS, "plan/rows", "r1 rnew r2 rk3".into());
        let sheet = wire.sheet("plan").unwrap();
        assert_eq!(
            sheet.cells[&CellPos::new(4, 1)].content,
            Content::Error(ErrorCode::NotAvailable)
        );
        // The run now covers the new row.
        assert_eq!(sheet.cells[&CellPos::new(1, 3)].fill, Some(Fill { rows: 6, cols: 2 }));
        wire.set(SHEETS, "plan/rows", "r1 r3..r4 next=r5".into());
        assert_eq!(
            wire.sheet("plan").unwrap().at(CellPos::new(2, 1)).unwrap().content,
            Content::Bool(true)
        );
    }

    #[test]
    fn a_line_that_could_not_be_read_stays_an_error() {
        let (sheet, _) = SheetCells::read("# sheet: Plan\nB2 1o0 cars\n");
        let files = Files { sheets: BTreeMap::from([("plan".into(), sheet)]), ..Files::default() };
        let mut wire = files.wire();
        wire.set(SHEETS, "plan/rows", "rnew r1..r2".into());
        wire.set("cells:plan", "r1/c1", r#"{"v":{"new":1}}"#.into());
        let sheet = wire.sheet("plan").unwrap();
        assert_eq!(sheet.notes[1].text, "B3 1o0 cars");
        for a1 in ["A2", "B3"] {
            let error = Content::Error(ErrorCode::Unreadable);
            assert_eq!(sheet.at(a1.parse().unwrap()).unwrap().content, error);
        }
    }

    #[test]
    fn edits_on_both_sides_are_kept() {
        let base = sample().wire();
        let doc = doc_of(&sample());
        // The page changes one cell and a style while the disk changes others.
        let mut ours = base.clone();
        ours.set("cells:plan", "r1/c2", r#"{"v":450}"#.into());
        ours.set(PARTS, "styles.json", r#"{"version":1,"styles":{"loud":{"bold":true}}}"#.into());
        write(&mut doc.transact_mut(), &Wire::changes(&base, &ours));
        let mut disk = base.clone();
        disk.set("cells:plan", "r1/c1", r#"{"v":"Bicycles"}"#.into());
        disk.0.get_mut("cells:plan").unwrap().remove("rk3/c1");
        disk.set(PARTS, "styles.json", r#"{"version":1,"formats":{"bps":"0"}}"#.into());
        disk.set(SHEETS, "plan/name", "Model".into());

        let now = Wire::read(&doc.transact());
        write(&mut doc.transact_mut(), &merge(&base, &now, &disk));
        let merged = Wire::read(&doc.transact());
        assert_eq!(merged.get("cells:plan", "r1/c2").unwrap(), r#"{"v":450}"#);
        assert_eq!(merged.get("cells:plan", "r1/c1").unwrap(), r#"{"v":"Bicycles"}"#);
        assert_eq!(merged.get("cells:plan", "rk3/c1"), None);
        assert_eq!(merged.get(SHEETS, "plan/name").unwrap(), "Model");
        assert_eq!(
            merged.get(PARTS, "styles.json").unwrap(),
            r#"{"version":1,"styles":{"loud":{"bold":true}},"formats":{"bps":"0"}}"#
        );
        // Nothing is left to do the second time.
        assert_eq!(merge(&disk, &merged, &disk), []);
    }

    #[test]
    fn changes_reach_a_second_copy() {
        let doc = doc_of(&sample());
        let copy = Doc::new();
        let update = doc.transact().encode_state_as_update_v1(&yrs::StateVector::default());
        use yrs::updates::decoder::Decode;
        copy.transact_mut().apply_update(yrs::Update::decode_v1(&update).unwrap()).unwrap();
        assert_eq!(Wire::read(&copy.transact()), sample().wire());
    }

    fn plan(text: &str) -> Wire {
        let (sheet, _) = SheetCells::read(&format!("# sheet: Plan\n{text}"));
        Files { sheets: BTreeMap::from([("plan".into(), sheet)]), ..Files::default() }.wire()
    }

    fn merged(base: &Wire, doc: &Wire, disk: &Wire) -> Vec<String> {
        let mut out = doc.clone();
        out.apply(&merge(base, doc, disk));
        let text = out.sheet("plan").unwrap().write(None);
        let lines = text.lines().filter(|line| !line.starts_with('#'));
        lines.map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn a_row_put_in_on_disk_does_not_take_what_is_typed_below_the_last() {
        let base = plan("A5 5\nA9 9\n");
        let doc = plan("A5 5\nA9 9\nA10 \"typed\"\nA11 1  fill:A11:A12\n");
        let disk = plan("# rows: r1..r4 r10 r5..r9\nA5 \"new\"\nA6 5\nA10 9\n");
        assert_eq!(
            merged(&base, &doc, &disk),
            ["A5 \"new\"", "A6 5", "A10 9", "A11 \"typed\"", "A12 1 fill:A12:A13"]
        );
        // Both adding at the end is no conflict: the disk's cell wins, and the rest is kept.
        let disk = plan("A5 5\nA9 9\nA10 10\n");
        assert_eq!(merged(&base, &doc, &disk), ["A5 5", "A9 9", "A10 10", "A11 1 fill:A11:A12"]);
    }

    #[test]
    fn a_run_keeps_to_the_rows_that_are_left() {
        let base = plan("A2 2\nA5 5\n");
        let doc = plan("A2 2\nA5 5\nB2 =A2  fill:B2:B5\n");
        // Without its last row, then without its first.
        let disk = plan("# rows: r1..r4 next=r6\nA2 2\n");
        assert_eq!(merged(&base, &doc, &disk), ["A2 2", "B2 =A2 fill:B2:B4"]);
        let disk = plan("# rows: r1 r3..r5\nA4 5\n");
        assert_eq!(merged(&base, &doc, &disk), ["B2 =A2 fill:B2:B4", "A4 5"]);
        // A page that takes the row out leaves a run with no end, which shows an error.
        let mut torn = doc.clone();
        torn.set(SHEETS, "plan/rows", "r1..r4 next=r6".into());
        let cell = torn.sheet("plan").unwrap().at(CellPos::new(2, 2)).unwrap();
        assert_eq!(cell.content, Content::Error(ErrorCode::Unreadable));
    }

    #[test]
    fn a_row_put_in_on_disk_stays_when_the_page_put_one_in_too() {
        let base = plan("A9 9\n");
        let disk = plan("# rows: r1..r4 r10 r5..r9\nA5 \"new\"\nA10 9\n");
        let doc = plan("# rows: r1..r10 raa\nA9 9\nA10 \"typed\"\n");
        assert_eq!(merged(&base, &doc, &disk), ["A5 \"new\"", "A10 9", "A11 \"typed\""]);
        // A number the disk skipped is still the page's to use.
        let far = plan("# rows: r1..r4 r12 r5..r9 next=r13\nA5 \"new\"\nA10 9\n");
        assert_eq!(merged(&base, &doc, &far), ["A5 \"new\"", "A10 9", "A11 \"typed\""]);
        // Taken in once already, it is not put in again.
        assert_eq!(merge(&base, &disk, &disk), []);
        let more = plan("# rows: r1..r4 r10 r5..r9\nA5 \"new\"\nA10 9\nA11 1\n");
        assert_eq!(merged(&base, &more, &disk), ["A5 \"new\"", "A10 9", "A11 1"]);
    }

    #[test]
    fn a_comment_goes_with_the_row_it_is_on() {
        let thread = |row: &str| {
            let anchor = json!({"sheet": "plan", "from": [row, "c1"], "to": [row, "c1"]});
            json!({"version": 1, "anchors": [anchor]}).to_string()
        };
        let base = plan("A9 9\n");
        let disk = plan("# rows: r1..r4 r10 r5..r9\nA10 9\n");
        let mut doc = plan("A9 9\nA10 1\n");
        doc.set(PARTS, "comments/t1.json", thread("r10"));
        doc.set(PARTS, "comments/t2.json", thread("r9"));
        doc.apply(&merge(&base, &doc.clone(), &disk));
        assert_eq!(doc.get(PARTS, "comments/t1.json"), Some(&thread("r11")));
        assert_eq!(doc.get(PARTS, "comments/t2.json"), Some(&thread("r9")));
    }

    #[test]
    fn formulas_read_the_same_cells_after_a_merge() {
        // Each side wrote for its own rows: the page has a new formula, the disk is without row 2.
        let base = plan("A1 1\nA2 2\nA5 5\n");
        let doc = plan("A1 1\nA2 2\nA5 5\nC5 =A5+SUM(plan!A1:A5)+A2\n");
        let disk = plan("# rows: r1 r3..r5\nA1 1\nA4 5\nD4 =A4\n");
        assert_eq!(
            merged(&base, &doc, &disk),
            ["A1 1", "A4 5", "C4 =A4+SUM(plan!A1:A4)+#REF!", "D4 =A4"]
        );
        // The page put a row in, which the disk's formula did not know of.
        let doc = plan("# rows: raa\nA2 1\nA3 2\nA6 5\n");
        let disk = plan("A1 1\nA2 2\nA5 5\nD5 =A5\n");
        assert_eq!(merged(&base, &doc, &disk), ["A2 1", "A3 2", "A6 5", "D6 =A6"]);
    }

    #[test]
    fn a_shortened_run_leaves_a_line_that_does_not_read() {
        let base = plan("A2 2\nA5 5\n");
        let mut doc = plan("A2 2\nA5 5\nB2 =A2  fill:B2:B5\n");
        doc.set("cells:plan", "r3/c2", r#"{"bad":"B3 #oops 1"}"#.into());
        let disk = plan("# rows: r1 r3..r5\nA4 5\n");
        let changes = merge(&base, &doc, &disk);
        assert!(changes.iter().all(|c| c.key != "r3/c2"), "{changes:?}");
        doc.apply(&changes);
        let sheet = doc.sheet("plan").unwrap();
        let at = |row| sheet.at(CellPos::new(row, 2)).unwrap().content;
        assert_eq!(at(2), Content::Error(ErrorCode::Unreadable));
        assert_eq!(at(3), Content::Formula("=A3".into()));
    }

    #[test]
    fn the_page_s_formulas_read_its_own_rows_when_numbers_meet() {
        // Both used `r10`: the disk for a row above row 5, the page for the row it typed in.
        let base = plan("A9 9\n");
        let disk = plan("# rows: r1..r4 r10 r5..r9\nA10 9\n");
        let doc = plan("A9 9\nA10 1\nB1 =A10\nB2 =SUM(A1:A10)\nB3 =A12\n");
        assert_eq!(
            merged(&base, &doc, &disk),
            ["B1 =A11", "B2 =SUM(A1:A11)", "B3 =A13", "A10 9", "A11 1"]
        );
    }

    #[test]
    fn every_cell_of_a_run_reads_what_it_read() {
        let base = plan("A1 1\nA5 5\n");
        let doc = plan("A1 1\nA5 5\nC1 =A2-A1  fill:C1:D5\n");
        // A row put in above row 2, then row 2 taken out.
        let disk = plan("# rows: r1 raa r2..r5\nA1 1\nA6 5\n");
        let runs = ["A1 1", "C1 =A3-A1 fill:C1:D2", "C3 =A4-A3 fill:C3:D6", "A6 5"];
        assert_eq!(merged(&base, &doc, &disk), runs);
        let disk = plan("# rows: r1 r3..r5\nA1 1\nA4 5\n");
        let runs = ["A1 1", "C1 =#REF!-A1 fill:C1:D1", "C2 =A3-A2 fill:C2:D4", "A4 5"];
        assert_eq!(merged(&base, &doc, &disk), runs);
    }

    #[test]
    fn random_merges_keep_every_formula_on_its_cells() {
        // A small generator, so a failure repeats.
        let mut seed = 11u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most
        };
        // Column A names each row, so a formula in B to D is known by the names of its own row and of
        // the row it reads.
        let named = |ids: &[String], names: &BTreeMap<String, String>| {
            let mut sheet = SheetCells::new("Plan");
            sheet.rows = Ids::parse('r', &ids.join(" "), 1000).0.trimmed();
            for (at, id) in ids.iter().enumerate() {
                if let Some(name) = names.get(id) {
                    let line = CellLine::new(Content::Text(name.as_str().into()));
                    sheet.cells.insert(CellPos::new(at as u32 + 1, 1), line);
                }
            }
            sheet
        };
        let reads = |sheet: &SheetCells| {
            let mut out = BTreeMap::new();
            let name = |row: u32| match sheet.at(CellPos::new(row, 1)).map(|cell| cell.content) {
                Some(Content::Text(name)) => Some(String::from(name)),
                _ => None,
            };
            for (pos, cell) in sheet.expand() {
                if let (Content::Formula(formula), Some(own)) = (&cell.content, name(pos.row)) {
                    let read = formula.strip_prefix("=A").and_then(|row| row.parse().ok());
                    out.insert((own, pos.col), read.map(name));
                }
            }
            out
        };
        for round in 0..1500 {
            let count = 4 + next(6);
            let ids: Vec<String> = (1..=count).map(|n| format!("r{n}")).collect();
            let names: BTreeMap<_, _> =
                ids.iter().map(|id| (id.clone(), format!("base {id}"))).collect();
            let base = named(&ids, &names);
            // The disk takes rows out, and puts in ones with the next free numbers.
            let (mut disk_ids, mut disk_names) = (ids.clone(), names.clone());
            for _ in 0..next(3) {
                disk_ids.remove(next(disk_ids.len() as u32) as usize);
            }
            for n in 1..=next(3) {
                let id = format!("r{}", count + n);
                disk_names.insert(id.clone(), format!("disk {id}"));
                disk_ids.insert(next(disk_ids.len() as u32) as usize, id);
            }
            // The page types below the last row, and puts in rows with words for ids.
            let (mut doc_ids, mut doc_names) = (ids.clone(), names.clone());
            for n in 1..=next(3) {
                doc_ids.push(format!("r{}", count + n));
                doc_names.insert(format!("r{}", count + n), format!("page {n}"));
            }
            for n in 0..next(3) {
                doc_names.insert(format!("raa{n}"), format!("page raa{n}"));
                doc_ids.insert(next(doc_ids.len() as u32) as usize, format!("raa{n}"));
            }
            if next(3) == 0 {
                doc_ids.remove(next(doc_ids.len() as u32) as usize);
            }
            let mut doc = named(&doc_ids, &doc_names);
            let most = doc_ids.len() as u32;
            for _ in 0..3 {
                let (a, b, col) = (next(most) + 1, next(most) + 1, 2 + next(3));
                let formula = CellLine::new(Content::Formula(format!("=A{}", next(most) + 1)));
                doc.put(CellPos::new(a, col), Some(formula));
                doc.fill(CellRange::new(CellPos::new(a, col), CellPos::new(b.max(a), col)));
            }
            let wire = |sheet: SheetCells| {
                Files { sheets: BTreeMap::from([("plan".into(), sheet)]), ..Files::default() }
                    .wire()
            };
            let disk = named(&disk_ids, &disk_names);
            let texts = [&base, &doc, &disk].map(|sheet| sheet.write(None));
            let wanted = reads(&doc);
            let mut out = wire(doc);
            out.apply(&merge(&wire(base), &out.clone(), &wire(disk)));
            let merged = out.sheet("plan").unwrap();
            let left: BTreeSet<String> = (1..=merged.used().map_or(0, |used| used.end.row))
                .filter_map(|row| match merged.at(CellPos::new(row, 1))?.content {
                    Content::Text(name) => Some(String::from(name)),
                    _ => None,
                })
                .collect();
            let shown = || format!("round {round}: {texts:#?} {}", merged.write(None));
            // Every row is there unless one of the two took it out.
            for name in disk_names.values().chain(doc_names.values()) {
                let in_all = |ids: &[String], names: &BTreeMap<String, String>| {
                    ids.iter().any(|id| names.get(id) == Some(name))
                };
                let stays = match name.starts_with("base") {
                    true => in_all(&disk_ids, &disk_names) && in_all(&doc_ids, &doc_names),
                    false => in_all(&disk_ids, &disk_names) || in_all(&doc_ids, &doc_names),
                };
                assert_eq!(left.contains(name), stays, "{name} {}", shown());
            }
            let now = reads(&merged);
            for ((own, col), read) in wanted {
                // What it read below the last row has no name to follow it by.
                let Some(Some(read)) = read else { continue };
                if left.contains(&own) {
                    let now = now.get(&(own.clone(), col)).cloned().flatten().flatten();
                    // Taken out at the end, a row is only blank there. Never is it another one.
                    let read = left.contains(&read).then_some(read);
                    assert_eq!(now, read, "{own} {col} {}", shown());
                }
            }
        }
    }

    #[test]
    fn a_suggestion_changed_on_disk_gets_the_numbers_after_a_row_put_in_there() {
        let part = |changes: &str| {
            format!(r#"{{"frame":{{"plan":{{"rows":"r1..r3"}}}},"changes":[{changes}]}}"#)
        };
        let mut base = Wire::default();
        base.set(BOOK, "sheets", r#"[{"id":"plan"}]"#.into());
        base.set(SHEETS, "plan/name", "Plan".into());
        base.set(SHEETS, "plan/rows", "r1..r3".into());
        base.set(&cells_map("plan"), "r3/c1", r#"{"v":1}"#.into());
        base.set(PARTS, "suggestions/s-1.json", part("1,2"));
        base.set(PARTS, "suggestions/s-2.json", part("1,2"));
        let mut disk = base.clone();
        disk.set(SHEETS, "plan/rows", "r4 r1..r3".into());
        disk.set(PARTS, "suggestions/s-1.json", part("1"));
        // Typed below the last row at the same time.
        let mut doc = base.clone();
        doc.set(SHEETS, "plan/rows", "r1..r4".into());
        doc.set(&cells_map("plan"), "r4/c1", r#"{"v":2}"#.into());
        let mut merged = doc.clone();
        merged.apply(&merge(&base, &doc, &disk));
        let read = |id: u32| -> Value {
            serde_json::from_str(merged.get(PARTS, &format!("suggestions/s-{id}.json")).unwrap())
                .unwrap()
        };
        assert_ne!(read(2)["frame"]["plan"]["rows"], "r1..r3");
        assert_eq!(read(1)["frame"], read(2)["frame"]);
        assert_eq!(read(1)["changes"], serde_json::json!([1]));
    }

    #[test]
    fn a_suggestion_keeps_its_addresses_with_its_frame() {
        let base = r#"{"reason":"a","frame":{"plan":1},"changes":[1]}"#;
        let doc = r#"{"reason":"b","frame":{"plan":1},"changes":[]}"#;
        let disk = r#"{"reason":"a","frame":{"plan":2},"changes":[1]}"#;
        let sides = [base, doc, disk].map(|text| serde_json::from_str(text).ok());
        let both = merge_part("suggestions/s-1.json", sides, Wins::Disk).unwrap();
        assert_eq!(both.to_string(), r#"{"reason":"b","frame":{"plan":2},"changes":[1]}"#);
    }

    #[test]
    fn every_cut_counts_when_the_files_changed_as_well() {
        let book = |moves: Option<u64>| {
            let mut wire = Wire::default();
            if let Some(moves) = moves {
                wire.set(BOOK, MOVES, moves.to_string());
            }
            wire
        };
        let page = |own: Option<u64>, mark: &str, number: u64| {
            let mut wire = book(own);
            wire.set(MOVES, mark, number.to_string());
            wire
        };
        let after = |base: &Wire, doc: &Wire, disk: &Wire| {
            let mut out = doc.clone();
            out.apply(&merge(base, doc, disk));
            assert_eq!(out.files().book[MOVES], json!(out.moves()));
            out.moves()
        };
        // The folder goes back to before the first cut while the page has made a second one.
        let doc = page(None, "p", 50);
        assert!(![0, 7, 50].contains(&after(&book(Some(7)), &doc, &book(None))));
        // Someone else's cut arrives with the files, beside one that is not saved.
        let doc = page(Some(7), "p", 50);
        assert_eq!(after(&book(Some(7)), &doc, &book(Some(20))), 70);
        // Without any cut the field is not there, also when the document still counts a page's.
        let (mut doc, saved) = (page(None, "p", 50), book(Some(50)));
        doc.apply(&merge(&saved, &doc, &book(None)));
        assert_eq!(doc.moves(), 0);
        assert!(!doc.files().book.contains_key(MOVES));
        // The files have what the document has already.
        let doc = page(Some(7), "p", 50);
        assert_eq!(after(&book(Some(7)), &doc, &book(Some(57))), 57);
        // A save does not count as a change.
        let saved = Wire::changes(&Wire::default(), &doc.files().wire());
        assert_eq!(saved[0].after.as_deref(), Some("57"));
        assert!(merge(&doc.files().wire(), &doc, &doc.files().wire()).is_empty());
    }
}
