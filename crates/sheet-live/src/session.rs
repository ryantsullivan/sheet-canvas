//! One open workbook as this process sees it: its content, its calculated values, and what changed
//! since when.
//!
//! The document is the shared truth. [`Session::sync`] takes in what others did to it, and
//! [`Session::edit`] makes a change of our own in one transaction, so it lands whole or not at all.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map as Json, Value, json};
use sheet_data::Query;
use sheet_kit::SheetKit;
use sheet_model::book::{Book, FileProblem};
use sheet_model::calc::{
    self, CalcBook, CalcEngine, CalcError, CalcName, CalcSheet, CalcTable, CellEdit, CellInput,
    CellRef, Lines, RangeRef,
};
use sheet_model::cells::{CellLine, Cells, Content, MAX_FILL, SheetCells};
use sheet_model::files::Author;
use sheet_model::formula::{Mention, mentions};
use sheet_model::link;
use sheet_model::numfmt::{NumberFormat, Shown, general_shorter};
use sheet_model::reference::name_formula;
use sheet_model::{CellPos, CellRange, CellStyle, CellValue, ErrorCode, MAX_ROWS};
use sheet_trace::{Filled, Graph};
use yrs::{Doc, ReadTxn, Transact, TransactionMut};

use crate::aside::Aside;
use crate::blocks::{self, Block, Read};
use crate::following::Following;
use crate::marks::{Measured, Probe, probes};
use crate::suggest::same_author;
use crate::target::{self, Target};
use crate::theirs::Theirs;
use crate::wire::{self, Axes, BOOK, Change, Entry, Files, PARTS, RESULTS, SHEETS, Wire, sheet_of};

/// How many changes are remembered. A version from before the oldest one has to be read again.
const REMEMBERED: usize = 20_000;
/// The most places that `news` names.
const MOST_NEWS: usize = 20;

/// How long a part counts as being built after Claude last worked on it.
const BUILDING: Duration = Duration::from_secs(600);
/// How long a request for a draft of the whole workbook waits for Claude to write, where nothing tells
/// whether it still stands.
const ASKED: Duration = Duration::from_secs(1800);

/// Something in the workbook that a change touched.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Range(String, CellRange),
    /// A whole sheet: its rows, columns, name or existence.
    Sheet(String),
    /// A defined name, in lowercase.
    Name(String),
    /// A field of `workbook.json`, or another file.
    Part(String),
}

/// Why an edit was refused. The message says what to do.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(pub String);

impl From<String> for Refused {
    fn from(message: String) -> Self {
        Self(message)
    }
}

/// A watched output, before and after an edit.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    /// As `workbook.json` lists it.
    pub name: String,
    pub before: CellValue,
    pub after: CellValue,
    pub shown_before: String,
    pub shown_after: String,
}

/// What an edit is compared with, also when the data files are read after it.
#[derive(Default)]
pub(crate) struct Since {
    /// The version that the edit made.
    pub version: String,
    pub errors: BTreeMap<(String, CellPos), ErrorCode>,
    pub watched: Vec<(String, Watched)>,
}

/// Which changes and which calculation a session is at.
pub(crate) type State = (u64, Instant);

pub struct Session {
    pub(crate) wire: Wire,
    following: Following,
    pub(crate) files: Files,
    /// Every cell of every sheet with its own content, fill runs spread out.
    cells: BTreeMap<String, Cells>,
    /// The sheets in order.
    order: Vec<String>,
    kit: SheetKit,
    calc: Box<dyn CalcEngine>,
    /// The formulas of the rules for how cells look.
    pub(crate) probes: Vec<Probe>,
    /// Where they are calculated, once a cell they are for is looked at.
    pub(crate) aside: RefCell<Option<Aside>>,
    /// What rules need to know about all the cells they are for, by sheet and place in its list.
    pub(crate) measured: RefCell<BTreeMap<(String, usize), Measured>>,
    pub(crate) timezone: Option<String>,
    /// Why nothing could be calculated, when nothing could.
    calc_problem: Option<String>,
    failed: BTreeMap<CellRef, String>,
    /// The cells that hold a value without a line of their own, by the place of their sheet: a
    /// formula elsewhere fills them.
    spilled: BTreeSet<CellRef>,
    /// How the workbook was before the last edit.
    pub(crate) last_edit: Since,
    /// The version of Claude's last suggestion, and the errors there were just before it.
    pub(crate) last_suggested: (String, BTreeMap<(String, CellPos), ErrorCode>),
    /// Marks versions as this session's, so one from before a restart is never taken for a new one.
    mark: String,
    revision: u64,
    /// How many entries of the document the last edit changed.
    pub(crate) wrote: usize,
    /// The changes that Claude made itself and can still take back, with everything that came between
    /// them. The first is always Claude's.
    made: VecDeque<Made>,
    /// What the last edit wrote, until it is signed.
    pub(crate) unsigned: Vec<Change>,
    /// When the values were last brought up to date.
    calculated: Instant,
    /// How often they were.
    calculations: u64,
    /// The oldest revision whose later changes are all still remembered.
    since: u64,
    /// Where the workbook changed, at which revision, and whether this session wrote it.
    log: VecDeque<(u64, Place, bool)>,
    /// The revision up to which `news` has told what others changed.
    told: Option<u64>,
    /// The same for what open suggestions held and hold no more, or hold now, by their author.
    held: VecDeque<(u64, Author, Place)>,
    /// What is written while someone keeps it here.
    pub(crate) recorded: Option<Vec<Change>>,
    formats: BTreeMap<String, NumberFormat>,
    /// The files as types, made when first asked for after a change.
    book: OnceCell<Book>,
    /// The linked sources and pivots on the sheets.
    blocks: Vec<Block>,
    answers: BTreeMap<String, Read>,
    /// The cells of `cells` that blocks fill, with the empty line each has of its own, if any.
    laid: BTreeMap<String, BTreeMap<CellPos, Option<CellLine>>>,
    /// The sheets, files and names that Claude is building here, and when it last did.
    building: BTreeMap<String, Instant>,
    /// The sheets that a person asked Claude to fill, and when, until it begins there or its draft is done.
    asked: BTreeMap<String, Instant>,
    /// When Claude first wrote something after that.
    answered: Option<Instant>,
    /// Whether the request was seen to stand, so it is known when it does no more.
    stands: bool,
    /// What others did on those sheets meanwhile, which stays as it is.
    pub(crate) theirs: Theirs,
    /// What the open suggestions ask of data files, as last worked out.
    pub(crate) suggested_questions: RefCell<Option<blocks::SuggestedAsks>>,
    /// What of `building` nobody relies on yet, as last worked out.
    pub(crate) still_new: RefCell<Option<Arc<crate::route::StillNew>>>,
}

/// One change to the document, kept so that Claude can go back past it.
pub(crate) struct Made {
    /// The version that Claude was given with it, for a change of its own that still stands.
    pub version: Option<String>,
    /// Whether it takes an earlier one back, so nothing builds on it.
    pub undoes: bool,
    pub changes: Vec<Change>,
}

/// How many changes are kept for Claude to take back, and how many entries of the document in all.
const MOST_MADE: usize = 400;
const MOST_KEPT: usize = 300_000;

/// A workbook being changed. Sheets and files are copied when they are first touched.
pub struct Draft<'a> {
    session: &'a Session,
    pub book: Json<String, Value>,
    pub(crate) sheets: BTreeMap<String, Option<SheetCells>>,
    pub(crate) parts: BTreeMap<String, Option<Value>>,
    /// Cells went elsewhere or a column got another name, which the formulas of the workbook follow
    /// and those of open suggestions do not.
    pub(crate) moved: bool,
    /// Whether a formula gives something else now, where the change knows that. Without it, each formula
    /// is compared with the one that stood in its cell.
    pub(crate) formulas: Option<bool>,
}

impl<'a> Draft<'a> {
    pub(crate) fn new(session: &'a Session) -> Self {
        let book = session.files.book.clone();
        Self {
            session,
            book,
            sheets: BTreeMap::new(),
            parts: BTreeMap::new(),
            moved: false,
            formulas: None,
        }
    }

    pub fn session(&self) -> &'a Session {
        self.session
    }

    pub fn sheet(&mut self, id: &str) -> Option<&mut SheetCells> {
        let copy = || self.session.files.sheets.get(id).cloned();
        self.sheets.entry(id.to_string()).or_insert_with(copy).as_mut()
    }

    /// Adds a sheet after the others and gives its id.
    pub fn add_sheet(&mut self, name: &str) -> Result<String, Refused> {
        self.add_sheet_beside(name, |_| false)
    }

    /// The same, with an id that is not among some more that are taken.
    pub fn add_sheet_beside(
        &mut self,
        name: &str,
        is_taken: impl Fn(&str) -> bool,
    ) -> Result<String, Refused> {
        target::check_sheet_name(name)?;
        let all = self.session.files.sheets.iter().map(|(id, s)| (id, Some(s)));
        let all: BTreeMap<_, _> =
            all.chain(self.sheets.iter().map(|(id, s)| (id, s.as_ref()))).collect();
        let lower = name.to_lowercase();
        // A sheet without a name of its own goes by its id.
        let taken = |(id, sheet): (&&String, &Option<&SheetCells>)| {
            sheet.is_some_and(|s| {
                if s.name.is_empty() { **id == lower } else { s.name.to_lowercase() == lower }
            })
        };
        if all.iter().any(taken) {
            return Err(Refused(format!("There is already a sheet named `{name}`.")));
        }
        let id = target::new_id(name, |id| all.contains_key(&id.to_string()) || is_taken(id));
        self.sheets.insert(id.clone(), Some(SheetCells::new(name)));
        let mut list = match self.book.get("sheets") {
            Some(Value::Array(list)) => list.clone(),
            _ => Vec::new(),
        };
        list.push(serde_json::json!({ "id": id }));
        self.book.insert("sheets".into(), Value::Array(list));
        Ok(id)
    }

    /// Puts other cells in the place of a sheet's.
    pub fn set_sheet(&mut self, id: &str, cells: SheetCells) {
        self.sheets.insert(id.to_string(), Some(cells));
    }

    /// A JSON file of the folder, made with only its version when it is not there.
    pub fn part(&mut self, path: &str) -> &mut Json<String, Value> {
        let copy = || self.session.files.parts.get(path).cloned();
        let part = self.parts.entry(path.to_string()).or_insert_with(copy);
        let part = part.get_or_insert(Value::Null);
        if !part.is_object() {
            *part = serde_json::json!({ "version": 1 });
        }
        part.as_object_mut().expect("it was just made an object")
    }

    /// Takes a JSON file out of the folder.
    pub fn drop_part(&mut self, path: &str) {
        self.parts.insert(path.to_string(), None);
    }

    /// Refuses more filled cells on a sheet than can be calculated.
    pub(crate) fn check_size(&self) -> Result<(), Refused> {
        for (id, sheet) in &self.sheets {
            let filled = sheet.as_ref().map_or(0, SheetCells::filled);
            if filled > MAX_FILL
                && self.session.files.sheets.get(id).is_none_or(|s| s.filled() < filled)
            {
                return Err(Refused(format!(
                    "Nothing was written: the filled cells of one sheet can be {MAX_FILL} at most. \
                     Fill or style only the rows and columns that are used."
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn changes(mut self) -> Vec<Change> {
        // Compared as this version reads them, so an entry is written only when the change touched it:
        // cells whose row is gone, and shapes that only a newer version knows, stay as they are.
        let files = &self.session.files;
        let mut sheets = BTreeMap::new();
        let mut after = BTreeMap::new();
        for (id, new) in &mut self.sheets {
            let old = files.sheets.get(id);
            if let (Some(old), Some(new)) = (old, new.as_mut()) {
                sheets.insert(id.clone(), only_different(old, new));
            } else if let Some(old) = old {
                sheets.insert(id.clone(), old.clone());
            }
            if let Some(new) = new.take() {
                after.insert(id.clone(), new);
            }
        }
        let parts =
            self.parts.keys().filter_map(|id| Some((id.clone(), files.parts.get(id)?.clone())));
        let before = Files { book: files.book.clone(), sheets, parts: parts.collect() };
        let mut before = before.wire();
        // What is left of a sheet that is gone would show up in a new one with the same id.
        for id in self.sheets.keys().filter(|id| !files.sheets.contains_key(*id)) {
            let left = self.session.wire.0.get(&wire::cells_map(id)).into_iter().flatten();
            for (key, text) in left {
                before.set(&wire::cells_map(id), key, text.clone());
            }
            for what in ["rows", "cols"].map(|what| format!("{id}/{what}")) {
                if let Some(text) = self.session.wire.get(SHEETS, &what) {
                    before.set(SHEETS, &what, text.clone());
                }
            }
        }
        let after = Files {
            book: self.book,
            sheets: after,
            parts: self.parts.into_iter().filter_map(|(k, v)| Some((k, v?))).collect(),
        };
        let mut changes = Wire::changes(&before, &after.wire());
        changes.extend(self.moved.then(|| self.session.new_moves()));
        changes
    }
}

/// Leaves only the cells that differ in the new cells of a sheet, and gives the old ones without the
/// others, so that a small change to a large sheet is quick to write down.
fn only_different(old: &SheetCells, new: &mut SheetCells) -> SheetCells {
    if old.rows != new.rows || old.cols != new.cols || old.notes != new.notes {
        return old.clone();
    }
    let (mut was, mut is) = (Cells::new(), Cells::new());
    for (pos, before, after) in old.cells.differences(&new.cells) {
        was.extend(before.map(|line| (*pos, line.clone())));
        is.extend(after.map(|line| (*pos, line.clone())));
    }
    new.cells = is;
    let mut out = SheetCells::new(old.name.clone());
    (out.rows, out.cols) = (old.rows.clone(), old.cols.clone());
    (out.cells, out.notes) = (was, old.notes.clone());
    out
}

/// What stands under a change that Claude made itself.
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Signature {
    /// The session that Claude made it in, and how many it had signed by then.
    by: String,
    n: u64,
    /// How many entries it changed. An update can bring more than that, when others changed something
    /// at the same time.
    pub changes: usize,
}

impl Signature {
    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// Whether nothing was signed between the two.
    pub fn follows(&self, last: Option<&Self>) -> bool {
        self.n == last.filter(|last| last.by == self.by).map_or(1, |last| last.n + 1)
    }
}

impl Session {
    /// A session with nothing in it yet; [`sync`](Self::sync) fills it.
    pub fn new(mark: impl Into<String>, kit: SheetKit, calc: Box<dyn CalcEngine>) -> Self {
        Self {
            wire: Wire::default(),
            following: Following::default(),
            files: Files::default(),
            cells: BTreeMap::new(),
            order: Vec::new(),
            kit,
            calc,
            probes: Vec::new(),
            aside: RefCell::default(),
            measured: RefCell::default(),
            timezone: None,
            calc_problem: None,
            failed: BTreeMap::new(),
            spilled: BTreeSet::new(),
            last_edit: Since::default(),
            last_suggested: Default::default(),
            mark: mark.into(),
            revision: 0,
            wrote: 0,
            made: VecDeque::new(),
            unsigned: Vec::new(),
            calculated: Instant::now(),
            calculations: 0,
            since: 0,
            told: None,
            log: VecDeque::new(),
            held: VecDeque::new(),
            recorded: None,
            formats: BTreeMap::new(),
            book: OnceCell::new(),
            blocks: Vec::new(),
            answers: BTreeMap::new(),
            laid: BTreeMap::new(),
            building: BTreeMap::new(),
            asked: BTreeMap::new(),
            answered: None,
            stands: false,
            theirs: Theirs::default(),
            suggested_questions: RefCell::default(),
            still_new: RefCell::default(),
        }
    }

    /// The linked sources and pivots that are on a sheet, with what they show.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Whether the answer under this key is the one to a query.
    pub(crate) fn has_answer(&self, key: &str, query: &Query) -> bool {
        self.answers.get(key).is_some_and(|read| read.0.asked == *query)
    }

    /// The answer to what a block asks of a data file: its own, or the one for a block that is only
    /// suggested so far.
    pub(crate) fn answer(&self, block: &str, query: &Query) -> Option<&Read> {
        let from = format!("{block}{}", blocks::SUGGESTED);
        let rest = self.answers.range(from.clone()..).take_while(|(key, _)| key.starts_with(&from));
        let all = self.answers.get(block).into_iter().chain(rest.map(|(_, read)| read));
        all.into_iter().find(|read| read.0.asked == *query)
    }

    /// The first cell of a range that holds something of its own.
    pub(crate) fn typed_in(&self, sheet: &str, range: CellRange) -> Option<CellPos> {
        self.typed(sheet, range).next()
    }

    /// The cells of a range that hold something of their own, in reading order.
    pub(crate) fn typed(&self, sheet: &str, range: CellRange) -> impl Iterator<Item = CellPos> {
        let laid = self.laid.get(sheet);
        let own = self.cells(sheet).range(range.start..=range.end).filter(move |(pos, line)| {
            range.contains(**pos)
                && line.content != Content::Blank
                && laid.is_none_or(|laid| !laid.contains_key(pos))
        });
        own.map(|(pos, _)| *pos)
    }

    /// The cells of a sheet without what linked sources and pivots show there.
    pub(crate) fn own_cells(&self, sheet: &str) -> Cow<'_, Cells> {
        let mut cells = Cow::Borrowed(self.cells(sheet));
        for (pos, under) in self.laid.get(sheet).into_iter().flatten() {
            match under {
                Some(line) => cells.to_mut().insert(*pos, line.clone()),
                None => cells.to_mut().remove(pos),
            };
        }
        cells
    }

    /// Takes the cells of blocks off a sheet, so that only its own are left.
    fn lift(&mut self, sheet: &str) {
        let Some(laid) = self.laid.remove(sheet) else { return };
        let Some(cells) = self.cells.get_mut(sheet) else { return };
        for (pos, under) in laid {
            match under {
                Some(line) => cells.insert(pos, line),
                None => cells.remove(&pos),
            };
        }
    }

    /// Puts the cells of blocks on a sheet, where it has none of its own.
    fn cover(&mut self, sheet: &str) {
        let Some(cells) = self.cells.get_mut(sheet) else { return };
        let mut laid = BTreeMap::new();
        for block in self.blocks.iter().filter(|block| block.at.sheet == sheet) {
            for (pos, line) in block.cells.iter() {
                let own = cells.get(pos);
                if own.is_some_and(|own| own.content != Content::Blank) {
                    continue;
                }
                let mut line = line.clone();
                if let Some(own) = own {
                    line.role = own.role.or(line.role);
                    line.format = own.format.clone().or(line.format);
                    line.style = own.style.clone();
                    line.link = own.link.clone();
                }
                laid.insert(*pos, cells.insert(*pos, line));
            }
        }
        if !laid.is_empty() {
            self.laid.insert(sheet.to_string(), laid);
        }
    }

    /// Brings linked sources and pivots up to date with the values, and the values with them.
    fn lay(&mut self) {
        blocks::settle(self, |session, next| {
            let sheets: BTreeSet<String> = session
                .blocks
                .iter()
                .chain(&next)
                .filter(|block| !(session.blocks.contains(block) && next.contains(block)))
                .map(|block| block.at.sheet.clone())
                .collect();
            let around = |blocks: &[Block]| -> Vec<_> {
                blocks.iter().map(|b| (b.at.sheet.clone(), b.table(), b.unknown.clone())).collect()
            };
            let reload = around(&session.blocks) != around(&next) || session.calc_problem.is_some();
            let filled = |session: &Session, sheet: &str| -> BTreeMap<CellPos, CellInput> {
                let laid = session.laid.get(sheet).into_iter().flat_map(BTreeMap::keys);
                laid.map(|pos| (*pos, session.cells[sheet][pos].content.input())).collect()
            };
            let was: Vec<_> = sheets.iter().map(|sheet| filled(session, sheet)).collect();
            sheets.iter().for_each(|sheet| session.lift(sheet));
            session.blocks = next;
            sheets.iter().for_each(|sheet| session.cover(sheet));
            session.book.take();
            if reload {
                return session.calculate(None);
            }
            let mut edits = Vec::new();
            for (sheet, was) in sheets.iter().zip(was) {
                let Some(index) = session.index(sheet) else { continue };
                let now = filled(session, sheet);
                let gone = was.keys().filter(|pos| !now.contains_key(*pos));
                let gone = gone.map(|pos| (*pos, Content::Blank.input()));
                let new = now.iter().filter(|(pos, input)| was.get(*pos) != Some(*input));
                let new = new.map(|(pos, input)| (*pos, input.clone()));
                edits.extend(
                    gone.chain(new).map(|(cell, input)| CellEdit {
                        at: CellRef { sheet: index, cell },
                        input,
                    }),
                );
            }
            session.calculate(Some(edits));
        });
    }

    /// The tables that formulas can use: those of the workbook, linked sources that are shown whole,
    /// and pivots.
    pub fn named_tables(&self) -> Vec<Table> {
        let own = self.tables().into_iter().map(|(_, table)| table);
        own.chain(self.blocks.iter().filter_map(Block::table)).collect()
    }

    /// Another workbook, calculated as this one is. None when that fails.
    pub(crate) fn calculated(&self, book: &Book) -> Option<Box<dyn CalcEngine>> {
        let mut calc = self.calc.shadow().ok()?;
        let mut input = book.calc();
        input.timezone.clone_from(&self.timezone);
        input.drop_misfits();
        calc.load(&input).ok()?;
        calc.recalculate().ok()?;
        Some(calc)
    }

    /// The workbook from its files without their cells, and what in them does not read.
    fn read_book(&self) -> Result<(Book, Vec<FileProblem>), FileProblem> {
        // Their names alone, which references are looked up by.
        let sheets = self.files.sheets.iter().map(|(id, sheet)| {
            (format!("sheets/{id}.cells"), SheetCells::new(&*sheet.name).write(None))
        });
        let parts = self.files.parts.iter().map(|(path, value)| (path.clone(), value.to_string()));
        let book =
            ("workbook.json".to_string(), Value::Object(self.files.book.clone()).to_string());
        Book::read(&sheets.chain(parts).chain([book]).collect())
    }

    /// What [`Self::book`] lacks because it does not read.
    pub(crate) fn unread(&self) -> Vec<FileProblem> {
        match self.read_book() {
            Ok((_, problems)) => problems,
            Err(problem) => vec![problem],
        }
    }

    /// The workbook with a type for every file, for work that reads all of it, such as an audit. It
    /// is kept until the next change.
    pub fn book(&self) -> &Book {
        self.book.get_or_init(|| {
            let mut book = match self.read_book() {
                Ok((book, _)) => book,
                Err(_) => {
                    // The cells still count when the fields around them do not read.
                    let name = self.files.book.get("name").and_then(Value::as_str);
                    let mut book = Book::new(name.unwrap_or_default());
                    for id in &self.order {
                        book.add_sheet(id, "");
                    }
                    book
                }
            };
            for (id, sheet) in &mut book.sheets {
                sheet.cells = self.files.sheets[id].clone();
                // A run that starts under a result keeps its look beside it.
                for block in self.blocks.iter().filter(|block| block.at.sheet == *id) {
                    sheet.cells.open_up(block.at.range);
                }
                // What a linked source or a pivot shows counts as typed there, in work that reads the
                // workbook. It is never saved from here.
                for pos in self.laid.get(id).into_iter().flat_map(BTreeMap::keys) {
                    sheet.cells.cells.insert(*pos, self.cells[id][pos].clone());
                }
            }
            book
        })
    }

    /// A copy to try changes on. Nothing done to it reaches this workbook or its document.
    pub fn shadow(&self) -> Result<Self, Refused> {
        let calc = self.calc.shadow().map_err(|e| Refused(e.to_string()))?;
        Ok(Self {
            wire: self.wire.clone(),
            following: Following::default(),
            files: self.files.clone(),
            cells: self.cells.clone(),
            order: self.order.clone(),
            kit: self.kit.clone(),
            calc,
            probes: self.probes.clone(),
            aside: RefCell::default(),
            measured: RefCell::default(),
            timezone: self.timezone.clone(),
            calc_problem: self.calc_problem.clone(),
            failed: self.failed.clone(),
            spilled: self.spilled.clone(),
            mark: self.mark.clone(),
            revision: self.revision,
            wrote: 0,
            made: VecDeque::new(),
            unsigned: Vec::new(),
            calculated: self.calculated,
            calculations: self.calculations,
            since: self.revision,
            told: self.told,
            log: VecDeque::new(),
            held: VecDeque::new(),
            recorded: None,
            formats: self.formats.clone(),
            last_edit: Since::default(),
            last_suggested: Default::default(),
            blocks: self.blocks.clone(),
            answers: self.answers.clone(),
            laid: self.laid.clone(),
            book: OnceCell::new(),
            building: BTreeMap::new(),
            asked: BTreeMap::new(),
            answered: None,
            stands: false,
            theirs: Theirs::default(),
            suggested_questions: RefCell::default(),
            still_new: RefCell::default(),
        })
    }

    /// Whether a pivot can show something else when these cells do. The calculation alone then does not
    /// give the values, since pivots are worked out between its rounds.
    pub fn reaches_pivots(&self, cells: &[CellRef]) -> bool {
        let reads: Vec<_> = self.blocks.iter().flat_map(|b| blocks::reads(self, b)).collect();
        if reads.is_empty() {
            return false;
        }
        self.reached(cells.to_vec()).iter().any(|at| {
            reads.iter().any(|read| read.sheet == at.sheet && read.range.contains(at.cell))
        })
    }

    /// The calculation alone, on a copy, to try many values on. Refused when nothing could be
    /// calculated. Pivots stay as they are: see [`Session::reaches_pivots`].
    pub fn calculation(&self) -> Result<Box<dyn CalcEngine>, Refused> {
        if let Some(problem) = &self.calc_problem {
            return Err(Refused(format!("The workbook cannot be calculated: {problem}")));
        }
        self.calc.shadow().map_err(|e| Refused(e.to_string()))
    }

    /// Makes changes that the workbook itself does not have, on a copy of it. Its version stays that of
    /// the workbook, which is what a write is checked against.
    pub(crate) fn try_out(&mut self, changes: &[Change]) {
        let revision = self.revision;
        self.take(changes, true);
        self.revision = revision;
        self.log.clear();
        self.held.clear();
    }

    /// The value of a cell by its place in [`order`](Self::order), as of the last calculation.
    pub fn value_at(&self, at: CellRef) -> CellValue {
        self.order.get(at.sheet as usize).map_or(CellValue::Blank, |id| self.value(id, at.cell))
    }

    /// The ranges that a cell's formula reads, in the order it names them.
    pub(crate) fn reads(&self, at: CellRef) -> Vec<RangeRef> {
        self.calc.precedents(at).unwrap_or_default()
    }

    /// Names the process that has this session, which every version starts with.
    pub(crate) fn call(&mut self, mark: &str) {
        self.mark = mark.to_string();
    }

    /// This process's number in `moves`, changed to one that was never there before.
    pub(crate) fn new_moves(&self) -> Change {
        let mut hash = DefaultHasher::new();
        (self.version(), self.moves()).hash(&mut hash);
        Change {
            map: wire::MOVES.into(),
            key: self.mark.clone(),
            before: self.wire.get(wire::MOVES, &self.mark).cloned(),
            after: Some((hash.finish() >> 11).max(1).to_string()),
        }
    }

    /// `moves` in `workbook.json`: another number after every cut and paste.
    pub(crate) fn moves(&self) -> u64 {
        self.files.book.get("moves").and_then(Value::as_u64).unwrap_or(0)
    }

    pub fn files(&self) -> &Files {
        &self.files
    }

    pub fn kit(&self) -> &SheetKit {
        &self.kit
    }

    pub fn set_kit(&mut self, kit: SheetKit) {
        self.kit = kit;
        self.read_formats();
    }

    /// The IANA name of the person's time zone, for `TODAY` and `NOW`. Set it before the first
    /// [`sync`](Self::sync), which calculates; a later change calculates again.
    pub fn set_timezone(&mut self, timezone: Option<String>) {
        if self.timezone != timezone {
            self.timezone = timezone;
            if !self.order.is_empty() {
                self.calculate(None);
                self.lay();
            }
        }
    }

    /// A calculation of the same kind without a workbook.
    pub(crate) fn new_calc(&self) -> Box<dyn CalcEngine> {
        self.calc.another()
    }

    /// The ids of the sheets, in order.
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// Every cell of a sheet, fill runs spread out.
    pub fn cells(&self, sheet: &str) -> &Cells {
        static NONE: Cells = Cells::new();
        self.cells.get(sheet).unwrap_or(&NONE)
    }

    /// The cells of a range that hold something, in reading order: those with a line of their own, and
    /// blank lines for those that a formula elsewhere fills.
    pub fn held(&self, sheet: &str, range: CellRange) -> BTreeMap<CellPos, Cow<'_, CellLine>> {
        let own = self.cells(sheet).range(range.start..=range.end);
        let own = own.map(|(pos, line)| (*pos, Cow::Borrowed(line)));
        let mut out: BTreeMap<_, _> = own.filter(|(pos, _)| range.contains(*pos)).collect();
        for pos in self.spills(sheet, range) {
            out.entry(pos).or_insert_with(|| Cow::Owned(CellLine::new(Content::Blank)));
        }
        out
    }

    /// The cells of a range that a formula elsewhere fills.
    pub(crate) fn spills(&self, sheet: &str, range: CellRange) -> impl Iterator<Item = CellPos> {
        let at = |cell| CellRef { sheet: self.index(sheet).unwrap_or(u32::MAX), cell };
        let spilled = self.spilled.range(at(range.start)..=at(range.end));
        spilled.map(|at| at.cell).filter(move |pos| range.contains(*pos))
    }

    /// The smallest range from `A1` that holds everything a sheet shows.
    pub fn used(&self, sheet: &str) -> Option<CellRange> {
        let whole = CellRange::new(
            CellPos::new(1, 1),
            CellPos::new(sheet_model::MAX_ROWS, sheet_model::MAX_COLS),
        );
        let own = self.files.sheets.get(sheet)?.used();
        let spills = self.spills(sheet, whole).map(CellRange::cell);
        let blocks = self.blocks.iter().filter(|block| block.at.sheet == sheet);
        let blocks = blocks.map(|block| block.at.range);
        own.into_iter().chain(spills).chain(blocks).reduce(|a, b| CellRange {
            start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
            end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
        })
    }

    /// Why nothing could be calculated, when nothing could.
    pub fn calc_problem(&self) -> Option<&str> {
        self.calc_problem.as_deref()
    }

    /// The cells that could not be calculated, and why.
    pub fn failed(&self) -> &BTreeMap<CellRef, String> {
        &self.failed
    }

    /// The workbook's version, to send back with a write.
    pub fn version(&self) -> String {
        format!("{}-{}", self.mark, self.revision)
    }

    /// The version of what shows: the content's, and which calculation the values are from, as those can
    /// change with the clock alone.
    pub fn moment(&self) -> String {
        format!("{}.{}", self.version(), self.calculations)
    }

    /// Refuses a write based on a version when what it touches has changed since.
    pub fn check(&self, version: &str, touched: &[Place]) -> Result<(), Refused> {
        self.check_for(version, touched, None, &[])
    }

    /// The same for an author who read the workbook with their own suggestions on it, so that a
    /// change to those counts as well. `open` has the places of each change they still suggest, and
    /// whether it can no longer be taken: somebody's edit of one cell takes all of such a change away.
    pub(crate) fn check_for(
        &self,
        version: &str,
        touched: &[Place],
        author: Option<&Author>,
        open: &[(Vec<Place>, bool)],
    ) -> Result<(), Refused> {
        let revision = version
            .strip_prefix(&self.mark)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|n| (self.since..=self.revision).contains(n))
            .ok_or_else(|| {
                Refused(format!(
                    "`{version}` is not a version of this workbook that can still be checked. Read the \
                     cells again and use the version that comes with them."
                ))
            })?;
        let later = self.log.iter().filter(|(at, ..)| *at > revision).map(|(_, place, _)| place);
        let held = self.held.iter().filter(|(at, by, _)| {
            *at > revision && author.is_some_and(|author| same_author(by, author))
        });
        let edits: Vec<&Place> = later.collect();
        let gone = open.iter().filter(|(places, stale)| {
            edits.iter().any(|edit| match edit {
                Place::Range(..) => places.iter().any(|place| meets(edit, place)),
                Place::Part(part) if part.starts_with("suggestions/") => false,
                Place::Part(part) if part.starts_with("comments/") => false,
                _ => *stale,
            })
        });
        let gone = gone.flat_map(|(places, _)| places);
        let later = edits.iter().copied().chain(held.map(|(_, _, place)| place)).chain(gone);
        let mut hit: Vec<String> = Vec::new();
        // A formula written for the cells as they were would read others now.
        if edits.contains(&&Place::Part("moves".into())) {
            hit.push("cells that were cut and pasted, or the name of a table column".into());
        }
        for place in later {
            for touch in touched.iter().filter(|touch| meets(place, touch)) {
                let what = match (place, touch) {
                    (Place::Range(id, a), Place::Range(_, b)) => {
                        let shared = overlap(*a, *b).unwrap_or(*a);
                        self.address(id, shared)
                    }
                    (Place::Sheet(id), _) => {
                        format!("the rows, columns or name of {}", self.sheet_name(id))
                    }
                    (Place::Name(name), _) => format!("the name {name}"),
                    (_, Place::Range(id, range)) => self.address(id, *range),
                    (Place::Range(id, range), _) => self.address(id, *range),
                    (Place::Part(part), _) => part.clone(),
                };
                if !hit.contains(&what) {
                    hit.push(what);
                }
            }
        }
        if hit.is_empty() {
            return Ok(());
        }
        let more =
            if hit.len() > 5 { format!(" and {} more", hit.len() - 5) } else { String::new() };
        hit.truncate(5);
        Err(Refused(format!(
            "Nothing was written, because this changed after you read it: {}{more}. Read it again, then \
             write with the new version.",
            hit.join(", ")
        )))
    }

    /// What others changed since this was last asked, for people: addresses, sheets, names and files.
    /// The first time that is nothing, as what is there already is not news.
    pub fn news(&mut self) -> Vec<String> {
        if self.revision == 0 {
            // Nothing has been read yet.
            return Vec::new();
        }
        let told = self.told.replace(self.revision).unwrap_or(self.revision);
        let mut news: Vec<String> = Vec::new();
        for (_, place, _) in self.log.iter().filter(|(at, _, own)| *at > told && !own) {
            let what = match place {
                Place::Range(id, range) => self.address(id, *range),
                Place::Sheet(id) => {
                    format!(
                        "any cell of {}, whose rows, columns or name changed",
                        self.sheet_name(id)
                    )
                }
                Place::Name(name) => format!("the name {name}"),
                // Sizes, formatting and what is only suggested change no number.
                Place::Part(part)
                    if part.starts_with("sheets/")
                        || part.starts_with("suggestions/")
                        || part == "styles.json"
                        || part == "moves" =>
                {
                    continue;
                }
                Place::Part(part) => part.clone(),
            };
            if !news.contains(&what) {
                news.push(what);
            }
        }
        if news.len() > MOST_NEWS {
            let more = news.len() - MOST_NEWS;
            news.truncate(MOST_NEWS);
            news.push(format!("and {more} more"));
        }
        news
    }

    /// Takes in what changed in the document. True when anything did.
    pub fn sync(&mut self, doc: &Doc) -> bool {
        !self.pull(doc).is_empty()
    }

    /// The same, and gives what changed.
    pub(crate) fn pull(&mut self, doc: &Doc) -> Vec<Change> {
        let changes = self.following.news(doc, &self.wire);
        self.take_in(&changes, &doc.transact());
        changes
    }

    /// The same at the start of a change to the document.
    pub fn sync_in(&mut self, txn: &mut TransactionMut) -> bool {
        let changes = self.following.news_in(txn, &self.wire);
        self.take_in(&changes, txn);
        !changes.is_empty()
    }

    fn take_in<T: ReadTxn>(&mut self, changes: &[Change], _txn: &T) {
        let before = self.cells_before(changes);
        self.take(changes, false);
        self.keep_theirs(changes, before);
        #[cfg(test)]
        assert_eq!(self.wire, Wire::read(_txn), "a change to the document was missed");
    }

    /// Whether Claude is still building a sheet, a file or a name, which goes by
    /// [`key_of`](crate::route::key_of).
    pub(crate) fn is_building(&self, key: &str) -> bool {
        self.asked.get(key).is_some_and(|at| self.stands || at.elapsed() < ASKED)
            || self.building.get(key).is_some_and(|last| last.elapsed() < BUILDING)
    }

    /// The same, however long Claude left it.
    pub(crate) fn has_built(&self, key: &str) -> bool {
        self.building.contains_key(key)
    }

    /// As if the person had asked for a draft too long ago.
    #[cfg(test)]
    pub(crate) fn forget_asking(&mut self) {
        let long_ago = Instant::now().checked_sub(ASKED).expect("the machine is up long enough");
        self.asked.values_mut().for_each(|at| *at = long_ago);
    }

    /// As if Claude had left these for longer than it builds.
    #[cfg(test)]
    pub(crate) fn leave_alone(&mut self, keys: &[&str]) {
        let long_ago = Instant::now().checked_sub(BUILDING).expect("the machine is up long enough");
        for key in keys {
            *self.building.get_mut(*key).unwrap() = long_ago;
        }
    }

    /// Changes with every change and every calculation.
    pub(crate) fn state(&self) -> State {
        (self.revision, self.calculated)
    }

    /// Counts the changes that this session took in.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Everything that is there before a change of Claude's, and the sheets that are new.
    pub(crate) fn building_from(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let all = self.files.sheets.keys().chain(self.files.parts.keys()).cloned().collect();
        let new = self.order.iter().filter(|id| crate::route::is_new_sheet(self, id));
        (all, new.cloned().collect())
    }

    /// Notes what Claude has just built: what was not there before, and the new parts it went on with.
    /// The change was only made at once when every part it touched was new, or the workbook takes any.
    pub(crate) fn built(
        &mut self,
        (there, new_sheets): (BTreeSet<String>, BTreeSet<String>),
        touched: &[(Place, bool)],
    ) {
        let now = Instant::now();
        if !self.asked.is_empty() {
            self.answered.get_or_insert(now);
        }
        let all = self.files.sheets.keys().chain(self.files.parts.keys());
        let made: Vec<String> = all.filter(|key| !there.contains(*key)).cloned().collect();
        let touched = touched.iter().filter(|(_, new)| *new);
        let touched = touched.filter_map(|(place, _)| crate::route::key_of(place));
        for key in made.into_iter().chain(touched) {
            // What others did on a sheet that was left for long is no part of a new beginning.
            if !self.is_building(&key) {
                self.theirs.forget(&key);
            }
            self.asked.remove(&key);
            // A sheet that begins with a chart or a dashboard is being built as well.
            let part = self.files.parts.get(&key);
            let under = part.and_then(|part| crate::route::sheet_under(self, &key, part));
            if let Some(id) = under.filter(|id| new_sheets.contains(id)) {
                self.asked.remove(&id);
                self.building.insert(id, now);
            }
            self.building.insert(key, now);
        }
    }

    /// Notes that Claude looks at the workbook to go on in it, so what is typed on an empty sheet before
    /// its first change does not end what it is about to build there.
    pub fn begin(&mut self) {
        let empty = self.order.iter().filter(|id| crate::route::is_empty(self, id));
        for id in empty.cloned().collect::<Vec<_>>() {
            if !self.is_building(&id) {
                self.theirs.forget(&id);
            }
            self.building.insert(id, Instant::now());
        }
    }

    /// The person asks Claude to write this workbook. It builds on every sheet there is, around what
    /// they have there by now and what they type until it is done.
    pub fn begin_asked(&mut self) {
        let now = Instant::now();
        (self.answered, self.stands) = (None, false);
        for id in self.order.clone() {
            if self.is_building(&id) || crate::route::is_empty(self, &id) {
                self.asked.insert(id, now);
                continue;
            }
            let axes = self.wire.axes(&id);
            let cells = self.cells.get(&id).into_iter().flatten();
            self.theirs.there(&id, cells.map(|(pos, line)| (axes.key(*pos), line)));
            if let Some(layout) = self.files.parts.get(&format!("sheets/{id}.json")) {
                self.theirs.layout(&id, &Value::Null, layout);
            }
            // The name that a new sheet gets by itself is nobody's.
            let number = self.sheet_name(&id).strip_prefix("Sheet").map(str::trim);
            if !number.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit())) {
                self.theirs.name(&id);
            }
            for (path, value) in &self.files.parts {
                let on = crate::route::sheet_under(self, path, value);
                if !path.starts_with("sheets/") && on.as_ref() == Some(&id) {
                    self.theirs.part(path, &id);
                }
            }
            self.asked.insert(id, now);
        }
    }

    /// Whether a person's request for a draft waits here.
    pub fn is_asked(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Tells whether that request still stands. Once it did, it is over as soon as it does not: the person
    /// took it back, or Claude's turn for it ended. Before that it may only not be sent yet.
    pub fn still_asked(&mut self, stands: bool) {
        if self.stands && !stands {
            self.asked.clear();
            self.answered = None;
            self.forget_theirs();
        }
        self.stands = stands;
    }

    /// Claude's turn ended this long ago. The sheets it left then that others did something on are not
    /// being built any more, so what it changes there from now on waits for the person. A draft that was asked
    /// for is done as well, if it began before that and nothing says that the request still stands.
    pub fn turn_ended(&mut self, ago: Duration) {
        if !self.stands && self.answered.is_some_and(|at| at.elapsed() >= ago) {
            self.asked.clear();
            self.answered = None;
        }
        let theirs = &self.theirs;
        self.building.retain(|key, last| last.elapsed() < ago || !theirs.has_sheet(key));
        self.forget_theirs();
    }

    fn forget_theirs(&mut self) {
        let stands = self.stands;
        self.asked.retain(|_, at| stands || at.elapsed() < ASKED);
        let building = &self.building;
        let asked = &self.asked;
        self.theirs.retain(|id| {
            asked.contains_key(id) || building.get(id).is_some_and(|last| last.elapsed() < BUILDING)
        });
    }

    /// What the cells of sheets that are being built show, for those that changes of somebody else reach.
    fn cells_before(&self, changes: &[Change]) -> BTreeMap<(String, String), Option<CellLine>> {
        let mut out = BTreeMap::new();
        let mut known: BTreeMap<&str, wire::Axes> = BTreeMap::new();
        for change in changes {
            let Some(id) = sheet_of(&change.map).filter(|id| self.is_building(id)) else {
                continue;
            };
            let axes = &*known.entry(id).or_insert_with(|| self.wire.axes(id));
            let cells = self.cells.get(id);
            let Some(pos) = axes.pos(&change.key) else {
                out.insert((id.to_string(), change.key.clone()), None);
                continue;
            };
            // A run that got longer or shorter reaches cells without an entry of their own.
            let end = [&change.before, &change.after].into_iter().flatten().filter_map(|text| {
                axes.pos(serde_json::from_str::<Value>(text).ok()?.get("to")?.as_str()?)
            });
            let end = end.fold(pos, |a, b| CellPos::new(a.row.max(b.row), a.col.max(b.col)));
            let run = CellRange::new(pos, end);
            for pos in run.cells().take(MAX_FILL as usize) {
                let line = cells.and_then(|cells| cells.get(&pos)).cloned();
                out.insert((id.to_string(), axes.key(pos)), line);
            }
        }
        out
    }

    /// What somebody else did on a sheet that Claude is building stays as it is, and the rest of the
    /// sheet is still Claude's to go on with. A name, a chart or another file that they changed is not.
    fn keep_theirs(
        &mut self,
        changes: &[Change],
        before: BTreeMap<(String, String), Option<CellLine>>,
    ) {
        if self.building.is_empty() && self.asked.is_empty() {
            return;
        }
        self.forget_theirs();
        let mut axes: BTreeMap<String, wire::Axes> = BTreeMap::new();
        for ((id, key), was) in before {
            let axes = axes.entry(id.clone()).or_insert_with(|| self.wire.axes(&id));
            let cells = self.cells.get(&id);
            let is = axes.pos(&key).and_then(|pos| cells?.get(&pos));
            self.theirs.cell(&id, &key, was.as_ref(), is);
        }
        for change in changes {
            match change.map.as_str() {
                SHEETS => {
                    let Some((id, what)) = change.key.split_once('/') else { continue };
                    if !self.files.sheets.contains_key(id) {
                        self.building.remove(id);
                        self.asked.remove(id);
                    } else if what == "name" && self.is_building(id) {
                        self.theirs.name(id);
                    }
                }
                BOOK if change.key == "names" => {
                    for name in changed_names(change) {
                        self.building.remove(&crate::route::name_key(&name));
                    }
                }
                wire::COMMENTS => {
                    let id = change.key.split('/').next().unwrap_or("");
                    let spots = self.talk(id).into_iter().flat_map(|talk| talk.spots);
                    for at in spots.filter_map(|spot| spot.at).collect::<Vec<_>>() {
                        if !self.is_building(&at.sheet) {
                            continue;
                        }
                        let axes = self.wire.axes(&at.sheet);
                        let cells = self.cells.get(&at.sheet).into_iter().flatten();
                        let said = cells.filter(|(pos, line)| {
                            at.range.contains(**pos) && line.content != Content::Blank
                        });
                        self.theirs.talked_of(&at.sheet, said.map(|(pos, _)| axes.key(*pos)));
                    }
                }
                PARTS => {
                    let [was, is] = [&change.before, &change.after].map(|text| {
                        let text = text.as_deref();
                        text.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
                    });
                    if let Some(id) = change.key.strip_prefix("sheets/") {
                        let id = id.trim_end_matches(".json");
                        if self.is_building(id) {
                            self.theirs.layout(id, &was, &is);
                        }
                        continue;
                    }
                    self.building.remove(&change.key);
                    let mut on = [&was, &is]
                        .into_iter()
                        .filter_map(|value| crate::route::sheet_under(self, &change.key, value));
                    if let Some(id) = on.find(|id| self.is_building(id)) {
                        self.theirs.part(&change.key, &id);
                    }
                }
                _ => {}
            }
        }
    }

    /// Makes a change in one step: takes in what others did, checks the version the change was based
    /// on, runs it on a copy, and writes only what is different. Gives back what the change returned
    /// and the watched outputs that moved.
    ///
    /// `touches` says, once the workbook is up to date, what the change is about to touch.
    pub fn edit<R>(
        &mut self,
        txn: &mut TransactionMut,
        version: &str,
        touches: impl FnOnce(&Self) -> Result<Vec<Place>, Refused>,
        change: impl FnOnce(&mut Draft) -> Result<R, Refused>,
    ) -> Result<(R, Vec<Moved>), Refused> {
        self.sync_in(txn);
        let touched = touches(self)?;
        self.check(version, &touched)?;
        let watched = self.watched_cells();
        let (out, changes) = self.change(txn, change)?;
        self.wrote = changes.iter().filter(|change| change.before != change.after).count();
        self.unsigned = changes;
        let moved = self.moved(&watched);
        self.last_edit = Since { version: self.version(), watched, errors: BTreeMap::new() };
        Ok((out, moved))
    }

    /// Makes a change in one step, on the workbook as this session last took it in, and gives back
    /// what changed in the document.
    pub fn change<R>(
        &mut self,
        txn: &mut TransactionMut,
        change: impl FnOnce(&mut Draft) -> Result<R, Refused>,
    ) -> Result<(R, Vec<Change>), Refused> {
        let mut draft = Draft::new(self);
        let out = change(&mut draft)?;
        draft.check_size()?;
        self.keep_results(&draft)?;
        let changes = draft.changes();
        self.write(txn, &changes);
        Ok((out, changes))
    }

    /// The same for a change that the person makes where there is no page with a workbook of its own.
    /// It is somebody else's for whoever this session is for, so they hear of it. `plan` says what to
    /// change, once the workbook is up to date.
    pub fn change_for_person<P>(
        &mut self,
        txn: &mut TransactionMut,
        plan: impl FnOnce(&Self) -> Result<P, Refused>,
        change: impl FnOnce(&mut Draft, P),
    ) -> Result<(), Refused> {
        self.sync_in(txn);
        let plan = plan(self)?;
        let mut draft = Draft::new(self);
        change(&mut draft, plan);
        draft.check_size()?;
        self.keep_results(&draft)?;
        let changes = draft.changes();
        wire::write(txn, &changes);
        self.sync_in(txn);
        Ok(())
    }

    pub(crate) fn not_over(&self, block: &Block) -> Refused {
        Refused(format!(
            "{} is the result of {}, which fills its cells itself. Change what it reads, or use other \
             cells.",
            self.address(&block.at.sheet, block.at.range),
            block.name
        ))
    }

    /// Whether some cells of a range are missing their values.
    pub(crate) fn is_unknown(&self, at: &Target) -> bool {
        let blocks = self.blocks.iter().filter(|block| block.at.sheet == at.sheet);
        let runs = self.files.sheets.get(&at.sheet).map(SheetCells::unused_runs);
        let runs: Vec<CellRange> = runs.into_iter().flat_map(|runs| runs.into_values()).collect();
        let mut all = blocks.flat_map(|block| &block.unknown).chain(&runs);
        all.any(|range| range.overlaps(&at.range))
    }

    /// What linked sources and pivots fill, for work that says where numbers come from.
    pub fn results(&self) -> Vec<Filled> {
        self.blocks.iter().filter_map(|block| self.result(block)).collect()
    }

    pub(crate) fn result(&self, block: &Block) -> Option<Filled> {
        let source = self.files.parts.get(&format!("{}.json", block.id))?.get("source")?;
        let (what, from) = match block.id.starts_with("data/") {
            true => ("linked source", source.get("path")?),
            false => ("pivot", source),
        };
        Some(Filled {
            range: RangeRef { sheet: self.index(&block.at.sheet)?, range: block.at.range },
            name: block.name.clone(),
            by: format!("{what} {}", block.name),
            reads: blocks::reads(self, block),
            problem: blocks::why_no_table(block),
            cut: block.cut_from.is_some(),
            from: from.as_str()?.to_string(),
            table: block.table().and_then(|table| self.calc_table(table)),
        })
    }

    /// Refuses a change that types over what a linked source or a pivot shows, which would only leave
    /// an error in its place.
    pub(crate) fn keep_results(&self, draft: &Draft) -> Result<(), Refused> {
        for (id, sheet) in &draft.sheets {
            let (Some(new), Some(old)) = (sheet, self.files.sheets.get(id)) else { continue };
            // When rows or columns move, the results move along.
            if new.rows != old.rows || new.cols != old.cols {
                continue;
            }
            let blocks = self.blocks.iter().filter(|block| {
                block.at.sheet == *id && !draft.parts.contains_key(&format!("{}.json", block.id))
            });
            let blocks: Vec<&Block> = blocks.collect();
            if blocks.is_empty() {
                continue;
            }
            // Only new lines count. The cells of a block have none of their own that hold anything.
            let changed = new.cells.iter().filter(|(pos, line)| {
                line.content != Content::Blank && old.cells.get(pos) != Some(line)
            });
            for (pos, line) in changed {
                let filled = line.fill.map_or(CellRange::cell(*pos), |fill| fill.range(*pos));
                let over = |block: &&&Block| {
                    let mut cells = block.cells.keys().filter(|pos| filled.contains(**pos));
                    let holds = |line: CellLine| line.content != Content::Blank;
                    block.at.range.overlaps(&filled)
                        && cells.any(|pos| new.at(*pos).is_some_and(holds))
                };
                if let Some(block) = blocks.iter().find(over) {
                    return Err(self.not_over(block));
                }
            }
        }
        Ok(())
    }

    /// Writes changes into the document and takes them in.
    pub(crate) fn write(&mut self, txn: &mut TransactionMut, changes: &[Change]) {
        wire::write(txn, changes);
        if let Some(recorded) = &mut self.recorded {
            recorded.extend_from_slice(changes);
        }
        self.take(changes, true);
    }

    /// Writes what is no part of the workbook, so that its version stays.
    pub(crate) fn write_aside(&mut self, txn: &mut TransactionMut, changes: &[Change]) {
        wire::write(txn, changes);
        self.wire.apply(changes);
    }

    /// Says in the document that what the last edit changed is Claude's, in the edit's own transaction.
    /// A page can then take it back.
    pub fn sign(&mut self, txn: &mut TransactionMut) {
        let (key, before) = (wire::SIGNED, self.wire.get(wire::CLAUDE, wire::SIGNED).cloned());
        let last = before.as_deref().and_then(Signature::read).filter(|last| last.by == self.mark);
        let n = last.map_or(1, |last| last.n + 1);
        let now = Signature { by: self.mark.clone(), n, changes: self.wrote };
        let after = Some(json!(now).to_string());
        let signed = [Change { map: wire::CLAUDE.into(), key: key.into(), before, after }];
        self.write_aside(txn, &signed);
        let changes = std::mem::take(&mut self.unsigned);
        // What was accepted is the person's to take back.
        if changes.is_empty() && self.wrote > 0 {
            return;
        }
        // One that changed nothing counts as well: its version is that of the change before it, which is
        // not what taking it back means.
        // It was kept as one of those that came after an earlier one.
        if !changes.is_empty() && self.made.back().is_some_and(|last| last.version.is_none()) {
            self.made.pop_back();
        }
        self.made.push_back(Made { version: Some(self.version()), undoes: false, changes });
        self.forget();
    }

    /// Drops what is too much to keep, and what no change of Claude's comes before.
    fn forget(&mut self) {
        let mut kept: usize = self.made.iter().map(|made| made.changes.len()).sum();
        while let Some(first) = self.made.front()
            && (first.version.is_none() || self.made.len() > MOST_MADE || kept > MOST_KEPT)
        {
            kept -= first.changes.len();
            self.made.pop_front();
        }
    }

    pub(crate) fn made(&mut self) -> &mut VecDeque<Made> {
        &mut self.made
    }

    /// The document's content, as this session last took it in.
    pub(crate) fn wire(&self) -> &Wire {
        &self.wire
    }

    /// The watched outputs that are not what they were.
    pub(crate) fn moved(&self, watched: &[(String, Watched)]) -> Vec<Moved> {
        self.moved_since(watched, |_, _, _| false)
    }

    /// The watched outputs that hold something else than they did.
    /// `skip` leaves cells of a sheet out, given where they were and where they are.
    pub(crate) fn moved_since(
        &self,
        watched: &[(String, Watched)],
        skip: impl Fn(&str, CellPos, CellPos) -> bool,
    ) -> Vec<Moved> {
        let after = self.watched_cells();
        let mut moved = Vec::new();
        let mut seen = HashSet::new();
        for (item, now) in &after {
            // An output that is only there before or after did not move.
            let Some((_, was)) = watched.iter().find(|(name, _)| name == item) else { continue };
            let single = now.at.range.start == now.at.range.end;
            let cells: BTreeSet<CellPos> = match single {
                true => BTreeSet::from([now.at.range.start]),
                false => was.cells.keys().chain(now.cells.keys()).copied().collect(),
            };
            for pos in cells.into_iter().filter(|pos| now.at.range.contains(*pos)) {
                // A single output is followed wherever its name points; a range cell by cell.
                let then = if single { was.at.range.start } else { pos };
                if skip(&now.at.sheet, then, pos) {
                    continue;
                }
                if !was.at.range.contains(then) || !seen.insert((now.at.sheet.clone(), pos)) {
                    continue;
                }
                let (before, shown_before) = was.cells.get(&then).cloned().unwrap_or_default();
                let (after, shown_after) = now.cells.get(&pos).cloned().unwrap_or_default();
                if after != before {
                    let cell = || self.address(&now.at.sheet, CellRange::cell(pos));
                    let name = if single { item.clone() } else { cell() };
                    moved.push(Moved { name, before, after, shown_before, shown_after });
                }
            }
        }
        moved
    }

    fn remember(&mut self, place: Place, own: bool) {
        // Typing in one cell again and again needs one entry, the latest.
        if let Some((at, last, by)) = self.log.back_mut()
            && *last == place
            && *by == own
        {
            *at = self.revision;
            return;
        }
        self.log.push_back((self.revision, place, own));
        if self.log.len() > REMEMBERED
            && let Some((at, ..)) = self.log.pop_front()
        {
            self.since = at.max(self.since);
        }
    }

    /// What was changed on this copy of a workbook since it was made. After very many changes that is whole
    /// sheets and not their cells.
    pub(crate) fn places_since(&self, of: &Session) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        let mut add = |place: Place| {
            if !out.contains(&place) {
                out.push(place);
            }
        };
        if self.since <= of.revision {
            let later = self.log.iter().filter(|(at, ..)| *at > of.revision);
            later.for_each(|(_, place, _)| add(place.clone()));
            return out;
        }
        let sheets = self.files.sheets.keys().chain(of.files.sheets.keys());
        sheets.for_each(|id| add(Place::Sheet(id.clone())));
        let parts = self.files.parts.keys().chain(of.files.parts.keys());
        parts.for_each(|path| add(Place::Part(path.clone())));
        let names = self.names().into_iter().chain(of.names());
        names.for_each(|name| add(Place::Name(name.name.to_lowercase())));
        out
    }

    pub(crate) fn take(&mut self, changes: &[Change], own: bool) {
        if changes.is_empty() {
            return;
        }
        let held = self.no_longer_held(changes);
        self.revision += 1;
        if !self.made.is_empty() {
            self.made.push_back(Made { version: None, undoes: false, changes: changes.to_vec() });
            self.forget();
        }
        self.held.extend(held.into_iter().map(|(by, place)| (self.revision, by, place)));
        while self.held.len() > REMEMBERED {
            self.since = self.held.pop_front().map_or(self.since, |(at, ..)| at.max(self.since));
        }
        self.wire.apply(changes);
        self.book.take();
        let mut sheets: BTreeSet<&str> = BTreeSet::new();
        let mut reshaped: BTreeSet<&str> = BTreeSet::new();
        let (mut reload, mut rules) = (false, false);
        let mut places = Vec::new();
        let mut talked: BTreeSet<&str> = BTreeSet::new();
        for change in changes {
            let value =
                || change.after.as_ref().and_then(|text| serde_json::from_str::<Value>(text).ok());
            match change.map.as_str() {
                BOOK => {
                    if change.key == "names" {
                        places.extend(changed_names(change).into_iter().map(Place::Name));
                    } else {
                        places.push(Place::Part(change.key.clone()));
                    }
                    reload |= change.key == "names" || change.key == "sheets";
                    match value() {
                        Some(value) => self.files.book.insert(change.key.clone(), value),
                        None => self.files.book.shift_remove(&change.key),
                    };
                }
                PARTS if wire::thread_of(&change.key).is_some() => {
                    talked.extend(wire::thread_of(&change.key));
                }
                PARTS => {
                    places.push(Place::Part(change.key.clone()));
                    reload |= change.key.starts_with("tables/");
                    rules |= change.key.starts_with("sheets/");
                    let now = value();
                    if change.key.starts_with("sheets/") {
                        // SUBTOTAL leaves out the hidden rows. Only a load can say which they are.
                        let was = self.files.parts.get(&change.key);
                        reload |= hidden_rows(was) != hidden_rows(now.as_ref());
                    }
                    match now {
                        Some(value) => self.files.parts.insert(change.key.clone(), value),
                        None => self.files.parts.remove(&change.key),
                    };
                }
                SHEETS => {
                    if let Some((id, _)) = change.key.split_once('/') {
                        sheets.insert(id);
                        reshaped.insert(id);
                        reload = true;
                    }
                }
                wire::COMMENTS => talked.extend(change.key.split_once('/').map(|(id, _)| id)),
                wire::MOVES => places.push(Place::Part(wire::MOVES.into())),
                RESULTS => {
                    let answer = change.after.as_deref().and_then(blocks::read_answer);
                    match answer {
                        Some(answer) => self.answers.insert(change.key.clone(), answer),
                        None => self.answers.remove(&change.key),
                    };
                }
                map => {
                    if let Some(id) = sheet_of(map) {
                        sheets.insert(id);
                    }
                }
            }
        }
        for id in talked {
            let path = format!("comments/{id}.json");
            places.push(Place::Part(path.clone()));
            match self.wire.thread(id) {
                Some(thread) => self.files.parts.insert(path, thread),
                None => self.files.parts.remove(&path),
            };
        }
        self.wire.sum_moves(&mut self.files.book);
        // Only a sheet's own cells are compared. The blocks come back on top at the end.
        let covered: Vec<String> = sheets
            .iter()
            .filter(|id| self.laid.contains_key(**id))
            .map(|id| id.to_string())
            .collect();
        covered.iter().for_each(|id| self.lift(id));
        let (mut edits, mut bare) = (Vec::new(), Vec::new());
        for id in sheets {
            // Runs past the limit leave cells unknown, which only a whole load can say.
            let over = |sheet: &SheetCells| sheet.filled() > MAX_FILL;
            reload |= self.files.sheets.get(id).is_some_and(over);
            let mut old = self.cells.remove(id).unwrap_or_default();
            // Reading every cell of a large sheet again takes a while, so what changed is put in its
            // place where that says the same.
            let patched = match reshaped.contains(id) {
                true => None,
                false => self.patch(id, changes),
            };
            let sheet = match &patched {
                Some(_) => self.files.sheets.remove(id),
                None => self.wire.sheet(id),
            };
            reload |= sheet.as_ref().is_some_and(over);
            // A fill run can reach any cell. Without one, only the cells that were written changed.
            let few = patched.flatten().filter(|_| !reload);
            let cells = match (&few, &sheet) {
                (Some(places), Some(sheet)) => {
                    let mut now = Cells::new();
                    let mut was = Cells::new();
                    for pos in places {
                        now.extend(sheet.at(*pos).map(|line| (*pos, line)));
                        was.extend(old.remove(pos).map(|line| (*pos, line)));
                    }
                    let whole = std::mem::replace(&mut old, was);
                    self.cells.insert(id.to_string(), whole);
                    now
                }
                (_, sheet) => sheet.as_ref().map(SheetCells::expand).unwrap_or_default(),
            };
            if reshaped.contains(id) {
                places.push(Place::Sheet(id.to_string()));
            } else {
                let different = different(&old, &cells);
                places.extend(
                    rectangles(&different).into_iter().map(|r| Place::Range(id.to_string(), r)),
                );
                if let Some(index) = self.order.iter().position(|o| o == id) {
                    let blank = CellLine::new(Content::Blank);
                    let content =
                        |cells: &Cells, pos| cells.get(pos).unwrap_or(&blank).content.clone();
                    for pos in &different {
                        if !cells.contains_key(pos) {
                            bare.push(CellRef { sheet: index as u32, cell: *pos });
                        }
                        let now = content(&cells, pos);
                        if now != content(&old, pos) {
                            let at = CellRef { sheet: index as u32, cell: *pos };
                            edits.push(CellEdit { at, input: now.input() });
                        }
                    }
                }
            }
            match sheet {
                Some(sheet) => {
                    self.files.sheets.insert(id.to_string(), sheet);
                    self.cells.entry(id.to_string()).or_default().extend(cells);
                }
                None => {
                    self.files.sheets.remove(id);
                }
            }
        }
        for place in places {
            self.remember(place, own);
        }
        self.read_formats();
        self.order = self.read_order();
        for id in &covered {
            self.cover(id);
            // A cell that was emptied under a block shows the block again.
            let laid = self.laid.get(id);
            let index = self.order.iter().position(|o| o == id).map(|i| i as u32);
            edits.retain(|edit| {
                Some(edit.at.sheet) != index
                    || laid.is_none_or(|laid| !laid.contains_key(&edit.at.cell))
            });
        }
        self.measured.take();
        reload |= rules && probes(&self.files, &self.order) != self.probes;
        if reload || self.calc_problem.is_some() {
            self.calculate(None);
        } else {
            self.calculate(Some(edits));
            // A formula may give a cell the very value that was typed there, which is no change.
            for at in bare {
                if !matches!(self.calc.value(at), Ok(CellValue::Blank) | Err(_)) {
                    self.spilled.insert(at);
                }
            }
        }
        self.lay();
    }

    /// Puts the changed cells of a sheet in their place. Gives the cells when they are few and no fill
    /// run has to do with them, and nothing at all when the sheet has to be read again whole.
    fn patch(&mut self, id: &str, changes: &[Change]) -> Option<Option<Vec<CellPos>>> {
        const FEW: usize = 64;
        let sheet = self.files.sheets.get_mut(id).filter(|sheet| sheet.notes.is_empty())?;
        let axes = Axes::new(&sheet.rows, &sheet.cols);
        let mut lines = Vec::new();
        for change in changes.iter().filter(|change| sheet_of(&change.map) == Some(id)) {
            // A cell whose row or column is gone is not on the sheet.
            let Some(pos) = axes.pos(&change.key) else { continue };
            let line = match change.after.as_ref().map(|text| wire::read_entry(pos, text, &axes)) {
                Some(Entry::Cell(line)) => Some(line),
                Some(Entry::Broken(_)) => return None,
                None => None,
            };
            lines.push((pos, line));
        }
        let places: Vec<CellPos> = lines.iter().map(|(pos, _)| *pos).collect();
        let mut plain = lines.len() <= FEW;
        for (pos, line) in lines {
            plain &= line.as_ref().is_none_or(|line| line.fill.is_none());
            let was = match line {
                Some(line) => sheet.cells.insert(pos, line),
                None => sheet.cells.remove(&pos),
            };
            plain &= was.is_none_or(|was| was.fill.is_none());
        }
        Some(plain.then_some(places))
    }

    /// Brings values up to date: from the given edits, or from the start.
    fn calculate(&mut self, edits: Option<Vec<CellEdit>>) {
        if edits.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        let done = match edits {
            Some(edits) => self.calc.set_cells(&edits),
            None => {
                self.spilled.clear();
                self.probes = probes(&self.files, &self.order);
                self.aside.take();
                let book = self.calc_book();
                self.calc.load(&book)
            }
        };
        self.finish(done);
    }

    /// Brings `NOW` and `TODAY` up to date when the values are older than `age` and a formula or a
    /// name uses either. The content stays as it is, and so does the version. True when it calculated.
    pub fn refresh(&mut self, age: Duration) -> bool {
        if self.calculated.elapsed() < age || self.calc_problem.is_some() {
            return false;
        }
        let clock = ["NOW", "TODAY"];
        let used =
            self.calls(&clock) || self.probes.iter().any(|probe| calls(&probe.formula, &clock));
        if used {
            self.finish(Ok(()));
            self.lay();
        } else {
            self.calculated = Instant::now();
        }
        used
    }

    /// Whether a formula or a name calls any of these functions.
    fn calls(&self, functions: &[&str]) -> bool {
        let calls = |text: &str| calls(text, functions);
        let mut lines = self.files.sheets.values().flat_map(|sheet| sheet.cells.values());
        lines.any(|line| matches!(&line.content, Content::Formula(f) if calls(f)))
            || self.names().iter().any(|name| calls(&name.refers))
    }

    /// The workbook as it reads at this moment, when a formula in it tells the time.
    pub(crate) fn at_this_moment(&self) -> Option<Self> {
        if self.calc_problem.is_some() || !self.calls(&["NOW", "TODAY"]) {
            return None;
        }
        let mut now = self.shadow().ok()?;
        now.finish(Ok(()));
        now.lay();
        Some(now)
    }

    /// The cells whose value is another one each time they are calculated: random ones, and those that
    /// follow the clock.
    pub(crate) fn restless(&self) -> BTreeSet<CellRef> {
        self.reached(self.restless_formulas())
    }

    /// The formulas that this begins with.
    pub(crate) fn restless_formulas(&self) -> Vec<CellRef> {
        if !self.calls(&RESTLESS) {
            return Vec::new();
        }
        let named: Vec<String> = self
            .names()
            .into_iter()
            .filter(|name| calls(&name.refers, &RESTLESS))
            .map(|name| name.name)
            .collect();
        let is_restless = |formula: &str| {
            calls(formula, &RESTLESS)
                || mentions(formula).iter().any(|mention| match mention {
                    Mention::Word(word) | Mention::Call(word) => {
                        named.iter().any(|name| name.eq_ignore_ascii_case(word))
                    }
                    Mention::Sheet(_) => false,
                })
        };
        let mut cells = Vec::new();
        for (sheet, id) in (0..).zip(&self.order) {
            let own = self.cells(id).iter().filter(|(_, line)| {
                matches!(&line.content, Content::Formula(formula) if is_restless(formula))
            });
            cells.extend(own.map(|(cell, _)| CellRef { sheet, cell: *cell }));
        }
        cells
    }

    /// The ranges that some cells take their values from, with the cells themselves, and the names in
    /// those formulas in lower case. None when that cannot be told from the formulas alone.
    pub(crate) fn sources_of(
        &self,
        cells: Vec<RangeRef>,
    ) -> Option<(Vec<RangeRef>, BTreeSet<String>)> {
        let graph = Graph::build(&self.calc_book());
        // Each formula is taken out once it was looked at, so that a long chain stays quick.
        let mut formulas: BTreeMap<(u32, u32), BTreeMap<u32, _>> = BTreeMap::new();
        for (at, formula) in graph.formulas() {
            let column = formulas.entry((at.sheet, at.cell.col)).or_default();
            column.insert(at.cell.row, (at.cell, formula));
        }
        let mut words = BTreeSet::new();
        let (mut out, mut next, mut seen) = (Vec::new(), cells, HashSet::new());
        while let Some(at) = next.pop() {
            if !seen.insert(at) {
                continue;
            }
            let id = self.order.get(at.sheet as usize)?;
            let fills = |block: &crate::blocks::Block| {
                block.at.sheet == *id && block.at.range.overlaps(&at.range)
            };
            if graph.is_unknown(at)
                || self.spills(id, at.range).next().is_some()
                || self.blocks().iter().any(fills)
            {
                return None;
            }
            let (start, end) = (at.range.start, at.range.end);
            let columns = formulas.range_mut((at.sheet, start.col)..=(at.sheet, end.col));
            let mut inside = Vec::new();
            for (_, column) in columns {
                let rows: Vec<u32> =
                    column.range(start.row..=end.row).map(|(row, _)| *row).collect();
                inside.extend(rows.iter().filter_map(|row| column.remove(row)));
            }
            for (cell, formula) in inside {
                if formula.dynamic || !formula.unknown.is_empty() || formula.problem.is_some() {
                    return None;
                }
                next.extend(formula.reads.iter().map(|read| read.range));
                if let Some(Content::Formula(text)) =
                    self.cells(id).get(&cell).map(|line| &line.content)
                {
                    words.extend(mentioned(text));
                }
            }
            out.push(at);
        }
        // A name can stand for a formula with names of its own.
        let names = self.names();
        let mut left: Vec<_> = names.iter().map(|n| (n.name.to_lowercase(), &n.refers)).collect();
        loop {
            let (used, rest): (Vec<_>, Vec<_>) =
                left.into_iter().partition(|(name, _)| words.contains(name));
            if used.is_empty() {
                return Some((out, words));
            }
            for (_, refers) in used {
                words.extend(mentioned(refers));
            }
            left = rest;
        }
    }

    /// Some cells, and all whose value comes from them.
    pub(crate) fn reached(&self, mut next: Vec<CellRef>) -> BTreeSet<CellRef> {
        let mut out = BTreeSet::new();
        if next.is_empty() {
            return out;
        }
        let graph = Graph::build(&self.calc_book());
        // Which formula fills a cell is not kept, so all of those count.
        next.extend(self.spilled.iter().copied());
        // Nor which cells `INDIRECT` or `OFFSET` picks, so a formula with one may read any of these.
        let picks = graph.formulas().filter(|(_, formula)| formula.dynamic);
        next.extend(picks.map(|(at, _)| at));
        while let Some(at) = next.pop() {
            if out.insert(at) {
                let range = CellRange::cell(at.cell);
                next.extend(graph.readers(RangeRef { sheet: at.sheet, range }));
            }
        }
        out
    }

    /// Calculates what was loaded or changed, and notes what came of it.
    fn finish(&mut self, ready: Result<(), CalcError>) {
        self.calculated = Instant::now();
        self.calculations += 1;
        self.measured.take();
        let calc = &mut self.calc;
        match ready.and_then(|()| calc.recalculate()) {
            Ok(result) => {
                self.calc_problem = None;
                let value = |at| calc.value(at).unwrap_or(CellValue::error(ErrorCode::Unsupported));
                let aside = self.aside.get_mut();
                if aside.as_mut().is_some_and(|aside| !aside.follow(&result.changed, value)) {
                    *aside = None;
                }
                for at in result.changed {
                    let own =
                        |id| self.cells.get(id).is_some_and(|cells| cells.contains_key(&at.cell));
                    let blank = matches!(calc.value(at), Ok(CellValue::Blank) | Err(_));
                    match blank || self.order.get(at.sheet as usize).is_none_or(own) {
                        true => self.spilled.remove(&at),
                        false => self.spilled.insert(at),
                    };
                }
                self.failed = result.failed.into_iter().map(|f| (f.at, f.why)).collect();
            }
            Err(error) => {
                self.calc_problem = Some(error.to_string());
                self.failed.clear();
                self.spilled.clear();
            }
        }
    }

    pub(crate) fn calc_book(&self) -> CalcBook {
        let sheets = self.order.iter().map(|id| {
            let settings = self.files.parts.get(&format!("sheets/{id}.json"));
            let (hidden_rows, filtered_rows) = hidden_rows(settings);
            CalcSheet {
                name: self.sheet_name(id).to_string(),
                cells: self
                    .cells(id)
                    .iter()
                    .filter(|(_, line)| line.content != Content::Blank)
                    .map(|(pos, line)| (*pos, line.content.input()))
                    .collect(),
                unknown: self.files.sheets[id]
                    .unused_runs()
                    .into_values()
                    .chain(
                        self.blocks
                            .iter()
                            .filter(|b| b.at.sheet == *id)
                            .flat_map(|b| b.unknown.clone()),
                    )
                    .collect(),
                hidden_rows,
                filtered_rows,
            }
        });
        let blocks = self.blocks.iter().filter_map(Block::table);
        let blocks = blocks.filter_map(|table| self.calc_table(table));
        let mut book = CalcBook {
            sheets: sheets.collect(),
            names: self.calc_names(),
            tables: self.own_calc_tables().into_iter().chain(blocks).collect(),
            timezone: self.timezone.clone(),
        };
        // One table that is still only a header must not keep every formula from calculating.
        book.drop_misfits();
        book
    }

    pub(crate) fn calc_names(&self) -> Vec<CalcName> {
        let names = self.names().into_iter().filter_map(|name| {
            let sheet = match &name.sheet {
                // A name for a sheet that is gone is for no sheet, not for all of them.
                Some(id) => Some(self.index(id)?),
                None => None,
            };
            let formula = name_formula(&name.refers);
            Some(CalcName { name: name.name, formula, sheet })
        });
        names.collect()
    }

    fn calc_table(&self, table: Table) -> Option<CalcTable> {
        Some(CalcTable {
            range: RangeRef { sheet: self.index(&table.at.sheet)?, range: table.at.range },
            name: table.name,
            columns: table.columns,
            totals: table.totals,
        })
    }

    /// The tables of the workbook, without what linked sources and pivots make.
    pub(crate) fn own_calc_tables(&self) -> Vec<CalcTable> {
        self.tables().into_iter().filter_map(|(_, table)| self.calc_table(table)).collect()
    }

    fn read_order(&self) -> Vec<String> {
        let listed = match self.files.book.get("sheets") {
            Some(Value::Array(list)) => list.as_slice(),
            _ => &[],
        };
        let mut out: Vec<String> = Vec::new();
        let listed = listed.iter().filter_map(|sheet| sheet.get("id")?.as_str());
        for id in listed.chain(self.files.sheets.keys().map(String::as_str)) {
            if self.files.sheets.contains_key(id) && !out.iter().any(|o| o == id) {
                out.push(id.to_string());
            }
        }
        out
    }

    fn read_formats(&mut self) {
        let own = self.files.parts.get("styles.json").and_then(|styles| styles.get("formats"));
        let own = own.and_then(Value::as_object).into_iter().flatten();
        let own = own.filter_map(|(name, code)| Some((name.clone(), code.as_str()?.to_string())));
        let all = self.kit.formats.clone().into_iter().chain(own);
        self.formats =
            all.filter_map(|(name, code)| Some((name, NumberFormat::parse(&code).ok()?))).collect();
    }

    /// The position of a sheet among the others.
    pub fn index(&self, sheet: &str) -> Option<u32> {
        self.order.iter().position(|id| id == sheet).map(|i| i as u32)
    }

    /// The id of the sheet at this place, the other way around.
    pub fn sheet_at(&self, index: u32) -> Option<&str> {
        self.order.get(index as usize).map(String::as_str)
    }

    pub fn sheet_name<'a>(&'a self, id: &'a str) -> &'a str {
        // A file without its name line goes by its id.
        let name = self.files.sheets.get(id).map(|sheet| sheet.name.as_str());
        name.filter(|name| !name.is_empty()).unwrap_or(id)
    }

    /// Whether a sheet is hidden, by its id.
    pub fn is_hidden(&self, sheet: &str) -> bool {
        let sheets = self.files.book.get("sheets").and_then(Value::as_array);
        sheets.into_iter().flatten().any(|own| {
            own.get("id").and_then(Value::as_str) == Some(sheet)
                && own.get("hidden") == Some(&Value::Bool(true))
        })
    }

    /// A range as a formula writes it: `'Unit costs'!B4:C9`.
    pub fn address(&self, sheet: &str, range: CellRange) -> String {
        format!("{}!{range}", target::quoted(self.sheet_name(sheet)))
    }

    /// The value a cell shows.
    pub fn value(&self, sheet: &str, pos: CellPos) -> CellValue {
        if self.calc_problem.is_some() {
            // Typed values are certain, and nothing else is.
            return match self.cells(sheet).get(&pos) {
                Some(line) => wire::plain_value(&line.content)
                    .unwrap_or_else(|| CellValue::error(ErrorCode::Unsupported)),
                None => CellValue::Blank,
            };
        }
        let at = self.index(sheet).map(|sheet| CellRef { sheet, cell: pos });
        match at.map(|at| self.calc.value(at)) {
            Some(Ok(value)) => value,
            Some(Err(_)) => CellValue::error(ErrorCode::Unsupported),
            None => CellValue::Blank,
        }
    }

    /// A value as a cell shows it, in the cell's number format.
    pub fn shown(&self, sheet: &str, pos: CellPos) -> Shown {
        let line = self.cells(sheet).get(&pos);
        self.show(line, &self.value(sheet, pos))
    }

    pub fn show(&self, line: Option<&CellLine>, value: &CellValue) -> Shown {
        self.shown_in(line).map(|format| format.show(value)).unwrap_or_default()
    }

    /// The shorter ways to show a value where its column is too narrow, from the longest to the
    /// shortest. Only a number without a format of its own has any: a format says how many decimals
    /// there are.
    pub fn shorter(&self, line: Option<&CellLine>, value: &CellValue) -> Vec<String> {
        match value {
            CellValue::Number(n) if self.shown_in(line).is_some_and(NumberFormat::is_general) => {
                general_shorter(*n)
            }
            _ => Vec::new(),
        }
    }

    /// The number format that a cell shows in.
    pub(crate) fn shown_in(&self, line: Option<&CellLine>) -> Option<&NumberFormat> {
        let name = match line {
            Some(CellLine { format: Some(name), .. }) => name.as_str(),
            Some(CellLine { content: Content::Date(date), .. }) => {
                if date.has_time() {
                    "datetime"
                } else {
                    "date"
                }
            }
            _ => "general",
        };
        self.formats.get(name).or_else(|| self.formats.get("general"))
    }

    /// A number format by its name.
    pub fn format(&self, name: &str) -> Option<&NumberFormat> {
        self.formats.get(name)
    }

    /// The Excel codes of the formats a workbook names itself.
    pub fn own_formats(&self) -> impl Iterator<Item = (&str, &str)> {
        let own = self.files.parts.get("styles.json").and_then(|styles| styles.get("formats"));
        let own = own.and_then(Value::as_object).into_iter().flatten();
        own.filter_map(|(name, code)| Some((name.as_str(), code.as_str()?)))
    }

    /// Whether a number format of this name can be used.
    pub fn has_format(&self, name: &str) -> bool {
        self.formats.contains_key(name)
    }

    pub fn format_names(&self) -> impl Iterator<Item = &str> {
        self.formats.keys().map(String::as_str)
    }

    /// The direct formatting a workbook names in `styles.json`.
    pub fn styles(&self) -> BTreeMap<String, CellStyle> {
        let styles = self.files.parts.get("styles.json").and_then(|styles| styles.get("styles"));
        let styles = styles.and_then(Value::as_object).into_iter().flatten();
        styles
            .filter_map(|(name, style)| {
                Some((name.clone(), serde_json::from_value(style.clone()).ok()?))
            })
            .collect()
    }

    /// How a cell looks: its role in the kit, with its own formatting on top.
    pub fn look(&self, line: &CellLine, value: &CellValue) -> CellStyle {
        let mut style = line.role.map(|role| self.kit.role(role).clone()).unwrap_or_default();
        if line.fails(value) {
            style = style.with(&self.kit.failed_check);
        }
        if link::of(line).is_some() {
            style = style.with(&link::look());
        }
        match line.style.as_ref().and_then(|name| self.styles().remove(name)) {
            Some(own) => style.with(&own),
            None => style,
        }
    }

    /// How a part of a table looks, under what its cells have themselves. `styleOf` in
    /// `grid/src/theme.ts` does the same.
    pub(crate) fn table_style(&self, part: &str) -> CellStyle {
        match part {
            "header" => self.kit.role(sheet_model::Role::Header).clone(),
            "total" => self.kit.role(sheet_model::Role::Total).clone(),
            "band" => CellStyle {
                fill: Some(sheet_model::Color::token("surface-sunken")),
                ..CellStyle::default()
            },
            _ => CellStyle::default(),
        }
    }

    /// The look of a cell in the rows of a table. Nearly all that a list holds is typed, so an input there
    /// has its color without the fill, and the shading of the rows shows.
    pub(crate) fn in_list(&self, line: &CellLine, look: CellStyle) -> CellStyle {
        let own = line.style.as_ref().and_then(|name| self.styles().get(name)?.fill.clone());
        match line.role {
            Some(sheet_model::Role::Input) => CellStyle { fill: own, ..look },
            _ => look,
        }
    }

    /// The defined names, as `workbook.json` lists them.
    pub fn names(&self) -> Vec<Name> {
        let list = self.files.book.get("names").and_then(Value::as_array).into_iter().flatten();
        list.filter_map(Name::read).collect()
    }

    /// What already goes by a name in formulas besides the defined names, such as `a table`.
    pub fn named(&self, name: &str) -> Option<&'static str> {
        let lower = name.to_lowercase();
        self.files.parts.iter().find_map(|(path, value)| {
            let what = match path.split_once('/')?.0 {
                "tables" => "a table",
                "data" => "a linked source",
                "pivots" => "a pivot",
                _ => return None,
            };
            (value.get("name")?.as_str()?.to_lowercase() == lower).then_some(what)
        })
    }

    /// The structured tables, by id.
    pub fn tables(&self) -> Vec<(String, Table)> {
        let files = self.files.parts.iter().filter_map(|(path, value)| {
            let id = path.strip_prefix("tables/")?.strip_suffix(".json")?;
            let columns = value.get("columns")?.as_array()?.iter();
            let at = target::plain(self, value.get("ref")?.as_str()?).ok()?;
            Some((
                id.to_string(),
                Table {
                    name: value.get("name")?.as_str()?.to_string(),
                    at,
                    columns: columns.filter_map(|c| Some(c.as_str()?.to_string())).collect(),
                    totals: value.get("totals").and_then(Value::as_bool).unwrap_or(false),
                },
            ))
        });
        files.collect()
    }

    /// The outputs the workbook watches, as it lists them, and where they are.
    pub fn watched(&self) -> Vec<(String, Target)> {
        let list = self.files.book.get("watched").and_then(Value::as_array).into_iter().flatten();
        list.filter_map(|item| {
            let name = item.as_str()?;
            Some((name.to_string(), target::resolve(self, name).ok()?))
        })
        .collect()
    }

    /// The watched outputs with what their cells hold. That takes in the cells
    /// that a formula elsewhere fills.
    pub(crate) fn watched_cells(&self) -> Vec<(String, Watched)> {
        let read = |at: Target| {
            let range = at.range;
            let cells = self.held(&at.sheet, range).into_keys();
            let holds = |pos| (pos, (self.value(&at.sheet, pos), self.shown(&at.sheet, pos).text));
            Watched { cells: cells.map(holds).collect(), at }
        };
        self.watched().into_iter().map(|(name, at)| (name, read(at))).collect()
    }
}

pub(crate) fn calls(formula: &str, functions: &[&str]) -> bool {
    mentions(formula).iter().any(|mention| match mention {
        Mention::Call(name) => {
            let name = name.rsplit('.').next().unwrap_or(name);
            functions.iter().any(|function| function.eq_ignore_ascii_case(name))
        }
        _ => false,
    })
}

/// Whether a formula adds up a list, or stands where the workbook says that a result is. That is what a
/// person looks at first.
pub fn is_total(line: &CellLine) -> bool {
    const TOTALS: [&str; 12] = [
        "SUM",
        "SUBTOTAL",
        "AGGREGATE",
        "AVERAGE",
        "COUNT",
        "COUNTA",
        "MIN",
        "MAX",
        "SUMIF",
        "SUMIFS",
        "SUMPRODUCT",
        "NPV",
    ];
    match &line.content {
        Content::Formula(formula) => {
            matches!(line.role, Some(sheet_model::Role::Total | sheet_model::Role::Output))
                || calls(formula, &TOTALS)
        }
        _ => false,
    }
}

/// Functions with another value each time.
const RESTLESS: [&str; 4] = ["RAND", "RANDBETWEEN", "RANDARRAY", "NOW"];

/// A watched output: where it is, and what its cells hold with how they show.
pub(crate) struct Watched {
    pub(crate) at: Target,
    cells: BTreeMap<CellPos, (CellValue, String)>,
}

/// A defined name.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub name: String,
    /// A range such as `Inputs!$B$2`, or a formula with its `=`.
    pub refers: String,
    /// The id of the one sheet it can be used on.
    pub sheet: Option<String>,
    pub note: Option<String>,
}

impl Name {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            name: text("name")?,
            refers: text("ref")?,
            sheet: text("sheet"),
            note: text("note"),
        })
    }
}

/// A structured table.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    pub at: Target,
    pub columns: Vec<String>,
    pub totals: bool,
}

/// The names that were added, changed or taken away, in lowercase.
fn changed_names(change: &Change) -> Vec<String> {
    let read = |text: &Option<String>| -> Vec<Value> {
        text.as_deref().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
    };
    let (before, after) = (read(&change.before), read(&change.after));
    let changed = before
        .iter()
        .filter(|n| !after.contains(n))
        .chain(after.iter().filter(|n| !before.contains(n)));
    changed.filter_map(|n| Some(n.get("name")?.as_str()?.to_lowercase())).collect()
}

fn overlap(a: CellRange, b: CellRange) -> Option<CellRange> {
    a.overlaps(&b).then(|| CellRange {
        start: CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col)),
        end: CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col)),
    })
}

/// The words of a formula that can be a name, in lower case.
fn mentioned(formula: &str) -> impl Iterator<Item = String> {
    mentions(formula).into_iter().filter_map(|mention| match mention {
        Mention::Word(name) | Mention::Call(name) => Some(name.to_lowercase()),
        Mention::Sheet(_) => None,
    })
}

pub(crate) fn meets(change: &Place, touch: &Place) -> bool {
    match (change, touch) {
        (Place::Range(a, x), Place::Range(b, y)) => a == b && x.overlaps(y),
        (Place::Sheet(a) | Place::Range(a, _), Place::Sheet(b))
        | (Place::Sheet(a), Place::Range(b, _)) => a == b,
        (a, b) => a == b,
    }
}

/// The cells that differ, in order.
pub(crate) fn different(old: &Cells, new: &Cells) -> Vec<CellPos> {
    old.differences(new).into_iter().map(|(pos, ..)| *pos).collect()
}

/// Cells in order as rectangles: runs along a row, joined with equal runs in the row above.
pub fn rectangles(cells: &[CellPos]) -> Vec<CellRange> {
    let mut out: Vec<CellRange> = Vec::new();
    let mut row: Vec<CellRange> = Vec::new();
    // Rectangles that end in the row above, by their columns.
    let mut open: BTreeMap<(u32, u32), CellRange> = BTreeMap::new();
    let mut close = |row: &mut Vec<CellRange>, open: &mut BTreeMap<(u32, u32), CellRange>| {
        let mut next = BTreeMap::new();
        for run in row.drain(..) {
            let columns = (run.start.col, run.end.col);
            let joined = match open.remove(&columns) {
                Some(above) if above.end.row + 1 == run.start.row => {
                    CellRange { start: above.start, end: run.end }
                }
                Some(above) => {
                    out.push(above);
                    run
                }
                None => run,
            };
            next.insert(columns, joined);
        }
        out.extend(std::mem::replace(open, next).into_values());
    };
    for &pos in cells {
        match row.last_mut() {
            Some(run) if run.end.row == pos.row && run.end.col + 1 == pos.col => run.end = pos,
            Some(run) if run.end.row == pos.row => row.push(CellRange::cell(pos)),
            _ => {
                close(&mut row, &mut open);
                row.push(CellRange::cell(pos));
            }
        }
    }
    close(&mut row, &mut open);
    close(&mut row, &mut open);
    out
}

/// Rows from the first to the last.
type Rows = Vec<(u32, u32)>;

/// The rows that a sheet's settings hide: by hand, and with the filters of tables.
pub(crate) fn hidden_rows(settings: Option<&Value>) -> (Rows, Rows) {
    let row = |text: &str| text.parse().ok().filter(|row| (1..=MAX_ROWS).contains(row));
    let bands = settings.and_then(|settings| settings.get("rows")?.as_array());
    let bands = bands.into_iter().flatten().filter_map(|band| lines(band, &row));
    let bands: Vec<Lines> = bands.collect();
    (calc::hidden_lines(&bands), calc::filtered_lines(&bands))
}

/// What an entry of the rows or columns in a sheet's settings says.
pub(crate) fn lines(band: &Value, read: &dyn Fn(&str) -> Option<u32>) -> Option<Lines> {
    let range = band.get("range")?.as_str()?;
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    let (a, b) = (read(a)?, read(b)?);
    let is = |key: &str| band.get(key) == Some(&Value::Bool(true));
    // As the files are read: a whole number, also when it is written as 1.0.
    let level = band.get("level").and_then(Value::as_f64);
    let level = level.filter(|n| *n >= 1.0 && n.fract() == 0.0).map(|n| n.min(7.0));
    Some(Lines {
        first: a.min(b),
        last: a.max(b),
        hidden: is("hidden"),
        filtered: is("filtered"),
        level: level.unwrap_or(0.0) as u8,
        collapsed: is("collapsed"),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::nocalc::NoCalc;
    use serde_json::json;
    use yrs::{Doc, Transact};

    pub fn files(sheets: &[(&str, &str)], book: Value) -> Files {
        let Value::Object(book) = book else { panic!("workbook.json is an object") };
        let sheets = sheets.iter().map(|(id, text)| (id.to_string(), SheetCells::read(text).0));
        Files { book, sheets: sheets.collect(), parts: BTreeMap::new() }
    }

    pub fn open(files: &Files) -> (Doc, Session) {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session = Session::new("t", SheetKit::neutral(), Box::new(NoCalc::default()));
        session.sync(&doc);
        (doc, session)
    }

    fn plan() -> (Doc, Session) {
        open(&files(
            &[("plan", "# sheet: Plan\nA1 1  fmt:currency0\nB1 =A1  fill:B1:D1\nA3 2027-01-31\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "names": [{"name": "Start", "ref": "Plan!$A$1"}, {"name": "First", "ref": "Plan!A1"}], "watched": ["Start"]}),
        ))
    }

    fn range(a1: &str) -> Place {
        Place::Range("plan".into(), a1.parse().unwrap())
    }

    fn put(n: f64) -> impl FnOnce(&mut Draft) -> Result<(), Refused> {
        move |draft| {
            let sheet = draft.sheet("plan").unwrap();
            sheet.put(CellPos::new(1, 1), Some(CellLine::new(Content::Number(n))));
            Ok(())
        }
    }

    #[test]
    fn the_clock_is_read_again_only_where_it_is_used() {
        for (formula, again) in [("=TODAY()+1", true), ("=B1*2", false)] {
            let (_, mut session) =
                open(&files(&[("plan", &format!("# sheet: Plan\nA1 {formula}\n"))], json!({})));
            let before = session.calculated;
            session.refresh(Duration::from_secs(60));
            assert_eq!(session.calculated, before);
            let version = session.version();
            session.failed.insert(CellRef { sheet: 9, cell: CellPos::new(1, 1) }, "old".into());
            session.refresh(Duration::ZERO);
            assert!(session.calculated > before);
            // A calculation replaces the list of cells that failed.
            let kept = session.failed.keys().any(|at| at.sheet == 9);
            assert_eq!(kept, !again, "{formula}");
            assert_eq!(session.version(), version);
        }
    }

    #[test]
    fn the_typed_book_follows_every_change() {
        let (doc, mut session) = plan();
        assert_eq!(session.book().sheet_order(), session.order());
        let one = CellPos::new(1, 1);
        let version = session.version();
        session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), put(7.0)).unwrap();
        assert_eq!(session.book().sheets["plan"].cells.cells[&one].content, Content::Number(7.0));
        assert_eq!(session.value_at(CellRef { sheet: 0, cell: one }), CellValue::Number(7.0));
        assert_eq!(session.book().calc(), session.calc_book());
    }

    #[test]
    fn hiding_rows_takes_them_out_of_a_subtotal() {
        let mut files = files(
            &[(
                "plan",
                "# sheet: Plan\nA1 1\nA2 2\nA3 4\nB1 =SUBTOTAL(109,A1:A3)\nB2 =SUBTOTAL(9,A1:A3)\n",
            )],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        );
        let hide = |range: &str| json!({"version": 1, "rows": [{"range": range, "hidden": true}]});
        files.parts.insert("sheets/plan.json".into(), hide("2"));
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let engine = Box::new(sheet_calc::Engine::default());
        let mut session = Session::new("t", SheetKit::neutral(), engine);
        session.sync(&doc);
        let totals = |session: &Session| {
            [1, 2].map(|row| session.value_at(CellRef { sheet: 0, cell: CellPos::new(row, 2) }))
        };
        assert_eq!(totals(&session), [5.0, 7.0].map(CellValue::Number));
        assert_eq!(session.book().calc(), session.calc_book());
        for (settings, visible) in [
            (hide("2:3"), 1.0),
            (json!({"version": 1, "rows": [{"range": "3", "level": 1.0, "collapsed": true}]}), 3.0),
            (json!({"version": 1}), 7.0),
        ] {
            let change = |draft: &mut Draft| {
                draft.parts.insert("sheets/plan.json".into(), Some(settings));
                Ok(())
            };
            session.change(&mut doc.transact_mut(), change).unwrap();
            assert_eq!(totals(&session), [visible, 7.0].map(CellValue::Number));
        }
    }

    #[test]
    fn a_table_that_does_not_fit_keeps_no_formula_from_calculating() {
        let mut files = files(
            &[(
                "plan",
                "# sheet: Plan\nA1 Bikes\nB1 =1+1\nA3 Docks\nA4 5\nB4 =SUM(docks[Docks])\n",
            )],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        );
        for (id, name, range, columns) in [
            ("a", "Bikes", "Plan!A1:A1", json!(["Bikes"])),
            ("b", "Docks", "Plan!A3:A4", json!(["Docks"])),
            ("c", "DOCKS", "Plan!A3:A4", json!(["Docks"])),
            ("d", "Wide", "Plan!A3:B4", json!(["Docks"])),
        ] {
            let table = json!({"name": name, "ref": range, "columns": columns});
            files.parts.insert(format!("tables/{id}.json"), table);
        }
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let engine = Box::new(sheet_calc::Engine::default());
        let mut session = Session::new("t", SheetKit::neutral(), engine);
        session.sync(&doc);
        assert_eq!(session.tables().len(), 4);
        let value = |row| session.value_at(CellRef { sheet: 0, cell: CellPos::new(row, 2) });
        assert_eq!((value(1), value(4)), (CellValue::Number(2.0), CellValue::Number(5.0)));
    }

    #[test]
    fn values_show_in_their_formats() {
        let (_, session) = plan();
        let shown = |a1: &str| session.shown("plan", a1.parse().unwrap()).text;
        assert_eq!(["A1", "A3", "C1", "Z9"].map(shown), ["$1", "2027-01-31", "#UNSUPPORTED!", ""]);
        assert_eq!(session.failed().len(), 3);
    }

    #[test]
    fn an_edit_lands_in_the_document_and_reports_the_watched_outputs() {
        let (doc, mut session) = plan();
        let version = session.version();
        let mut txn = doc.transact_mut();
        let ((), moved) =
            session.edit(&mut txn, &version, |_| Ok(vec![range("A1")]), put(5.0)).unwrap();
        drop(txn);
        assert_eq!((moved[0].name.as_str(), moved[0].shown_after.as_str()), ("Start", "5"));
        assert_ne!(session.version(), version);
        assert_eq!(Wire::read(&doc.transact()), session.wire);
        // Our own change is not news.
        assert!(!session.sync(&doc));
    }

    #[test]
    fn a_write_is_refused_only_where_someone_changed_the_cells_since() {
        let (doc, mut session) = plan();
        let version = session.version();
        let mut page = session.wire.clone();
        page.set("cells:plan", "r1/c2", r#"{"f":"=A1*2","to":"r1/c4"}"#.into());
        wire::write(&mut doc.transact_mut(), &Wire::changes(&session.wire, &page));

        let mut txn = doc.transact_mut();
        let refused =
            session.edit(&mut txn, &version, |_| Ok(vec![range("C1:C9")]), put(5.0)).unwrap_err();
        assert!(refused.0.contains("Plan!C1"), "{refused}");
        assert_eq!(session.value("plan", CellPos::new(1, 1)), CellValue::Number(1.0));
        session.edit(&mut txn, &version, |_| Ok(vec![range("A1")]), put(5.0)).unwrap();

        // A row put in moves every address on the sheet.
        page = session.wire.clone();
        page.set(SHEETS, "plan/rows", "rnew".into());
        wire::write(&mut txn, &Wire::changes(&session.wire, &page));
        let version = session.version();
        session.sync_in(&mut txn);
        assert!(session.check(&version, &[range("Z99")]).is_err());
        assert!(session.check(&version, &[Place::Name("other".into())]).is_ok());
        assert!(session.check("other-1", &[]).is_err());
        assert!(session.check(&session.version(), &[range("A1")]).is_ok());
    }

    #[test]
    fn what_others_changed_is_told_once() {
        let mut empty = Session::new("m", SheetKit::neutral(), Box::new(NoCalc::default()));
        let (doc, mut session) = plan();
        // What was there from the start is not news, also when it was asked before anything was read.
        assert!(empty.news().is_empty());
        empty.sync(&doc);
        assert!(empty.news().is_empty() && session.news().is_empty());
        let mut txn = doc.transact_mut();
        let version = session.version();
        session.edit(&mut txn, &version, |_| Ok(vec![range("A1")]), put(5.0)).unwrap();
        assert!(session.news().is_empty());
        let mut page = session.wire.clone();
        page.set("cells:plan", "r1/c2", r#"{"v":7}"#.into());
        page.set("parts", "sheets/plan.json", r#"{"version":1,"gridlines":false}"#.into());
        wire::write(&mut txn, &Wire::changes(&session.wire, &page));
        session.sync_in(&mut txn);
        // A run that lost its formula, and no word of the grid lines.
        assert_eq!(session.news(), ["Plan!B1:D1"]);
        assert!(session.news().is_empty());
        // With new rows, what else changed on the sheet cannot be told by its address.
        page = session.wire.clone();
        page.set(SHEETS, "plan/rows", "rnew r1".into());
        wire::write(&mut txn, &Wire::changes(&session.wire, &page));
        session.sync_in(&mut txn);
        assert_eq!(session.news(), ["any cell of Plan, whose rows, columns or name changed"]);
    }

    #[test]
    fn new_sheets_go_last_and_keep_their_names_apart() {
        let (doc, mut session) = plan();
        let version = session.version();
        let mut txn = doc.transact_mut();
        let add = |name: &'static str| move |draft: &mut Draft| draft.add_sheet(name);
        let (id, _) = session.edit(&mut txn, &version, |_| Ok(vec![]), add("Unit costs")).unwrap();
        assert_eq!(
            (id.as_str(), session.order()),
            ("unit-costs", &["plan".into(), id.clone()][..])
        );
        for bad in ["PLAN", "a/b", ""] {
            assert!(session.edit(&mut txn, &version, |_| Ok(vec![]), add(bad)).is_err());
        }
        let cell = CellRange::cell(CellPos::new(1, 1));
        assert_eq!(session.address(&id, cell), "'Unit costs'!A1");
    }

    #[test]
    fn cells_join_into_rectangles() {
        let cells = |range: &str| range.parse::<CellRange>().unwrap().cells().collect::<Vec<_>>();
        let mut all = [cells("B2:D4"), cells("F2:F2"), cells("B6:C6")].concat();
        all.sort();
        let mut found: Vec<String> = rectangles(&all).iter().map(CellRange::to_string).collect();
        found.sort();
        assert_eq!(found, ["B2:D4", "B6:C6", "F2"]);
    }

    #[test]
    fn an_edit_writes_only_the_cells_it_touches() {
        let (doc, mut session) = plan();
        let ours = [
            ("cells:plan", "r9/c1", r#"{"v":9}"#),
            ("cells:plan", "r5/c2", r#"{"v":2,"role":"brandnew"}"#),
            ("cells:plan", "r5/c4", r#"{"img":"x","v":{"new":1}}"#),
            ("cells:plan", "r5/c5", r#"{"v":7}"#),
            (SHEETS, "plan/rows", "r1..r8 next=r10"),
            (SHEETS, "plan/cols", "c1..c4"),
        ];
        let change = |(map, key, after): (&str, &str, &str)| Change {
            map: map.into(),
            key: key.into(),
            before: None,
            after: Some(after.into()),
        };
        wire::write(&mut doc.transact_mut(), &ours.map(change));
        session.sync(&doc);
        let version = session.version();
        session
            .edit(&mut doc.transact_mut(), &version, |_| Ok(vec![range("A1")]), put(7.0))
            .unwrap();
        let now = Wire::read(&doc.transact());
        for (map, key, text) in ours {
            assert_eq!(now.get(map, key).map(String::as_str), Some(text), "{key}");
        }
        // So a write elsewhere, based on the version before, still goes through.
        assert!(session.check(&version, &[range("Z9")]).is_ok());
    }

    #[test]
    fn a_whole_column_is_too_much_to_fill() {
        let (doc, mut session) = plan();
        let version = session.version();
        let wide = |draft: &mut Draft| {
            let look = sheet_model::edit::Look {
                format: Some(Some("integer".into())),
                ..Default::default()
            };
            draft.sheet("plan").unwrap().restyle("B1:C1048576".parse().unwrap(), &look);
            Ok(())
        };
        let error =
            session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), wide).unwrap_err();
        assert!(error.0.contains("at most"), "{error}");
        assert_eq!(session.version(), version);
    }

    #[test]
    fn every_cell_of_a_watched_range_is_followed() {
        let (doc, mut session) = open(&files(
            &[("plan", "A1 1\nA2 2\n")],
            json!({"sheets": [{"id": "plan"}], "watched": ["plan!A1:A5"],
                "names": [{"name": "Rate", "ref": "plan!$A$1", "sheet": "gone"}]}),
        ));
        // A sheet without a name goes by its id, and a name for a sheet that is gone is left out.
        assert_eq!(session.address("plan", CellRange::cell(CellPos::new(1, 1))), "plan!A1");
        assert_eq!(session.calc_book().names, []);
        let version = session.version();
        let put = |draft: &mut Draft| {
            let sheet = draft.sheet("plan").unwrap();
            sheet.put(CellPos::new(5, 1), Some(CellLine::new(Content::Number(5.0))));
            sheet.put(CellPos::new(2, 1), None);
            Ok(())
        };
        let (_, moved) =
            session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), put).unwrap();
        let moved: Vec<_> = moved
            .iter()
            .map(|m| (m.name.as_str(), m.shown_before.as_str(), m.shown_after.as_str()))
            .collect();
        assert_eq!(moved, [("plan!A2", "2", ""), ("plan!A5", "", "5")]);
    }

    #[test]
    fn a_new_sheet_starts_empty_and_its_name_is_its_own() {
        let (doc, mut session) =
            open(&files(&[("costs", "A1 1\n")], json!({"sheets": [{"id": "costs"}]})));
        // Typed into a sheet as its file went away.
        let left = Change {
            map: "cells:plan".into(),
            key: "r1/c1".into(),
            before: None,
            after: Some(r#"{"v":9}"#.into()),
        };
        wire::write(&mut doc.transact_mut(), &[left]);
        session.sync(&doc);
        let version = session.version();
        let add = |draft: &mut Draft| {
            assert!(draft.add_sheet("Costs").is_err());
            draft.add_sheet("Plan")
        };
        let (id, _) = session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), add).unwrap();
        assert_eq!(id, "plan");
        assert_eq!(session.files().sheets["plan"].cells.len(), 0);
        assert_eq!(Wire::read(&doc.transact()).get("cells:plan", "r1/c1"), None);
    }

    #[test]
    fn a_new_name_moves_no_output() {
        let (doc, mut session) = open(&files(
            &[("plan", "# sheet: Plan\nA1 1\nA2 2\n")],
            json!({"sheets": [{"id": "plan"}], "watched": ["Totals"],
                "names": [{"name": "Totals", "ref": "Plan!A1:A5"}]}),
        ));
        let version = session.version();
        let rename = |draft: &mut Draft| {
            draft.sheet("plan").unwrap().name = "Model".into();
            draft.book.insert("names".into(), json!([{"name": "Totals", "ref": "Model!A1:A5"}]));
            Ok(())
        };
        let edited = session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), rename);
        assert_eq!(edited.unwrap().1, []);
        let version = session.version();
        let drop = |draft: &mut Draft| {
            draft.book.remove("names");
            Ok(())
        };
        let edited = session.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), drop);
        assert_eq!(edited.unwrap().1, []);
    }

    #[test]
    fn a_session_that_followed_every_change_agrees_with_a_new_one() {
        let (doc, mut session) = plan();
        let mut other = open(&session.files().clone()).1;
        let mut seed = 7_u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most
        };
        for step in 0..300 {
            let pos = CellPos::new(next(9) + 1, next(6) + 1);
            let end = CellPos::new(pos.row + next(4), pos.col + next(3));
            let (kind, range) = (next(6), CellRange::new(pos, end));
            let mut txn = doc.transact_mut();
            session.sync_in(&mut txn);
            let changed = session.change(&mut txn, |draft| {
                let sheet = draft.sheet("plan").unwrap();
                let line = CellLine::new(Content::Number(f64::from(step)));
                match kind {
                    0 => sheet.fill(range),
                    1 => sheet.clear(range),
                    2 => sheet.put(pos, None),
                    3 => {
                        let formula = Content::Formula("=A1+1".into());
                        sheet.put(pos, Some(CellLine::new(formula)));
                    }
                    _ => sheet.put(pos, Some(line)),
                }
                Ok(())
            });
            changed.unwrap();
            other.sync_in(&mut txn);
            let mut new = Session::new("n", SheetKit::neutral(), Box::new(NoCalc::default()));
            new.sync_in(&mut txn);
            for session in [&session, &other] {
                assert_eq!(session.files(), new.files(), "step {step}");
                assert_eq!(session.cells, new.cells, "step {step}");
                assert_eq!(session.wire, new.wire, "step {step}");
                for pos in new.cells("plan").keys() {
                    let value = session.value("plan", *pos);
                    assert_eq!(value, new.value("plan", *pos), "step {step}: {pos}");
                }
            }
        }
    }
}
