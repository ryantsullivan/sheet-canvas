//! The live workbook as a page holds it: what the grid shows, and what a person does to it.
//!
//! The page has its own copy of the document and its own calculation, so a cell shows its new value
//! before the change has reached anyone else. Its undo takes back the person's own edits only.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map as Json, Value, json};
use sheet_model::address::{MAX_COLS, MAX_ROWS, col_name, col_number};
use sheet_model::cells::{CellLine, Cells, Content, SheetCells};
use sheet_model::date::Date;
use sheet_model::entry::{self, Locale};
use sheet_model::files::{ChartKind, Conditional};
use sheet_model::formula::{Line, follow, relocate, rename_columns, rename_sheets};
use sheet_model::link;
use sheet_model::numfmt::{NumberFormat, plain_code};
use sheet_model::reference::SheetRange;
use sheet_model::spark::SparkKind;
use sheet_model::{CellPos, CellRange, CellStyle, CellValue, Color, Role, Words, words};
use yrs::updates::decoder::Decode;
use yrs::{Doc, Transact, Update};

use crate::back::{self, Around, can_go_back, is_moves};
use crate::board;
use crate::build::{change_bands, outline_of, set_hidden, set_level, set_size};
use crate::carry;
use crate::chart;
use crate::draw;
use crate::duplicate;
use crate::extend;
use crate::filter;
use crate::follow::{self, How};
use crate::limits::{self, Choice, NewLimit};
use crate::marks::{self, Mark};
use crate::names;
use crate::rechart::{self, Rechart};
use crate::scenario::{self, ScenarioEdit};
use crate::session::{Draft, Refused, Session, Signature};
use crate::show::{self, SIDES};
use crate::sketch;
use crate::wire::{self, Axes, Change, Wire, sheet_of};
use crate::{merges, tables as listed, tall, target, typed, walk};

mod review;
pub use review::{Chosen, Now, On, Say};

/// Marks a person's changes to a document.
pub const ORIGIN_PERSON: &str = "person";

pub(crate) const STYLES: &str = "styles.json";
/// How many steps can be taken back.
const MOST_STEPS: usize = 200;
/// How many changes are kept to take a step back around them.
const MOST_LOGGED: usize = 2000;
/// What was done this long before a lost connection may not have arrived. The page takes up to 33
/// seconds to notice that the server has gone silent.
const UNSURE: Duration = Duration::from_secs(45);
/// The server saves once nothing has changed for half a second, and a large workbook takes a while.
const SAVED: Duration = Duration::from_secs(2);
/// A row or column that is styled whole is styled at least this far, so that what is typed there
/// next has the look, and a file does not list a million blank cells.
const WHOLE_ROWS: u32 = 1000;
const WHOLE_COLS: u32 = 26;
const ROW_SIZE: f64 = 24.0;
const COL_SIZE: f64 = 96.0;

/// A rectangle of cells, as the grid gives it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Rect {
    top: u32,
    left: u32,
    bottom: u32,
    right: u32,
}

impl Rect {
    pub fn range(self) -> CellRange {
        let end = CellPos::new(self.bottom.clamp(1, MAX_ROWS), self.right.clamp(1, MAX_COLS));
        CellRange::new(CellPos::new(self.top.max(1), self.left.max(1)), end)
    }

    pub fn of(range: CellRange) -> Self {
        let (a, b) = (range.start, range.end);
        Self { top: a.row, left: a.col, bottom: b.row, right: b.col }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct At {
    row: u32,
    col: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Typed {
    row: u32,
    col: u32,
    input: String,
    /// The text piece by piece, when some of its words have a look of their own. Left out, none has.
    #[serde(default)]
    words: Option<Vec<words::Run>>,
}

impl Typed {
    /// Gives text its looks. A number or a date has none.
    fn dress(&mut self, content: &mut Content) {
        let Some(mut runs) = self.words.take() else { return };
        let Content::Text(text) = content else { return };
        for run in &mut runs {
            run.mark.link = run.mark.link.take().and_then(|to| link::typed(&to));
        }
        let words = Words::from_runs(runs);
        if *words == **text {
            *text = words;
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Filled {
    source: Rect,
    target: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Row,
    Col,
}

/// Tells `null`, which takes away, from a field that is not there, which leaves alone.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    from: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(from).map(Some)
}

/// What the grid asks for, as `SheetEdit` in `grid/src/model.ts` has it.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SheetEdit {
    Set {
        cells: Vec<Typed>,
        #[serde(default)]
        fill: Option<Filled>,
    },
    Clear {
        ranges: Vec<Rect>,
    },
    Move {
        from: Rect,
        to: At,
    },
    Look {
        ranges: Vec<Rect>,
        #[serde(default, deserialize_with = "given")]
        role: Option<Option<Role>>,
        #[serde(default, deserialize_with = "given")]
        format: Option<Option<String>>,
        #[serde(default, deserialize_with = "given")]
        style: Option<Option<Json<String, Value>>>,
        /// As a person types it: `tea.example`, `mail@tea.example` or `Plan!B4`.
        #[serde(default, deserialize_with = "given")]
        link: Option<Option<String>>,
        /// Also the rows that a filter hides, for cells that are pasted there too.
        #[serde(default)]
        all: bool,
    },
    Insert {
        axis: Axis,
        at: u32,
        count: u32,
    },
    Remove {
        axis: Axis,
        from: u32,
        to: u32,
    },
    /// Without a size, rows go by their contents again.
    Resize {
        axis: Axis,
        from: u32,
        to: u32,
        size: Option<f64>,
    },
    Hide {
        axis: Axis,
        from: u32,
        to: u32,
        hidden: bool,
    },
    Outline {
        axis: Axis,
        runs: Vec<Run>,
    },
    Merge {
        ranges: Vec<Rect>,
    },
    Unmerge {
        ranges: Vec<Rect>,
    },
    /// Puts a conditional format in the place of another, or before it with `add`. None takes it away.
    Rule {
        at: usize,
        rule: Option<NewRule>,
        #[serde(default)]
        add: bool,
    },
    /// Gives a conditional format another place in the list.
    Rank {
        from: usize,
        to: usize,
    },
    /// Says what cells accept, in place of what they had, or lets them take anything. `at` is the place
    /// of the validation that this one was.
    Limit {
        #[serde(default)]
        at: Option<usize>,
        ranges: Vec<Rect>,
        limit: Option<NewLimit>,
    },
    /// Copies what cells accept and their conditional formats to where the cells are pasted. `sheet` has
    /// them when it is another one, and `rows` are those that came along when a filter hides some.
    Carry {
        from: Rect,
        to: Rect,
        #[serde(default)]
        rows: Option<Vec<u32>>,
        #[serde(default)]
        sheet: Option<String>,
        /// Leaves the rows of `to` alone that a filter hides.
        #[serde(default)]
        seen: bool,
        /// Only what cells look like, and not what they accept.
        #[serde(default)]
        look: bool,
        /// Other blocks that go at the same time, so that each is read as it was before.
        #[serde(default)]
        more: Vec<Block>,
    },
    /// Makes a table of cells. Without `headers`, a row for them is put above.
    Table {
        range: Rect,
        headers: bool,
    },
    /// Puts a chart that was copied on the sheet, as its file has it.
    #[serde(rename = "putChart")]
    PutChart {
        chart: Value,
        cell: At,
    },
    /// Changes a table, by its id.
    Retable {
        table: String,
        #[serde(flatten)]
        to: listed::Changed,
    },
    /// Chooses which rows of a table show, by one of its columns. No filter lets all of them, and no
    /// column means every column.
    Filter {
        table: String,
        #[serde(default)]
        column: Option<String>,
        #[serde(default)]
        filter: Option<filter::NewFilter>,
    },
    /// Puts the rows of a table in the order of a column.
    Sort {
        table: String,
        column: String,
        #[serde(default)]
        descending: bool,
    },
    /// Puts the rows of plain cells in the order of a column of the sheet, by its number.
    #[serde(rename = "sortCells")]
    SortCells {
        range: Rect,
        col: u32,
        #[serde(default)]
        descending: bool,
    },
    /// Leaves the cells of a table, which is one no more.
    Untable {
        table: String,
    },
    /// Makes a chart of cells and puts it beside them. Of one cell, it takes those around it.
    Chart {
        range: Rect,
        /// Other blocks of cells that go in it, such as a column that stands apart.
        #[serde(default)]
        more: Vec<Rect>,
        kind: ChartKind,
    },
    /// Makes a small chart of each row of numbers, in the cells beside them.
    Sparks {
        range: Rect,
        kind: SparkKind,
    },
    /// Changes how a floating chart looks, or which cells it draws.
    Rechart {
        float: String,
        to: Rechart,
    },
    /// Keeps the first rows and columns in sight while the rest scrolls. None of either lets all scroll.
    Freeze {
        rows: u32,
        cols: u32,
    },
    /// Moves a floating chart to a cell, or gives it another size.
    Place {
        float: String,
        cell: At,
        width: f64,
        height: f64,
    },
    /// Takes a floating chart away. One that a dashboard shows too stays there.
    Lift {
        float: String,
    },
}

/// A conditional format as the page has it: as in the file, but its style is spelled out.
#[derive(Clone, Debug, Deserialize)]
pub struct NewRule {
    pub(crate) range: Rect,
    pub(crate) rule: Json<String, Value>,
}

/// Rows or columns at one level of the outline, where 0 is outside every group.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Run {
    pub from: u32,
    pub to: u32,
    pub level: u8,
    #[serde(default)]
    pub closed: bool,
}

/// Changes to the sheets themselves, as `SheetsEdit` in `canvas/src/workbook.ts` has them.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SheetsEdit {
    Add {
        id: String,
        name: String,
        at: Option<usize>,
    },
    /// Puts a copy of a sheet after it.
    Duplicate {
        from: String,
        id: String,
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Move {
        id: String,
        to: usize,
    },
    Hide {
        id: String,
        hidden: bool,
    },
    Remove {
        id: String,
    },
    /// Takes away a walkthrough that the workbook keeps.
    DropWalk {
        id: String,
    },
    /// Calls the workbook something else. Its folder keeps its name.
    Title {
        name: String,
    },
    /// Makes a name for cells or a formula, or changes the one that `was` is. Without `name` it goes.
    Name {
        #[serde(default)]
        was: Option<String>,
        #[serde(default)]
        name: Option<String>,
        /// What it stands for, as a person types it: `Inputs!B2`, or a formula with its `=`.
        #[serde(default)]
        to: Option<String>,
        /// The sheet that `was` belongs to, when it is not for all of them.
        #[serde(default)]
        scope: Option<String>,
    },
}

/// Whether a change is in no file and no one's to take back.
fn is_aside(change: &Change) -> bool {
    [wire::RESULTS, wire::CLAUDE, wire::WALK].contains(&change.map.as_str())
}

/// One thing the person did, or took back.
struct Step {
    /// The sheet it was done on, for the page to show when it is taken back.
    sheet: Option<String>,
    /// Its place in the log.
    at: u64,
    /// Whether it takes back a change of Claude's, or brings one back that was.
    of_claude: bool,
}

/// What came of taking back a step.
struct TakenBack {
    /// The step that undoes this one. None when it was left as it is, since others built on it.
    step: Option<Step>,
    /// Whether a part of it stays, since someone wrote over it.
    kept: bool,
}

/// What came of taking back a change of Claude's.
#[derive(Debug, PartialEq, Serialize)]
pub struct ClaudeUndone {
    /// The sheet that shows it.
    pub sheet: Option<String>,
    /// How much of it was left as it is, since it was changed after that.
    pub left: Left,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Left {
    None,
    Some,
    All,
}

/// What of the person's was not done again after a lost connection.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct LeftOut {
    /// The cells, as `Plan!B4`.
    pub cells: Vec<String>,
    /// Whether there is something that is no cell.
    pub others: bool,
    /// How many cells were in rows or columns that did not come back either.
    pub unplaced: usize,
}

/// A day or a time in a cell.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Moment {
    /// As it shows. None when typing just that would give another one, as with a month alone.
    pub text: Option<String>,
}

/// One change to the document, by anyone.
struct Logged {
    at: u64,
    mine: bool,
    when: Instant,
    changes: Vec<Change>,
}

/// One cell as the grid draws it, `CellView` in `grid/src/model.ts`.
#[derive(Debug, PartialEq, Serialize)]
pub struct View {
    text: String,
    /// The text piece by piece, when some of its words have a look of their own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<words::Run>,
    /// The color that the number format gives this value, such as `[Red]`, over the cell's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    /// Shorter ways to write a plain number, for a column that is too narrow for the text.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shorter: Vec<String>,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<CellStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    /// The format that the cell itself was given, for a copy to take along.
    #[serde(rename = "formatName", skip_serializing_if = "Option::is_none")]
    format_name: Option<String>,
    /// Where it leads: its own link, or the address that it holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    /// The link that the cell itself was given, for a copy to take along.
    #[serde(rename = "ownLink", skip_serializing_if = "Option::is_none")]
    own_link: Option<String>,
    /// What a formula comes to, as a person would type it, to paste it as a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    /// The part of a table that it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    table: Option<&'static str>,
    /// What the sheet's rules do to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    mark: Option<Mark>,
}

/// A workbook open in a page.
pub struct Page {
    doc: Doc,
    session: Session,
    locale: Locale,
    /// Starts the ids of new rows and columns, so that no other writer picks the same ones.
    mark: String,
    /// How many of them were given out.
    given: u64,
    /// The person's changes that the server does not have yet, as updates.
    waiting: VecDeque<Vec<u8>>,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// Claude's own changes since the page connected, which the person can take back as well.
    claude: Vec<Step>,
    /// Everything since the oldest step that can be taken back.
    log: VecDeque<Logged>,
    /// The next place in the log.
    next: u64,
    /// When the connection was lost.
    lost: Option<Instant>,
    /// The step that last set a control, which a drag goes on with.
    dragged: Option<u64>,
}

impl Page {
    /// `chance` is a random number, one for each page.
    pub fn new(mut session: Session, locale: Locale, chance: u64) -> Self {
        // Seven places leave four for the count, since an id has eleven at most after its letter.
        // The first is a letter other than `x`, which the format gives out itself.
        let first = char::from(b'a' + (chance % 23) as u8);
        let mark = format!("{first}{}", base36(chance / 23 % 36u64.pow(6), 6));
        session.call(&mark);
        let (doc, done, undone) = (Doc::new(), Vec::new(), Vec::new());
        let waiting = VecDeque::new();
        Self {
            doc,
            session,
            locale,
            mark,
            given: 0,
            waiting,
            done,
            undone,
            claude: Vec::new(),
            log: VecDeque::new(),
            next: 0,
            lost: None,
            dragged: None,
        }
    }

    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Takes in an update from the server. True when it changed anything. There can be something to
    /// [`send`](Self::send) after it.
    pub fn receive(&mut self, update: &[u8]) -> Result<bool, Refused> {
        let changes = self.take_in(update)?;
        let changed = !changes.is_empty();
        if let Some(signed) = changes.iter().find(|change| change.map == wire::CLAUDE) {
            self.signed(signed, &changes);
        }
        self.note(changes, false);
        Ok(changed)
    }

    /// Makes a step of a change that Claude signed. When it did not come alone, nobody can tell what of it
    /// is Claude's, and the ones before it are not the last any more.
    fn signed(&mut self, signed: &Change, changes: &[Change]) {
        let read = |text: &Option<String>| text.as_deref().and_then(Signature::read);
        let entries = || changes.iter().filter(|change| !is_aside(change));
        let (Some(now), last) = (read(&signed.after), read(&signed.before)) else { return };
        if now.changes != entries().count() || !now.follows(last.as_ref()) {
            self.claude.clear();
        } else if entries().any(can_go_back) {
            let sheet = entries().find_map(|change| back::sheet_changed(&self.session, change));
            // Before its changes are in the log, which drops what is no step's.
            self.remember(Step { sheet, at: self.next, of_claude: true });
        }
    }

    fn remember(&mut self, step: Step) {
        self.claude.push(step);
        if self.claude.len() > MOST_STEPS {
            self.claude.remove(0);
        }
    }

    fn take_in(&mut self, update: &[u8]) -> Result<Vec<Change>, Refused> {
        let bad = |e: String| Refused(format!("An update from the server does not read: {e}."));
        let update = Update::decode_v1(update).map_err(|e| bad(e.to_string()))?;
        let mut txn = self.doc.transact_mut();
        txn.apply_update(update).map_err(|e| bad(e.to_string()))?;
        drop(txn);
        Ok(self.session.pull(&self.doc))
    }

    /// Says that the connection is gone.
    pub fn lose(&mut self) {
        self.lost.get_or_insert_with(Instant::now);
    }

    /// What the server may not have of what the person did: a list of changes for each time they changed
    /// something. A page can keep it, for [`redo_kept`](Self::redo_kept) in another one.
    pub fn unsent(&self) -> Vec<Vec<Change>> {
        self.unsent_from(0)
    }

    fn unsent_from(&self, first: u64) -> Vec<Vec<Change>> {
        // What someone else changed after the person arrived with theirs before it.
        let answered = |logged: &Logged| {
            let later = self.log.iter().filter(|l| l.at > logged.at && !l.mine);
            later.flat_map(|l| &l.changes).any(|theirs| {
                logged
                    .changes
                    .iter()
                    .any(|own| !is_moves(own) && (&own.map, &own.key) == (&theirs.map, &theirs.key))
            })
        };
        let recent = self.log.iter().filter(|logged| logged.at >= first);
        let unsure = recent.filter(|logged| self.unsure(logged) && !answered(logged));
        unsure.map(|logged| logged.changes.clone()).collect()
    }

    /// Of [`unsent`](Self::unsent), what the server can have received and not saved, when it stopped as
    /// the connection was lost: the last changes, up to a pause that was long enough to save.
    pub fn unsaved(&self) -> Vec<Vec<Change>> {
        let mut since = self.lost.unwrap_or_else(Instant::now);
        let recent = self.log.iter().rev().take_while(|logged| {
            let is_recent = since.saturating_duration_since(logged.when) < SAVED;
            since = since.min(logged.when);
            is_recent
        });
        self.unsent_from(recent.last().map_or(self.next, |logged| logged.at))
    }

    /// Does again what a page kept that closed before the server had it. Each can be taken back. Gives
    /// what was left out, as [`restart`](Self::restart) does.
    pub fn redo_kept(&mut self, kept: Vec<Vec<Change>>) -> LeftOut {
        let from = self.next;
        let left = self.again(kept);
        for at in from..self.next {
            let Some(logged) = self.log.iter().find(|logged| logged.at == at) else { continue };
            let sheet =
                logged.changes.iter().find_map(|change| back::sheet_changed(&self.session, change));
            self.done.push(Step { sheet, at, of_claude: false });
        }
        left
    }

    /// Starts again from the server's whole document, after a lost connection. The person's steps
    /// can still be taken back, and what they did since then, or so shortly before that it never arrived,
    /// is done again. Gives what was left out, because someone else changed the same meanwhile.
    pub fn restart(&mut self, update: &[u8]) -> Result<LeftOut, Refused> {
        self.lose();
        let unsure = self.unsent();
        self.lost = None;
        self.doc = Doc::new();
        self.waiting.clear();
        // What came meanwhile is in one piece, and not only Claude's.
        let news = self.take_in(update)?;
        if news.iter().any(|change| change.map == wire::CLAUDE && change.after.is_some()) {
            // Claude's last change came while the page was away, so the ones before it are not the last.
            self.claude.clear();
        }
        self.note(news, false);
        Ok(self.again(unsure))
    }

    /// Does the person's changes again where nobody changed the same meanwhile, and says where they did.
    fn again(&mut self, unsure: Vec<Vec<Change>>) -> LeftOut {
        // What each entry was in the end, for the person.
        let meant: BTreeMap<_, _> = (unsure.iter().flatten().filter(|change| !is_moves(change)))
            .map(|change| ((change.map.clone(), change.key.clone()), change.clone()))
            .collect();
        for changes in unsure {
            let now = |change: &Change| self.session.wire().get(&change.map, &change.key);
            let missing: Vec<Change> = changes
                .iter()
                .filter(|change| now(change) != change.after.as_ref())
                .cloned()
                .collect();
            let (moves, missing): (Vec<Change>, Vec<Change>) =
                missing.into_iter().partition(is_moves);
            // Where the server has something else again, someone has been there since. Cells stand alone,
            // and the parts of anything else go together or not at all.
            // A step can bring back a row with what is in it.
            let brings = |sheet: &str| {
                let own = |key: &str| key.split('/').next() == Some(sheet);
                changes.iter().any(|c| c.map == wire::SHEETS && own(&c.key))
            };
            let has_no_place =
                |c: &Change| self.is_unplaced(c) && !sheet_of(&c.map).is_some_and(brings);
            let taken = |c: &Change| now(c) != c.before.as_ref() || has_no_place(c);
            let alone = moves.is_empty() && missing.iter().all(|c| sheet_of(&c.map).is_some());
            let missing: Vec<Change> = match alone {
                true => missing.into_iter().filter(|c| !taken(c)).collect(),
                false if missing.iter().any(taken) => continue,
                false => missing,
            };
            if missing.is_empty() {
                continue;
            }
            let moves = moves.iter().take(1).map(|_| self.session.new_moves());
            let missing: Vec<Change> = moves.chain(missing).collect();
            self.write(missing);
        }
        let there = |change: &&Change| {
            self.session.wire().get(&change.map, &change.key) != change.after.as_ref()
        };
        let mut left = LeftOut::default();
        for change in meant.values().filter(there) {
            match self.cell_of(change) {
                None if self.is_unplaced(change) => {
                    left.unplaced += usize::from(change.after.is_some());
                }
                Some(cell) => left.cells.push(cell),
                None => left.others = true,
            }
        }
        left
    }

    /// Whether a change is about a cell in a row or a column that its sheet does not have, such as one that
    /// was inserted without a connection and not again after it.
    fn is_unplaced(&self, change: &Change) -> bool {
        let sheet = sheet_of(&change.map);
        sheet.is_some_and(|sheet| self.session.wire().axes(sheet).pos(&change.key).is_none())
    }

    /// The cell that a change is about, as a formula writes it. None for anything else.
    fn cell_of(&self, change: &Change) -> Option<String> {
        let sheet = sheet_of(&change.map)?;
        let pos = self.session.wire().axes(sheet).pos(&change.key)?;
        Some(self.session.address(sheet, CellRange::new(pos, pos)))
    }

    /// Writes changes of the person's into the document, to send and to take back.
    fn write(&mut self, changes: Vec<Change>) -> u64 {
        let mut txn = self.doc.transact_mut_with(ORIGIN_PERSON);
        self.session.write(&mut txn, &changes);
        self.waiting.push_back(txn.encode_update_v1());
        drop(txn);
        self.note(changes, true)
    }

    /// Keeps a change in the log, and gives its place there.
    fn note(&mut self, mut changes: Vec<Change>, mine: bool) -> u64 {
        // Answers from data files are no one's change, and can be long.
        changes.retain(|change| !is_aside(change));
        let at = self.next;
        if !changes.is_empty() {
            self.next += 1;
            self.log.push_back(Logged { at, mine, when: Instant::now(), changes });
        }
        self.forget();
        while self.log.len() > MOST_LOGGED && !self.log.front().is_some_and(|l| self.unsure(l)) {
            // The oldest step goes.
            let all = [&mut self.done, &mut self.undone, &mut self.claude].into_iter();
            let oldest = all.filter(|steps| !steps.is_empty()).min_by_key(|steps| steps[0].at);
            let Some(steps) = oldest else { break };
            steps.remove(0);
            self.forget();
        }
        at
    }

    /// Whether the server may not have this yet.
    fn unsure(&self, logged: &Logged) -> bool {
        logged.mine
            && match self.lost {
                Some(lost) => lost.saturating_duration_since(logged.when) < UNSURE,
                None => logged.when.elapsed() < UNSURE,
            }
    }

    /// Drops what is older than every step, except what the server may not have yet.
    fn forget(&mut self) {
        let steps = self.done.iter().chain(&self.undone).chain(&self.claude);
        let oldest = steps.map(|step| step.at).min().unwrap_or(self.next);
        while self.log.front().is_some_and(|l| l.at < oldest && !self.unsure(l)) {
            self.log.pop_front();
        }
    }

    /// The next of the person's changes to send to the server, as an update.
    pub fn send(&mut self) -> Option<Vec<u8>> {
        self.waiting.pop_front()
    }

    // What the page shows

    /// What of the workbook is there to see.
    fn shown(&self) -> Shown<'_> {
        Shown::of(&self.session)
    }

    /// The same as [`Shown::workbook`], and which steps can be taken.
    pub fn workbook(&self) -> Value {
        let mut book = self.shown().workbook();
        book["canUndo"] = (!self.done.is_empty()).into();
        book["canRedo"] = (!self.undone.is_empty()).into();
        book["canUndoClaude"] = (!self.claude.is_empty()).into();
        book
    }

    pub fn sheet(&self, id: &str) -> Option<Value> {
        self.shown().sheet(id)
    }

    pub fn views(&self, sheet: &str, at: Rect) -> Vec<(u32, u32, View)> {
        self.shown().views(sheet, at)
    }

    pub fn input(&self, sheet: &str, at: At) -> String {
        self.shown().input(sheet, at)
    }

    pub fn summary(&self, sheet: &str, ranges: &[Rect]) -> Value {
        self.shown().summary(sheet, ranges)
    }

    fn format_of(&self, line: &CellLine) -> Option<&NumberFormat> {
        self.shown().format_of(line)
    }

    /// A chart as its file has it, to copy.
    pub fn chart_file(&self, id: &str) -> Option<&Value> {
        self.session.files().parts.get(&format!("charts/{id}.json"))
    }

    /// A day or a time in a cell, for replacing a part of what it shows. None for any other cell.
    pub fn moment(&self, sheet: &str, at: At) -> Option<Moment> {
        let line = self.session.cells(sheet).get(&CellPos::new(at.row, at.col))?;
        let format = self.session.shown_in(Some(line));
        entry::is_moment(&line.content, format).then(|| Moment {
            text: format.and_then(|f| entry::moment_shown(&line.content, f, self.locale)),
        })
    }

    /// What a cell with a day or a time is to hold once this is typed there. None when that is neither.
    pub fn moment_typed(&self, sheet: &str, at: At, text: &str) -> Option<String> {
        let line = self.session.cells(sheet).get(&CellPos::new(at.row, at.col))?;
        let format = self.session.shown_in(Some(line))?;
        entry::moment_typed(text, &line.content, format, self.locale)
    }

    /// What can be chosen in a cell.
    pub fn choices(&self, sheet: &str, at: At) -> Vec<Choice> {
        let pos = CellPos::new(at.row, at.col);
        let own = limits::choices(&self.session, sheet, pos);
        if own.is_empty() { listed::totals(&self.session, sheet, pos) } else { own }
    }

    /// The values of a table's column, for the menu of its header.
    /// With `words`, only those that show them.
    pub fn column(&self, sheet: &str, table: &str, column: &str, words: &str) -> Option<Value> {
        filter::column(&self.session, sheet, table, column, words)
    }

    /// What is typed in a cell, with the `=` that it stands for when it is a formula without one, such as
    /// `+A1*2`, and without the points between thousands where people write those.
    pub fn entered(&self, sheet: &str, at: At, input: &str) -> String {
        let format = self.session.cells(sheet).get(&CellPos::new(at.row, at.col));
        let format = format.and_then(|line| self.format_of(line));
        let is_text =
            input.trim_start().starts_with('\'') || format.is_some_and(NumberFormat::is_text);
        // A cell with decimals shows them after a point, so one there is no mark between thousands.
        let line = self.session.cells(sheet).get(&CellPos::new(at.row, at.col));
        let has_point =
            matches!(line.map(|line| &line.content), Some(Content::Number(n)) if n.fract() != 0.0);
        if self.locale.decimal_comma
            && !is_text
            && !has_point
            && let Some(plain) = entry::thousands(input)
        {
            return plain;
        }
        let content = || entry::read(input, format, self.locale).content;
        let formula = (!is_text).then(|| typed::as_formula(&self.session, &content()));
        formula.flatten().unwrap_or_else(|| input.to_string())
    }

    /// Why a cell does not take what is typed in it, if it does not.
    pub fn refusal(&self, sheet: &str, at: At, input: &str) -> Option<String> {
        let pos = CellPos::new(at.row, at.col);
        limits::refusal(&self.session, sheet, pos, input, self.locale)
    }

    /// What a cell would show in each of these formats, given by their Excel codes. Where the cell holds
    /// something of another sort, such as a text or an amount for a date format, it is an example.
    pub fn examples(&self, sheet: &str, at: At, codes: &[String], exact: bool) -> Vec<String> {
        let pos = CellPos::new(at.row, at.col);
        let line = self.session.cells(sheet).get(&pos);
        let own = line.and_then(|line| match (&line.format, &line.content) {
            (None, Content::Date(_)) => Some(true),
            _ => self.format_of(line).map(NumberFormat::is_date),
        });
        let is_date = own.unwrap_or(false);
        let value = match self.session.value(sheet, pos) {
            CellValue::Number(n) => Some(n),
            _ => None,
        };
        let day = Date::from_ymd(self.locale.year, 3, 31).map_or(0.0, Date::serial);
        let show = |code: &String| {
            let Ok(format) = NumberFormat::parse(code) else { return String::new() };
            let n = value.filter(|_| exact || format.is_date() == is_date).unwrap_or_else(|| {
                if format.is_date() {
                    day + 0.604_166_67
                } else if format.is_percent() {
                    0.125
                } else {
                    1234.5
                }
            });
            format.show(&CellValue::Number(n)).text
        };
        codes.iter().map(show).collect()
    }

    /// The number that a text means when it is typed for a cell, which its key names: "30%" is 0.3.
    pub fn number_for(&self, key: &str, text: &str) -> Result<f64, Refused> {
        let Some((sheet, cell)) = self.session.cell_at(key) else {
            return Err(Refused("This cell is not in the workbook any more.".into()));
        };
        let line = self.session.cells(&sheet).get(&cell);
        let format = line.and_then(|line| self.format_of(line));
        match entry::read(text.trim(), format, self.locale).content {
            Content::Number(n) => Ok(n),
            Content::Date(date) => Ok(date.serial()),
            _ => Err(Refused("A goal is a number, as you would type it in the cell.".into())),
        }
    }

    // What the person does

    fn step(
        &mut self,
        sheet: Option<&str>,
        change: impl FnOnce(&mut Draft) -> Result<(), Refused>,
    ) -> Result<(), Refused> {
        let mut txn = self.doc.transact_mut_with(ORIGIN_PERSON);
        let ((), changes) = self.session.change(&mut txn, change)?;
        if changes.is_empty() {
            return Ok(());
        }
        self.waiting.push_back(txn.encode_update_v1());
        drop(txn);
        let at = self.note(changes, true);
        self.push_step(Step { sheet: sheet.map(str::to_string), at, of_claude: false });
        Ok(())
    }

    /// A new step to take back, whose changes are in the log.
    fn push_step(&mut self, step: Step) {
        self.undone.clear();
        self.done.push(step);
        if self.done.len() > MOST_STEPS {
            self.done.remove(0);
        }
        self.forget();
    }

    /// Makes edits to one sheet, as one step.
    pub fn apply(&mut self, sheet: &str, edits: Vec<SheetEdit>) -> Result<(), Refused> {
        self.apply_together(vec![(sheet.to_string(), edits)])
    }

    /// Makes edits to some sheets, as one step, which shows the first of them when it is taken back.
    pub fn apply_together(
        &mut self,
        changes: Vec<(String, Vec<SheetEdit>)>,
    ) -> Result<(), Refused> {
        if changes.iter().any(|(sheet, _)| self.session.index(sheet).is_none()) {
            return Err(Refused("This sheet is not there any more.".into()));
        }
        let first = changes.first().map(|(sheet, _)| sheet.clone());
        let (locale, mark) = (self.locale, self.mark.clone());
        let mut given = self.given;
        let formulas = typed_formulas(&changes);
        let done = self.step(first.as_deref(), |draft| {
            for (sheet, edits) in changes {
                let sheet = sheet.as_str();
                // What comes with other edits, as a copy does, brings its own look.
                let alone = edits.iter().filter(|edit| !is_link(edit)).count() == 1;
                let mut edits = edits.into_iter();
                while let Some(edit) = edits.next() {
                    match edit {
                        SheetEdit::Set { mut cells, fill } => {
                            // A fill goes past the rows that a filter hides, as in Excel.
                            if let Some(over) = fill.map(|fill| fill.target.range()) {
                                let seen = filter::seen(draft, sheet, over);
                                if seen != [over] {
                                    cells.retain(|at| {
                                        seen.iter()
                                            .any(|part| part.contains(CellPos::new(at.row, at.col)))
                                    });
                                }
                            }
                            let held =
                                || cells.iter().filter(|at| !at.input.is_empty() && inside(at));
                            let places =
                                held().map(|at| CellRange::cell(CellPos::new(at.row, at.col)));
                            if let (None, Some(range)) = (&fill, places.reduce(around)) {
                                let inputs = held().map(|at| at.input.as_str());
                                listed::grow(draft, sheet, range, inputs)?;
                            }
                            let bounds = match &fill {
                                Some(fill) => Some(fill.target.range()),
                                None => bounds(&cells),
                            };
                            let filled =
                                fill.as_ref().map(|f| (f.source.range(), f.target.range()));
                            let new = match (&fill, alone) {
                                (None, true) => {
                                    let typed = held().map(|at| CellPos::new(at.row, at.col));
                                    extend::empty(draft, sheet, typed)?
                                }
                                _ => Vec::new(),
                            };
                            set(draft, sheet, cells, fill, (locale, alone))?;
                            if let Some((range, target)) = filled {
                                let copied = carry::Copied { range, rows: None };
                                let inside =
                                    target.contains(range.start) && target.contains(range.end);
                                carry::fill(draft, sheet, &copied, target, inside);
                            }
                            extend::totals(draft, sheet, &new)?;
                            extend::column(draft, sheet, &new)?;
                            bounds.map_or(Ok(()), |at| headers(draft, sheet, at))?;
                        }
                        SheetEdit::Clear { ranges } => {
                            // Rows that a filter hides keep what nobody sees going.
                            for range in ranges {
                                for range in filter::seen(draft, sheet, range.range()) {
                                    clear(draft, sheet, range);
                                    headers(draft, sheet, range)?;
                                }
                            }
                        }
                        SheetEdit::Move { from, to } => {
                            let (from, to) = (from.range(), CellPos::new(to.row, to.col));
                            // The first cell of a merged one takes over what another one held.
                            let into = |range: &Rect| {
                                let range = range.range();
                                range.start == to
                                    && range.contains(from.start)
                                    && range.contains(from.end)
                            };
                            let merging = edits.as_slice().iter().any(|edit| match edit {
                                SheetEdit::Merge { ranges } => ranges.iter().any(into),
                                _ => false,
                            });
                            let way = if merging { Moving::Merging } else { Moving::Cells };
                            relocate_cells(draft, sheet, from, to, way)?;
                        }
                        SheetEdit::Look { ranges, role, format, style, link, all } => {
                            let link = link.map(|to| to.map(|to| linked(&to)).transpose());
                            let link = link.transpose()?;
                            let format = name_format(draft, format)?;
                            let look = Dress { role, format, style, link };
                            for range in ranges.into_iter().map(Rect::range) {
                                let parts = match all {
                                    true => vec![range],
                                    false => filter::seen(draft, sheet, range),
                                };
                                for range in parts {
                                    dress(draft, sheet, range, &look)?;
                                }
                            }
                        }
                        SheetEdit::Insert { axis, at, count } => {
                            let ids = (given..).map(|n| format!("{mark}{}", base36(n, 1)));
                            insert(draft, sheet, axis, at, count, ids)?;
                            given += u64::from(count);
                            if axis == Axis::Row && count > 0 {
                                extend::calculated(draft, sheet, at, count)?;
                            }
                        }
                        SheetEdit::Remove { axis, from, to } => {
                            let (from, to) = (from.min(to).max(1), from.max(to));
                            if axis == Axis::Col || to > MAX_ROWS {
                                remove(draft, sheet, axis, (from, to))?;
                                continue;
                            }
                            let parts = filter::to_remove(draft, sheet, from, to);
                            if parts.is_empty() {
                                return Err(Refused(
                                    "A filter hides these rows. Show them first to delete them."
                                        .into(),
                                ));
                            }
                            for part in parts.into_iter().rev() {
                                remove(draft, sheet, axis, part)?;
                            }
                        }
                        SheetEdit::Resize { axis, from, to, size } => {
                            bands(draft, sheet, axis, |list, most, read, write| {
                                let lines = (from.min(to).max(1), from.max(to).min(most));
                                // Dragged to nothing hides, and to any size shows again what was
                                // hidden so. A filter still hides its rows.
                                if size.is_some_and(|size| size <= 0.0) {
                                    return set_hidden(list, lines, true, read, write);
                                }
                                change_bands(list, lines, read, write, &|band| {
                                    band.shift_remove("hidden");
                                    if size.is_none() {
                                        band.shift_remove("size");
                                    }
                                });
                                if let Some(size) = size {
                                    set_size(list, lines, size.clamp(1.0, 2000.0), read, write);
                                }
                            })?;
                        }
                        SheetEdit::Hide { axis, from, to, hidden } => {
                            bands(draft, sheet, axis, |list, most, read, write| {
                                let lines = (from.min(to).max(1), from.max(to).min(most));
                                set_hidden(list, lines, hidden, read, write);
                            })?;
                        }
                        SheetEdit::Outline { axis, runs } => {
                            bands(draft, sheet, axis, |list, most, read, write| {
                                for run in runs {
                                    let lines = (
                                        run.from.min(run.to).max(1),
                                        run.from.max(run.to).min(most),
                                    );
                                    set_level(
                                        list,
                                        lines,
                                        (run.level.min(7), run.closed),
                                        read,
                                        write,
                                    );
                                }
                            })?;
                        }
                        SheetEdit::Merge { ranges } => {
                            let ranges: Vec<CellRange> =
                                ranges.into_iter().map(Rect::range).collect();
                            merge(draft, sheet, &ranges)?;
                        }
                        SheetEdit::Unmerge { ranges } => {
                            let ranges: Vec<CellRange> =
                                ranges.into_iter().map(Rect::range).collect();
                            merges::split(draft, sheet, &ranges);
                        }
                        SheetEdit::Rule { at, rule, add } => {
                            set_rule(draft, sheet, (at, add), rule, locale)?
                        }
                        SheetEdit::Rank { from, to } => rules(draft, sheet, |list| {
                            if from < list.len() {
                                let rule = list.remove(from);
                                list.insert(to.min(list.len()), rule);
                            }
                        })?,
                        SheetEdit::Limit { at, ranges, limit } => {
                            let ranges: Vec<CellRange> =
                                ranges.into_iter().map(Rect::range).collect();
                            limits::set(draft, sheet, at, &ranges, limit, locale)?
                        }
                        SheetEdit::Carry { from, to, rows, sheet: other, seen, look, more } => {
                            let blocks = [Block { from, to, rows }].into_iter().chain(more);
                            let blocks: Vec<_> = blocks
                                .map(|Block { from, to, rows }| {
                                    let (range, to) = (from.range(), to.range());
                                    let changed = match seen {
                                        true => filter::seen(draft, sheet, to),
                                        false => vec![to],
                                    };
                                    (carry::Copied { range, rows }, to, changed)
                                })
                                .collect();
                            let other = other.as_deref().unwrap_or(sheet);
                            let lists: &[&str] = match look {
                                true => &["conditional"],
                                false => &carry::LISTS,
                            };
                            carry::along(draft, sheet, other, &blocks, lists);
                        }
                        SheetEdit::PutChart { chart, cell } => {
                            let session = draft.session();
                            let cell = CellPos::new(
                                cell.row.clamp(1, MAX_ROWS),
                                cell.col.clamp(1, MAX_COLS),
                            );
                            let at = session.address(sheet, CellRange::cell(cell));
                            let bad = || Refused("There is no chart to paste.".into());
                            let Value::Object(mut chart) = chart else { return Err(bad()) };
                            chart.shift_remove("version");
                            let mut place = json!({ "cell": at });
                            for side in ["width", "height"] {
                                let was = chart.get("place").and_then(|place| place.get(side));
                                place[side] = was.cloned().unwrap_or_default();
                            }
                            chart.insert("place".into(), place);
                            let taken = paths(draft);
                            let taken = |id: &str| taken.contains(&format!("charts/{id}.json"));
                            let (id, file) = show::new_chart(session, chart.into(), taken)?;
                            let Value::Object(file) = file else { return Err(bad()) };
                            draft.part(&format!("charts/{id}.json")).extend(file);
                        }
                        SheetEdit::Table { range, headers } => {
                            let id = format!("{mark}{}", base36(given, 1));
                            given += 1;
                            let ids = [id].into_iter();
                            listed::make(draft, sheet, range.range(), headers, None, ids)?;
                        }
                        SheetEdit::Retable { table, to } => {
                            let id = format!("{mark}{}", base36(given, 1));
                            given += 1;
                            listed::change(draft, sheet, &table, to, [id].into_iter())?;
                        }
                        SheetEdit::Filter { table, column, filter } => {
                            filter::set(draft, sheet, &table, column.as_deref(), filter)?;
                        }
                        SheetEdit::Sort { table, column, descending } => {
                            filter::sort(draft, sheet, &table, &[(&column, descending)])?;
                        }
                        SheetEdit::SortCells { range, col, descending } => {
                            filter::sort_cells(draft, sheet, range.range(), &[(col, descending)])?;
                        }
                        SheetEdit::Untable { table } => listed::release(draft, sheet, &table)?,
                        SheetEdit::Chart { range, more, kind } => {
                            let charts = paths(draft).into_iter().filter_map(|path| {
                                let id = path.strip_prefix("charts/")?.strip_suffix(".json")?;
                                Some((id.to_string(), now(draft, &path)?.clone()))
                            });
                            let charts = charts.collect();
                            let parts = parts_of(range, more);
                            let (id, file) =
                                sketch::over(draft.session(), sheet, &parts, kind, &charts)?;
                            if let Value::Object(file) = file {
                                *draft.part(&format!("charts/{id}.json")) = file;
                            }
                        }
                        SheetEdit::Sparks { range, kind } => {
                            let made = sketch::sparks(draft.session(), sheet, range.range(), kind)?;
                            let typed = made.into_iter().map(|(at, spark)| Typed {
                                row: at.row,
                                col: at.col,
                                input: spark.formula(),
                                words: None,
                            });
                            set(draft, sheet, typed.collect(), None, (locale, false))?;
                        }
                        SheetEdit::Rechart { float, to } => {
                            floating(draft, sheet, &float)?;
                            let path = format!("charts/{float}.json");
                            let was = now(draft, &path).cloned().unwrap_or_default();
                            let fields = rechart::change(draft.session(), sheet, &was, to)?;
                            let file = draft.part(&path);
                            for (key, value) in fields {
                                match value {
                                    Value::Null => file.shift_remove(&key),
                                    value => file.insert(key, value),
                                };
                            }
                        }
                        SheetEdit::Freeze { rows, cols } => {
                            if rows >= MAX_ROWS || cols >= MAX_COLS {
                                return Err(Refused("Some of the sheet has to scroll.".into()));
                            }
                            let settings = draft.part(&format!("sheets/{sheet}.json"));
                            match (rows, cols) {
                                (0, 0) => settings.shift_remove("freeze"),
                                _ => settings
                                    .insert("freeze".into(), json!({ "rows": rows, "cols": cols })),
                            };
                        }
                        SheetEdit::Place { float, cell, width, height } => {
                            let whole = |side: f64| match side.is_finite() {
                                true => side.round().clamp(*SIDES.start(), *SIDES.end()) as u32,
                                false => *SIDES.start() as u32,
                            };
                            let cell = CellPos::new(
                                cell.row.clamp(1, MAX_ROWS),
                                cell.col.clamp(1, MAX_COLS),
                            );
                            let place = floating(draft, sheet, &float)?;
                            place.insert("cell".into(), cell.to_string().into());
                            for (name, side) in [("width", width), ("height", height)] {
                                // A file may hold a size that dragging does not give.
                                if place.get(name).and_then(Value::as_f64) != Some(side) {
                                    place.insert(name.into(), whole(side).into());
                                }
                            }
                        }
                        SheetEdit::Lift { float } => {
                            floating(draft, sheet, &float)?;
                            let path = format!("charts/{float}.json");
                            if show::shown_by(draft.session(), &float).is_empty() {
                                draft.drop_part(&path);
                            } else {
                                draft.part(&path).shift_remove("place");
                            }
                        }
                    }
                }
            }
            Ok(())
        });
        self.given = given;
        if let (Ok(()), Some((sheet, cells))) = (&done, formulas) {
            self.widen(&sheet, &cells)?;
        }
        done
    }

    /// Makes room for what formulas came to, as part of the step that typed them.
    fn widen(&mut self, sheet: &str, cells: &[CellPos]) -> Result<(), Refused> {
        let held = self.session.cells(sheet);
        let lines: Vec<_> =
            cells.iter().filter_map(|at| Some((*at, held.get(at)?.clone()))).collect();
        let mut txn = self.doc.transact_mut_with(ORIGIN_PERSON);
        let ((), changes) = self.session.change(&mut txn, |draft| {
            let session = draft.session();
            let needs = typed::widths(draft, &lines, |at| session.value(sheet, at));
            typed::make_room(draft, sheet, &needs)
        })?;
        if changes.is_empty() {
            return Ok(());
        }
        self.waiting.push_back(txn.encode_update_v1());
        drop(txn);
        let Some(step) = self.log.back_mut().filter(|logged| logged.mine) else { return Ok(()) };
        for change in changes {
            let same = |known: &&mut Change| known.map == change.map && known.key == change.key;
            match step.changes.iter_mut().find(same) {
                Some(known) => known.after = change.after,
                None => step.changes.push(change),
            }
        }
        Ok(())
    }

    /// Sets filters and controls of a dashboard, as one step. With `more` it goes on with the last one, as
    /// while a slider is dragged, so that undo takes back the whole drag.
    pub fn filter(
        &mut self,
        sheet: &str,
        values: &[(String, Value)],
        more: bool,
    ) -> Result<(), Refused> {
        let mut chosen = Vec::new();
        for (filter, value) in values {
            chosen.extend(board::choose_typed(&self.session, sheet, filter, value, self.locale)?);
        }
        let last = |page: &Self| page.done.last().map(|step| step.at);
        let was = last(self);
        let before = was.filter(|_| more && was == self.dragged);
        self.step(Some(sheet), |draft| {
            board::write(draft, chosen);
            Ok(())
        })?;
        if last(self) != was
            && let Some(before) = before
        {
            self.join(before);
        }
        // One that changed nothing leaves the step of something else as the last.
        self.dragged = last(self).filter(|_| last(self) != was || before.is_some());
        Ok(())
    }

    /// Makes the last step a part of the one before it, when nobody else changed anything between them.
    fn join(&mut self, before: u64) {
        let count = self.log.len();
        let is_next = count > 1
            && self.log[count - 2].at == before
            && self.done.last().is_some_and(|step| step.at == self.log[count - 1].at);
        if !is_next {
            return;
        }
        let (Some(last), Some(step)) = (self.log.pop_back(), self.log.back_mut()) else { return };
        step.when = last.when;
        for change in last.changes {
            let same = |known: &&mut Change| known.map == change.map && known.key == change.key;
            match step.changes.iter_mut().find(same) {
                Some(known) => known.after = change.after,
                None => step.changes.push(change),
            }
        }
        self.done.pop();
    }

    /// Changes the sheets themselves, as one step.
    pub fn arrange(&mut self, edit: SheetsEdit) -> Result<(), Refused> {
        let shown = match &edit {
            SheetsEdit::Add { id, .. }
            | SheetsEdit::Duplicate { id, .. }
            | SheetsEdit::Rename { id, .. }
            | SheetsEdit::Move { id, .. }
            | SheetsEdit::Hide { id, .. }
            | SheetsEdit::Remove { id } => Some(id.clone()),
            SheetsEdit::DropWalk { .. } | SheetsEdit::Title { .. } | SheetsEdit::Name { .. } => {
                None
            }
        };
        self.step(shown.as_deref(), |draft| arrange(draft, edit))
    }

    /// Changes the scenarios, as one step. No sheet shows it.
    pub fn scenario(&mut self, edit: ScenarioEdit) -> Result<(), Refused> {
        let locale = self.locale;
        self.step(None, |draft| scenario::edit(draft, edit, locale))
    }

    /// Takes back the person's last step that still can be, and says which sheet it was on.
    pub fn undo(&mut self) -> Option<String> {
        while let Some(step) = self.done.pop() {
            if let Some(back) = self.take_back(&step, true) {
                if let Some(back) = &back.step
                    && step.of_claude
                {
                    // Claude's change is there again, as its last.
                    self.remember(Step { sheet: step.sheet.clone(), ..*back });
                }
                self.undone.extend(back.step);
                return step.sheet;
            }
        }
        None
    }

    pub fn redo(&mut self) -> Option<String> {
        while let Some(step) = self.undone.pop() {
            if let Some(back) = self.take_back(&step, true) {
                self.claude.retain(|claude| claude.at != step.at);
                self.done.extend(back.step);
                return step.sheet;
            }
        }
        None
    }

    /// Takes back the last change that Claude made itself, as a step of the person's, so undo brings it
    /// back. What was changed since stays.
    pub fn undo_claude(&mut self) -> Option<ClaudeUndone> {
        let step = self.claude.pop()?;
        let (sheet, back) = (step.sheet.clone(), self.take_back(&step, false));
        let left = match &back {
            None | Some(TakenBack { step: None, .. }) => Left::All,
            Some(TakenBack { kept: true, .. }) => Left::Some,
            Some(_) => Left::None,
        };
        if let Some(step) = back.and_then(|back| back.step) {
            self.push_step(step);
        }
        self.forget();
        Some(ClaudeUndone { sheet, left })
    }

    /// Undoes a step around what others did since: theirs stays, and what comes back reads the cells
    /// where they are now. Gives nothing when there is nothing left to change. `last` says that the
    /// person's own later steps were all taken back already.
    fn take_back(&mut self, step: &Step, last: bool) -> Option<TakenBack> {
        let from = self.log.iter().position(|logged| logged.at == step.at)?;
        // Without others, nothing is different from what the person's last step left.
        let alone = self.log.iter().skip(from + 1).all(|logged| last && logged.mine);
        let since = self.log.iter().skip(from + 1).rev().map(|logged| &*logged.changes);
        let around = back::around(&self.session, &self.log[from].changes, since, alone, last);
        let (mut changes, kept) = match around {
            Around::Nothing => return None,
            Around::Stays => return Some(TakenBack { step: None, kept: true }),
            Around::Changes { changes, kept } => (changes, kept),
        };
        // Cells that come back have moved once more.
        let moved = self.log[from].changes.iter().any(is_moves);
        if moved {
            changes.push(self.session.new_moves());
        }
        let at = self.write(changes);
        Some(TakenBack {
            step: Some(Step { sheet: step.sheet.clone(), at, of_claude: step.of_claude }),
            kept,
        })
    }

    /// The document's content, for tests and for finding out what is wrong.
    pub fn content(&self) -> Wire {
        Wire::read(&self.doc.transact())
    }
}

/// A number in digits and small letters, with zeros in front up to a length.
fn base36(mut n: u64, least: usize) -> String {
    let mut out = Vec::new();
    while n > 0 || out.len() < least {
        out.push(char::from_digit((n % 36) as u32, 36).expect("it is below 36"));
        n /= 36;
    }
    out.iter().rev().collect()
}

/// Reads an open workbook for whoever shows it: the canvas, and the view inside a conversation, which
/// gets its answers from the engine.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    session: &'a Session,
}

impl<'a> Shown<'a> {
    pub fn of(session: &'a Session) -> Self {
        Self { session }
    }

    /// What is not on one sheet: the name, the sheets, the formats and the kit's name.
    pub fn workbook(&self) -> Value {
        let session = self.session;
        let book = &session.files().book;
        let sheets = session.order().iter().map(|id| {
            let mut sheet = json!({ "id": id, "name": session.sheet_name(id) });
            if entry_of(book, id).is_some_and(|entry| entry.get("hidden") == Some(&json!(true))) {
                sheet["hidden"] = true.into();
            }
            if board::has(session, id) {
                sheet["dashboard"] = true.into();
            }
            sheet
        });
        json!({
            "name": book.get("name").and_then(Value::as_str).unwrap_or_default(),
            "sheets": sheets.collect::<Vec<_>>(),
            "formats": session.own_formats().collect::<BTreeMap<_, _>>(),
            "kit": book.get("kit"),
            "problem": session.calc_problem(),
            "names": names::listed(session),
        })
    }

    /// The shape of one sheet: its sizes, what stays in place, what is used, and the names a formula
    /// on it can use. Nothing for a sheet that is not there.
    pub fn sheet(&self, id: &str) -> Option<Value> {
        let session = self.session;
        session.index(id)?;
        let settings = session.files().parts.get(&format!("sheets/{id}.json"));
        let get = |key: &str| settings.and_then(|settings| settings.get(key));
        let frozen = |key: &str| get("freeze").and_then(|f| f.get(key)?.as_u64()).unwrap_or(0);
        let whole = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
        let filled = session.held(id, whole).into_iter().filter(|(pos, line)| {
            line.content != Content::Blank || session.value(id, *pos) != CellValue::Blank
        });
        let used = filled.map(|(pos, _)| CellRange::cell(pos)).reduce(|a, b| CellRange {
            start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
            end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
        });
        let names = session.names().into_iter().filter(|name| match &name.sheet {
            Some(only) => only == id,
            None => true,
        });
        let names = names.map(|name| {
            let refers = name.refers.strip_prefix('=').unwrap_or(&name.refers);
            let at = target::plain(session, refers).ok().filter(|at| at.sheet == id);
            let shown = refers.replace('$', "");
            json!({ "name": name.name, "refersTo": shown, "range": at.map(|at| Rect::of(at.range)) })
        });
        let tables = session.named_tables().into_iter().map(|table| {
            let refers = session.address(&table.at.sheet, table.at.range);
            let range = (table.at.sheet == id).then(|| Rect::of(table.at.range));
            json!({ "name": table.name, "refersTo": refers, "range": range })
        });
        let floats = draw::placed(session, id).into_iter().map(|(float, place)| {
            let chart = &session.files().parts[&format!("charts/{float}.json")];
            let words = ["title", "alt"].iter().find_map(|key| chart.get(key)?.as_str());
            let spec = chart::spec(session, &float).ok();
            json!({
                "chart": spec.map(|spec| rechart::info(session, &spec)),
                "id": float,
                "label": words.unwrap_or("Chart"),
                "cell": { "row": place.cell.row, "col": place.cell.col },
                "width": place.width,
                "height": place.height,
            })
        });
        let row = |text: &str| text.parse().ok().filter(|row| (1..=MAX_ROWS).contains(row));
        let mut rows = sizes(get("rows"), MAX_ROWS, ROW_SIZE, &row);
        rows["grown"] = json!(tall::grown(session, id, &draw::Sizes::set(settings)));
        Some(json!({
            "name": session.sheet_name(id),
            "rows": rows,
            "cols": sizes(get("columns"), MAX_COLS, COL_SIZE, &col_number),
            "frozen": { "rows": frozen("rows"), "cols": frozen("cols") },
            "gridlines": get("gridlines").and_then(Value::as_bool).unwrap_or(true),
            "used": used.map(Rect::of),
            "merges": merges::listed(settings).into_iter().map(Rect::of).collect::<Vec<_>>(),
            "names": names.chain(tables).collect::<Vec<_>>(),
            "rules": self.rules(id),
            "limits": limits::shown(session, id),
            "tables": listed::shown(session, id),
            "floats": floats.collect::<Vec<_>>(),
        }))
    }

    /// The conditional formats of a sheet, as `SheetRule` in `grid/src/model.ts`.
    fn rules(&self, id: &str) -> Vec<Value> {
        let styles = self.session.styles();
        let rules = marks::rules_of(self.session.files(), id).into_iter();
        let shown = rules.map(|(at, one)| {
            let mut rule = json!(one.rule);
            if let Some(name) = rule.get("style").and_then(Value::as_str) {
                rule["style"] = json!(styles.get(name).cloned().unwrap_or_default());
            }
            json!({ "at": at, "range": Rect::of(one.range), "rule": rule })
        });
        shown.collect()
    }

    /// The cells of a range that show anything, as `[row, column, view]`.
    pub fn views(&self, sheet: &str, at: Rect) -> Vec<(u32, u32, View)> {
        let styles = self.session.styles();
        let mut held = self.session.held(sheet, at.range());
        let mut marks = self.session.marks(sheet, at.range());
        // Rules colour empty cells too, and so do tables.
        let mut parts = listed::parts(self.session, sheet, at.range());
        parts.retain(|pos, part| *part != "row" || held.contains_key(pos));
        for pos in marks.keys().chain(parts.keys()) {
            held.entry(*pos).or_insert_with(|| Cow::Owned(CellLine::new(Content::Blank)));
        }
        let views = held.into_iter().map(|(pos, line)| {
            let (mark, table) = (marks.remove(&pos), parts.remove(&pos));
            (pos.row, pos.col, View { mark, table, ..self.view(sheet, pos, &line, &styles) })
        });
        views.collect()
    }

    fn view(
        &self,
        sheet: &str,
        pos: CellPos,
        line: &CellLine,
        styles: &BTreeMap<String, CellStyle>,
    ) -> View {
        let value = self.session.value(sheet, pos);
        let format = match (&line.format, &line.content) {
            (Some(name), _) => Some(name.as_str()),
            (None, Content::Date(date)) => Some(if date.has_time() { "datetime" } else { "date" }),
            _ => None,
        };
        let shown = self.session.show(Some(line), &value);
        let words = match &line.content {
            // A format can show something else around or in place of the text.
            Content::Text(words) if words.is_marked() && **words == *shown.text => words.to_runs(),
            _ => Vec::new(),
        };
        View {
            text: shown.text,
            color: shown.color.map(|color| color.to_string()),
            shorter: self.session.shorter(Some(line), &value),
            words,
            kind: match value {
                CellValue::Blank => "empty",
                CellValue::Number(_) => "number",
                CellValue::Text(_) => "text",
                CellValue::Bool(_) => "boolean",
                CellValue::Error { .. } => "error",
            },
            role: line.role.map(Role::name),
            style: line.style.as_ref().and_then(|name| styles.get(name)).cloned(),
            format: format.and_then(|name| self.code(name)).map(str::to_string),
            format_name: line.format.clone(),
            link: link::of(line),
            own_link: line.link.clone(),
            // A formula can fill cells that hold nothing themselves.
            value: match &line.content {
                Content::Formula(_) => Some(self.typed(line, value)),
                Content::Blank if value != CellValue::Blank => Some(self.typed(line, value)),
                // Text in a cell of text can look like a number or a formula elsewhere.
                Content::Text(_) if self.format_of(line).is_some_and(NumberFormat::is_text) => {
                    Some(self.typed(line, value))
                }
                _ => None,
            },
            table: None,
            mark: None,
        }
    }

    /// A value as a person would type it in a cell.
    fn typed(&self, line: &CellLine, value: CellValue) -> String {
        let content = match value {
            CellValue::Blank => Content::Blank,
            CellValue::Number(n) => Content::Number(n),
            // So that it stays text in any other cell.
            CellValue::Text(text) => return self.as_typed(&Content::Text(text.into()), None),
            CellValue::Bool(yes) => Content::Bool(yes),
            CellValue::Error { error } => return error.to_string(),
        };
        self.as_typed(&content, self.format_of(line))
    }

    /// What a cell holds, as a person would type it. Text that would be taken for a formula says that it
    /// is none.
    fn as_typed(&self, content: &Content, format: Option<&NumberFormat>) -> String {
        let text = entry::show(content, format);
        let is_open = !format.is_some_and(NumberFormat::is_text) && !text.starts_with('\'');
        match is_open && typed::as_formula(self.session, content).is_some() {
            true => format!("'{text}"),
            false => text,
        }
    }

    /// The Excel code of a number format.
    fn code(&self, name: &str) -> Option<&'a str> {
        let own = self.session.own_formats().find(|(own, _)| *own == name).map(|(_, code)| code);
        own.or_else(|| self.session.kit().formats.get(name).map(String::as_str))
    }

    /// The cells of a range that somebody typed something in, as `[row, column, input]`.
    pub fn inputs(&self, sheet: &str, at: Rect) -> Vec<(u32, u32, String)> {
        let (cells, range) = (self.session.cells(sheet), at.range());
        let rows = CellPos::new(range.start.row, 1)..=CellPos::new(range.end.row, MAX_COLS);
        let inside = cells.range(rows).filter(|(pos, _)| range.contains(**pos));
        let typed = inside.map(|(pos, line)| {
            (pos.row, pos.col, self.as_typed(&line.content, self.format_of(line)))
        });
        typed.filter(|(_, _, text)| !text.is_empty()).collect()
    }

    /// A cell as the person would type it.
    pub fn input(&self, sheet: &str, at: At) -> String {
        let pos = CellPos::new(at.row, at.col);
        let Some(line) = self.session.cells(sheet).get(&pos) else { return String::new() };
        self.as_typed(&line.content, self.format_of(line))
    }

    fn format_of(&self, line: &CellLine) -> Option<&'a NumberFormat> {
        line.format.as_ref().and_then(|name| self.session.format(name))
    }

    /// What the numbers in some ranges come to, in the format of the first of them. Rows that a filter
    /// leaves out do not count, as they are not copied either.
    pub fn summary(&self, sheet: &str, ranges: &[Rect]) -> Value {
        let out = chart::LeftOut::of(self.session, sheet);
        let mut seen = BTreeSet::new();
        // Days and amounts do not add up, so each has numbers of its own.
        let (mut count, mut numbers, mut days) = (0, Vec::new(), Vec::new());
        let mut first_day = None;
        // A cell of each number format, by which the numbers show.
        let mut like: Vec<CellLine> = Vec::new();
        let mut is_day: HashMap<Option<String>, bool> = HashMap::new();
        for (i, range) in ranges.iter().enumerate() {
            for (pos, line) in self.session.held(sheet, range.range()) {
                if out.has(pos.row) {
                    continue;
                }
                if ranges.len() > 1 && !seen.insert(pos) && i > 0 {
                    continue;
                }
                match self.session.value(sheet, pos) {
                    CellValue::Blank => continue,
                    CellValue::Number(n) => {
                        let is_day = matches!(line.content, Content::Date(_))
                            || *is_day.entry(line.format.clone()).or_insert_with(|| {
                                self.format_of(&line).is_some_and(NumberFormat::is_day)
                            });
                        if is_day {
                            days.push(n);
                            first_day.get_or_insert_with(|| line.into_owned());
                        } else {
                            let same = like.iter().position(|own| own.format == line.format);
                            let at = same.unwrap_or(like.len());
                            if same.is_none() {
                                like.push(line.into_owned());
                            }
                            numbers.push((n, at));
                        }
                    }
                    _ => {}
                }
                count += 1;
            }
        }
        let mut out = json!({ "count": count });
        let least = |all: &[f64]| all.iter().copied().fold(f64::INFINITY, f64::min);
        let most = |all: &[f64]| all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let show = |like: &Option<CellLine>, n: f64| {
            self.session.show(like.as_ref(), &CellValue::Number(n)).text
        };
        if !numbers.is_empty() {
            // The smallest and the largest are cells that show so. An amount and a share have no format in
            // common, so what they come to together is a plain number.
            let sort = |line: &CellLine| {
                let format = self.format_of(line);
                let words = format.and_then(NumberFormat::unit_words);
                format.map(|format| (format.is_percent(), words))
            };
            let units = like.iter().filter_map(sort).collect::<Vec<_>>();
            let is_one = units.windows(2).all(|pair| pair[0] == pair[1]);
            let first = like.first().filter(|_| is_one).cloned();
            let own = |at: usize| like.get(at).filter(|line| line.format.is_some());
            let one = |(n, at): (f64, usize)| show(&own(at).cloned().or(first.clone()), n);
            let by = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0);
            let sum: f64 = numbers.iter().map(|(n, _)| n).sum();
            out["numbers"] = json!({
                "sum": show(&first, sum),
                "average": show(&first, sum / numbers.len() as f64),
                "min": numbers.iter().copied().min_by(by).map(one),
                "max": numbers.iter().copied().max_by(by).map(one),
            });
        } else if !days.is_empty() {
            out["days"] = json!({
                "first": show(&first_day, least(&days)),
                "last": show(&first_day, most(&days)),
            });
        }
        out
    }
}

/// What `workbook.json` says about a sheet.
fn entry_of<'a>(book: &'a Json<String, Value>, id: &str) -> Option<&'a Value> {
    let mut list = book.get("sheets")?.as_array()?.iter();
    list.find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
}

/// The sizes of a sheet's rows or columns: how many there are, the usual size, and the others as
/// `[from, to, size]`. A size of 0 is hidden.
fn sizes(list: Option<&Value>, count: u32, size: f64, read: &dyn Fn(&str) -> Option<u32>) -> Value {
    let list = list.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let place = |band: &Value| {
        let range = band.get("range").and_then(Value::as_str)?;
        let (a, b) = range.split_once(':').unwrap_or((range, range));
        let (a, b) = (read(a)?, read(b)?);
        Some((a.min(b), a.max(b)))
    };
    let is = |band: &Value, key: &str| band.get(key).and_then(Value::as_bool) == Some(true);
    let bands = list.iter().filter_map(|band| {
        let (a, b) = place(band)?;
        let own = match is(band, "hidden") || is(band, "filtered") {
            true => 0.0,
            false => band.get("size").and_then(Value::as_f64)?,
        };
        Some((a, b, own))
    });
    let marked = list.iter().filter(|band| is(band, "filtered")).filter_map(place);
    json!({
        "count": count,
        "size": size,
        "bands": bands.collect::<Vec<_>>(),
        "outline": outline_of(list, read),
        "filtered": marked.collect::<Vec<_>>(),
    })
}

pub(crate) fn gone() -> Refused {
    Refused("This sheet is not there any more.".into())
}

/// The number format of a cell being changed, with the formats this change named.
pub(crate) fn format_in(draft: &Draft, name: Option<&String>) -> Option<NumberFormat> {
    let name = name?;
    let own = draft.parts.get(STYLES).and_then(Option::as_ref);
    let own = own.and_then(|styles| styles.get("formats")?.get(name)?.as_str());
    match own {
        Some(code) => NumberFormat::parse(code).ok(),
        None => draft.session().format(name).cloned(),
    }
}

/// Whether an edit only says where a cell leads, as for the links of a pasted page, or what it accepts.
/// A block of cells that was copied, and where it goes. `rows` has the ones that came along.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    from: Rect,
    to: Rect,
    #[serde(default)]
    rows: Option<Vec<u32>>,
}

/// All the blocks of cells that a chart draws.
pub(crate) fn parts_of(range: Rect, more: Vec<Rect>) -> Vec<CellRange> {
    [range].into_iter().chain(more).map(Rect::range).collect()
}

fn is_link(edit: &SheetEdit) -> bool {
    matches!(edit, SheetEdit::Look { role: None, format: None, .. } | SheetEdit::Carry { .. })
}

/// The formulas of an edit that only types into cells of one sheet.
fn typed_formulas(changes: &[(String, Vec<SheetEdit>)]) -> Option<(String, Vec<CellPos>)> {
    let [(sheet, edits)] = changes else { return None };
    let mut edits = edits.iter().filter(|edit| !is_link(edit));
    let (Some(SheetEdit::Set { cells, fill: None }), None) = (edits.next(), edits.next()) else {
        return None;
    };
    let formulas = cells.iter().filter(|at| at.input.starts_with(['=', '+', '-']) && inside(at));
    let cells: Vec<_> = formulas.map(|at| CellPos::new(at.row, at.col)).collect();
    (!cells.is_empty() && cells.len() <= typed::MOST_FORMULAS).then(|| (sheet.clone(), cells))
}

fn inside(at: &Typed) -> bool {
    (1..=MAX_ROWS).contains(&at.row) && (1..=MAX_COLS).contains(&at.col)
}

/// The smallest range that holds the typed cells.
fn bounds(cells: &[Typed]) -> Option<CellRange> {
    let places = cells.iter().filter(|at| inside(at)).map(|at| CellPos::new(at.row, at.col));
    places.map(CellRange::cell).reduce(around)
}

fn around(a: CellRange, b: CellRange) -> CellRange {
    CellRange {
        start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    }
}

/// Types into cells. When that is all there is to it, the cells take on what goes with it: a formula a
/// number format, and a column room for its numbers.
fn set(
    draft: &mut Draft,
    id: &str,
    cells: Vec<Typed>,
    fill: Option<Filled>,
    (locale, alone): (Locale, bool),
) -> Result<(), Refused> {
    if let Some(fill) = fill {
        return filled(draft, id, cells, fill, locale);
    }
    let Some(bounds) = bounds(&cells) else { return Ok(()) };
    // Formats are looked up once each, since a paste can hold many cells.
    let mut formats: HashMap<Option<String>, Option<NumberFormat>> = HashMap::new();
    let mut named: HashMap<String, String> = HashMap::new();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    if cells.len() > 1000 {
        sheet.open_up(bounds);
    }
    let looks: Vec<Option<CellLine>> = {
        let writer = sheet.writer(bounds);
        cells.iter().map(|at| writer.at(CellPos::new(at.row.max(1), at.col.max(1)))).collect()
    };
    let mut lines: Vec<(CellPos, CellLine)> = Vec::with_capacity(cells.len());
    // The formulas that may take on a format, each with the one it falls back to.
    let mut open: Vec<(usize, Option<String>)> = Vec::new();
    let looked = typed::Looked::default();
    // The styles of cells with lines in them, each with the one that also wraps.
    let mut broken: HashMap<Option<String>, Option<String>> = HashMap::new();
    let count = cells.len();
    for (mut typed, had) in cells.into_iter().zip(looks) {
        if !inside(&typed) {
            continue;
        }
        let mut line = had.unwrap_or_else(|| CellLine::new(Content::Blank));
        let format = formats
            .entry(line.format.clone())
            .or_insert_with(|| format_in(draft, line.format.as_ref()));
        let mut entry = entry::read(&typed.input, format.as_ref(), locale);
        // A checkbox is ticked also where all else that is typed would be text.
        if format.as_ref().is_some_and(NumberFormat::is_text)
            && let Some(on) = match typed.input.as_str() {
                "TRUE" => Some(true),
                "FALSE" => Some(false),
                _ => None,
            }
            && limits::has_box(draft.session(), id, CellPos::new(typed.row, typed.col))
        {
            entry.content = Content::Bool(on);
        }
        if alone
            && !format.as_ref().is_some_and(NumberFormat::is_text)
            && !typed.input.trim_start().starts_with('\'')
            && let Some(formula) = typed::as_formula(draft.session(), &entry.content)
        {
            entry.content = Content::Formula(formula);
        }
        if alone && count <= typed::MOST_FORMULAS {
            let took = typed::took_on(draft, id, &line, &looked);
            if let Content::Formula(_) = entry.content {
                // Someone who changes a plain formula has seen how it shows.
                let new = !matches!(line.content, Content::Formula(_));
                if took || new && line.format.is_none() {
                    open.push((lines.len(), line.format.take()));
                }
            } else if took {
                // The format went with the formula, and what is typed now may bring its own.
                let own = entry::read(&typed.input, None, locale);
                if own.format.is_some() || matches!(own.content, Content::Date(_)) {
                    (entry, line.format) = (own, None);
                }
            }
        }
        // Of an amount, the sign that is typed counts and not the one that the cell had.
        if let Some(format) = format.as_ref().filter(|format| !format.is_text()) {
            let own = entry::read(&typed.input, None, locale);
            let shows = |sign| format.show(&CellValue::Number(1.0)).text.contains(sign);
            if entry::sign_of(&own).is_some_and(|sign| !shows(sign)) {
                (entry, line.format) = (own, None);
            }
        }
        // A date typed over a date shows its year when it is typed with one, and a plain number shows as
        // one. The format may only be there because of how the last date was typed.
        if matches!(line.content, Content::Date(_))
            && format.as_ref().is_some_and(NumberFormat::is_day)
        {
            let own = entry::read(&typed.input, None, locale);
            let own_format = own.format.as_deref().and_then(|code| NumberFormat::parse(code).ok());
            // The editor shows every date with its year, which is only news when it is another one.
            let year = |content: &Content| match content {
                Content::Date(date) => Some(date.ymd().0),
                _ => None,
            };
            let has_year =
                own_format.map_or(year(&own.content) != year(&line.content), |own| own.has_year());
            let hides = format.as_ref().is_some_and(|format| !format.has_year());
            let is_new = match own.content {
                Content::Date(_) => hides && has_year,
                Content::Number(_) => true,
                _ => false,
            };
            if is_new {
                (entry, line.format) = (own, None);
            }
        }
        line.content = entry.content;
        typed.dress(&mut line.content);
        // Lines that somebody typed show as lines, as in Excel.
        if alone && matches!(&line.content, Content::Text(text) if text.contains('\n')) {
            let kit = |role| draft.session().kit().role(role).wrap == Some(true);
            if !line.role.is_some_and(kit) {
                if !broken.contains_key(&line.style) {
                    let wrap = Json::from_iter([("wrap".to_string(), json!(true))]);
                    let new = restyled(draft, line.style.as_deref(), &wrap)?;
                    broken.insert(line.style.clone(), new);
                }
                line.style = broken[&line.style].clone();
            }
        }
        // An emptied cell leads nowhere, and an address that is typed leads where it says. Of a copy,
        // the link came with it.
        if match &line.content {
            Content::Blank => true,
            Content::Text(text) => alone && link::in_text(text).is_some(),
            _ => false,
        } {
            line.link = None;
        }
        if let (None, Some(code)) = (&line.format, entry.format) {
            if !named.contains_key(&code) {
                let name = format_name(draft, &code)?;
                named.insert(code.clone(), name);
            }
            line.format = named.get(&code).cloned();
        }
        lines.push((CellPos::new(typed.row, typed.col), line));
    }
    typed::take_on(draft, id, &mut lines, open, &looked);
    // What formulas come to is only known after the edit, which `widen` waits for.
    let numbers =
        if alone { typed::widths(draft, &lines, |_| CellValue::Blank) } else { Vec::new() };
    let mut writer = draft.sheet(id).ok_or_else(gone)?.writer(bounds);
    for (pos, line) in lines {
        writer.put(pos, line);
    }
    typed::make_room(draft, id, &numbers)
}

/// Cells filled from others: each takes the look of the one it came from, and formulas that follow one
/// pattern stay one line.
fn filled(
    draft: &mut Draft,
    id: &str,
    cells: Vec<Typed>,
    fill: Filled,
    locale: Locale,
) -> Result<(), Refused> {
    let (source, target) = (fill.source.range(), fill.target.range());
    let from = |pos: CellPos| {
        let turn = |at: u32, start: u32, count: u32| {
            start + (i64::from(at) - i64::from(start)).rem_euclid(i64::from(count)) as u32
        };
        CellPos::new(
            turn(pos.row, source.start.row, source.rows()),
            turn(pos.col, source.start.col, source.cols()),
        )
    };
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let sources: Cells = {
        let mut all = sheet.expand();
        all.retain(|pos, _| source.contains(*pos));
        all
    };
    let mut formats: HashMap<Option<String>, Option<NumberFormat>> = HashMap::new();
    let mut new = Cells::new();
    for mut typed in cells {
        let pos = CellPos::new(typed.row, typed.col);
        if !target.contains(pos) {
            continue;
        }
        let blank = || CellLine::new(Content::Blank);
        let mut line = sources.get(&from(pos)).cloned().unwrap_or_else(blank);
        let format = formats
            .entry(line.format.clone())
            .or_insert_with(|| format_in(draft, line.format.as_ref()));
        let mut content = entry::read(&typed.input, format.as_ref(), locale).content;
        typed.dress(&mut content);
        // The same words look as they did where they come from.
        let is_same = |content: &Content| match (content, &line.content) {
            (Content::Text(new), Content::Text(had)) => !new.is_marked() && **new == **had,
            _ => false,
        };
        if !is_same(&content) {
            line.content = content;
        }
        new.insert(pos, line);
    }
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    // One formula filled down or across: the cells it came from and the new ones are one run.
    let down = source.start.col == target.start.col && source.end.col == target.end.col;
    let mut left = new;
    let single = if down { source.rows() == 1 } else { source.cols() == 1 };
    if single {
        for (start, line) in &sources {
            let Content::Formula(formula) = &line.content else { continue };
            let over = if down {
                CellRange::new(
                    CellPos::new(target.start.row, start.col),
                    CellPos::new(target.end.row, start.col),
                )
            } else {
                CellRange::new(
                    CellPos::new(start.row, target.start.col),
                    CellPos::new(start.row, target.end.col),
                )
            };
            let reads = |pos: CellPos| match left.get(&pos).map(|line| &line.content) {
                Some(Content::Formula(formula)) => Some(formula.clone()),
                None if pos == *start => Some(formula.clone()),
                _ => None,
            };
            if !over.cells().all(|pos| reads(pos).is_some()) {
                continue;
            }
            sheet.clear(over);
            sheet.lay_formulas(line, over, |pos| reads(pos).unwrap_or_default());
            left.retain(|pos, _| !over.contains(*pos));
        }
    }
    let mut writer = sheet.writer(target);
    for (pos, line) in left {
        writer.put(pos, line);
    }
    Ok(())
}

/// Empties cells and leaves how they look.
fn clear(draft: &mut Draft, id: &str, range: CellRange) {
    let Some(sheet) = draft.sheet(id) else { return };
    let Some(range) = sheet.used().and_then(|used| meet(used, range)) else { return };
    empty(sheet, range);
}

fn empty(sheet: &mut SheetCells, range: CellRange) {
    let blank = || CellLine::new(Content::Blank);
    sheet.repeat(range, &Content::Blank, |had| CellLine {
        content: Content::Blank,
        link: None,
        ..had.cloned().unwrap_or_else(blank)
    });
}

/// Makes one cell of each range. It keeps what its first cell holds, and the others are emptied.
pub(crate) fn merge(draft: &mut Draft, id: &str, ranges: &[CellRange]) -> Result<(), Refused> {
    let tables = tables(draft, id);
    if let Some(table) = tables.iter().find(|t| ranges.iter().any(|r| r.overlaps(&t.range))) {
        return Err(Refused(format!(
            "These cells are in the table {}, where each cell stays by itself.",
            table.name
        )));
    }
    let shown = draft.session().blocks().iter().find(|block| {
        block.at.sheet == id && ranges.iter().any(|range| range.overlaps(&block.at.range))
    });
    if let Some(block) = shown {
        return Err(draft.session().not_over(block));
    }
    merges::add(draft, id, ranges)?;
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let Some(used) = sheet.used() else { return Ok(()) };
    for CellRange { start, end } in ranges {
        let beside = (start.col < end.col).then(|| {
            CellRange::new(CellPos::new(start.row, start.col + 1), CellPos::new(start.row, end.col))
        });
        let below = (start.row < end.row)
            .then(|| CellRange::new(CellPos::new(start.row + 1, start.col), *end));
        for range in [beside, below].into_iter().flatten().filter_map(|range| meet(used, range)) {
            empty(sheet, range);
        }
    }
    Ok(())
}

fn meet(a: CellRange, b: CellRange) -> Option<CellRange> {
    a.overlaps(&b).then(|| CellRange {
        start: CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col)),
        end: CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col)),
    })
}

/// How cells come to another place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moving {
    Cells,
    /// The first of the merged cells takes over what another one held.
    Merging,
    /// Whole rows or columns, to empty ones that were put in for them.
    Lines,
}

/// Cut and paste on one sheet. Every formula and name that reads the cells follows them, and one that
/// read what they now cover is an error, as in Excel. When merging, it reads the new content instead.
pub(crate) fn relocate_cells(
    draft: &mut Draft,
    id: &str,
    from: CellRange,
    to: CellPos,
    way: Moving,
) -> Result<(), Refused> {
    let merging = way == Moving::Merging;
    let (rows, cols) = (
        i64::from(to.row) - i64::from(from.start.row),
        i64::from(to.col) - i64::from(from.start.col),
    );
    if rows == 0 && cols == 0 {
        return Ok(());
    }
    let moved = |pos: CellPos| {
        let place = |at: u32, by: i64, most| {
            u32::try_from(i64::from(at) + by).ok().filter(|at| (1..=most).contains(at))
        };
        Some(CellPos::new(place(pos.row, rows, MAX_ROWS)?, place(pos.col, cols, MAX_COLS)?))
    };
    let (Some(start), Some(end)) = (moved(from.start), moved(from.end)) else {
        return Err(Refused("The cells do not fit there.".into()));
    };
    let over = CellRange::new(start, end);
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    if sheet.broken().iter().any(|(pos, _)| from.contains(*pos)) {
        return Err(Refused(
            "A cell here could not be read from its file, so these cells cannot be moved. Clear it \
             or type it again first."
                .into(),
        ));
    }
    // What is pasted would take away the block's place, and the block with it. A part that is cut has
    // no cells to paste, and what reads it would read blanks.
    let held = draft.session().blocks().iter().find(|block| {
        let at = block.at.range;
        let whole = from.contains(at.start) && from.contains(at.end);
        block.at.sheet == id && !whole && (at.overlaps(&over) || at.overlaps(&from))
    });
    if let Some(block) = held {
        return Err(draft.session().not_over(block));
    }
    let filtered = filter::filtered(draft, id);
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let pieces = sheet.take_pieces(from);
    sheet.clear(over);
    sheet.put_down(&pieces, rows, cols);
    let follow = |range: CellRange| {
        let holds = |a: CellRange, b: CellRange| a.contains(b.start) && a.contains(b.end);
        if holds(from, range) {
            return Some(CellRange::new(moved(range.start)?, moved(range.end)?));
        }
        // Where only the order of its lines changes, a range keeps all of them.
        if way == Moving::Lines {
            // Also with only some of them in it, as its other lines came along to the same place.
            let hull = |(a, b): (u32, u32), (f, t): (u32, u32), (d, e): (u32, u32)| {
                let (first, last) = (a.max(f), b.min(t));
                (first <= last && d <= b + 1 && a <= e + 1)
                    .then(|| (a.min(d + (first - f)), b.max(d + (last - f))))
            };
            let across = |of: CellRange| match cols == 0 {
                true => (of.start.row, of.end.row),
                false => (of.start.col, of.end.col),
            };
            // What leaves a range is out of it, once its old place is taken away.
            let (a, b) = hull(across(range), across(from), across(over)).unwrap_or(across(range));
            let CellRange { start, end } = range;
            return Some(match cols == 0 {
                true => CellRange::new(CellPos::new(a, start.col), CellPos::new(b, end.col)),
                false => CellRange::new(CellPos::new(start.row, a), CellPos::new(end.row, b)),
            });
        }
        // A range whose first or last line went along the same way grows or shrinks to it.
        let (mut a, mut b) = (range.start, range.end);
        if cols == 0 && from.start.col <= a.col && b.col <= from.end.col {
            let line = |row| match (from.start.row..=from.end.row).contains(&row) {
                true => (i64::from(row) + rows) as u32,
                false => row,
            };
            (a.row, b.row) = (line(a.row), line(b.row));
        } else if rows == 0 && from.start.row <= a.row && b.row <= from.end.row {
            let line = |col| match (from.start.col..=from.end.col).contains(&col) {
                true => (i64::from(col) + cols) as u32,
                false => col,
            };
            (a.col, b.col) = (line(a.col), line(b.col));
        }
        // An end that went past the other one leaves the cells between them behind.
        let first = from.contains(range.start);
        if a.row > b.row {
            (a.row, b.row) = match first {
                true => (from.end.row + 1, over.end.row),
                false => (over.start.row, from.start.row - 1),
            };
        }
        if a.col > b.col {
            (a.col, b.col) = match first {
                true => (from.end.col + 1, over.end.col),
                false => (over.start.col, from.start.col - 1),
            };
        }
        let new = CellRange::new(a, b);
        if new != range {
            return Some(new);
        }
        (merging || !holds(over, range)).then_some(range)
    };
    let merged = merges::on(draft, id);
    let name = draft.session().sheet_name(id).to_lowercase();
    rewrite_all(draft, How::Block, |own, formula| {
        relocate(formula, |sheet, range| {
            let here = sheet.map_or(own == Some(id), |sheet| sheet.to_lowercase() == name);
            if here { follow(range) } else { Some(range) }
        })
    });
    draft.moved = true;
    merges::relocate(draft, id, merged, from, over);
    let session = draft.session();
    filter::settle(draft, id, &filtered, |pos| {
        let was = |at: u32, by: i64| u32::try_from(i64::from(at) - by).unwrap_or(1);
        match () {
            () if over.contains(pos) => {
                session.value(id, CellPos::new(was(pos.row, rows), was(pos.col, cols)))
            }
            () if from.contains(pos) => CellValue::Blank,
            () => session.value(id, pos),
        }
    });
    headers(draft, id, from)?;
    headers(draft, id, over)
}

/// Writes every formula, name and range of the workbook again. `to` gets the sheet a formula is on,
/// or none for one that is on no sheet.
pub(crate) fn rewrite_all(draft: &mut Draft, how: How, to: impl Fn(Option<&str>, &str) -> String) {
    // The formulas of a run all change alike then.
    let alike = how == How::Sheets;
    let ids = draft.session().order().to_vec();
    for id in &ids {
        // Only the sheets with a formula that changes are copied.
        let changes = |sheet: &SheetCells| {
            sheet.cells.values().any(|line| match &line.content {
                Content::Formula(formula) => {
                    line.fill.is_some() && !alike || to(Some(id), formula) != *formula
                }
                _ => false,
            })
        };
        let now = match draft.sheets.get(id) {
            Some(sheet) => sheet.as_ref(),
            None => draft.session().files().sheets.get(id),
        };
        if now.is_some_and(changes)
            && let Some(sheet) = draft.sheet(id)
        {
            sheet.rewrite(alike, |formula| to(Some(id), formula));
        }
    }
    if let Some(Value::Array(names)) = draft.book.get_mut("names") {
        names.iter_mut().for_each(|name| follow::name(name, &to));
    }
    if let Some(Value::Array(watched)) = draft.book.get_mut("watched") {
        watched.retain_mut(|item| follow::watched(item, &to));
    }
    for path in paths(draft) {
        let Some(mut was) = now(draft, &path).cloned() else { continue };
        follow::current(&path, &mut was, &|sheet, key| {
            // The rows and columns get their new places after this, and a sheet that goes is still in
            // the session.
            let session = draft.session();
            let files = &session.files().sheets;
            let cells = draft.sheets.get(sheet).and_then(Option::as_ref).or(files.get(sheet))?;
            let cell = Axes::of(cells).pos(key)?;
            let lasting = has_ids(cells, cell);
            Some(follow::Place { sheet: session.sheet_name(sheet).to_string(), cell, lasting })
        });
        let Some(new) = follow::part(&path, &was, how, &to) else { continue };
        draft.parts.insert(path, new);
    }
}

/// A table as the draft has it.
pub(crate) struct Table {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) range: CellRange,
    pub(crate) columns: Vec<String>,
    pub(crate) totals: bool,
}

/// The tables on a sheet.
pub(crate) fn tables(draft: &Draft, id: &str) -> Vec<Table> {
    let name = draft.session().sheet_name(id).to_lowercase();
    let paths = paths(draft).into_iter().filter(|path| path.starts_with("tables/"));
    let read = paths.filter_map(|path| {
        let part = now(draft, &path)?;
        let at: SheetRange = part.get("ref")?.as_str()?.parse().ok()?;
        let columns = part.get("columns")?.as_array()?.iter();
        (at.sheet.to_lowercase() == name).then_some(Table {
            name: part.get("name")?.as_str()?.to_string(),
            range: at.range,
            columns: columns.map(|c| c.as_str().unwrap_or_default().to_string()).collect(),
            totals: part.get("totals").and_then(Value::as_bool).unwrap_or(false),
            path,
        })
    });
    read.collect()
}

/// A name that no column has yet: the one asked for, or with a number behind it.
pub(crate) fn free_column(columns: &[String], wanted: &str) -> String {
    let taken = |name: &str| columns.iter().any(|c| c.to_lowercase() == name.to_lowercase());
    if !wanted.is_empty() && !taken(wanted) {
        return wanted.to_string();
    }
    let (base, first) = if wanted.is_empty() { ("Column", 1) } else { (wanted, 2) };
    (first..).map(|n| format!("{base}{n}")).find(|name| !taken(name)).expect("names never run out")
}

/// Keeps a table's columns named as its header cells say, once some cells were changed. As in Excel, a
/// header is text, is never empty and is there once, and formulas follow its name.
pub(crate) fn headers(draft: &mut Draft, id: &str, changed: CellRange) -> Result<(), Refused> {
    for Table { path, name, range, mut columns, .. } in tables(draft, id) {
        if columns.len() != range.cols() as usize {
            continue;
        }
        let sheet = draft.sheet(id).ok_or_else(gone)?;
        let mut typed = Vec::new();
        for (at, col) in (range.start.col..=range.end.col).enumerate() {
            let pos = CellPos::new(range.start.row, col);
            let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
            let same = matches!(&had.content, Content::Text(text) if *text == columns[at]);
            if changed.contains(pos) && !same {
                typed.push((at, pos, std::mem::take(&mut columns[at]), had));
            }
        }
        if typed.is_empty() {
            continue;
        }
        let mut renamed = Vec::new();
        for (at, pos, old, had) in typed {
            let new = free_column(&columns, entry::show(&had.content, None).trim());
            columns[at].clone_from(&new);
            sheet.put(
                pos,
                Some(CellLine { content: crate::tables::named(&had.content, &new), ..had }),
            );
            renamed.push((old, new));
        }
        draft.part(&path).insert("columns".into(), columns.into());
        let filters = draft.part(&path).get_mut("filters").and_then(Value::as_array_mut);
        for filter in filters.into_iter().flatten() {
            let was =
                filter.get("column").and_then(Value::as_str).unwrap_or_default().to_lowercase();
            if let Some((_, new)) = renamed.iter().find(|(old, _)| old.to_lowercase() == was) {
                filter["column"] = new.clone().into();
            }
        }
        // Only a formula in the table can leave the table's name out.
        let sheet = draft.sheet(id).ok_or_else(gone)?;
        sheet.rewrite_in(range, |formula| rename_columns(formula, &name, true, &renamed));
        columns_renamed(draft, &name, &renamed);
    }
    Ok(())
}

/// Makes everything that names columns of a table or a linked source follow their new names: formulas,
/// charts, tiles and pivots. `renamed` holds the old name and the new one.
pub(crate) fn columns_renamed(draft: &mut Draft, table: &str, renamed: &[(String, String)]) {
    draft.moved = true;
    rewrite_all(draft, How::Sheets, |_, formula| rename_columns(formula, table, false, renamed));
    let new_name = |was: &str| {
        let same = |(old, _): &&(String, String)| old.to_lowercase() == was.to_lowercase();
        renamed.iter().find(same).map(|(_, new)| new.clone())
    };
    for path in paths(draft) {
        let new = now(draft, &path).and_then(|part| match path.split_once('/')?.0 {
            "dashboards" => follow::table_tiles(part, table, &new_name),
            "pivots" => follow::pivot_columns(part, table, &new_name),
            _ => None,
        });
        if let Some(new) = new {
            draft.parts.insert(path, Some(new));
        }
    }
}

struct Dress {
    role: Option<Option<Role>>,
    /// By name.
    format: Option<Option<String>>,
    style: Option<Option<Json<String, Value>>>,
    link: Option<Option<String>>,
}

fn linked(to: &str) -> Result<String, Refused> {
    link::typed(to).ok_or_else(|| {
        Refused(format!("`{to}` is not an address that a cell can link to, such as tea.example."))
    })
}

fn name_format(
    draft: &mut Draft,
    format: Option<Option<String>>,
) -> Result<Option<Option<String>>, Refused> {
    Ok(match format {
        Some(Some(text)) => Some(Some(format_name(draft, &text)?)),
        other => other,
    })
}

/// The list of names in `styles.json` that holds formats or styles.
fn named_in<'a>(draft: &'a mut Draft, list: &str) -> Result<&'a mut Json<String, Value>, Refused> {
    let part = draft.part(STYLES);
    part.entry(list)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| Refused(format!("`{list}` in styles.json is not a list of names.")))
}

/// The name of a number format that the kit or the workbook has, by its name or its Excel code.
pub(crate) fn known_format(draft: &Draft, text: &str) -> Option<String> {
    let known = formats_of(draft);
    if known.contains_key(text) {
        return Some(text.to_string());
    }
    // `year` and a whole number are both `0`, so the plainest name stands for a code.
    let plain = plain_code(text);
    let same = known.iter().filter(|(_, code)| plain_code(code) == plain);
    same.min_by_key(|(name, _)| (name.as_str() == "year", name.len())).map(|(name, _)| name.clone())
}

/// The number formats of the kit and the workbook, by name.
fn formats_of(draft: &Draft) -> BTreeMap<String, String> {
    let mut known = draft.session().kit().formats.clone();
    let own = match draft.parts.get(STYLES) {
        Some(part) => part.as_ref(),
        None => draft.session().files().parts.get(STYLES),
    };
    let own = own.and_then(|styles| styles.get("formats")?.as_object());
    let own = own.into_iter().flatten();
    known.extend(own.filter_map(|(name, code)| Some((name.clone(), code.as_str()?.to_string()))));
    known
}

/// The name of a format given by its name or its Excel code. A code that has none gets one in
/// `styles.json`.
pub(crate) fn format_name(draft: &mut Draft, text: &str) -> Result<String, Refused> {
    if let Some(name) = known_format(draft, text) {
        return Ok(name);
    }
    if let Err(why) = NumberFormat::parse(text) {
        return Err(Refused(format!("The number format does not read: {why}.")));
    }
    let base = match NumberFormat::parse(text) {
        Ok(format) if format.is_percent() => "percent",
        Ok(format) if format.is_date() => "date",
        _ if text.contains(['$', '€', '£', '¥']) => "currency",
        _ => "number",
    };
    let known = formats_of(draft);
    let name = (1..)
        .map(|n| format!("{base}-{n}"))
        .find(|name| !known.contains_key(name))
        .expect("names never run out");
    named_in(draft, "formats")?.insert(name.clone(), text.into());
    Ok(name)
}

/// Changes how cells look.
fn dress(draft: &mut Draft, id: &str, range: CellRange, look: &Dress) -> Result<(), Refused> {
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let range = within_reach(sheet, range);
    // Each style the cells have now becomes another one.
    let mut styles: BTreeMap<Option<String>, Option<String>> = BTreeMap::new();
    if let Some(change) = &look.style {
        let pieces = sheet.pieces(range);
        let mut now: BTreeSet<Option<String>> =
            pieces.iter().map(|(_, line)| line.style.clone()).collect();
        let size = |range: CellRange| u64::from(range.rows()) * u64::from(range.cols());
        if pieces.iter().map(|(part, _)| size(*part)).sum::<u64>() < size(range) {
            now.insert(None);
        }
        for name in now {
            let new = match change {
                Some(change) => restyled(draft, name.as_deref(), change)?,
                None => None,
            };
            styles.insert(name, new);
        }
    }
    let plain = sheet_model::edit::Look {
        role: look.role,
        format: look.format.clone(),
        style: None,
        link: look.link.clone(),
        over: look
            .style
            .as_ref()
            .map(|change| change.as_ref().map_or_else(words::Mark::all, named_by)),
        unlink: look.link.is_some(),
    };
    draft.sheet(id).ok_or_else(gone)?.dress(range, |line| {
        plain.apply(line);
        if let Some(new) = styles.get(&line.style) {
            line.style.clone_from(new);
        }
    });
    Ok(())
}

/// The looks that a change of formatting says something about, on or off.
fn named_by(change: &Json<String, Value>) -> CellStyle {
    let on = |field: &str| change.contains_key(field).then_some(true);
    CellStyle {
        bold: on("bold"),
        italic: on("italic"),
        underline: on("underline"),
        strike: on("strike"),
        color: on("color").map(|_| Color::token("text")),
        ..CellStyle::default()
    }
}

/// Whole rows and columns are styled as far as the sheet is used, and some way on.
fn within_reach(sheet: &SheetCells, mut range: CellRange) -> CellRange {
    let end = sheet.used().map_or(range.start, |used| used.end);
    if range.end.row == MAX_ROWS {
        range.end.row = end.row.max(WHOLE_ROWS).max(range.start.row);
    }
    if range.end.col == MAX_COLS {
        range.end.col = end.col.max(WHOLE_COLS).max(range.start.col);
    }
    range
}

/// The name of a style that is another one with a change on top. One that says the same is used
/// again, and a new one is named after what it does.
fn restyled(
    draft: &mut Draft,
    from: Option<&str>,
    change: &Json<String, Value>,
) -> Result<Option<String>, Refused> {
    let list = named_in(draft, "styles")?;
    let mut style = match from.and_then(|name| list.get(name)) {
        Some(Value::Object(style)) => style.clone(),
        _ => Json::new(),
    };
    for (field, value) in change {
        if value.is_null() {
            style.shift_remove(field);
        } else if let (Some(Value::Object(sides)), Value::Object(new), "border") =
            (style.get_mut(field), value, field.as_str())
        {
            // The sides that the change does not name stay.
            sides.extend(new.clone());
        } else {
            style.insert(field.clone(), value.clone());
        }
    }
    if let Some(Value::Object(sides)) = style.get_mut("border") {
        sides.retain(|_, side| !side.is_null());
        if sides.is_empty() {
            style.shift_remove("border");
        }
    }
    if style.is_empty() {
        return Ok(None);
    }
    let read: Result<CellStyle, _> = serde_json::from_value(Value::Object(style.clone()));
    if let Err(why) = read {
        return Err(Refused(format!("This formatting does not read: {why}.")));
    }
    let same = |other: &Value| {
        other.as_object().is_some_and(|other| {
            other.len() == style.len() && style.iter().all(|(k, v)| other.get(k) == Some(v))
        })
    };
    if let Some((name, _)) = list.iter().find(|(_, other)| same(other)) {
        return Ok(Some(name.clone()));
    }
    let base = style_name(&style);
    let name = std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|name| !list.contains_key(name))
        .expect("names never run out");
    list.insert(name.clone(), Value::Object(style));
    Ok(Some(name))
}

/// A name that says what a style does, such as `bold-accent`.
fn style_name(style: &Json<String, Value>) -> String {
    let mut words: Vec<String> = Vec::new();
    for (field, value) in style {
        let word = match (field.as_str(), value) {
            ("bold" | "italic" | "underline" | "strike" | "wrap", Value::Bool(true)) => {
                field.clone()
            }
            (_, Value::Bool(false)) => format!("no-{field}"),
            ("color", Value::String(color)) if !color.starts_with('#') => color.clone(),
            ("color", _) => "colored".into(),
            ("fill", Value::String(color)) if !color.starts_with('#') => format!("on-{color}"),
            ("fill", _) => "filled".into(),
            ("size", Value::Number(size)) => format!("size-{size}").replace('.', "-"),
            ("align" | "vertical", Value::String(side)) => side.clone(),
            ("indent", _) => "indented".into(),
            ("border", _) => "bordered".into(),
            _ => continue,
        };
        words.push(word);
    }
    let mut name = String::new();
    for c in words.join("-").to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
            name.push(c);
        }
    }
    name.truncate(48);
    let name = name.trim_matches('-');
    let fits = name.starts_with(|c: char| c.is_ascii_lowercase());
    if fits { name.to_string() } else { "style".into() }
}

pub(crate) type Read<'a> = &'a dyn Fn(&str) -> Option<u32>;
pub(crate) type Write<'a> = &'a dyn Fn(u32) -> String;

/// Changes the list of a sheet's conditional formats.
pub(crate) fn rules(
    draft: &mut Draft,
    id: &str,
    change: impl FnOnce(&mut Vec<Value>),
) -> Result<(), Refused> {
    let settings = draft.part(&format!("sheets/{id}.json"));
    let list = settings.entry("conditional").or_insert_with(|| json!([]));
    let list = list
        .as_array_mut()
        .ok_or_else(|| Refused("`conditional` in the sheet's settings is not a list.".into()))?;
    change(list);
    if list.is_empty() {
        settings.shift_remove("conditional");
    }
    Ok(())
}

/// Sets, adds or takes away one conditional format.
pub(crate) fn set_rule(
    draft: &mut Draft,
    id: &str,
    (at, add): (usize, bool),
    rule: Option<NewRule>,
    locale: Locale,
) -> Result<(), Refused> {
    let Some(NewRule { range, rule: mut new }) = rule else {
        return rules(draft, id, |list| {
            if at < list.len() {
                list.remove(at);
            }
        });
    };
    let mut was = Json::new();
    rules(draft, id, |list| {
        if let Some(Value::Object(old)) = list.get(at).filter(|_| !add) {
            was.clone_from(old);
        }
    })?;
    if let Some(Value::Object(style)) = new.get("style").cloned() {
        // The name of a style that is still the same stays, also where another one looks alike.
        let named = was.get("style").and_then(Value::as_str);
        let old = named.and_then(|name| named_in(draft, "styles").ok()?.get(name).cloned());
        let name = match (named, old) {
            (Some(name), Some(Value::Object(old))) if old == style => name.to_string(),
            _ => restyled(draft, None, &style)?
                .ok_or_else(|| Refused("Choose how the cells should look.".into()))?,
        };
        new.insert("style".into(), name.into());
    }
    for formula in ["formula", "value", "to"].iter().filter_map(|key| new.get(*key)?.as_str()) {
        if let Some(formula) = formula.strip_prefix('=')
            && let Err(why) = sheet_trace::parse(formula)
        {
            return Err(Refused(format!("The formula does not read: {why}")));
        }
    }
    // A number or a date is typed here the way it is in a cell.
    for key in ["value", "to"] {
        let Some(typed) = new.get(key).and_then(Value::as_str) else { continue };
        match entry::read(typed, None, locale).content {
            Content::Number(number) => new.insert(key.into(), json!(number)),
            Content::Date(date) => new.insert(key.into(), date.to_string().into()),
            Content::Bool(yes) => {
                new.insert(key.into(), if yes { "=TRUE" } else { "=FALSE" }.into())
            }
            // Without the mark that a person puts before it.
            Content::Text(text) if text.starts_with('=') => {
                new.insert(key.into(), format!("=\"{}\"", text.replace('"', "\"\"")).into())
            }
            Content::Text(text) => new.insert(key.into(), String::from(text).into()),
            _ => None,
        };
    }
    // What a newer version wrote beside the rule stays.
    const OWN: [&str; 11] = [
        "range", "rule", "op", "value", "to", "style", "formula", "stops", "color", "set",
        "reverse",
    ];
    was.retain(|key, _| !OWN.contains(&key.as_str()));
    let mut whole = Json::new();
    whole.insert("range".into(), range.range().to_string().into());
    whole.extend(new);
    whole.extend(was);
    let whole = Value::Object(whole);
    if let Err(why) = serde_json::from_value::<Conditional>(whole.clone()) {
        return Err(Refused(format!("This conditional format does not read: {why}.")));
    }
    rules(draft, id, |list| match list.get_mut(at) {
        Some(old) if !add => *old = whole,
        _ => list.insert(at.min(list.len()), whole),
    })
}

/// Changes the list of a sheet's row or column sizes.
pub(crate) fn bands(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    change: impl FnOnce(&mut Vec<Value>, u32, Read, Write),
) -> Result<(), Refused> {
    let key = match axis {
        Axis::Row => "rows",
        Axis::Col => "columns",
    };
    let settings = draft.part(&format!("sheets/{id}.json"));
    let list = settings.entry(key).or_insert_with(|| json!([]));
    let list = list
        .as_array_mut()
        .ok_or_else(|| Refused(format!("`{key}` in the sheet's settings is not a list.")))?;
    let row = |text: &str| text.parse().ok().filter(|row| (1..=MAX_ROWS).contains(row));
    match axis {
        Axis::Row => change(list, MAX_ROWS, &row, &|row| row.to_string()),
        Axis::Col => change(list, MAX_COLS, &col_number, &col_name),
    }
    if list.is_empty() {
        settings.shift_remove(key);
    }
    Ok(())
}

/// Every cell from one row or column to another.
pub(crate) fn lines(axis: Axis, from: u32, to: u32) -> CellRange {
    match axis {
        Axis::Row => CellRange::new(CellPos::new(from, 1), CellPos::new(to, MAX_COLS)),
        Axis::Col => CellRange::new(CellPos::new(1, from), CellPos::new(MAX_ROWS, to)),
    }
}

const fn most(axis: Axis) -> u32 {
    match axis {
        Axis::Row => MAX_ROWS,
        Axis::Col => MAX_COLS,
    }
}

/// The last row or column that holds anything, or has a look.
fn last(sheet: &SheetCells, axis: Axis) -> u32 {
    let broken = sheet.broken().into_iter().map(|(pos, _)| pos);
    let all = sheet.used().map(|used| used.end).into_iter().chain(broken);
    let at = |pos: CellPos| if axis == Axis::Row { pos.row } else { pos.col };
    all.map(at).max().unwrap_or(0)
}

/// Whether the row and column of a cell are among those of the sheet. The ids of places past them are
/// only the next free ones, which a new row anywhere can get.
pub(crate) fn has_ids(sheet: &SheetCells, cell: CellPos) -> bool {
    cell.row <= last(sheet, Axis::Row).max(sheet.rows.len() as u32)
        && cell.col <= last(sheet, Axis::Col).max(sheet.cols.len() as u32)
}

/// Moves a sheet's cells from a row or column on.
fn slide(sheet: &mut SheetCells, axis: Axis, from: u32, by: i64) {
    let end = last(sheet, axis);
    if from <= end {
        let (rows, cols) = if axis == Axis::Row { (by, 0) } else { (0, by) };
        sheet.slide(lines(axis, from, end), rows, cols);
    }
}

fn ids(sheet: &mut SheetCells, axis: Axis) -> &mut sheet_model::ids::Ids {
    match axis {
        Axis::Row => &mut sheet.rows,
        Axis::Col => &mut sheet.cols,
    }
}

impl Draft<'_> {
    /// Puts empty rows or columns before the one at `at`. All that refers to cells follows.
    pub fn insert_lines(
        &mut self,
        sheet: &str,
        axis: Axis,
        at: u32,
        count: u32,
    ) -> Result<(), Refused> {
        let new = self.new_lines(sheet, axis);
        insert(self, sheet, axis, at, count, new)
    }

    /// Ids for new rows or columns of a sheet.
    pub(crate) fn new_lines(
        &mut self,
        sheet: &str,
        axis: Axis,
    ) -> impl Iterator<Item = String> + use<> {
        let mark = self.sheet(sheet).map_or(0, |own| ids(own, axis).next());
        (mark..).map(|n| format!("i{}", base36(n, 1)))
    }

    /// The name of a number format given by its name or its Excel code, which is new when it has none.
    pub fn format_named(&mut self, text: &str) -> Result<String, Refused> {
        format_name(self, text)
    }

    /// The name of a style that is another one with fields changed, or taken away with null. None when
    /// nothing of it is left.
    pub fn style_with(
        &mut self,
        from: Option<&str>,
        change: &Json<String, Value>,
    ) -> Result<Option<String>, Refused> {
        restyled(self, from, change)
    }

    /// Takes out the rows or columns from one to another. What stood on them becomes `#REF!`.
    pub fn remove_lines(
        &mut self,
        sheet: &str,
        axis: Axis,
        from: u32,
        to: u32,
    ) -> Result<(), Refused> {
        remove(self, sheet, axis, (from, to))
    }
}

/// New rows or columns before the one at `at`, which look like the ones next to them.
pub(crate) fn insert(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    at: u32,
    count: u32,
    new: impl Iterator<Item = String>,
) -> Result<(), Refused> {
    let most = most(axis);
    if count == 0 || !(1..=most).contains(&at) {
        return Ok(());
    }
    not_inside(draft, id, axis, |first, last| first < at && at <= last)?;
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let end = last(sheet, axis);
    if end >= at && end.saturating_add(count) > most || count > most - at + 1 {
        return Err(Refused("That would push cells off the end of the sheet.".into()));
    }
    // The runs that reach over the place are split there, so each part follows its own way.
    if at <= end {
        sheet.slide(lines(axis, at, end), 0, 0);
    }
    let headers =
        renumber(draft, id, axis, |n| Some(if n >= at { n.saturating_add(count) } else { n }))?;
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    slide(sheet, axis, at, i64::from(count));
    // Past everything there is, the new rows are like the ones there, and need no ids of their own.
    if at <= end || (at as usize) <= ids(sheet, axis).len() {
        ids(sheet, axis).insert(at, new.take(count as usize));
    }
    // Like Excel, new cells look like the ones before them, but not like a header or a total.
    let wide = sheet.used().map_or(0, |used| match axis {
        Axis::Row => used.end.col,
        Axis::Col => used.end.row,
    });
    let place = |line: u32, across: u32| match axis {
        Axis::Row => CellPos::new(line, across),
        Axis::Col => CellPos::new(across, line),
    };
    let dressed = |line: Option<u32>| {
        let mut looks: BTreeMap<u32, CellLine> = BTreeMap::new();
        if let Some(line) = line {
            let range = CellRange::new(place(line, 1), place(line, wide.max(1)));
            for (range, line) in sheet.pieces(range) {
                let bare = CellLine { content: Content::Blank, fill: None, link: None, ..line };
                let across = |pos: CellPos| if axis == Axis::Row { pos.col } else { pos.row };
                for pos in range.cells() {
                    // A cell's own line comes before the run around it.
                    looks.entry(across(pos)).or_insert_with(|| bare.clone());
                }
            }
        }
        looks
    };
    let (before, after) =
        (dressed(at.checked_sub(1).filter(|n| *n > 0)), dressed(Some(at + count)));
    let kind = |line: &&CellLine| !matches!(line.role, Some(Role::Header | Role::Total));
    for across in 1..=wide {
        let near = [before.get(&across), after.get(&across)];
        if let Some(line) = near.into_iter().flatten().find(kind)
            && (line.role.is_some() || line.format.is_some() || line.style.is_some())
        {
            let over = CellRange::new(place(at, across), place(at + count - 1, across));
            sheet.lay(over.start, line, over);
        }
    }
    for (pos, name) in headers {
        let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
        sheet.put(pos, Some(CellLine { content: Content::Text(name.into()), ..had }));
    }
    // More rows in the frozen part make it larger.
    freeze(draft, id, axis, |frozen| if at <= frozen { frozen + count } else { frozen });
    Ok(())
}

/// Refuses rows or columns that would change the inside of a result. It fills the same cells again, but
/// the formulas that read some of them would have moved.
fn not_inside(
    draft: &Draft,
    id: &str,
    axis: Axis,
    cuts: impl Fn(u32, u32) -> bool,
) -> Result<(), Refused> {
    let session = draft.session();
    let cut = |block: &&crate::Block| {
        let CellRange { start, end } = block.at.range;
        let (first, last) = match axis {
            Axis::Row => (start.row, end.row),
            Axis::Col => (start.col, end.col),
        };
        block.at.sheet == id && cuts(first, last)
    };
    session.blocks().iter().find(cut).map_or(Ok(()), |block| Err(session.not_over(block)))
}

/// Takes rows or columns out, both ends included.
pub(crate) fn remove(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    (from, to): (u32, u32),
) -> Result<(), Refused> {
    let (from, to) = (from.max(1), to.min(most(axis)));
    if from > to {
        return Ok(());
    }
    not_inside(draft, id, axis, |first, last| {
        first <= to && from <= last && !(from <= first && last <= to)
    })?;
    let gone_from = |n: u32| (from..=to).contains(&n);
    for table in tables(draft, id).into_iter().filter(|_| axis == Axis::Row) {
        let (first, end) = (table.range.start.row, table.range.end.row);
        if gone_from(first) && !gone_from(end) {
            return Err(Refused(format!(
                "Row {first} has the headers of the table {}, which needs them. Delete all of the \
                 table's rows, or leave that one.",
                table.name
            )));
        }
        let mut data = first + 1..=end - u32::from(table.totals).min(end - first);
        if !gone_from(first) && !data.is_empty() && data.all(gone_from) {
            return Err(Refused(format!(
                "The table {} needs at least one row. Leave one and clear it, or delete the headers \
                 too.",
                table.name
            )));
        }
        if table.totals && gone_from(end) && !gone_from(first) {
            draft.part(&table.path).shift_remove("totals");
        }
    }
    let filtered = filter::filtered(draft, id);
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    // Past the last cell and the last id there is nothing to take out.
    let known = last(sheet, axis).max(ids(sheet, axis).len() as u32).min(to);
    sheet.clear(lines(axis, from, to));
    let count = to - from + 1;
    renumber(draft, id, axis, |n| match n {
        n if n < from => Some(n),
        n if n > to => Some(n - count),
        _ => None,
    })?;
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    slide(sheet, axis, to + 1, -i64::from(count));
    if from <= known {
        ids(sheet, axis).remove(from, known);
    }
    freeze(draft, id, axis, |frozen| {
        frozen - (frozen.min(to) + 1).saturating_sub(from).min(frozen)
    });
    // The filter of a column that is gone hides nothing any more.
    if axis == Axis::Col {
        let session = draft.session();
        filter::settle(draft, id, &filtered, |pos| {
            let col = if pos.col < from { pos.col } else { pos.col + count };
            session.value(id, CellPos::new(pos.row, col))
        });
    }
    Ok(())
}

/// Where a chart floats, when it does so on this sheet.
fn floating<'a>(
    draft: &'a mut Draft,
    sheet: &str,
    chart: &str,
) -> Result<&'a mut Json<String, Value>, Refused> {
    let path = format!("charts/{chart}.json");
    let place = |file: &Value| file.get("place")?.get("sheet")?.as_str().map(str::to_string);
    if now(draft, &path).and_then(place).as_deref() != Some(sheet) {
        return Err(Refused("This chart is not on the sheet any more.".into()));
    }
    let place = draft.part(&path).get_mut("place").and_then(Value::as_object_mut);
    Ok(place.expect("the place was just read"))
}

fn freeze(draft: &mut Draft, id: &str, axis: Axis, change: impl Fn(u32) -> u32) {
    let key = if axis == Axis::Row { "rows" } else { "cols" };
    let path = format!("sheets/{id}.json");
    let frozen = now(draft, &path).and_then(|settings| settings.get("freeze")?.get(key)?.as_u64());
    let Some(now) = frozen.and_then(|now| u32::try_from(now).ok()) else { return };
    let new = change(now);
    if new != now
        && let Some(freeze) = draft.part(&path).get_mut("freeze").and_then(Value::as_object_mut)
    {
        freeze.insert(key.into(), new.into());
    }
}

/// Makes everything that names cells of a sheet follow its rows or columns to their new numbers. Gives
/// the headers that new columns of a table need.
fn renumber(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    to: impl Fn(u32) -> Option<u32>,
) -> Result<Vec<(CellPos, String)>, Refused> {
    let name = draft.session().sheet_name(id).to_lowercase();
    let turns = |line| (line == Line::Row) == (axis == Axis::Row);
    let read = |own: Option<&str>, formula: &str| {
        follow(formula, |on, line, n| {
            let here = on.map_or(own == Some(id), |on| on.to_lowercase() == name);
            if here && turns(line) { to(n) } else { Some(n) }
        })
    };
    let headers = table_columns(draft, id, axis, &to);
    rewrite_all(draft, How::Lines, read);
    // A chart stays by the cell it stood on, or where that was.
    for path in paths(draft).into_iter().filter(|path| path.starts_with("charts/")) {
        let Some(mut chart) = now(draft, &path).cloned() else { continue };
        let Some(place) = chart.get_mut("place") else { continue };
        let on_it = place.get("sheet").and_then(Value::as_str) == Some(id);
        let cell = place.get("cell").and_then(Value::as_str).and_then(|cell| cell.parse().ok());
        let Some(cell) = cell.filter(|_| on_it) else { continue };
        let CellPos { mut row, mut col } = cell;
        let line = if axis == Axis::Row { &mut row } else { &mut col };
        *line = (1..=*line).rev().find_map(&to).unwrap_or(1).min(most(axis));
        let new = CellPos::new(row, col);
        if new != cell {
            place["cell"] = new.to_string().into();
            draft.parts.insert(path, Some(chart));
        }
    }
    Ok(headers)
}

/// A table that gets columns or loses some has to list the ones it has now. Gives the headers of the
/// new ones.
fn table_columns(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    to: &impl Fn(u32) -> Option<u32>,
) -> Vec<(CellPos, String)> {
    let mut headers = Vec::new();
    if axis == Axis::Row {
        return headers;
    }
    for Table { path, range, columns: names, .. } in tables(draft, id) {
        let (first, end) = (range.start.col, range.end.col);
        let left: Vec<(u32, u32)> = (first..=end).filter_map(|col| Some((col, to(col)?))).collect();
        let (Some((_, start)), Some((_, stop))) = (left.first(), left.last()) else { continue };
        if names.len() as u32 != range.cols()
            || stop - start == end - first && left.len() as u32 == end - first + 1
        {
            continue;
        }
        let mut all = names.clone();
        let new = (*start..=*stop).map(|col| match left.iter().find(|(_, now)| *now == col) {
            Some((was, _)) => names[(was - first) as usize].clone(),
            None => {
                let name = free_column(&all, "");
                headers.push((CellPos::new(range.start.row, col), name.clone()));
                all.push(name.clone());
                name
            }
        });
        let new: Vec<String> = new.collect();
        let part = draft.part(&path);
        filter::keep(part, &new);
        part.insert("columns".into(), new.into());
    }
    headers
}

/// The files of the folder, with the ones that the draft adds.
pub(crate) fn paths(draft: &Draft) -> BTreeSet<String> {
    draft.session().files().parts.keys().chain(draft.parts.keys()).cloned().collect()
}

/// A file of the folder as it is in the draft.
pub(crate) fn now<'a>(draft: &'a Draft, path: &str) -> Option<&'a Value> {
    match draft.parts.get(path) {
        Some(part) => part.as_ref(),
        None => draft.session().files().parts.get(path),
    }
}

/// Adds, renames, moves, hides or takes away a sheet.
pub(crate) fn arrange(draft: &mut Draft, edit: SheetsEdit) -> Result<(), Refused> {
    // Sheets that `workbook.json` does not list come last, and are listed from now on.
    let mut order = draft.session().order().to_vec();
    let known = |id: &str| draft.session().index(id).is_some();
    let free = |draft: &Draft, name: &str, but: Option<&str>| {
        target::check_sheet_name(name)?;
        let session = draft.session();
        let mut others = session.order().iter().filter(|id| Some(id.as_str()) != but);
        match others.any(|id| session.sheet_name(id).to_lowercase() == name.to_lowercase()) {
            true => Err(Refused(format!("There is already a sheet named `{name}`."))),
            false => Ok(()),
        }
    };
    const LAST: &str = "A workbook needs at least one sheet that shows.";
    let hidden = |draft: &Draft, id: &str| {
        entry_of(&draft.book, id).is_some_and(|entry| entry.get("hidden") == Some(&json!(true)))
    };
    let mut hide = None;
    match edit {
        SheetsEdit::Name { was, name, to, scope } => {
            let was = (was.as_deref(), scope.as_deref());
            return names::edit(draft, was, name.as_deref(), to.as_deref());
        }
        SheetsEdit::DropWalk { id } => {
            draft.drop_part(&walk::file(&id));
            return Ok(());
        }
        SheetsEdit::Title { name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err(Refused("A workbook needs a title.".into()));
            }
            draft.book.insert("name".into(), name.into());
            return Ok(());
        }
        SheetsEdit::Add { id, name, at } => {
            free(draft, &name, None)?;
            if known(&id) || !sheet_model::book::is_id(&id) {
                return Err(Refused("The sheet could not be added. Try again.".into()));
            }
            order.insert(at.unwrap_or(order.len()).min(order.len()), id.clone());
            draft.sheets.insert(id, Some(SheetCells::new(name)));
        }
        SheetsEdit::Duplicate { from, id, name } => {
            free(draft, &name, None)?;
            if known(&id) || !sheet_model::book::is_id(&id) {
                return Err(Refused("The sheet could not be copied. Try again.".into()));
            }
            let at = order.iter().position(|other| *other == from).ok_or_else(gone)?;
            duplicate::of(draft, &from, &id, &name)?;
            order.insert(at + 1, id);
        }
        SheetsEdit::Rename { id, name } => {
            free(draft, &name, Some(&id))?;
            let was = draft.session().sheet_name(&id).to_lowercase();
            draft.sheet(&id).ok_or_else(gone)?.name.clone_from(&name);
            rewrite_all(draft, How::Sheets, |_, formula| {
                rename_sheets(formula, &[], |sheet| {
                    Some(if sheet.to_lowercase() == was { name.clone() } else { sheet.into() })
                })
            });
        }
        SheetsEdit::Move { id, to } => {
            let from = order.iter().position(|other| *other == id).ok_or_else(gone)?;
            order.remove(from);
            order.insert(to.min(order.len()), id);
        }
        SheetsEdit::Hide { id, hidden: off } => {
            if !known(&id) {
                return Err(gone());
            }
            if off && !order.iter().any(|other| *other != id && !hidden(draft, other)) {
                return Err(Refused(LAST.into()));
            }
            hide = Some((id, off));
        }
        SheetsEdit::Remove { id } => {
            if !known(&id) {
                return Err(gone());
            }
            if !order.iter().any(|other| *other != id && !hidden(draft, other)) {
                return Err(Refused(LAST.into()));
            }
            order.retain(|other| *other != id);
            let was = draft.session().sheet_name(&id).to_lowercase();
            draft.sheets.insert(id.clone(), None);
            let before: Vec<String> = {
                let session = draft.session();
                session.order().iter().map(|id| session.sheet_name(id).to_string()).collect()
            };
            rewrite_all(draft, How::Sheets, |_, formula| {
                rename_sheets(formula, &before, |sheet| {
                    (sheet.to_lowercase() != was).then(|| sheet.into())
                })
            });
            if let Some(Value::Array(names)) = draft.book.get_mut("names") {
                names.retain(|name| name.get("sheet").and_then(Value::as_str) != Some(&id));
            }
            // Its settings go with it, and so do the charts that were on it.
            let parts = draft.session().files().parts.iter();
            let on_it = parts.filter(|(path, part)| {
                let place = part.get("place").and_then(|place| place.get("sheet")?.as_str());
                **path == format!("sheets/{id}.json")
                    || **path == format!("dashboards/{id}.json")
                    || path.starts_with("charts/") && place == Some(&id)
            });
            let on_it: Vec<String> = on_it.map(|(path, _)| path.clone()).collect();
            draft.parts.extend(on_it.into_iter().map(|path| (path, None)));
        }
    }
    let list = order.iter().map(|id| {
        let mut entry = entry_of(&draft.book, id).cloned().unwrap_or_else(|| json!({ "id": id }));
        if let Some((_, hidden)) = hide.as_ref().filter(|(hidden, _)| hidden == id)
            && let Some(entry) = entry.as_object_mut()
        {
            match hidden {
                true => entry.insert("hidden".into(), true.into()),
                false => entry.shift_remove("hidden"),
            };
        }
        entry
    });
    let list: Vec<Value> = list.collect();
    draft.book.insert("sheets".into(), list.into());
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::nocalc::NoCalc;
    use crate::session::tests::files;
    use crate::suggest::{MOVED, Pick, Stamp, Why};
    use crate::wire::Files;
    use sheet_kit::SheetKit;
    use sheet_model::files::Author;
    use yrs::{ReadTxn, StateVector, TransactionMut};

    /// A page on some files, and the server's document.
    fn page_on(files: &Files) -> (Page, Doc) {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let session = Session::new("t", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut page =
            Page::new(session, Locale { year: 2027, day_first: false, decimal_comma: false }, 1234);
        page.receive(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        (page, doc)
    }

    const PLAN: &str = "# sheet: Plan\nA1 \"Month\"  @header\nB1 \"Sales\"  @header\nA2 1  @input fmt:currency0\n\
        B2 =A2*2  @calc fill:B2:B6\nA3 2  @input\nA4 3  @input\nB7 =SUM(B2:B6)  @total\n";

    pub fn plan() -> (Page, Doc) {
        let mut files = files(
            &[
                ("plan", PLAN),
                ("costs", "# sheet: Costs\nA1 =Plan!B4+Plan!B7\nA2 =SUM(Plan!B:B)\n"),
            ],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}, {"id": "costs"}],
                "names": [{"name": "Total", "ref": "Plan!$B$7"}], "watched": ["Total", "Plan!B4"]}),
        );
        let mut part = |path: &str, value| files.parts.insert(path.to_string(), value);
        part(
            "sheets/plan.json",
            json!({"version": 1, "rows": [{"range": "4:5", "size": 40}],
            "freeze": {"rows": 1}, "merges": ["A6:B6"],
            "conditional": [{"range": "B2:B6", "rule": "formula", "formula": "=A2>1", "style": "s"}]}),
        );
        part(
            "charts/sales.json",
            json!({"version": 1, "type": "column", "title": "Plan!B2",
            "place": {"sheet": "plan", "cell": "D4", "width": 400, "height": 300},
            "categories": "Plan!A2:A6",
            "series": [{"values": "Plan!B2:B6", "totals": ["Plan!B2", "Plan!B6"]}]}),
        );
        page_on(&files)
    }

    fn edits(value: Value) -> Vec<SheetEdit> {
        serde_json::from_value(value).unwrap()
    }

    fn lines(page: &Page, sheet: &str) -> Vec<String> {
        let sheet = &page.session.files().sheets[sheet];
        let line = |(pos, line): (&CellPos, &CellLine)| {
            line.text(*pos).split_whitespace().collect::<Vec<_>>().join(" ")
        };
        sheet.cells.iter().map(line).collect()
    }

    pub fn input(page: &Page, sheet: &str, a1: &str) -> String {
        let pos: CellPos = a1.parse().unwrap();
        page.input(sheet, At { row: pos.row, col: pos.col })
    }

    fn part<'a>(page: &'a Page, path: &str) -> &'a Value {
        &page.session.files().parts[path]
    }

    fn undo_brings_back(page: &mut Page, before: &Wire) {
        // The number that stands for cuts and pastes is always a new one.
        let plain = |mut content: Wire| {
            content.0.remove(wire::MOVES);
            content
        };
        let content = |page: &Page| plain(page.content());
        let before = &plain(before.clone());
        let after = content(page);
        assert_ne!(after, *before);
        page.undo();
        assert_eq!(content(page), *before);
        page.redo();
        assert_eq!(content(page), after);
        page.undo();
    }

    #[test]
    fn typing_keeps_the_look_and_gives_a_format_only_where_there_is_none() {
        let (mut page, _) = plan();
        let before = page.content();
        page.apply(
            "plan",
            edits(json!([{"type": "set", "cells": [
                {"row": 2, "col": 1, "input": "1,250"},
                {"row": 3, "col": 1, "input": "$12.50"},
                {"row": 9, "col": 1, "input": "5%"},
                {"row": 4, "col": 2, "input": "=A4*3"},
                {"row": 1, "col": 1, "input": ""},
            ]}])),
        )
        .unwrap();
        let now = lines(&page, "plan");
        assert!(now.contains(&"A1 blank @header".into()), "{now:?}");
        assert!(now.contains(&"A2 1250 @input fmt:currency0".into()), "{now:?}");
        assert!(now.contains(&"A3 12.5 @input fmt:currency2".into()), "{now:?}");
        assert!(now.contains(&"A9 0.05 fmt:percent0".into()), "{now:?}");
        assert!(now.contains(&"B4 =A4*3 @calc".into()), "{now:?}");
        assert_eq!(input(&page, "plan", "B5"), "=A5*2");
        undo_brings_back(&mut page, &before);
    }

    #[test]
    fn words_of_a_cell_keep_their_own_look() {
        let (mut page, _doc) = plan();
        let go = |page: &mut Page, value: Value| page.apply("plan", edits(value)).unwrap();
        let line = |page: &Page, at: &str| {
            lines(page, "plan").into_iter().find(|line| line.starts_with(at)).unwrap_or_default()
        };
        let words = json!([{"text": "Late", "bold": true}, {"text": ": "},
            {"text": "invoice", "link": "tea.example", "color": "danger"}]);
        let set = |input: &str, words: &Value| json!([{"type": "set", "cells": [{"row": 3, "col": 1, "input": input, "words": words}]}]);
        go(&mut page, set("Late: invoice", &words));
        let late = r#"md"**Late**: [invoice](https://tea.example){danger}""#;
        assert_eq!(line(&page, "A3"), format!("A3 {late} @input"));
        let at = Rect { top: 3, left: 1, bottom: 3, right: 1 };
        let view = json!(page.views("plan", at).pop().unwrap().2);
        assert_eq!(view["words"][0], json!({"text": "Late", "bold": true}));
        assert_eq!(view["words"][2]["link"], "https://tea.example");
        // Words that do not belong to the text say nothing, and neither do those of a number.
        go(&mut page, set("Soon", &words));
        assert_eq!(line(&page, "A3"), "A3 \"Soon\" @input");
        go(&mut page, set("12", &json!([{"text": "12", "bold": true}])));
        assert_eq!(line(&page, "A3"), "A3 12 @input");
        // A fill takes them along, and typing the text again without them does not.
        go(&mut page, set("Late: invoice", &words));
        go(
            &mut page,
            json!([{"type": "set", "cells": [{"row": 4, "col": 1, "input": "Late: invoice"}],
                "fill": {"source": {"top": 3, "left": 1, "bottom": 3, "right": 1},
                    "target": {"top": 3, "left": 1, "bottom": 4, "right": 1}}}]),
        );
        assert_eq!(line(&page, "A4"), format!("A4 {late} @input"));
        go(&mut page, set("Late: invoice", &Value::Null));
        assert_eq!(line(&page, "A3"), "A3 \"Late: invoice\" @input");
        // What the whole cell says from now on, its words no longer do.
        let look = |change: Value| {
            let mut edit =
                json!({"type": "look", "ranges": [{"top": 4, "left": 1, "bottom": 4, "right": 1}]});
            edit.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            json!([edit])
        };
        go(&mut page, look(json!({"style": {"fill": "accent-soft"}})));
        assert!(line(&page, "A4").contains(late));
        go(&mut page, look(json!({"style": {"bold": null}})));
        assert!(line(&page, "A4").contains(r#"md"Late: [invoice]"#));
        go(&mut page, look(json!({"style": null})));
        assert_eq!(line(&page, "A4"), r#"A4 md"Late: [invoice](https://tea.example)" @input"#);
        go(&mut page, look(json!({"link": "B2"})));
        assert_eq!(line(&page, "A4"), r##"A4 "Late: invoice" @input link:#B2"##);
        // Text that came with a look for all of it is typed text like any other.
        let typed = |input: &str| {
            let mut edits = look(json!({"style": {"bold": true}}));
            let cells = json!([{"row": 4, "col": 1, "input": input}]);
            edits.as_array_mut().unwrap().push(json!({"type": "set", "cells": cells}));
            edits
        };
        go(&mut page, typed("https://tea.example"));
        assert!(!line(&page, "A4").contains("link:"), "{}", line(&page, "A4"));
        go(&mut page, typed("a\nb"));
        let a4 = Rect { top: 4, left: 1, bottom: 4, right: 1 };
        let style = page.views("plan", a4).pop().and_then(|(.., view)| view.style).unwrap();
        assert_eq!((style.wrap, style.bold), (Some(true), Some(true)));
    }

    #[test]
    fn a_link_stays_with_its_cell() {
        let (mut page, _) = plan();
        let at = json!([{"top": 2, "left": 1, "bottom": 2, "right": 1}]);
        let look = |link: Value| edits(json!([{"type": "look", "ranges": at, "link": link}]));
        page.apply("plan", look("tea.example/a b".into())).unwrap();
        let shown = |page: &Page, row| {
            let at = Rect { top: row, left: 1, bottom: row, right: 1 };
            page.views("plan", at).pop().and_then(|(.., view)| view.link)
        };
        assert_eq!(shown(&page, 2).as_deref(), Some("https://tea.example/a%20b"));
        assert!(
            lines(&page, "plan")
                .iter()
                .any(|line| line.ends_with("link:https://tea.example/a%20b"))
        );
        // Other words keep it, and it goes along when a row comes in above.
        let set = |row: u32, input: &str| {
            edits(json!([{"type": "set", "cells": [{"row": row, "col": 1, "input": input}]}]))
        };
        page.apply("plan", set(2, "Shop")).unwrap();
        page.apply("plan", edits(json!([{"type": "insert", "axis": "row", "at": 2, "count": 1}])))
            .unwrap();
        assert_eq!(shown(&page, 2), None);
        assert!(shown(&page, 3).is_some());
        // An address of its own leads there, and an empty cell nowhere.
        page.apply("plan", set(3, "www.rides.example")).unwrap();
        assert_eq!(shown(&page, 3).as_deref(), Some("https://www.rides.example"));
        page.apply("plan", set(3, "Shop")).unwrap();
        assert_eq!(shown(&page, 3), None);
        let error = page.apply("plan", look("javascript:alert(1)".into())).unwrap_err();
        assert!(error.0.contains("is not an address"), "{error}");
    }

    #[test]
    fn a_filled_formula_stays_one_line() {
        let (mut page, _) = plan();
        let cells: Vec<Value> = (3..=8)
            .map(|row| json!({"row": row, "col": 3, "input": format!("=B{row}+1")}))
            .collect();
        page.apply("plan", edits(json!([
            {"type": "set", "cells": [{"row": 2, "col": 3, "input": "=B2+1"}]},
            {"type": "look", "ranges": [{"top": 2, "left": 3, "bottom": 2, "right": 3}], "role": "calc"},
        ]))).unwrap();
        page.apply(
            "plan",
            edits(json!([{"type": "set", "cells": cells, "fill": {
            "source": {"top": 2, "left": 3, "bottom": 2, "right": 3},
            "target": {"top": 2, "left": 3, "bottom": 8, "right": 3}}}])),
        )
        .unwrap();
        assert!(lines(&page, "plan").contains(&"C2 =B2+1 @calc fill:C2:C8".into()));
    }

    #[test]
    fn a_moved_block_takes_its_readers_along() {
        let (mut page, _) = plan();
        let before = page.content();
        page.apply(
            "plan",
            edits(json!([{"type": "move",
            "from": {"top": 4, "left": 1, "bottom": 4, "right": 2}, "to": {"row": 10, "col": 4}}])),
        )
        .unwrap();
        assert_eq!(input(&page, "plan", "E10"), "=D10*2");
        assert_eq!(input(&page, "plan", "B4"), "");
        assert_eq!(input(&page, "plan", "B5"), "=A5*2");
        assert_eq!(input(&page, "costs", "A1"), "=Plan!E10+Plan!B7");
        assert_eq!(page.session.files().book["watched"], json!(["Total", "Plan!E10"]));
        undo_brings_back(&mut page, &before);
        // What the cells land on is gone for the formulas that read it.
        page.apply(
            "plan",
            edits(json!([{"type": "move",
            "from": {"top": 2, "left": 1, "bottom": 2, "right": 1}, "to": {"row": 7, "col": 2}}])),
        )
        .unwrap();
        assert_eq!(input(&page, "costs", "A1"), "=Plan!B4+Plan!#REF!");
        assert_eq!(page.session.files().book["names"], json!([{"name": "Total", "ref": "=#REF!"}]));
    }

    #[test]
    fn cells_are_merged_and_split() {
        let (mut page, _) = plan();
        let before = page.content();
        let merges = |page: &Page| page.sheet("plan").unwrap()["merges"].clone();
        let rect = |a1: &str| serde_json::to_value(Rect::of(a1.parse().unwrap())).unwrap();
        assert_eq!(merges(&page), json!([rect("A6:B6")]));
        // The first cell keeps what it holds, and a merged cell in the way is split.
        page.apply("plan", edits(json!([{"type": "merge", "ranges": [rect("A3:B6")]}]))).unwrap();
        assert_eq!(merges(&page), json!([rect("A3:B6")]));
        let shown = |page: &Page| ["A3", "B3", "A4", "B4", "B2"].map(|at| input(page, "plan", at));
        assert_eq!(shown(&page), ["2", "", "", "", "=A2*2"]);
        assert!(lines(&page, "plan").iter().any(|line| line.contains("blank @calc")));
        undo_brings_back(&mut page, &before);

        // What is held further in moves to the first cell. Formulas that read either one read it.
        page.apply(
            "costs",
            edits(json!([{"type": "set", "cells": [
            {"row": 5, "col": 1, "input": "=B7"}, {"row": 5, "col": 2, "input": "=B8"},
            {"row": 8, "col": 2, "input": "9"}]}])),
        )
        .unwrap();
        let before = page.content();
        let edit = json!([{"type": "move", "from": rect("B8:B8"), "to": {"row": 7, "col": 2}},
            {"type": "merge", "ranges": [rect("B7:C8")]}]);
        page.apply("costs", edits(edit)).unwrap();
        assert_eq!(
            ["A5", "B5", "B7", "B8"].map(|at| input(&page, "costs", at)),
            ["=B7", "=B7", "9", ""]
        );
        undo_brings_back(&mut page, &before);

        // A moved block takes the merged cells in it along, and splits those it lands on.
        let before = page.content();
        let edit = json!([{"type": "move", "from": rect("A6:B7"), "to": {"row": 10, "col": 3}},
            {"type": "merge", "ranges": [rect("D20:E20"), rect("F20:F21")]},
            {"type": "move", "from": rect("A1:A1"), "to": {"row": 20, "col": 5}}]);
        page.apply("plan", edits(edit)).unwrap();
        assert_eq!(merges(&page), json!([rect("C10:D10"), rect("F20:F21")]));
        undo_brings_back(&mut page, &before);
        page.apply("plan", edits(json!([{"type": "unmerge", "ranges": [rect("A1:F99")]}])))
            .unwrap();
        assert_eq!(merges(&page), json!([]));
        assert!(part(&page, "sheets/plan.json").get("merges").is_none());

        // One column left of a merged cell is a cell of its own.
        page.apply("plan", edits(json!([{"type": "merge", "ranges": [rect("A6:B6")]}]))).unwrap();
        page.apply("plan", edits(json!([{"type": "remove", "axis": "col", "from": 2, "to": 2}])))
            .unwrap();
        assert_eq!(merges(&page), json!([]));
        assert!(
            page.apply(
                "plan",
                edits(json!([{"type": "merge",
            "ranges": [rect("A1:B2"), rect("B2:C3")]}]))
            )
            .is_err()
        );
    }

    #[test]
    fn everything_follows_new_rows() {
        let (mut page, _) = plan();
        let before = page.content();
        page.apply("plan", edits(json!([{"type": "insert", "axis": "row", "at": 4, "count": 2}])))
            .unwrap();
        assert_eq!(
            lines(&page, "plan"),
            [
                "A1 \"Month\" @header",
                "B1 \"Sales\" @header",
                "A2 1 @input fmt:currency0",
                "B2 =A2*2 @calc fill:B2:B3",
                "A3 2 @input",
                "A4 blank @input fill:A4:A5",
                "B4 blank @calc fill:B4:B5",
                "A6 3 @input",
                "B6 =A6*2 @calc fill:B6:B8",
                "B9 =SUM(B2:B8) @total"
            ]
        );
        assert_eq!(input(&page, "costs", "A1"), "=Plan!B6+Plan!B9");
        assert_eq!(input(&page, "costs", "A2"), "=SUM(Plan!B:B)");
        assert_eq!(page.session.files().book["names"][0]["ref"], "Plan!$B$9");
        let sheet = part(&page, "sheets/plan.json");
        assert_eq!(sheet["rows"], json!([{"range": "6:7", "size": 40}]));
        assert_eq!(sheet["merges"], json!(["A8:B8"]));
        assert_eq!(sheet["conditional"][0]["range"], "B2:B8");
        let chart = part(&page, "charts/sales.json");
        assert_eq!(chart["place"]["cell"], "D6");
        let totals = json!(["Plan!B2", "Plan!B8"]);
        assert_eq!(chart["series"], json!([{"values": "Plan!B2:B8", "totals": totals}]));
        assert_eq!(chart["title"], "Plan!B2");
        // The old rows keep their ids, and the new ones have some that nobody else can pick.
        let rows = page.content().get("sheets", "plan/rows").unwrap().clone();
        assert!(
            rows.starts_with("r1..r3 r") && rows.len() == "r1..r3 r1234567a r1234567b".len(),
            "{rows}"
        );
        undo_brings_back(&mut page, &before);
        page.apply("plan", edits(json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}])))
            .unwrap();
        assert_eq!(part(&page, "sheets/plan.json")["freeze"], json!({"rows": 2}));
        assert_eq!(input(&page, "plan", "B8"), "=SUM(B3:B7)");
    }

    #[test]
    fn everything_follows_rows_that_go() {
        let (mut page, _) = plan();
        let before = page.content();
        page.apply("plan", edits(json!([{"type": "remove", "axis": "row", "from": 4, "to": 6}])))
            .unwrap();
        assert_eq!(input(&page, "plan", "B4"), "=SUM(B2:B3)");
        assert_eq!(input(&page, "costs", "A1"), "=Plan!#REF!+Plan!B4");
        assert_eq!(page.session.files().book["watched"], json!(["Total"]));
        let sheet = part(&page, "sheets/plan.json");
        assert_eq!((sheet.get("rows"), sheet["merges"].clone()), (None, json!([])));
        // A total goes with its cell.
        assert_eq!(part(&page, "charts/sales.json")["series"][0]["totals"], json!(["Plan!B2"]));
        undo_brings_back(&mut page, &before);
        // Without its numbers there is no chart.
        page.apply("plan", edits(json!([{"type": "remove", "axis": "col", "from": 2, "to": 2}])))
            .unwrap();
        assert!(!page.session.files().parts.contains_key("charts/sales.json"));
        undo_brings_back(&mut page, &before);
    }

    #[test]
    fn a_table_lists_the_columns_it_has() {
        let mut files = files(
            &[(
                "data",
                "# sheet: Data\nA1 \"Name\"\nB1 \"Size\"\nC1 \"Cost\"\nA2 \"x\"\nB2 1\nC2 2\n",
            )],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "Things",
            "ref": "Data!A1:C2", "columns": ["Name", "Size", "Cost"]}),
        );
        let (mut page, _) = page_on(&files);
        page.apply("data", edits(json!([{"type": "insert", "axis": "col", "at": 2, "count": 1}])))
            .unwrap();
        let table = part(&page, "tables/t.json");
        assert_eq!(table["ref"], "Data!A1:D2");
        assert_eq!(table["columns"], json!(["Name", "Column1", "Size", "Cost"]));
        assert_eq!(input(&page, "data", "B1"), "Column1");
        page.apply("data", edits(json!([{"type": "remove", "axis": "col", "from": 1, "to": 2}])))
            .unwrap();
        assert_eq!(part(&page, "tables/t.json")["columns"], json!(["Size", "Cost"]));
        let row = edits(json!([{"type": "remove", "axis": "row", "from": 1, "to": 1}]));
        assert!(page.apply("data", row).unwrap_err().0.contains("headers of the table Things"));
        page.apply("data", edits(json!([{"type": "remove", "axis": "row", "from": 1, "to": 2}])))
            .unwrap();
        assert!(!page.session.files().parts.contains_key("tables/t.json"));
    }

    #[test]
    fn formatting_is_named_once_and_built_up() {
        let (mut page, _) = plan();
        let before = page.content();
        let at = json!([{"top": 2, "left": 1, "bottom": 3, "right": 2}]);
        page.apply("plan", edits(json!([{"type": "look", "ranges": at, "style": {"bold": true}}])))
            .unwrap();
        page.apply(
            "plan",
            edits(json!([{"type": "look", "ranges": at, "style": {"fill": "accent"},
            "format": "#,##0.000"}])),
        )
        .unwrap();
        let styles = part(&page, "styles.json");
        assert_eq!(
            styles["styles"],
            json!({"bold": {"bold": true},
            "bold-on-accent": {"bold": true, "fill": "accent"}})
        );
        assert_eq!(styles["formats"], json!({"number-1": "#,##0.000"}));
        let now = lines(&page, "plan");
        assert!(now.contains(&"A2 1 @input fmt:number-1 style:bold-on-accent".into()), "{now:?}");
        assert!(
            now.contains(&"B2 =A2*2 @calc fmt:number-1 style:bold-on-accent fill:B2:B3".into()),
            "{now:?}"
        );
        let view = page.views("plan", Rect { top: 2, left: 1, bottom: 2, right: 1 });
        let view = serde_json::to_value(&view[0].2).unwrap();
        assert_eq!(
            view,
            json!({"text": "1.000", "kind": "number", "role": "input",
            "style": {"bold": true, "fill": "accent"}, "format": "#,##0.000", "formatName": "number-1"})
        );
        page.apply(
            "plan",
            edits(json!([{"type": "look", "ranges": at, "style": {"bold": null, "fill": null},
            "format": "currency0", "role": null}])),
        )
        .unwrap();
        assert!(lines(&page, "plan").contains(&"A2 1 fmt:currency0".into()));
        for _ in 0..3 {
            page.undo();
        }
        assert_eq!(page.content(), before);
        assert!(
            page.apply("plan", edits(json!([{"type": "look", "ranges": at, "format": "[oops"}])))
                .is_err()
        );
        assert_eq!(page.content(), before);
    }

    #[test]
    fn a_whole_column_is_styled_as_far_as_it_makes_sense() {
        let (mut page, _) = plan();
        let all = json!([{"top": 1, "left": 5, "bottom": MAX_ROWS, "right": 5}]);
        page.apply("plan", edits(json!([{"type": "look", "ranges": all, "format": "percent0"}])))
            .unwrap();
        assert!(lines(&page, "plan").contains(&"E1 blank fmt:percent0 fill:E1:E1000".into()));
        assert_eq!(
            page.sheet("plan").unwrap()["used"],
            json!({"top": 1, "left": 1, "bottom": 7, "right": 2})
        );
        page.apply("plan", edits(json!([{"type": "clear", "ranges": all}]))).unwrap();
        assert!(lines(&page, "plan").contains(&"E1 blank fmt:percent0 fill:E1:E1000".into()));
    }

    #[test]
    fn hidden_rows_come_back_in_their_size() {
        let (mut page, _) = plan();
        let hide = |from, to, hidden| {
            edits(
                json!([{"type": "hide", "axis": "row", "from": from, "to": to, "hidden": hidden}]),
            )
        };
        page.apply("plan", hide(3, 4, true)).unwrap();
        assert_eq!(
            page.sheet("plan").unwrap()["rows"]["bands"],
            json!([[3, 3, 0.0], [4, 4, 0.0], [5, 5, 40.0]])
        );
        page.apply("plan", hide(3, 4, false)).unwrap();
        assert_eq!(part(&page, "sheets/plan.json")["rows"], json!([{"range": "4:5", "size": 40}]));
    }

    #[test]
    fn rows_are_grouped_and_their_groups_closed() {
        let (mut page, _) = plan();
        let runs = |runs: Value| edits(json!([{"type": "outline", "axis": "row", "runs": runs}]));
        page.apply("plan", runs(json!([{"from": 3, "to": 5, "level": 1}]))).unwrap();
        page.apply("plan", runs(json!([{"from": 4, "to": 4, "level": 2, "closed": true}])))
            .unwrap();
        assert_eq!(
            page.sheet("plan").unwrap()["rows"]["outline"],
            json!([{"from": 3, "to": 3, "level": 1, "closed": false},
                {"from": 4, "to": 4, "level": 2, "closed": true},
                {"from": 5, "to": 5, "level": 1, "closed": false}])
        );
        // The sizes the rows have are kept.
        assert_eq!(
            part(&page, "sheets/plan.json")["rows"],
            json!([{"range": "3", "level": 1}, {"range": "4", "size": 40, "level": 2, "collapsed": true},
                {"range": "5", "size": 40, "level": 1}])
        );
        page.apply("plan", runs(json!([{"from": 3, "to": 5, "level": 0}]))).unwrap();
        assert_eq!(part(&page, "sheets/plan.json")["rows"], json!([{"range": "4:5", "size": 40}]));
    }

    #[test]
    fn sheets_are_added_renamed_moved_hidden_and_removed() {
        let (mut page, _) = plan();
        let before = page.content();
        let edit = |value| serde_json::from_value::<SheetsEdit>(value).unwrap();
        page.arrange(edit(json!({"type": "add", "id": "s-1", "name": "Notes", "at": 1}))).unwrap();
        page.arrange(edit(json!({"type": "rename", "id": "plan", "name": "Year 1"}))).unwrap();
        assert_eq!(input(&page, "costs", "A1"), "='Year 1'!B4+'Year 1'!B7");
        assert_eq!(part(&page, "charts/sales.json")["categories"], "'Year 1'!A2:A6");
        page.arrange(edit(json!({"type": "move", "id": "plan", "to": 2}))).unwrap();
        page.arrange(edit(json!({"type": "hide", "id": "s-1", "hidden": true}))).unwrap();
        assert_eq!(
            page.workbook()["sheets"],
            json!([{"id": "s-1", "name": "Notes", "hidden": true},
            {"id": "costs", "name": "Costs"}, {"id": "plan", "name": "Year 1"}])
        );
        assert!(
            page.arrange(edit(json!({"type": "rename", "id": "plan", "name": "costs"}))).is_err()
        );
        page.arrange(edit(json!({"type": "remove", "id": "plan"}))).unwrap();
        assert_eq!(input(&page, "costs", "A1"), "=#REF!+#REF!");
        let files = page.session.files();
        assert!(files.parts.is_empty(), "{:?}", files.parts);
        assert_eq!(files.book["watched"], json!(["Total"]));
        for _ in 0..5 {
            page.undo();
        }
        assert_eq!(page.content(), before);
        assert_eq!(page.workbook()["canUndo"], false);
    }

    #[test]
    fn undo_leaves_what_others_did_since() {
        let (mut page, doc) = plan();
        let type_in = |row, input: &str| {
            edits(json!([{"type": "set", "cells": [
            {"row": row, "col": 1, "input": input}, {"row": row + 1, "col": 1, "input": input}]}]))
        };
        page.apply("plan", type_in(3, "77")).unwrap();
        // Someone else writes one of the two, and a cell of their own.
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        assert_eq!(Wire::read(&doc.transact()), page.content());
        let mut other = Session::new("o", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut txn = doc.transact_mut();
        other.sync_in(&mut txn);
        other
            .change(&mut txn, |draft| {
                set(
                    draft,
                    "plan",
                    vec![
                        Typed { row: 4, col: 1, input: "88".into(), words: None },
                        Typed { row: 9, col: 1, input: "99".into(), words: None },
                    ],
                    None,
                    (Locale { year: 2027, day_first: false, decimal_comma: false }, true),
                )
            })
            .unwrap();
        drop(txn);
        page.receive(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        assert_eq!(page.undo().as_deref(), Some("plan"));
        let shown = |page: &Page| ["A3", "A4", "A9"].map(|a1| input(page, "plan", a1));
        assert_eq!(shown(&page), ["2", "88", "99"]);
        page.redo();
        assert_eq!(shown(&page), ["77", "88", "99"]);
    }

    /// Another person's page on the server's document.
    pub fn page_on_doc(doc: &Doc) -> Page {
        let session = Session::new("o", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut other =
            Page::new(session, Locale { year: 2027, day_first: false, decimal_comma: false }, 99);
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        other.receive(&whole).unwrap();
        other
    }

    /// Someone else changes the server's document, once it has what the page did, and the page hears.
    fn someone_else(page: &mut Page, doc: &Doc, act: impl FnOnce(&mut Page)) {
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        let whole = |doc: &Doc| doc.transact().encode_state_as_update_v1(&StateVector::default());
        let mut other = page_on_doc(doc);
        act(&mut other);
        while let Some(update) = other.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        page.receive(&whole(doc)).unwrap();
        // After two cuts and pastes, the page has a number to send.
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        assert_eq!(page.content(), Wire::read(&doc.transact()));
    }

    pub fn typed(a1: &str, input: &str) -> Vec<SheetEdit> {
        let pos: CellPos = a1.parse().unwrap();
        edits(json!([{"type": "set", "cells": [{"row": pos.row, "col": pos.col, "input": input}]}]))
    }

    fn lines_edit(kind: &str, axis: &str, from: u32, to: u32) -> Vec<SheetEdit> {
        edits(match kind {
            "insert" => json!([{"type": kind, "axis": axis, "at": from, "count": to}]),
            _ => json!([{"type": kind, "axis": axis, "from": from, "to": to}]),
        })
    }

    #[test]
    fn times_read_as_times_and_add_up_to_hours() {
        let (mut page, _doc) = plan();
        for (at, text) in [
            ("H1", "9:15"),
            ("H2", "14:20"),
            ("H3", "2:30 PM"),
            ("H4", "=H2-H1"),
            ("H5", "=SUM(H1:H2)"),
            ("H6", "=(H2-H1)*24"),
            ("H7", "=H1/H2"),
            ("H8", "=H4*2"),
            ("H9", "=MAX(H1:H2)"),
            ("H10", "26:30"),
            ("H11", "=TIME(9,30,0)"),
        ] {
            page.apply("plan", typed(at, text)).unwrap();
        }
        let code = |row| {
            let name = page.session.cells("plan")[&CellPos::new(row, 8)].format.clone()?;
            page.shown().code(&name).map(str::to_string)
        };
        let codes: Vec<Option<String>> = (1..=11).map(code).collect();
        let hours = Some("[h]:mm");
        assert_eq!(
            codes.iter().map(Option::as_deref).collect::<Vec<_>>(),
            [
                Some("h:mm"),
                Some("h:mm"),
                Some("h:mm AM/PM"),
                hours,
                hours,
                None,
                None,
                hours,
                Some("h:mm"),
                hours,
                Some("h:mm"),
            ]
        );
        let input = |row| page.input("plan", At { row, col: 8 });
        assert_eq!([1, 3, 4, 10].map(input), ["9:15", "2:30 PM", "=H2-H1", "26:30"]);
        // The hours of the first formula are the format of all others.
        let formats = page.session.files().parts["styles.json"]["formats"].as_object().unwrap();
        assert_eq!(formats.values().filter(|code| **code == json!("[h]:mm")).count(), 1);
    }

    #[test]
    fn a_name_is_made_changed_and_taken_away() {
        let (mut page, _doc) = plan();
        let name = |page: &mut Page, edit: Value| {
            page.arrange(serde_json::from_value(edit).unwrap()).map_err(|why| why.0)
        };
        let formula = |page: &Page| page.input("plan", At { row: 1, col: 8 });
        page.apply("plan", typed("G1", "5%")).unwrap();
        name(&mut page, json!({"type": "name", "name": "TaxRate", "to": "Plan!G1"})).unwrap();
        page.apply("plan", typed("H1", "=100*taxrate+LEN(\"TaxRate\")")).unwrap();
        let names = |page: &Page| page.workbook()["names"].clone();
        assert_eq!(names(&page)[0]["refersTo"], "Plan!G1");
        assert_eq!(names(&page)[0]["sheet"], "plan");
        for (edit, why) in [
            (json!({"type": "name", "name": "taxrate", "to": "Plan!G2"}), "is a name already"),
            (json!({"type": "name", "name": "Q1", "to": "Plan!G2"}), "cannot be a name"),
            (json!({"type": "name", "name": "Rate", "to": "=G2*2"}), "with its sheet"),
            (json!({"type": "name", "was": "Rate", "name": "Rate2"}), "no name `Rate`"),
        ] {
            let said = name(&mut page, edit).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        name(&mut page, json!({"type": "name", "was": "TaxRate", "name": "Tax.Rate"})).unwrap();
        assert_eq!(formula(&page), "=100*Tax.Rate+LEN(\"TaxRate\")");
        name(
            &mut page,
            json!({"type": "name", "was": "Tax.Rate", "name": "Tax.Rate",
            "to": "Plan!G1:G2"}),
        )
        .unwrap();
        assert_eq!(names(&page)[0]["refersTo"], "Plan!G1:G2");
        page.undo();
        name(&mut page, json!({"type": "name", "was": "Tax.Rate"})).unwrap();
        assert_eq!(names(&page).as_array().unwrap().len(), 1);
        assert_eq!(formula(&page), "=100*Plan!$G$1+LEN(\"TaxRate\")");
        page.undo();
        assert_eq!(formula(&page), "=100*Tax.Rate+LEN(\"TaxRate\")");
    }

    #[test]
    fn a_name_of_one_sheet_and_one_of_all_are_two() {
        let files = files(
            &[("plan", "# sheet: Plan\nG1 1\nG2 2\n"), ("other", "# sheet: Other\nB1 1\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}, {"id": "other"}],
                "names": [{"name": "Total", "ref": "Plan!$G$1"},
                    {"name": "Total", "ref": "Plan!$G$2", "sheet": "plan"}]}),
        );
        let (mut page, _doc) = page_on(&files);
        let other = "other";
        let name = |page: &mut Page, edit: Value| {
            page.arrange(serde_json::from_value(edit).unwrap()).map_err(|why| why.0)
        };
        let set = |page: &mut Page, sheet: &str, a1: &str, input: &str| {
            let at: CellPos = a1.parse().unwrap();
            let edit = json!([{"type": "set", "cells": [
                {"row": at.row, "col": at.col, "input": input}]}]);
            page.apply(sheet, edits(edit)).unwrap();
        };
        set(&mut page, "plan", "H1", "=Total*2");
        set(&mut page, other, "A1", "=Total*2");
        set(&mut page, other, "A2", "=Plan!Total*2");
        let all = |page: &Page| {
            let at = |row| At { row, col: 1 };
            let own = page.input("plan", At { row: 1, col: 8 });
            [own, page.input(other, at(1)), page.input(other, at(2))]
        };
        name(&mut page, json!({"type": "name", "was": "Total", "name": "Sum1x"})).unwrap();
        assert_eq!(all(&page), ["=Total*2", "=Sum1x*2", "=Plan!Total*2"]);
        page.undo();
        name(&mut page, json!({"type": "name", "was": "Total", "scope": "plan", "name": "Own"}))
            .unwrap();
        assert_eq!(all(&page), ["=Own*2", "=Total*2", "=Plan!Own*2"]);
        name(&mut page, json!({"type": "name", "was": "Own", "scope": "plan"})).unwrap();
        assert_eq!(all(&page), ["=Plan!$G$2*2", "=Total*2", "=Plan!$G$2*2"]);
    }

    #[test]
    fn typed_signs_and_sums_count() {
        let (mut page, _doc) = plan();
        let shown = |page: &mut Page, input: &str| {
            page.apply("plan", typed("H1", input)).unwrap();
            let line = lines(page, "plan").into_iter().find(|line| line.starts_with("H1"));
            (line.unwrap_or_default(), page.input("plan", At { row: 1, col: 8 }))
        };
        assert_eq!(shown(&mut page, "$30").0, "H1 30 fmt:currency0");
        let euros = shown(&mut page, "€45").0;
        assert!(euros.starts_with("H1 45 ") && !euros.contains("currency0"), "{euros}");
        assert_eq!(shown(&mut page, "$7.50").0, "H1 7.5 fmt:currency2");
        assert_eq!(shown(&mut page, "$8").0, "H1 8 fmt:currency2");
        assert_eq!(shown(&mut page, "+5+3").1, "=+5+3");
        assert_eq!(shown(&mut page, "-B2").1, "=-B2");
        assert_eq!(shown(&mut page, "+total*2").1, "=+total*2");
        for words in [
            "+1-555-0100",
            "+1 555 0100",
            "+49 30 5550100",
            "+1 (555) 010-0100",
            "+49/30/1234567",
            "-tax",
            "- B2 is wrong",
            "'-B2",
            "'+5+3",
        ] {
            assert_eq!(shown(&mut page, words).1, words);
        }
        let cell = At { row: 1, col: 8 };
        assert_eq!(page.entered("plan", cell, "+B2*2"), "=+B2*2");
        for same in ["'+B2*2", "=B2", "+49/30/1234567", "-5"] {
            assert_eq!(page.entered("plan", cell, same), same);
        }
    }

    #[test]
    fn scales_stay_whole_and_only_seen_rows_change() {
        let (mut page, _doc) = plan();
        let at = |a1: &str| {
            let range: CellRange = a1.parse().unwrap();
            let (a, b) = (range.start, range.end);
            json!({"top": a.row, "left": a.col, "bottom": b.row, "right": b.col})
        };
        let rule = json!({"rule": "dataBar", "color": "accent"});
        let rule = json!({"range": at("H2:H7"), "rule": rule});
        let edit = json!([{"type": "rule", "at": 0, "rule": rule}]);
        page.apply("plan", edits(edit)).unwrap();
        let ranges = |page: &Page| -> Vec<String> {
            let list = part(page, "sheets/plan.json").get("conditional").cloned();
            let list = list.unwrap_or(json!([]));
            let list = list.as_array().unwrap().iter();
            list.map(|one| one["range"].as_str().unwrap().to_string()).collect()
        };
        for (from, to, now) in [
            ("G2", "H4", vec!["H2:H7"]),
            ("H3", "K3", vec!["H2:H7"]),
            ("H7", "H8:H9", vec!["H2:H9"]),
            ("H2:H7", "K2:K7", vec!["H2:H7", "K2:K7"]),
            // Where all of its cells are written over, a scale goes.
            ("K2:K7", "H2:H7", vec![]),
            ("G2", "H2:H9", vec![]),
        ] {
            page.apply("plan", edits(json!([{"type": "carry", "from": at(from), "to": at(to)}])))
                .unwrap();
            assert_eq!(ranges(&page), now, "{from} to {to}");
            if now != ["H2:H7"] {
                page.undo();
            }
        }
        let limit = json!([{"type": "limit", "ranges": [at("K2:K4")],
            "limit": {"type": "formula", "formula": "=K2>1"}}]);
        page.apply("plan", edits(limit)).unwrap();
        let before = part(&page, "sheets/plan.json")["validation"].clone();
        let look = json!([{"type": "carry", "from": at("G2"), "to": at("K2:K4"), "look": true}]);
        page.apply("plan", edits(look)).unwrap();
        assert_eq!(part(&page, "sheets/plan.json")["validation"], before);
    }

    #[test]
    fn blocks_pasted_over_each_other_keep_their_own_rules() {
        let (mut page, _doc) = plan();
        let at = |a1: &str| {
            let range: CellRange = a1.parse().unwrap();
            let (a, b) = (range.start, range.end);
            json!({"top": a.row, "left": a.col, "bottom": b.row, "right": b.col})
        };
        let limit = |col: &str, more: &str| {
            json!({"type": "limit", "ranges": [at(&format!("{col}1:{col}4"))],
                "limit": {"type": "formula", "formula": format!("={col}1>{more}")}})
        };
        page.apply("plan", edits(json!([limit("H", "1")]))).unwrap();
        page.apply("plan", edits(json!([limit("J", "2")]))).unwrap();
        let carry = json!([{"type": "carry", "from": at("H1:H4"), "to": at("J1:J4"),
            "more": [{"from": at("J1:J4"), "to": at("K1:K4")}]}]);
        page.apply("plan", edits(carry)).unwrap();
        let list = part(&page, "sheets/plan.json")["validation"].clone();
        let mut all: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                format!("{} {}", one["range"].as_str().unwrap(), one["formula"].as_str().unwrap())
            })
            .collect();
        all.sort();
        assert_eq!(all, ["H1:H4 =H1>1", "J1:J4 =J1>1", "K1:K4 =K1>2"]);
    }

    #[test]
    fn rules_come_along_when_cells_are_pasted_or_filled() {
        let (mut page, _doc) = plan();
        let at = |a1: &str| {
            let range: CellRange = a1.parse().unwrap();
            let (a, b) = (range.start, range.end);
            json!({"top": a.row, "left": a.col, "bottom": b.row, "right": b.col})
        };
        let ranges = |page: &Page, name: &str| -> Vec<(String, String)> {
            let list = part(page, "sheets/plan.json").get(name).cloned().unwrap_or(json!([]));
            let list = list.as_array().unwrap().iter();
            let text = |one: &Value, key: &str| one[key].as_str().unwrap_or("").to_string();
            list.map(|one| (text(one, "range"), text(one, "formula"))).collect()
        };
        let is = |list: Vec<(String, String)>, all: &[(&str, &str)]| {
            let list: Vec<(&str, &str)> =
                list.iter().map(|(range, formula)| (range.as_str(), formula.as_str())).collect();
            assert_eq!(list, all);
        };
        let limit = json!([{"type": "limit", "ranges": [at("H2:H4")],
            "limit": {"type": "formula", "formula": "=H2>G$1"}}]);
        page.apply("plan", edits(limit)).unwrap();
        // Filled down from its last cell, a rule goes on.
        let cells: Vec<Value> =
            (5..=7).map(|row| json!({"row": row, "col": 8, "input": "1"})).collect();
        let fill = json!([{"type": "set", "cells": cells,
            "fill": {"source": at("H4"), "target": at("H4:H7")}}]);
        page.apply("plan", edits(fill)).unwrap();
        is(ranges(&page, "validation"), &[("H2:H7", "=H2>G$1")]);
        // Filling inside of it changes nothing.
        let cells = json!([{"row": 3, "col": 8, "input": "1"}]);
        let fill = json!([{"type": "set", "cells": cells,
            "fill": {"source": at("H2"), "target": at("H2:H3")}}]);
        page.apply("plan", edits(fill)).unwrap();
        is(ranges(&page, "validation"), &[("H2:H7", "=H2>G$1")]);
        // Pasted elsewhere, its formula reads the cells beside it there, and repeats with the cells.
        let carry = |from: &str, to: &str| {
            edits(json!([{"type": "carry", "from": at(from), "to": at(to)}]))
        };
        page.apply("plan", carry("G2:H3", "J11:M12")).unwrap();
        let there = [("H2:H7", "=H2>G$1"), ("K11:K12", "=K11>J$1"), ("M11:M12", "=M11>L$1")];
        is(ranges(&page, "validation"), &there);
        page.undo();
        // Cells without any take away what was there, and only there.
        page.apply("plan", carry("G2", "H4:H5")).unwrap();
        is(ranges(&page, "validation"), &[("H2:H3", "=H2>G$1"), ("H6:H7", "=H6>G$1")]);
        page.undo();
        // Rows that a filter hid do not come along.
        let carry = json!([{"type": "carry", "from": at("H1:H4"), "to": at("K1:K2"),
            "rows": [1, 4]}]);
        page.apply("plan", edits(carry)).unwrap();
        is(ranges(&page, "validation"), &[("H2:H7", "=H2>G$1"), ("K2", "=K2>J$1")]);
        page.undo();
        page.arrange(SheetsEdit::Add { id: "other".into(), name: "Other".into(), at: None })
            .unwrap();
        let carry = json!([{"type": "carry", "from": at("H2:H3"), "to": at("B5:B6"),
            "sheet": "plan"}]);
        page.apply("other", edits(carry)).unwrap();
        let other = part(&page, "sheets/other.json")["validation"].clone();
        assert_eq!(other[0]["range"], "B5:B6");
        assert_eq!(other[0]["formula"], "=B5>A$1");
        // A conditional format does the same.
        let rule = json!([{"type": "rule", "at": 0, "add": true, "rule": {"range": at("H2:H7"),
            "rule": {"rule": "cell", "op": "greater", "value": 20, "style": {"bold": true}}}}]);
        page.apply("plan", edits(rule)).unwrap();
        let before = ranges(&page, "conditional").len();
        page.apply("plan", edits(json!([{"type": "carry", "from": at("H2"), "to": at("I2:I7")}])))
            .unwrap();
        let after = ranges(&page, "conditional");
        assert_eq!((after.len(), after[0].0.as_str()), (before, "H2:I7"));
    }

    #[test]
    fn a_number_format_colors_what_it_shows() {
        let (mut page, _doc) = plan();
        let look = json!([{"type": "look", "format": "0;[Red]-0",
            "ranges": [{"top": 1, "left": 8, "bottom": 2, "right": 8}]}]);
        page.apply("plan", edits(look)).unwrap();
        page.apply("plan", typed("H1", "5")).unwrap();
        page.apply("plan", typed("H2", "-5")).unwrap();
        let color = |row| {
            let at = Rect { top: row, left: 8, bottom: row, right: 8 };
            page.views("plan", at).remove(0).2.color
        };
        assert_eq!([color(1), color(2)], [None, Some("#ff0000".to_string())]);
    }

    #[test]
    fn a_formula_takes_the_format_of_the_cells_it_reads() {
        let mut files = files(
            &[(
                "plan",
                "# sheet: Plan\nA1 1200  fmt:currency0\nA2 800  fmt:currency0\nA3 5\nA4 2  fmt:integer\n\
                 B1 0.1  fmt:percent0\nB2 2027-01-05\nB3 2027-02-05\n",
            )],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        );
        files.parts.insert("styles.json".into(), json!({"version": 1}));
        let (mut page, _doc) = page_on(&files);
        let mut format = |formula: &str| {
            page.apply("plan", typed("D1", formula)).unwrap();
            let line = page.session.cells("plan")[&"D1".parse().unwrap()].clone();
            page.undo();
            line.format
        };
        let some = |name: &str| Some(name.to_string());
        for formula in ["=SUM(A1:A3)", "=a1*A3", "=A1/A4", "=A1*B1", "=A3+A1", "=-MAX(A1:A2)*2"] {
            assert_eq!(format(formula), some("currency0"), "{formula}");
        }
        // Amounts and counts in one range say nothing together.
        assert_eq!(format("=MAX(A:A)"), None);
        assert_eq!(format("=IF(A3>1,Plan!A1,\"\")"), some("currency0"));
        assert_eq!(format("=1-B1"), some("percent0"));
        assert_eq!(format("=B2+30"), some("date"));
        assert_eq!(format("=TODAY()"), some("date"));
        assert_eq!(format("=WORKDAY(B2,3)"), some("date"));
        assert_eq!(format("=DATEVALUE(\"2027-01-02\")"), some("date"));
        assert_eq!(format("=SUM(A4,A4)"), some("integer"));
        // One amount over another is a ratio, and the days between two dates are a count.
        for formula in ["=A1/A2", "=A1*A2", "=B3-B2", "=B3-TODAY()", "=A1>5", "=COUNT(A1:A2)"] {
            assert_eq!(format(formula), None, "{formula}");
        }
        // What is not known may be an amount or a date, and decimals must not get lost.
        for formula in ["=A1/Total", "=A1/SUM(Sales[Amount])", "=B1+0.005", "=A4*A3", "=A4+0.5"] {
            assert_eq!(format(formula), None, "{formula}");
        }
        for formula in ["=AVERAGE(A4,A4)", "=AVERAGE(B1:B1)", "=A1&\"\"", "=A3"] {
            assert_eq!(format(formula), None, "{formula}");
        }
        // An empty cell will hold what its format says, and one without a format could hold anything.
        assert_eq!(format("=A1/Z1"), None);
        assert_eq!(format("=B2-Z1"), None);
        // Only the column that is picked counts, and one in a mixed range could be either.
        assert_eq!(format("=INDEX(A1:B3,1,2)"), None);
        assert_eq!(format("=INDEX(A1:A2,1)"), some("currency0"));
        assert_eq!(format("=INDEX(A1:A3,3)"), None);
        // Other currencies are no plain numbers.
        page.apply(
            "plan",
            edits(json!([{"type": "look", "format": "[$CHF] #,##0.00",
            "ranges": [{"top": 9, "left": 1, "bottom": 9, "right": 1}]}])),
        )
        .unwrap();
        page.apply("plan", typed("A9", "100")).unwrap();
        let line = |page: &Page, a1: &str| page.session.cells("plan")[&a1.parse().unwrap()].clone();
        page.apply("plan", typed("D9", "=A9*2")).unwrap();
        assert_eq!(line(&page, "D9").format, line(&page, "A9").format);
        page.apply("plan", typed("D8", "=A1+A9")).unwrap();
        assert_eq!(line(&page, "D8").format, None);
        // A percentage stays one when its formula is changed.
        page.apply("plan", typed("D7", "=1-B1")).unwrap();
        page.apply("plan", typed("D7", "=1-B1/2")).unwrap();
        assert_eq!(line(&page, "D7").format.as_deref(), Some("percent0"));
        // A cell that has a format keeps it, and so does one whose formula is changed.
        page.apply("plan", typed("B1", "=A1")).unwrap();
        page.apply("plan", typed("C1", "=A3")).unwrap();
        page.apply("plan", typed("C1", "=A1")).unwrap();
        let of = |a1: &str| page.session.cells("plan")[&a1.parse().unwrap()].format.clone();
        assert_eq!((of("B1"), of("C1")), (some("percent0"), None));
        // One that came with a formula goes with it.
        page.apply("plan", typed("E1", "=SUM(A1:A3)")).unwrap();
        page.apply("plan", typed("E1", "=COUNT(A1:A3)")).unwrap();
        page.apply("plan", typed("E2", "=A1")).unwrap();
        page.apply("plan", typed("E2", "2027-01-05")).unwrap();
        page.apply("plan", typed("E3", "=A1")).unwrap();
        page.apply("plan", typed("E3", "5")).unwrap();
        let of = |a1: &str| page.session.cells("plan")[&a1.parse().unwrap()].format.clone();
        assert_eq!((of("E1"), of("E2"), of("E3")), (None, None, some("currency0")));
        // Formulas pasted with the cells they read go by those, not by what was there.
        let cells = [(1, "$80"), (2, "$1,200.50"), (3, "=SUM(F1:F2)"), (4, "=F3")];
        let cells = cells.map(|(row, input)| json!({"row": row, "col": 6, "input": input}));
        page.apply("plan", edits(json!([{"type": "set", "cells": cells}]))).unwrap();
        let of = |a1: &str| page.session.cells("plan")[&a1.parse().unwrap()].format.clone();
        assert_eq!(of("F2"), of("F3"));
        assert_eq!(of("F2"), of("F4"));
        assert!(of("F2").is_some() && of("F1") != of("F2"));
    }

    #[test]
    fn a_date_keeps_the_way_it_is_typed_and_formats_show_an_example() {
        let (mut page, _doc) = plan();
        let shown = |page: &Page, a1: &str| page.session.shown("plan", a1.parse().unwrap()).text;
        page.apply("plan", typed("D1", "1/5/2027")).unwrap();
        page.apply("plan", typed("D2", "1/6/2027")).unwrap();
        page.apply("plan", typed("D3", "2027-01-07")).unwrap();
        assert_eq!(
            ["D1", "D2", "D3"].map(|a1| shown(&page, a1)),
            ["1/5/2027", "1/6/2027", "2027-01-07"]
        );
        assert_eq!(page.session.own_formats().count(), 1);
        // The year shows once it is typed, and stays. A number is no date.
        for (input, shows) in [
            ("3/4", "3/4"),
            ("3/4/2025", "3/4/2025"),
            ("5/6", "5/6/"),
            ("July 4, 2027", "7/4/2027"),
            ("500", "500"),
        ] {
            page.apply("plan", typed("E1", input)).unwrap();
            assert!(shown(&page, "E1").starts_with(shows), "{input}: {}", shown(&page, "E1"));
        }
        page.apply("plan", typed("E2", "July 4, 2027")).unwrap();
        assert_eq!(shown(&page, "E2"), "July 4, 2027");
        // Correcting the day in the cell keeps the way it shows, and another year is told.
        for (input, shows) in [("3/4", "3/4"), ("2027-03-05", "3/5"), ("2026-03-05", "2026-03-05")]
        {
            page.apply("plan", typed("E3", input)).unwrap();
            assert_eq!(shown(&page, "E3"), shows);
        }

        let at = |row, col| At { row, col };
        let codes = ["General", "$#,##0.00", "0%", "m/d/yyyy", "nonsense["].map(String::from);
        assert_eq!(
            page.examples("plan", at(2, 1), &codes, false),
            ["1", "$1.00", "100%", "3/31/2027", ""]
        );
        assert_eq!(
            page.examples("plan", at(1, 1), &codes, false)[..3],
            ["1234.5", "$1,234.50", "13%"]
        );
        assert_eq!(
            page.examples("plan", at(1, 4), &codes, false)[1..4],
            ["$1,234.50", "13%", "1/5/2027"]
        );
    }

    #[test]
    fn a_column_makes_room_for_what_a_formula_comes_to() {
        let (_, doc) = plan();
        let calc = Box::new(sheet_calc::Engine::new());
        let session = Session::new("t", SheetKit::neutral(), calc);
        let mut page =
            Page::new(session, Locale { year: 2027, day_first: false, decimal_comma: false }, 1234);
        page.receive(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        let sizes = |page: &Page| page.sheet("plan").unwrap()["cols"]["bands"].clone();
        page.apply("plan", typed("E1", "$1,000.50")).unwrap();
        assert_eq!(sizes(&page), json!([]));
        page.apply("plan", typed("G1", "=E1*10000")).unwrap();
        assert_eq!(sizes(&page).as_array().unwrap().len(), 1);
        // It is one step with the formula.
        page.undo();
        assert_eq!(sizes(&page), json!([]));
        assert!(!page.session.cells("plan").contains_key(&"G1".parse().unwrap()));
        page.redo();
        assert_eq!(sizes(&page).as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_column_makes_room_for_what_is_typed_until_someone_sizes_it() {
        let (mut page, _doc) = plan();
        let sizes = |page: &Page| page.sheet("plan").unwrap()["cols"]["bands"].clone();
        page.apply("plan", typed("D2", "$1,234.50")).unwrap();
        page.apply("plan", typed("D3", "123456789012")).unwrap();
        assert_eq!(sizes(&page), json!([]));
        page.apply("plan", typed("D4", "$1,234,567.50")).unwrap();
        assert_eq!(sizes(&page), json!([[4, 4, 118.0]]));
        // It grows on for the next one, and never gets narrower.
        page.apply("plan", typed("D5", "2027-01-05 10:30")).unwrap();
        let wider = sizes(&page)[0][2].as_f64().unwrap();
        assert!(wider > 118.0);
        page.apply("plan", typed("D6", "$1,234,567.50")).unwrap();
        assert_eq!(sizes(&page)[0][2], wider);
        // Also when the longest is gone.
        page.apply("plan", typed("D5", "$80")).unwrap();
        page.apply("plan", typed("D7", "$12,345,678,901.00")).unwrap();
        assert!(sizes(&page)[0][2].as_f64().unwrap() > wider);
        page.undo();
        page.undo();
        // One step takes back both.
        page.undo();
        page.undo();
        assert_eq!(sizes(&page), json!([[4, 4, 118.0]]));
        page.undo();
        assert_eq!(sizes(&page), json!([]));
        assert_eq!(input(&page, "plan", "D4"), "");
        let resize = json!([{"type": "resize", "axis": "col", "from": 5, "to": 5, "size": 90}]);
        page.apply("plan", edits(resize)).unwrap();
        page.apply("plan", typed("E1", "2027-01-05 10:30")).unwrap();
        // Merged cells have the room of both columns.
        page.apply("plan", typed("A6", "2027-01-05 10:30")).unwrap();
        assert_eq!(sizes(&page), json!([[5, 5, 90.0]]));
        // Those beside one still make room, and so does large text.
        page.apply("plan", typed("B8", "$1,234,567.50")).unwrap();
        assert_eq!(sizes(&page), json!([[2, 2, 118.0], [5, 5, 90.0]]));
        let large = json!([{"type": "look", "ranges": [{"top": 1, "left": 7, "bottom": 1, "right": 7}], "style": {"size": 24}}]);
        page.apply("plan", edits(large)).unwrap();
        page.apply("plan", typed("G1", "$1,234.50")).unwrap();
        assert!(sizes(&page)[2][2].as_f64().unwrap() > 150.0);
        page.apply(
            "plan",
            edits(json!([{"type": "resize", "axis": "col", "from": 7, "to": 7, "size": 80}])),
        )
        .unwrap();
        page.apply("plan", typed("G1", "$1,234.60")).unwrap();
        assert_eq!(sizes(&page)[2], json!([7, 7, 80.0]));
    }

    #[test]
    fn undo_brings_back_formulas_that_read_the_cells_where_they_are_now() {
        let (mut page, doc) = plan();
        page.apply("plan", typed("B7", "5")).unwrap();
        someone_else(&mut page, &doc, |other| {
            other.apply("plan", lines_edit("insert", "row", 2, 1)).unwrap();
            let rename = json!({"type": "rename", "id": "plan", "name": "Year 1"});
            other.arrange(serde_json::from_value(rename).unwrap()).unwrap();
        });
        assert_eq!(input(&page, "plan", "B8"), "5");
        page.undo();
        assert_eq!(input(&page, "plan", "B8"), "=SUM(B3:B7)");

        let (mut page, doc) = plan();
        page.apply("costs", typed("A1", "")).unwrap();
        someone_else(&mut page, &doc, |other| {
            other.apply("plan", lines_edit("insert", "row", 2, 1)).unwrap();
            let rename = json!({"type": "rename", "id": "plan", "name": "Year 1"});
            other.arrange(serde_json::from_value(rename).unwrap()).unwrap();
        });
        page.undo();
        assert_eq!(input(&page, "costs", "A1"), "='Year 1'!B5+'Year 1'!B8");
    }

    #[test]
    fn undo_keeps_the_names_and_sheets_of_others() {
        let (mut page, doc) = plan();
        page.apply("plan", lines_edit("insert", "row", 3, 2)).unwrap();
        someone_else(&mut page, &doc, |other| {
            let mut txn = other.doc.transact_mut();
            let named = other.session.change(&mut txn, |draft| {
                let names = draft.book.get_mut("names").and_then(Value::as_array_mut).unwrap();
                names.push(json!({"name": "Last", "ref": "Plan!$A$6"}));
                draft.add_sheet("Notes").map(|_| ())
            });
            named.unwrap();
            other.waiting.push_back(txn.encode_update_v1());
        });
        assert_eq!(page.session.files().book["names"][0]["ref"], "Plan!$B$9");
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!(
            page.session.files().book["names"],
            json!([{"name": "Total", "ref": "Plan!$B$7"}, {"name": "Last", "ref": "Plan!$A$4"}])
        );
        assert_eq!(page.session.order().len(), 3);
        page.redo();
        assert_eq!(page.session.files().book["names"][1]["ref"], "Plan!$A$6");
    }

    #[test]
    fn undo_never_takes_what_others_put_in_a_new_sheet_or_row() {
        let (mut page, doc) = plan();
        let add = json!({"type": "add", "id": "new", "name": "New"});
        page.arrange(serde_json::from_value(add).unwrap()).unwrap();
        someone_else(&mut page, &doc, |other| other.apply("new", typed("A1", "x")).unwrap());
        assert_eq!(page.undo().as_deref(), Some("new"));
        assert_eq!(input(&page, "new", "A1"), "x");

        page.apply("plan", lines_edit("insert", "row", 3, 1)).unwrap();
        someone_else(&mut page, &doc, |other| other.apply("plan", typed("C3", "y")).unwrap());
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!(input(&page, "plan", "C3"), "y");
        assert_eq!(input(&page, "plan", "B8"), "=SUM(B2:B7)");
        assert_eq!(page.workbook()["canUndo"], false);
    }

    /// Claude writes cells, with its own tool.
    fn claude_writes(page: &mut Page, doc: &Doc, at: &str, value: Value) {
        let args = json!({"blocks": [{"at": at, "values": value}]});
        let update = claude_does(page, doc, |claude, txn, call| {
            crate::build::write_range(claude, txn, call, args)
        });
        page.receive(&update).unwrap();
    }

    /// Runs a tool of Claude's, and gives what the server sends of it.
    fn claude_does(
        page: &mut Page,
        doc: &Doc,
        tool: impl FnOnce(
            &mut Session,
            &mut TransactionMut,
            &crate::route::Call,
        ) -> Result<Value, Refused>,
    ) -> Vec<u8> {
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        let mut claude = Session::new("c", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut txn = doc.transact_mut();
        claude.sync_in(&mut txn);
        let version = claude.version();
        let out = tool(&mut claude, &mut txn, &crate::route::Call::direct(&version)).unwrap();
        // Signing it is no change to the workbook.
        assert_eq!(out["version"], claude.version());
        claude.sync_in(&mut txn);
        assert_eq!((out["version"].as_str(), claude.news()), (Some(&*claude.version()), vec![]));
        txn.encode_update_v1()
    }

    #[test]
    fn the_last_change_of_claude_s_can_be_taken_back() {
        let (mut page, doc) = plan();
        let can = |page: &Page| page.workbook()["canUndoClaude"] == true;
        someone_else(&mut page, &doc, |other| other.apply("plan", typed("D1", "x")).unwrap());
        assert!(!can(&page), "it is not Claude's");
        claude_writes(&mut page, &doc, "Costs!B1", json!(5));
        claude_writes(&mut page, &doc, "Plan!A3", json!([[20], [30]]));
        page.apply("plan", typed("A2", "7")).unwrap();
        page.apply("plan", typed("A4", "31")).unwrap();
        let cells = |page: &Page| ["A2", "A3", "A4"].map(|a1| input(page, "plan", a1));
        assert_eq!(cells(&page), ["7", "20", "31"]);

        // What the person changed since stays.
        let undone = |sheet: &str, left| ClaudeUndone { sheet: Some(sheet.into()), left };
        assert_eq!(page.undo_claude(), Some(undone("plan", Left::Some)));
        assert_eq!(cells(&page), ["7", "2", "31"]);
        // It is a step of the person's now, and Claude's last change is there again once they undo it.
        page.undo();
        assert_eq!(cells(&page), ["7", "20", "31"]);
        assert_eq!(page.undo_claude(), Some(undone("plan", Left::None)));
        assert_eq!(cells(&page), ["7", "2", "31"]);
        page.undo();
        page.redo();
        assert_eq!(cells(&page), ["7", "2", "31"]);

        // The one before it.
        assert_eq!(page.undo_claude(), Some(undone("costs", Left::None)));
        assert_eq!(input(&page, "costs", "B1"), "");
        assert!(!can(&page));
        assert_eq!(page.undo_claude(), None);

        // One that was written over is left as it is.
        claude_writes(&mut page, &doc, "Plan!A3", json!(40));
        page.apply("plan", typed("A3", "41")).unwrap();
        assert_eq!(page.undo_claude(), Some(undone("plan", Left::All)));
        assert_eq!(input(&page, "plan", "A3"), "41");
    }

    #[test]
    fn a_file_of_claude_s_that_was_changed_since_stays() {
        let (mut page, doc) = plan();
        let mut chart = json!({"version": 1, "type": "bar", "title": "One",
            "series": [{"values": "Plan!B2:B4"}], "place": {"sheet": "plan", "cell": "D2"}});
        let write = |chart: &Value| {
            let chart = chart.clone();
            move |claude: &mut Session, txn: &mut TransactionMut, call: &crate::route::Call| {
                let change = |draft: &mut Draft| {
                    *draft.part("charts/one.json") = chart.as_object().unwrap().clone();
                    Ok(vec![])
                };
                crate::build::run(claude, txn, call, |_| Ok(vec![]), change).map(|(out, _)| out)
            }
        };
        let update = claude_does(&mut page, &doc, write(&chart));
        page.receive(&update).unwrap();
        chart["type"] = "line".into();
        chart["title"] = "Two".into();
        let update = claude_does(&mut page, &doc, write(&chart));
        page.receive(&update).unwrap();
        page.step(Some("plan"), |draft| {
            draft.part("charts/one.json").insert("title".into(), "Mine".into());
            Ok(())
        })
        .unwrap();

        // The kind goes back, and the title that the person wrote stays.
        let undone = |left| Some(ClaudeUndone { sheet: Some("plan".into()), left });
        assert_eq!(page.undo_claude(), undone(Left::Some));
        let now = part(&page, "charts/one.json");
        assert_eq!((&now["type"], &now["title"]), (&json!("bar"), &json!("Mine")));
        // Without the chart, their title would go as well.
        assert_eq!(page.undo_claude(), undone(Left::All));
        assert_eq!(part(&page, "charts/one.json")["title"], "Mine");
    }

    #[test]
    fn a_workbook_is_called_something_else() {
        let (mut page, _doc) = plan();
        let name = |page: &Page| page.session.files().book.get("name").cloned();
        let was = name(&page);
        assert!(page.arrange(SheetsEdit::Title { name: "  ".into() }).is_err());
        page.arrange(SheetsEdit::Title { name: " Next year ".into() }).unwrap();
        assert_eq!(name(&page), Some(json!("Next year")));
        assert_eq!(page.undo(), None);
        assert_eq!(name(&page), was);
        page.redo();
        assert_eq!(name(&page), Some(json!("Next year")));
    }

    #[test]
    fn a_walkthrough_shows_and_a_kept_one_can_be_taken_back() {
        let (mut page, doc) = plan();
        let give = |page: &mut Page, args: Value| {
            let update = claude_does(page, &doc, |claude, txn, call| {
                walk::walk_through(claude, txn, &call.stamp, args)
            });
            page.receive(&update).unwrap();
        };
        let kept = |page: &Page| walk::kept(&page.session).len();
        let stops = json!([{"at": "Plan!A2", "say": "It starts at [this](Plan!A2)."}]);
        give(&mut page, json!({"stops": stops}));
        assert_eq!(walk::shown(&page.session)["now"]["stops"][0]["sheet"], "plan");
        // Nothing in the workbook changed.
        assert_eq!(page.workbook()["canUndoClaude"], false);

        give(&mut page, json!({"stops": stops, "name": "Tour"}));
        assert_eq!((page.workbook()["canUndoClaude"].clone(), kept(&page)), (json!(true), 1));
        assert_eq!(page.undo_claude().map(|undone| undone.left), Some(Left::None));
        assert_eq!((walk::shown(&page.session)["now"].clone(), kept(&page)), (Value::Null, 0));

        give(&mut page, json!({"stops": stops, "name": "Tour"}));
        page.arrange(SheetsEdit::DropWalk { id: "tour".into() }).unwrap();
        assert_eq!(kept(&page), 0);
        page.undo();
        assert_eq!(kept(&page), 1);
    }

    #[test]
    fn what_a_person_built_on_a_change_of_claude_s_stays_whole() {
        let left = |page: &mut Page| page.undo_claude().map(|undone| undone.left);
        let new_sheet = |page: &mut Page, doc: &Doc, name: &str| {
            let update = claude_does(page, doc, |claude, txn, call| {
                let args = json!({"new_sheets": [name], "blocks": [{"at": format!("{name}!A1"), "values": 5}]});
                crate::build::write_range(claude, txn, call, args)
            });
            page.receive(&update).unwrap();
            page.session.order().last().unwrap().clone()
        };
        // A sheet that was only renamed.
        let (mut page, doc) = plan();
        let id = new_sheet(&mut page, &doc, "New");
        page.arrange(SheetsEdit::Rename { id: id.clone(), name: "Mine".into() }).unwrap();
        assert_eq!(left(&mut page), Some(Left::All));
        assert_eq!(input(&page, &id, "A1"), "5");
        // One whose column was made wider.
        let id = new_sheet(&mut page, &doc, "Wide");
        let wide = json!([{"type": "resize", "axis": "col", "from": 1, "to": 1, "size": 200}]);
        page.apply(&id, edits(wide)).unwrap();
        assert_eq!(left(&mut page), Some(Left::All));
        // One that a formula elsewhere reads, one with a comment, and one that is hidden.
        new_sheet(&mut page, &doc, "Read");
        page.apply("plan", typed("D8", "=Read!A1*2")).unwrap();
        assert_eq!(left(&mut page), Some(Left::All));
        let id = new_sheet(&mut page, &doc, "Hidden");
        page.arrange(SheetsEdit::Hide { id, hidden: true }).unwrap();
        assert_eq!(left(&mut page), Some(Left::All));
        // One that nobody touched goes.
        let id = new_sheet(&mut page, &doc, "Third");
        page.apply("plan", typed("D9", "x")).unwrap();
        assert_eq!(left(&mut page), Some(Left::None));
        assert!(!page.session.order().contains(&id));

        // A filled column that someone typed into stays as it is, and is not half taken back.
        let (mut page, doc) = plan();
        for (row, value) in ["3", "4", "5", "6"].iter().zip(["1", "2", "3", "4"]) {
            page.apply("costs", typed(&format!("D{row}"), value)).unwrap();
        }
        page.apply("costs", typed("D3", "=A1*2")).unwrap();
        let update = claude_does(&mut page, &doc, |claude, txn, call| {
            crate::build::fill(claude, txn, call, json!({"from": "Costs!D3", "to": "D3:D6"}))
        });
        page.receive(&update).unwrap();
        assert!(page.session.wire().get("cells:costs", "r3/c4").unwrap().contains("\"to\""));
        page.apply("costs", typed("D5", "50")).unwrap();
        let before = ["D3", "D4", "D5", "D6"].map(|a1| input(&page, "costs", a1));
        assert_eq!(left(&mut page), Some(Left::All));
        assert_eq!(["D3", "D4", "D5", "D6"].map(|a1| input(&page, "costs", a1)), before);

        // Cells that Claude emptied and someone filled again keep the fill.
        let (mut page, doc) = plan();
        for (cell, value) in [("D4", "1"), ("D5", "2"), ("D3", "=A1*2")] {
            page.apply("costs", typed(cell, value)).unwrap();
        }
        let update = claude_does(&mut page, &doc, |claude, txn, call| {
            let empty = |draft: &mut Draft| {
                let costs = draft.sheet("costs").unwrap();
                for cell in ["D4", "D5"] {
                    costs.put(cell.parse().unwrap(), None);
                }
                Ok(vec![])
            };
            crate::build::run(claude, txn, call, |_| Ok(vec![]), empty).map(|(out, _)| out)
        });
        page.receive(&update).unwrap();
        page.step(Some("costs"), |draft| {
            draft.sheet("costs").unwrap().fill("D3:D5".parse().unwrap());
            Ok(())
        })
        .unwrap();
        assert!(page.session.wire().get("cells:costs", "r4/c4").is_none());
        let before = ["D4", "D5"].map(|a1| input(&page, "costs", a1));
        assert_eq!(before[0], "=A2*2");
        assert_eq!(left(&mut page), Some(Left::All));
        assert_eq!(["D4", "D5"].map(|a1| input(&page, "costs", a1)), before);
    }

    #[test]
    fn a_suggestion_that_claude_accepted_can_be_taken_back() {
        let (mut page, doc) = plan();
        suggest(&mut page, &doc, "A2 5  @input");
        assert_eq!(page.workbook()["canUndoClaude"], false);
        let update = claude_does(&mut page, &doc, |claude, txn, _| {
            let picks = [Pick::all(claude.suggestions()[0].id.clone())];
            assert_eq!(claude.settle(txn, &picks, true)?.done.len(), 1);
            claude.sign(txn);
            Ok(json!({"version": claude.version()}))
        });
        page.receive(&update).unwrap();
        assert_eq!(input(&page, "plan", "A2"), "5");
        assert_eq!(page.undo_claude().map(|undone| undone.left), Some(Left::None));
        assert_ne!(input(&page, "plan", "A2"), "5");
    }

    #[test]
    fn a_change_of_claude_s_goes_back_whatever_others_did_beside_it() {
        let (mut page, doc) = plan();
        let update = claude_does(&mut page, &doc, |claude, txn, call| {
            let change = |draft: &mut Draft| {
                *draft.part("charts/one.json") =
                    json!({"version": 1, "type": "bar", "title": "One",
                    "series": [{"values": "Plan!B2:B4"}], "place": {"sheet": "plan", "cell": "D2"}})
                    .as_object()
                    .unwrap()
                    .clone();
                let names = draft.book.get_mut("names").unwrap().as_array_mut().unwrap();
                names.push(json!({"name": "Theirs", "ref": "Plan!$A$2"}));
                Ok(vec![])
            };
            crate::build::run(claude, txn, call, |_| Ok(vec![]), change).map(|(out, _)| out)
        });
        page.receive(&update).unwrap();
        let above = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(above)).unwrap();
        assert_eq!(part(&page, "charts/one.json")["series"][0]["values"], "Plan!B3:B5");
        page.step(None, |draft| {
            let names = draft.book.get_mut("names").unwrap().as_array_mut().unwrap();
            names.push(json!({"name": "Mine", "ref": "Plan!$A$3"}));
            Ok(())
        })
        .unwrap();
        assert_eq!(page.undo_claude().map(|undone| undone.left), Some(Left::None));
        assert!(!page.session.files().parts.contains_key("charts/one.json"));
        let names = page.session.files().book["names"].clone();
        let names: Vec<&str> =
            names.as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Total", "Mine"]);
    }

    #[test]
    fn a_change_of_claude_s_that_comes_with_others_is_not_taken_back() {
        let (mut page, doc) = plan();
        claude_writes(&mut page, &doc, "Plan!A3", json!(20));
        let sent = page.content();
        claude_does(&mut page, &doc, |claude, txn, call| {
            let args = json!({"blocks": [{"at": "Plan!A4", "values": 30}]});
            crate::build::write_range(claude, txn, call, args)
        });
        let mut other = page_on_doc(&doc);
        other.apply("plan", typed("C5", "theirs")).unwrap();
        while let Some(update) = other.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        assert_eq!(page.content(), sent);
        page.receive(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        // Nor is the one before it, which is not the last.
        assert_eq!(page.undo_claude(), None);
        // The next one is.
        claude_writes(&mut page, &doc, "Plan!A4", json!(40));
        assert_eq!(page.undo_claude().map(|undone| undone.left), Some(Left::None));
        assert_eq!(["A4", "C5"].map(|a1| input(&page, "plan", a1)), ["30", "theirs"]);

        // One that came while the page was away is the last, and can't be told apart either.
        claude_writes(&mut page, &doc, "Plan!A3", json!(50));
        page.lose();
        claude_does(&mut page, &doc, |claude, txn, call| {
            let args = json!({"blocks": [{"at": "Plan!A4", "values": 60}]});
            crate::build::write_range(claude, txn, call, args)
        });
        page.restart(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        assert_eq!(page.undo_claude(), None);
    }

    #[test]
    fn a_change_of_claude_s_goes_back_after_a_lost_connection_and_moved_rows() {
        let (mut page, doc) = plan();
        claude_writes(&mut page, &doc, "Plan!A3", json!(20));
        page.lose();
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        page.restart(&whole).unwrap();
        let above = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(above)).unwrap();
        assert_eq!(input(&page, "plan", "A4"), "20");
        assert_eq!(page.undo_claude().map(|undone| undone.left), Some(Left::None));
        assert_eq!(input(&page, "plan", "A4"), "2");
        assert_eq!(page.workbook()["canUndoClaude"], false);
    }

    #[test]
    fn plain_cells_are_sorted_with_their_formulas() {
        let (mut page, _) = plan();
        for (at, text) in [
            ("H1", "Name"),
            ("I1", "Bikes"),
            ("J1", "Twice"),
            ("H2", "Mill"),
            ("I2", "9"),
            ("J2", "=I2*2"),
            ("H3", "Gate"),
            ("I3", "30"),
            ("J3", "=I3*2"),
            ("H4", "Dock"),
            ("I4", "4"),
            ("J4", "=I4*2"),
        ] {
            page.apply("plan", typed(at, text)).unwrap();
        }
        let sort = |col| {
            edits(json!([{"type": "sortCells", "col": col, "descending": true,
                "range": {"top": 2, "left": 8, "bottom": 1_048_576, "right": 10}}]))
        };
        page.apply("plan", sort(9)).unwrap();
        let read = |page: &Page| ["H2", "I3", "J4", "H1"].map(|a1| input(page, "plan", a1));
        assert_eq!(read(&page), ["Gate", "9", "=I4*2", "Name"]);
        assert!(page.apply("plan", sort(3)).is_err());
        page.undo();
        assert_eq!(read(&page), ["Mill", "30", "=I4*2", "Name"]);
    }

    #[test]
    fn what_a_closed_page_kept_is_done_again_in_the_next_one() {
        let (mut page, doc) = plan();
        page.lose();
        page.apply("plan", typed("C5", "mine")).unwrap();
        page.apply("plan", typed("C6", "also mine")).unwrap();
        let above = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(above)).unwrap();
        page.apply("plan", typed("C1", "on top")).unwrap();
        let kept: Vec<Vec<Change>> =
            serde_json::from_str(&serde_json::to_string(&page.unsent()).unwrap()).unwrap();

        let mut meanwhile = page_on_doc(&doc);
        meanwhile.apply("plan", typed("C6", "theirs")).unwrap();
        while let Some(update) = meanwhile.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }

        let mut next = page_on_doc(&doc);
        let left = next.redo_kept(kept.clone());
        assert_eq!(left.cells, ["Plan!C7"]);
        assert_eq!(
            ["C1", "C6", "C7"].map(|a1| input(&next, "plan", a1)),
            ["on top", "mine", "theirs"]
        );
        assert!(next.send().is_some());
        // Twice is the same as once, since another page can have kept it too.
        let content = next.content();
        next.redo_kept(kept);
        assert_eq!(next.content(), content);
        for _ in 0..3 {
            next.undo();
        }
        assert_eq!(["C5", "C6"].map(|a1| input(&next, "plan", a1)), ["", "theirs"]);
    }

    #[test]
    fn what_a_server_that_stopped_may_not_have_saved_is_what_came_after_the_last_pause() {
        let (mut page, _) = plan();
        for (at, text) in [("A3", "10"), ("A4", "11"), ("A5", "12"), ("A6", "13")] {
            page.apply("plan", typed(at, text)).unwrap();
        }
        let now = Instant::now();
        // Saved in the pause after the second one. The last two came right after each other.
        for (logged, ago) in page.log.iter_mut().zip([60, 55, 25, 10]) {
            logged.when = now - Duration::from_millis(100 * ago);
        }
        page.lost = Some(now);
        assert_eq!(page.unsent().len(), 4);
        assert_eq!(page.unsaved(), page.unsent()[2..]);
        page.lost = Some(now + Duration::from_secs(5));
        assert!(page.unsaved().is_empty());
    }

    #[test]
    fn what_never_arrived_is_done_again_after_a_lost_connection() {
        let (mut page, doc) = plan();
        someone_else(&mut page, &doc, |_| {});
        page.apply("plan", typed("A3", "10")).unwrap();
        page.apply("plan", typed("A3", "11")).unwrap();
        page.apply("plan", typed("A4", "12")).unwrap();
        page.lose();
        let mut other = Session::new("o", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut txn = doc.transact_mut();
        other.sync_in(&mut txn);
        let locale = Locale { year: 2027, day_first: false, decimal_comma: false };
        let theirs = vec![Typed { row: 4, col: 1, input: "99".into(), words: None }];
        other.change(&mut txn, |draft| set(draft, "plan", theirs, None, (locale, true))).unwrap();
        drop(txn);
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        let left = page.restart(&whole).unwrap();
        assert_eq!(left, LeftOut { cells: vec!["Plan!A4".into()], ..Default::default() });
        assert_eq!(["A3", "A4"].map(|a1| input(&page, "plan", a1)), ["11", "99"]);
        someone_else(&mut page, &doc, |_| {});
    }

    #[test]
    fn what_was_typed_in_a_row_that_does_not_come_back_is_told() {
        let (mut page, doc) = plan();
        page.lose();
        let above = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(above.clone())).unwrap();
        page.apply("plan", typed("A1", "new")).unwrap();
        page.apply("plan", typed("B1", "newer")).unwrap();
        page.apply("plan", typed("A4", "70")).unwrap();
        // Someone else inserts a row meanwhile.
        let (mut other, _) = plan();
        other.mark = "other".into();
        let whole = |doc: &Doc| doc.transact().encode_state_as_update_v1(&StateVector::default());
        other.restart(&whole(&doc)).unwrap();
        other.apply("plan", edits(above)).unwrap();
        while let Some(update) = other.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        let left = page.restart(&whole(&doc)).unwrap();
        assert_eq!((left.unplaced, left.others), (2, true));
        assert_eq!(["A1", "A4"].map(|a1| input(&page, "plan", a1)), ["", "70"]);
        // Nothing goes to the server that no sheet shows.
        someone_else(&mut page, &doc, |_| {});
        let wire = page.session.wire();
        let map = wire::cells_map("plan");
        let axes = wire.axes("plan");
        assert!(wire.0[&map].keys().all(|key| axes.pos(key).is_some()));
    }

    #[test]
    fn what_is_done_without_a_connection_is_done_again_after_it() {
        let (mut page, doc) = plan();
        page.lose();
        // Longer than a change that was sent is unsure.
        page.lost = page.lost.map(|lost| lost - 2 * UNSURE);
        page.apply("plan", typed("A3", "20")).unwrap();
        let above = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(above)).unwrap();
        page.apply("plan", typed("A5", "30")).unwrap();
        page.apply("plan", typed("B9", "gone")).unwrap();
        assert!(page.undo().is_some());
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        assert_eq!(page.restart(&whole).unwrap(), LeftOut::default());
        assert_eq!(["A4", "A5", "B9"].map(|a1| input(&page, "plan", a1)), ["20", "30", ""]);
        // The server gets all of it, and the steps can still be taken back.
        someone_else(&mut page, &doc, |_| {});
        assert!(page.undo().is_some());
        assert_eq!(input(&page, "plan", "A4"), "20");
        assert_ne!(input(&page, "plan", "A5"), "30");
    }

    #[test]
    fn what_someone_put_back_is_not_done_again_after_a_lost_connection() {
        let (mut page, doc) = plan();
        let before = input(&page, "plan", "A3");
        page.apply("plan", typed("A3", "11")).unwrap();
        // The server gets it, and Claude puts the old value back.
        someone_else(&mut page, &doc, |claude| claude.apply("plan", typed("A3", &before)).unwrap());
        assert_eq!(input(&page, "plan", "A3"), before);
        page.lose();
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        page.restart(&whole).unwrap();
        assert_eq!(input(&page, "plan", "A3"), before);
    }

    #[test]
    fn several_lines_go_in_one_step() {
        let mut files = files(
            &[(
                "data",
                "# sheet: Data\nA1 \"A\"\nB1 \"B\"\nC1 \"C\"\nD1 \"D\"\nA2 1\nD2 4\nA3 1\n",
            )],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "T",
            "ref": "Data!A1:D3", "columns": ["A", "B", "C", "D"]}),
        );
        files.parts.insert("sheets/data.json".into(), json!({"version": 1, "freeze": {"cols": 4}}));
        let (mut page, _) = page_on(&files);
        page.apply(
            "data",
            edits(json!([
                {"type": "remove", "axis": "col", "from": 4, "to": 4},
                {"type": "remove", "axis": "col", "from": 2, "to": 2},
            ])),
        )
        .unwrap();
        assert_eq!(part(&page, "tables/t.json")["columns"], json!(["A", "C"]));
        assert_eq!(part(&page, "tables/t.json")["ref"], "Data!A1:B3");
        assert_eq!(part(&page, "sheets/data.json")["freeze"], json!({"cols": 2}));
        let rows = page.apply("data", lines_edit("remove", "row", 2, 3)).unwrap_err();
        assert!(rows.0.contains("needs at least one row"), "{rows}");
    }

    #[test]
    fn a_table_s_headers_name_its_columns() {
        let mut files = files(
            &[(
                "data",
                "# sheet: Data\nA1 \"Name\"\nB1 \"Size\"\nC1 \"Cost\"\nA2 \"x\"\nB2 1\nC2 =[@Size]*2\n\
                D1 7\nE1 =SUM(Things[Size])\n",
            )],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "Things",
            "ref": "Data!A1:C2", "columns": ["Name", "Size", "Cost"]}),
        );
        let (mut page, _) = page_on(&files);
        page.apply("data", typed("B1", "Weight")).unwrap();
        let columns = |page: &Page| part(page, "tables/t.json")["columns"].clone();
        assert_eq!(columns(&page), json!(["Name", "Weight", "Cost"]));
        assert_eq!(input(&page, "data", "E1"), "=SUM(Things[Weight])");
        assert_eq!(input(&page, "data", "C2"), "=[@Weight]*2");
        let words = json!([{"text": "Net", "bold": true}, {"text": " weight"}]);
        let net = json!({"row": 1, "col": 2, "input": "Net weight", "words": words});
        page.apply("data", edits(json!([{"type": "set", "cells": [net]}]))).unwrap();
        assert_eq!(columns(&page), json!(["Name", "Net weight", "Cost"]));
        let net = &page.session.cells("data")[&"B1".parse().unwrap()].content;
        assert!(matches!(net, Content::Text(text) if text.is_marked()));
        page.apply("data", typed("B1", "name")).unwrap();
        assert_eq!(input(&page, "data", "B1"), "name2");
        page.apply("data", typed("B1", "2027")).unwrap();
        assert_eq!(columns(&page), json!(["Name", "2027", "Cost"]));
        let b1 =
            json!([{"type": "clear", "ranges": [{"top": 1, "left": 2, "bottom": 1, "right": 2}]}]);
        page.apply("data", edits(b1)).unwrap();
        assert_eq!(input(&page, "data", "B1"), "Column1");
        // Cutting a column out of a table leaves the table where it is.
        page.apply(
            "data",
            edits(json!([{"type": "move",
            "from": {"top": 1, "left": 3, "bottom": 2, "right": 3}, "to": {"row": 1, "col": 6}}])),
        )
        .unwrap();
        assert_eq!(part(&page, "tables/t.json")["ref"], "Data!A1:C2");
        assert_eq!(columns(&page), json!(["Name", "Column1", "Column2"]));
        assert_eq!(input(&page, "data", "F1"), "Cost");
    }

    #[test]
    fn headers_change_together_and_only_in_their_own_table() {
        let mut files = files(
            &[(
                "data",
                "# sheet: Data\nA1 \"Name\"\nB1 \"Size\"\nA2 1\nB2 =[@Name]*2\n\
                D1 \"Name\"\nE1 \"Size\"\nD2 1\nE2 =[@Name]*2+One[Size]\n",
            )],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        for (path, name, range) in
            [("tables/a.json", "One", "Data!A1:B2"), ("tables/b.json", "Two", "Data!D1:E2")]
        {
            let table =
                json!({"version": 1, "name": name, "ref": range, "columns": ["Name", "Size"]});
            files.parts.insert(path.into(), table);
        }
        let (mut page, _) = page_on(&files);
        let swap = json!([{"type": "set", "cells": [{"row": 1, "col": 1, "input": "Size"},
            {"row": 1, "col": 2, "input": "Name"}]}]);
        page.apply("data", edits(swap)).unwrap();
        assert_eq!(part(&page, "tables/a.json")["columns"], json!(["Size", "Name"]));
        assert_eq!(input(&page, "data", "B2"), "=[@Size]*2");
        assert_eq!(input(&page, "data", "E2"), "=[@Name]*2+One[Name]");
        assert_eq!(part(&page, "tables/b.json")["columns"], json!(["Name", "Size"]));
    }

    /// Claude suggests one cell, by its line in the file.
    pub fn suggest(page: &mut Page, doc: &Doc, line: &str) -> String {
        let (cells, _) = SheetCells::read(&format!("# sheet: S\n{line}\n"));
        suggest_with(page, doc, |draft| {
            for (pos, line) in &cells.cells {
                draft.sheet("plan").unwrap().put(*pos, Some(line.clone()));
            }
        })
    }

    pub fn suggest_with(page: &mut Page, doc: &Doc, act: impl FnOnce(&mut Draft)) -> String {
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
        let mut claude = Session::new("c", SheetKit::neutral(), Box::new(NoCalc::default()));
        let mut txn = doc.transact_mut();
        claude.sync_in(&mut txn);
        let why = Why { reason: "Try it".into(), batch: None };
        let stamp = Stamp { author: Author::claude(), now: String::new(), seed: 7 };
        let version = claude.version();
        let change = |draft: &mut Draft| {
            act(draft);
            Ok(())
        };
        let made = claude.propose(&mut txn, &version, (&why, &stamp), |_| Ok(vec![]), change);
        drop(txn);
        let update = doc.transact().encode_state_as_update_v1(&StateVector::default());
        page.receive(&update).unwrap();
        made.unwrap().1.id.unwrap()
    }

    fn stale(page: &Page) -> Option<String> {
        page.session.suggestions()[0].changes[0].stale.clone()
    }

    #[test]
    fn a_suggestion_is_outdated_once_cells_it_reads_are_cut_and_pasted() {
        let cut = |a: [u32; 2], to: [u32; 2]| {
            edits(json!([{"type": "move", "from": {"top": a[0], "left": a[1], "bottom": a[0],
                "right": a[1]}, "to": {"row": to[0], "col": to[1]}}]))
        };
        let (mut page, doc) = plan();
        let id = suggest(&mut page, &doc, "D1 =A2*2+Costs!A1");
        page.apply("plan", cut([2, 1], [9, 7])).unwrap();
        assert_eq!(stale(&page).unwrap(), MOVED);
        let copy = page.session.with(&[Pick::all(&id)]).unwrap();
        assert!(!copy.cells("plan").contains_key(&"D1".parse().unwrap()));

        // One that was made after the cut stops when the cut is undone.
        let (mut page, doc) = plan();
        page.apply("plan", cut([2, 1], [9, 7])).unwrap();
        suggest(&mut page, &doc, "D1 =SUM(G8:G10)");
        assert_eq!(stale(&page), None);
        page.undo();
        assert_eq!(stale(&page).unwrap(), MOVED);

        // A number reads nothing, and goes where the one before it still is.
        let (mut page, doc) = plan();
        suggest(&mut page, &doc, "A3 7  @input");
        page.apply("plan", cut([2, 1], [9, 7])).unwrap();
        assert_eq!(stale(&page), None);
        let (mut page, doc) = plan();
        suggest(&mut page, &doc, "D1 7");
        page.apply("plan", cut([2, 1], [9, 7])).unwrap();
        assert_eq!(stale(&page).unwrap(), MOVED);
    }

    pub fn sync_to(page: &mut Page, doc: &Doc) {
        while let Some(update) = page.send() {
            doc.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
        }
    }

    #[test]
    fn taking_back_one_cut_leaves_that_of_someone_else() {
        let cut = |row: u32, to: u32| {
            edits(json!([{"type": "move", "from": {"top": row, "left": 1, "bottom": row,
                "right": 1}, "to": {"row": to, "col": 7}}]))
        };
        let (mut page, doc) = plan();
        suggest(&mut page, &doc, "D1 =A2+A3");
        page.apply("plan", cut(2, 9)).unwrap();
        someone_else(&mut page, &doc, |other| other.apply("plan", cut(3, 12)).unwrap());
        page.undo();
        assert_eq!(input(&page, "plan", "A2"), "1");
        assert_eq!(input(&page, "plan", "A3"), "");
        assert_eq!(stale(&page).unwrap(), MOVED);

        // Two at once both count, on whichever page they meet, and so does another right after.
        let (mut page, doc) = plan();
        let mut other = page_on_doc(&doc);
        page.apply("plan", cut(2, 9)).unwrap();
        other.apply("plan", cut(3, 12)).unwrap();
        let own = [page.session.moves(), other.session.moves()];
        let sync = |from: &mut Page, to: &mut Page| {
            while let Some(update) = from.send() {
                to.receive(&update).unwrap();
            }
        };
        let first = page.send().unwrap();
        other.apply("plan", cut(4, 15)).unwrap();
        let second = other.session.moves();
        sync(&mut other, &mut page);
        other.receive(&first).unwrap();
        assert_eq!(page.session.moves(), other.session.moves());
        assert!(!own.contains(&page.session.moves()) && page.session.moves() != second);
        assert!(page.send().is_none() && other.send().is_none());

        // Claude's session sees a cut that was made beside another one, without a word from its page.
        let (mut page, doc) = plan();
        let mut other = page_on_doc(&doc);
        page.apply("plan", cut(2, 9)).unwrap();
        other.apply("plan", cut(3, 12)).unwrap();
        let mut claude = page_on_doc(&doc);
        sync(&mut page, &mut claude);
        let (version, before) = (claude.session.version(), claude.session.moves());
        sync(&mut other, &mut claude);
        assert_ne!(claude.session.moves(), before);
        let far = [crate::Place::Range("plan".into(), "Z99".parse().unwrap())];
        assert!(claude.session.check_for(&version, &far, None, &[]).is_err());

        // A cut that never arrived is made again beside another one.
        let (mut page, doc) = page_on(&files(
            &[("plan", "# sheet: Plan\nA1 0\nA2 1\nA3 2\nA4 3\nG12 0\n")],
            json!({"version": 1, "sheets": [{"id": "plan"}]}),
        ));
        page.apply("plan", cut(2, 9)).unwrap();
        let mut others = page_on_doc(&doc);
        others.apply("plan", cut(4, 12)).unwrap();
        sync_to(&mut others, &doc);
        let theirs = others.session.moves();
        page.restart(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        assert_eq!(input(&page, "plan", "G9"), "1");
        assert!(page.session.moves() != theirs && page.session.moves() != 0);

        // One that is not made again, since someone else wrote there, does not count.
        let (mut page, doc) = plan();
        page.apply("plan", cut(2, 9)).unwrap();
        let mut others = page_on_doc(&doc);
        others.apply("plan", typed("A2", "50")).unwrap();
        sync_to(&mut others, &doc);
        page.restart(&doc.transact().encode_state_as_update_v1(&StateVector::default())).unwrap();
        assert_eq!(input(&page, "plan", "A2"), "50");
        assert_eq!(page.session.moves(), 0);
    }

    #[test]
    fn a_suggestion_is_outdated_by_a_new_name_for_a_column_it_reads() {
        let mut files = files(
            &[("plan", "# sheet: Plan\nA1 \"Rides\"\nA2 3\nC1 =SUM(Trips[Rides])\n")],
            json!({"version": 1, "sheets": [{"id": "plan"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "Trips", "ref": "Plan!A1:A2", "columns": ["Rides"]}),
        );
        let (mut page, doc) = page_on(&files);
        suggest(&mut page, &doc, "D1 =SUM(Trips[Rides])*2");
        page.apply("plan", typed("A1", "Trips taken")).unwrap();
        assert_eq!(stale(&page).unwrap(), MOVED);
        page.undo();
        assert_eq!(stale(&page).unwrap(), MOVED);
    }

    #[test]
    fn a_table_without_its_last_row_has_no_totals() {
        let mut files = files(
            &[("data", "# sheet: Data\nA1 \"Size\"\nA2 1\nA3 2\nA4 =SUM(A2:A3)\n")],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "T",
            "ref": "Data!A1:A4", "columns": ["Size"], "totals": true}),
        );
        let (mut page, _) = page_on(&files);
        assert!(page.apply("data", lines_edit("remove", "row", 2, 3)).is_err());
        page.apply("data", lines_edit("remove", "row", 3, 4)).unwrap();
        let table = part(&page, "tables/t.json");
        assert_eq!((table["ref"].as_str(), table.get("totals")), (Some("Data!A1:A2"), None));
    }

    #[test]
    fn undo_goes_around_the_sizes_and_columns_of_others() {
        let mut start = files(
            &[("data", "# sheet: Data\nA1 \"A\"\nB1 \"B\"\nC1 \"C\"\nA2 1\n")],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        start.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "T",
            "ref": "Data!A1:C2", "columns": ["A", "B", "C"]}),
        );
        start.parts.insert(
            "sheets/data.json".into(),
            json!({"version": 1, "rows": [{"range": "8", "size": 30}]}),
        );
        let (mut page, doc) = page_on(&start);
        let size = |row: u32, size: u32| {
            edits(json!([{"type": "resize", "axis": "row", "from": row, "to": row, "size": size}]))
        };
        let rows = |page: &Page| part(page, "sheets/data.json")["rows"].clone();
        page.apply("data", typed("B1", "Mine")).unwrap();
        someone_else(&mut page, &doc, |other| {
            other.apply("data", lines_edit("insert", "col", 2, 1)).unwrap();
        });
        page.undo();
        assert_eq!(part(&page, "tables/t.json")["columns"], json!(["A", "Column1", "B", "C"]));
        assert_eq!(input(&page, "data", "C1"), "B");

        page.apply("data", size(5, 50)).unwrap();
        someone_else(&mut page, &doc, |other| {
            other.apply("data", lines_edit("insert", "row", 2, 2)).unwrap();
            other.apply("data", size(9, 70)).unwrap();
        });
        page.undo();
        assert_eq!(rows(&page), json!([{"range": "9", "size": 70}, {"range": "10", "size": 30}]));
        page.redo();
        assert_eq!(rows(&page)[0], json!({"range": "7", "size": 50}));

        page.apply("data", lines_edit("insert", "row", 2, 1)).unwrap();
        someone_else(&mut page, &doc, |other| other.apply("data", size(5, 44)).unwrap());
        page.undo();
        assert_eq!(rows(&page)[0], json!({"range": "4", "size": 44}));
    }

    #[test]
    fn a_size_from_the_same_step_moves_with_new_rows() {
        let (mut page, _) = page_on(&files(
            &[("data", "# sheet: Data\nA1 1\n")],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        ));
        page.apply(
            "data",
            edits(json!([
                {"type": "resize", "axis": "row", "from": 5, "to": 5, "size": 50},
                {"type": "insert", "axis": "row", "at": 2, "count": 1},
            ])),
        )
        .unwrap();
        assert_eq!(part(&page, "sheets/data.json")["rows"], json!([{"range": "6", "size": 50}]));
    }

    #[test]
    fn the_log_keeps_what_was_typed_without_a_connection_and_little_else() {
        let (mut page, doc) = plan();
        let whole = doc.transact().encode_state_as_update_v1(&StateVector::default());
        page.lose();
        page.apply("plan", typed("H1", "first")).unwrap();
        page.log.iter_mut().for_each(|logged| logged.when -= UNSURE);
        page.lost = page.lost.map(|lost| lost - UNSURE);
        for n in 0..MOST_STEPS + 5 {
            page.apply("plan", typed("H2", &n.to_string())).unwrap();
        }
        page.restart(&whole).unwrap();
        assert_eq!(input(&page, "plan", "H1"), "first");

        let (mut page, doc) = plan();
        for n in 0..5 {
            someone_else(&mut page, &doc, |other| {
                other.apply("plan", typed("H2", &n.to_string())).unwrap();
            });
        }
        assert!(page.log.is_empty());
    }

    #[test]
    fn a_dashboard_follows_its_cells() {
        let mut files = files(
            &[
                ("data", "# sheet: Data\nA1 \"Size\"\nA2 1\n"),
                ("board", "# sheet: Board\nA1 1\nA2 2\nA3 3\n"),
            ],
            json!({"version": 1, "sheets": [{"id": "data"}, {"id": "board"}]}),
        );
        files.parts.insert(
            "tables/t.json".into(),
            json!({"version": 1, "name": "T",
            "ref": "Data!A1:A2", "columns": ["Size"]}),
        );
        files.parts.insert("dashboards/board.json".into(), json!({"version": 1,
            "takeaway": {"ref": "Board!A3"},
            "filters": [{"cell": "Board!A1", "control": "choice", "columns": ["T[Size]"]}],
            "tiles": [
                {"id": "a", "type": "kpi", "title": "A", "value": "Board!A2", "compare": {"to": "Board!A3"}},
                {"id": "b", "type": "table", "source": "T", "columns": ["Size"], "sort": {"column": "size"}},
            ]}));
        let (mut page, _) = page_on(&files);
        let sheets = page.workbook()["sheets"].clone();
        assert_eq!(
            (&sheets[0]["dashboard"], &sheets[1]["dashboard"]),
            (&Value::Null, &json!(true))
        );
        page.apply("data", typed("A1", "Weight")).unwrap();
        page.apply("board", lines_edit("remove", "row", 3, 3)).unwrap();
        page.apply("board", lines_edit("insert", "row", 1, 1)).unwrap();
        assert_eq!(
            *part(&page, "dashboards/board.json"),
            json!({"version": 1,
            "filters": [{"cell": "Board!A2", "control": "choice", "columns": ["T[Weight]"]}],
            "tiles": [
                {"id": "a", "type": "kpi", "title": "A", "value": "Board!A3"},
                {"id": "b", "type": "table", "source": "T", "columns": ["Weight"], "sort": {"column": "Weight"}},
            ]})
        );
        let remove = json!({"type": "remove", "id": "board"});
        page.arrange(serde_json::from_value(remove).unwrap()).unwrap();
        assert!(!page.session.files().parts.contains_key("dashboards/board.json"));
    }

    #[test]
    fn a_linked_source_and_a_pivot_follow_their_cells() {
        let mut files = files(
            &[("data", "# sheet: Data\nA1 \"Size\"\nA2 1\nB1 \"North\"\n")],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        let table = json!({"version": 1, "name": "T", "ref": "Data!A1:A2", "columns": ["Size"]});
        files.parts.insert("tables/t.json".into(), table);
        let source = json!({"version": 1, "name": "Rides", "source": "data/rides.csv",
            "at": "Data!H1", "columns": [{"name": "Rider", "type": "text"}]});
        files.parts.insert("data/rides.json".into(), source);
        files.parts.insert(
            "pivots/p.json".into(),
            json!({"version": 1, "name": "P",
            "source": "T", "at": "Data!E1", "rows": [{"column": "Size"}],
            "values": [{"as": "count"}],
            "filters": [{"column": "Size", "op": "equal", "value": {"ref": "Data!B1"}}]}),
        );
        let (mut page, _) = page_on(&files);
        page.apply("data", lines_edit("insert", "row", 1, 2)).unwrap();
        assert_eq!(part(&page, "data/rides.json")["at"], "Data!H3");
        assert_eq!(part(&page, "pivots/p.json")["at"], "Data!E3");
        assert_eq!(part(&page, "pivots/p.json")["filters"][0]["value"]["ref"], "Data!B3");
        page.apply("data", typed("A3", "Weight")).unwrap();
        assert_eq!(part(&page, "pivots/p.json")["filters"][0]["column"], "Weight");
        assert_eq!(
            part(&page, "pivots/p.json")["rows"][0],
            json!({"column": "Weight", "label": "Size"})
        );
    }

    #[test]
    fn the_id_of_a_deleted_last_row_is_never_used_again() {
        let one = files(
            &[("data", "# sheet: Data\nA1 1\nA2 2\nA3 3\n")],
            json!({"version": 1, "sheets": [{"id": "data"}]}),
        );
        let (mut page, _) = page_on(&one);
        let key = |page: &Page| page.session.wire().axes("data").key(CellPos::new(3, 1));
        let was = key(&page);
        page.apply("data", lines_edit("remove", "row", 3, 3)).unwrap();
        page.apply("data", typed("A3", "new")).unwrap();
        assert_ne!(key(&page), was);
    }

    #[test]
    fn a_rule_keeps_its_meaning_when_its_first_cell_goes() {
        let (mut page, _) = plan();
        page.apply("plan", lines_edit("remove", "row", 2, 2)).unwrap();
        let rule = |page: &Page| part(page, "sheets/plan.json")["conditional"][0].clone();
        assert_eq!(
            (rule(&page)["range"].as_str(), rule(&page)["formula"].as_str()),
            (Some("B2:B5"), Some("=A2>1"))
        );
        page.undo();
        let cut = |top: u32, bottom: u32, left: u32, right: u32, row: u32, col: u32| {
            edits(json!([{"type": "move", "from": {"top": top, "left": left, "bottom": bottom,
                "right": right}, "to": {"row": row, "col": col}}]))
        };
        page.apply("plan", cut(2, 2, 1, 1, 20, 5)).unwrap();
        assert_eq!(rule(&page)["formula"], "=A2>1");
        page.undo();
        page.apply("plan", cut(2, 6, 1, 2, 12, 1)).unwrap();
        assert_eq!(
            (rule(&page)["range"].as_str(), rule(&page)["formula"].as_str()),
            (Some("B12:B16"), Some("=A12>1"))
        );
    }

    #[test]
    fn conditional_formats_are_made_changed_ordered_and_taken_away() {
        let (mut page, _) = plan();
        let conditional = |page: &Page| part(page, "sheets/plan.json")["conditional"].clone();
        let first = conditional(&page)[0].clone();
        let range = json!({"top": 2, "left": 1, "bottom": 6, "right": 1});
        let style = json!({"color": "danger", "fill": "delete-soft"});
        let new = json!({"rule": "cell", "op": "greater", "value": 1.0, "style": style});
        let add = |rule: &Value| {
            edits(
                json!([{"type": "rule", "at": 0, "add": true, "rule": {"range": range, "rule": rule}}]),
            )
        };
        page.apply("plan", add(&new)).unwrap();
        assert_eq!(
            conditional(&page),
            json!([{"range": "A2:A6", "rule": "cell", "op": "greater", "value": 1.0,
                "style": "danger-on-delete-soft"}, first])
        );
        let given = page.sheet("plan").unwrap()["rules"].clone();
        assert_eq!(given[0], json!({"at": 0, "range": range, "rule": new}));
        assert_eq!(given[1]["at"], 1);
        page.apply("plan", edits(json!([{"type": "rank", "from": 0, "to": 1}]))).unwrap();
        assert_eq!(conditional(&page)[0], first);
        let bars = json!([{"type": "rule", "at": 1,
            "rule": {"range": range, "rule": {"rule": "dataBar", "color": "accent"}}}]);
        page.apply("plan", edits(bars)).unwrap();
        assert_eq!(
            conditional(&page),
            json!([first, {"range": "A2:A6", "rule": "dataBar", "color": "accent"}])
        );
        let typed =
            json!({"rule": "cell", "op": "between", "value": "10%", "to": "=A9", "style": style});
        page.apply("plan", add(&typed)).unwrap();
        let first_of = conditional(&page)[0].clone();
        assert_eq!((&first_of["value"], &first_of["to"]), (&json!(0.1), &json!("=A9")));
        page.undo();
        for (typed, kept) in [("true", "=TRUE"), ("'00123", "00123"), ("'=a\"", "=\"=a\"\"\"")] {
            let rule = json!({"rule": "cell", "op": "equal", "value": typed, "style": style});
            page.apply("plan", add(&rule)).unwrap();
            assert_eq!(conditional(&page)[0]["value"], kept);
            page.undo();
        }
        for (bad, why) in [
            (
                json!({"rule": "formula", "formula": "=SUM(", "style": style}),
                "formula does not read",
            ),
            (json!({"rule": "cell", "op": "near", "value": 1, "style": style}), "does not read"),
            (json!({"rule": "formula", "formula": "=A2>1", "style": {}}), "Choose how"),
        ] {
            let refused = page.apply("plan", add(&bad)).unwrap_err().0;
            assert!(refused.contains(why), "{refused}");
        }
        for _ in 0..2 {
            let gone = json!([{"type": "rule", "at": 0, "rule": null}]);
            page.apply("plan", edits(gone)).unwrap();
        }
        assert!(part(&page, "sheets/plan.json").get("conditional").is_none());
        for _ in 0..5 {
            page.undo();
        }
        assert_eq!(conditional(&page), json!([first]));
    }

    #[test]
    fn edits_to_several_sheets_are_one_step() {
        let (mut page, _) = plan();
        let was = input(&page, "costs", "A1");
        let both = |second: &str| {
            vec![("plan".to_string(), typed("A9", "one")), (second.to_string(), typed("A1", "two"))]
        };
        assert!(page.apply_together(both("gone")).is_err());
        assert_eq!(input(&page, "plan", "A9"), "");
        page.apply_together(both("costs")).unwrap();
        assert_eq!(
            (input(&page, "plan", "A9"), input(&page, "costs", "A1")),
            ("one".into(), "two".into())
        );
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!((input(&page, "plan", "A9"), input(&page, "costs", "A1")), (String::new(), was));
    }

    #[test]
    fn a_scenario_follows_its_inputs_and_says_when_one_is_gone() {
        let mut files = files(
            &[("plan", "# sheet: Plan\nA1 1\nA2 2\nA3 3\nB5 =A1+A2+A3\n")],
            json!({"version": 1, "name": "S", "sheets": [{"id": "plan"}]}),
        );
        let key = |row: u32| Axes::of(&files.sheets["plan"]).key(CellPos::new(row, 1));
        let overrides = json!([{"ref": "Plan!A2", "id": format!("plan/{}", key(2)), "value": 20},
            {"ref": "Plan!A3", "id": format!("plan/{}", key(3)), "value": 30}]);
        let scenario = json!({"version": 1, "name": "Up", "overrides": overrides});
        files.parts.insert("scenarios/up.json".into(), scenario);
        let (mut page, _) = page_on(&files);
        let inputs = |page: &Page| -> Vec<String> {
            let all = page.session.scenario("Up").unwrap().inputs;
            all.iter().map(|input| input.cell.to_string()).collect()
        };
        page.apply("plan", lines_edit("insert", "row", 1, 1)).unwrap();
        assert_eq!(inputs(&page), ["A3", "A4"]);
        // The value goes with what was cut, and not to the place it left.
        let cut = json!([{"type": "move", "from": {"top": 3, "left": 1, "bottom": 3, "right": 1},
            "to": {"row": 3, "col": 4}}]);
        page.apply("plan", edits(cut)).unwrap();
        assert_eq!(inputs(&page), ["D3", "A4"]);
        page.apply("plan", lines_edit("insert", "row", 1, 1)).unwrap();
        assert_eq!(inputs(&page), ["D4", "A5"]);

        // With one input gone it would be another case under the same name.
        page.apply("plan", lines_edit("remove", "row", 5, 5)).unwrap();
        let scenario = page.session.scenario("Up").unwrap();
        assert_eq!((scenario.inputs.len(), scenario.problems.len()), (1, 1));
        assert!(page.session.with_scenario(&scenario).is_err());
        page.undo();
        assert_eq!(inputs(&page), ["D4", "A5"]);
    }

    #[test]
    fn a_scenario_with_an_old_address_goes_by_its_ids() {
        let mut files = files(
            &[("plan", "# sheet: Plan\nA1 1\nA2 2\nA3 3\n")],
            json!({"version": 1, "name": "S", "sheets": [{"id": "plan"}]}),
        );
        // A row was put into the file above the input, which is in the third one now.
        let id = format!("plan/{}", Axes::of(&files.sheets["plan"]).key(CellPos::new(3, 1)));
        let overrides = json!([{"ref": "Plan!A2", "id": id, "value": 30},
            {"ref": "Plan!A1", "id": "plan/rzzz/czzz", "value": 9}]);
        let scenario = json!({"version": 1, "name": "Up", "overrides": overrides});
        files.parts.insert("scenarios/up.json".into(), scenario);
        let (mut page, _) = page_on(&files);
        let inputs = |page: &Page| -> Vec<String> {
            let scenario = page.session.scenario("Up").unwrap();
            assert_eq!(scenario.problems.len(), 1);
            scenario.inputs.iter().map(|input| input.cell.to_string()).collect()
        };
        page.apply("plan", lines_edit("remove", "row", 2, 2)).unwrap();
        assert_eq!(inputs(&page), ["A2"]);
        page.undo();
        // Neither override goes along with a cell that only had its address.
        let cut = |row: u32, to: u32| {
            edits(
                json!([{"type": "move", "from": {"top": row, "left": 1, "bottom": row, "right": 1},
                "to": {"row": to, "col": 4}}]),
            )
        };
        page.apply("plan", cut(2, 2)).unwrap();
        page.apply("plan", cut(1, 1)).unwrap();
        assert_eq!(inputs(&page), ["A3"]);
        page.apply("plan", cut(3, 3)).unwrap();
        assert_eq!(inputs(&page), ["D3"]);
    }

    #[test]
    fn a_scenario_follows_a_blank_input_below_the_data() {
        let mut files = files(
            &[("plan", "# sheet: Plan\nA1 1\nB1 =A20\n")],
            json!({"version": 1, "name": "S", "sheets": [{"id": "plan"}]}),
        );
        let id = format!("plan/{}", Axes::of(&files.sheets["plan"]).key(CellPos::new(20, 1)));
        let overrides = json!([{"ref": "Plan!A20", "id": id, "value": 30}]);
        let scenario = json!({"version": 1, "name": "Up", "overrides": overrides});
        files.parts.insert("scenarios/up.json".into(), scenario);
        let (page, _) = page_on(&files);
        let follows = |edit: Vec<SheetEdit>, at: &str| {
            let (mut page, _) = page_on(&files);
            page.apply("plan", edit).unwrap();
            assert_eq!(input(&page, "plan", "B1"), format!("={at}"));
            let scenario = page.session.scenario("Up").unwrap();
            assert_eq!(scenario.inputs[0].cell.to_string(), at);
        };
        assert_eq!(page.session.scenario("Up").unwrap().inputs[0].cell.to_string(), "A20");
        follows(lines_edit("insert", "row", 10, 10), "A30");
        follows(lines_edit("remove", "row", 10, 10), "A19");
        follows(lines_edit("insert", "col", 3, 1), "A20");
    }

    #[test]
    fn a_range_keeps_the_cells_its_moved_end_went_past() {
        let (mut page, _) = plan();
        let cut = |from: u32, to: u32| {
            edits(json!([{"type": "move", "from": {"top": from, "left": 2,
            "bottom": from, "right": 2}, "to": {"row": to, "col": 2}}]))
        };
        page.apply("plan", cut(2, 20)).unwrap();
        assert_eq!(input(&page, "plan", "B7"), "=SUM(B3:B20)");
        page.undo();
        page.apply("plan", cut(6, 9)).unwrap();
        assert_eq!(input(&page, "plan", "B7"), "=SUM(B2:B9)");
    }

    #[test]
    fn a_workbook_always_shows_a_sheet() {
        let (mut page, _) = plan();
        let edit = |value| serde_json::from_value::<SheetsEdit>(value).unwrap();
        page.arrange(edit(json!({"type": "hide", "id": "costs", "hidden": true}))).unwrap();
        for last in [
            json!({"type": "hide", "id": "plan", "hidden": true}),
            json!({"type": "remove", "id": "plan"}),
        ] {
            assert!(page.arrange(edit(last)).unwrap_err().0.contains("at least one sheet"));
        }
    }

    #[test]
    fn the_status_bar_adds_up_in_the_cells_format() {
        let (page, _) = plan();
        let at = |top, left, bottom, right| Rect { top, left, bottom, right };
        let sum = page.summary("plan", &[at(1, 1, 3, 1), at(3, 1, 4, 1)]);
        assert_eq!(
            sum,
            json!({"count": 4, "numbers": {"sum": "$6", "average": "$2", "min": "$1", "max": "$3"}})
        );
        assert_eq!(page.summary("plan", &[at(20, 1, 30, 1)]), json!({"count": 0}));

        // Days are not added up, neither alone nor with numbers.
        let (mut page, _) = plan();
        for (row, input) in [(21, "2027-03-05"), (22, "2027-01-02"), (23, "10")] {
            let cell = json!([{"type": "set", "cells": [{"row": row, "col": 1, "input": input}]}]);
            page.apply("plan", edits(cell)).unwrap();
        }
        let days = page.summary("plan", &[at(21, 1, 22, 1)]);
        assert_eq!(
            days,
            json!({"count": 2, "days": {"first": "2027-01-02", "last": "2027-03-05"}})
        );
        let mixed = page.summary("plan", &[at(21, 1, 23, 1)]);
        assert_eq!(mixed["numbers"]["sum"], "10");
        assert_eq!(mixed["count"], 3);
        // An amount and a share have no sum with a sign, and the smallest shows as its cell does.
        let both = json!([{"type": "set", "cells": [{"row": 25, "col": 1, "input": "$12,400"},
            {"row": 26, "col": 1, "input": "-5%"}]}]);
        page.apply("plan", edits(both)).unwrap();
        let both = page.summary("plan", &[at(25, 1, 26, 1)])["numbers"].clone();
        assert_eq!((&both["min"], &both["max"]), (&json!("-5%"), &json!("$12,400")));
        assert_eq!(both["sum"], "12399.95");
        // Hours do.
        let look = json!([{"type": "set", "cells": [{"row": 21, "col": 1, "input": "7:30"},
            {"row": 22, "col": 1, "input": "8:00"}]}]);
        page.apply("plan", edits(look)).unwrap();
        assert!(page.summary("plan", &[at(21, 1, 22, 1)])["numbers"]["sum"].is_string());
    }

    #[test]
    fn rows_without_a_height_grow_with_their_text() {
        let (mut page, _) = plan();
        let apply =
            |page: &mut Page, edit: Value| page.apply("plan", edits(json!([edit]))).unwrap();
        let grown = |page: &Page| page.sheet("plan").unwrap()["rows"]["grown"].clone();
        let long = "Words that take more than one line in a column of the usual width";
        apply(&mut page, json!({"type": "set", "cells": [{"row": 40, "col": 6, "input": long}]}));
        let before = grown(&page);
        let at = json!([{"top": 40, "left": 6, "bottom": 40, "right": 6}]);
        apply(&mut page, json!({"type": "look", "ranges": at, "style": {"wrap": true}}));
        let after = grown(&page);
        let own = after.as_array().unwrap().iter().find(|run| run[0] == 40).unwrap();
        assert!(own[2].as_f64().unwrap() > 90.0, "{before} {after}");
        // A height that somebody gave it stays, until the row goes by its contents again.
        let resize = |size: Value| json!({"type": "resize", "axis": "row", "from": 40, "to": 40, "size": size});
        apply(&mut page, resize(json!(30)));
        assert_eq!(grown(&page), before);
        apply(&mut page, resize(Value::Null));
        assert_eq!(grown(&page), after);
        let rows = part(&page, "sheets/plan.json")["rows"].clone();
        assert!(!rows.to_string().contains("\"40\""), "{rows}");
        // A merged title has the width of its cells, and a large result needs its height too.
        let title = json!([{"top": 44, "left": 6, "bottom": 44, "right": 9}]);
        apply(
            &mut page,
            json!({"type": "set", "cells": [{"row": 44, "col": 6, "input": "Title"}, {"row": 46, "col": 6, "input": "=1+1"}]}),
        );
        apply(&mut page, json!({"type": "merge", "ranges": title}));
        apply(&mut page, json!({"type": "look", "ranges": title, "style": {"size": 24}}));
        let sum = json!([{"top": 46, "left": 6, "bottom": 46, "right": 6}]);
        apply(
            &mut page,
            json!({"type": "look", "ranges": sum, "style": {"size": 24, "wrap": true}}),
        );
        let high = |row: u32| {
            let grown = grown(&page);
            let run = grown.as_array().unwrap().iter().find(|run| run[0] == row).cloned();
            run.map(|run| run[2].as_f64().unwrap())
        };
        assert!(high(44).unwrap() > 40.0);
        assert_eq!(high(44), high(46));
        for _ in 0..4 {
            page.undo();
        }
        // Lines that are typed show as lines.
        apply(
            &mut page,
            json!({"type": "set", "cells": [{"row": 40, "col": 6, "input": "a\nb\nc"}]}),
        );
        apply(&mut page, json!({"type": "set", "cells": [{"row": 42, "col": 6, "input": "a\nb"}]}));
        let sizes: Vec<_> =
            grown(&page).as_array().unwrap().iter().map(|r| (r[0].clone(), r[2].clone())).collect();
        assert_eq!(sizes[sizes.len() - 2..], [(json!(40), json!(58.0)), (json!(42), json!(40.0))]);
    }

    #[test]
    fn a_total_takes_in_what_is_typed_right_after_its_list() {
        let (mut page, _) = plan();
        let put = |page: &mut Page, cells: &[(u32, u32, &str)]| {
            let cells = cells.iter().map(|(r, c, i)| json!({"row": r, "col": c, "input": i}));
            let edit = json!([{"type": "set", "cells": cells.collect::<Vec<_>>()}]);
            page.apply("plan", edits(edit)).unwrap();
        };
        put(&mut page, &[(20, 6, "1"), (21, 6, "2"), (22, 6, "=SUM(F20:F21)")]);
        page.apply("plan", edits(json!([{"type": "insert", "axis": "row", "at": 22, "count": 2}])))
            .unwrap();
        put(&mut page, &[(22, 6, "4")]);
        assert_eq!(input(&page, "plan", "F24"), "=SUM(F20:F22)");
        put(&mut page, &[(23, 6, "a note")]);
        assert_eq!(input(&page, "plan", "F24"), "=SUM(F20:F22)");
        page.undo();
        put(&mut page, &[(23, 6, "8")]);
        assert_eq!(input(&page, "plan", "F24"), "=SUM(F20:F23)");
        // One step takes both back.
        page.undo();
        assert_eq!(input(&page, "plan", "F24"), "=SUM(F20:F22)");
        // What another sheet has at the same place is not this list.
        put(&mut page, &[(40, 6, "=SUM(Costs!A41:A42)"), (43, 1, "9")]);
        assert_eq!(input(&page, "plan", "F40"), "=SUM(Costs!A41:A42)");
        // Beside a row as well, but not what is no list, and not from inside it.
        put(&mut page, &[(30, 6, "1"), (30, 7, "2"), (30, 9, "=AVERAGE(F30:G30)+1")]);
        put(&mut page, &[(30, 8, "3")]);
        assert_eq!(input(&page, "plan", "I30"), "=AVERAGE(F30:H30)+1");
        put(&mut page, &[(40, 6, "1"), (41, 6, "2"), (43, 6, "=VLOOKUP(1,F40:F41,1)")]);
        put(&mut page, &[(42, 6, "3")]);
        assert_eq!(input(&page, "plan", "F43"), "=VLOOKUP(1,F40:F41,1)");
        // Several at once, as a paste has them, are all in it.
        put(&mut page, &[(60, 6, "1"), (61, 6, "2"), (64, 6, "=SUM(F60:F61)")]);
        put(&mut page, &[(62, 6, "4"), (63, 6, "8")]);
        assert_eq!(input(&page, "plan", "F64"), "=SUM(F60:F63)");
        // What the formula reads by itself does not count twice.
        put(&mut page, &[(70, 6, "1"), (71, 6, "2"), (73, 6, "=SUM(F70:F71)-F72")]);
        put(&mut page, &[(72, 6, "4")]);
        assert_eq!(input(&page, "plan", "F73"), "=SUM(F70:F71)-F72");
        // A link that comes along with a pasted value does not make it anything else.
        put(&mut page, &[(80, 6, "1"), (81, 6, "2"), (83, 6, "=SUM(F80:F81)")]);
        let at = json!([{"top": 82, "left": 6, "bottom": 82, "right": 6}]);
        page.apply(
            "plan",
            edits(json!([
                {"type": "set", "cells": [{"row": 82, "col": 6, "input": "4"}]},
                {"type": "look", "ranges": at, "link": "https://tea.example"},
            ])),
        )
        .unwrap();
        assert_eq!(input(&page, "plan", "F83"), "=SUM(F80:F82)");
    }

    #[test]
    fn a_row_inside_a_table_gets_the_formulas_of_its_columns() {
        let (mut page, _) = plan();
        let cells = [
            (50, 6, "Item"),
            (50, 7, "Price"),
            (50, 8, "Twice"),
            (51, 6, "Tea"),
            (51, 7, "2"),
            (51, 8, "=G51*2"),
            (52, 6, "Cup"),
            (52, 7, "3"),
            (52, 8, "=G52*2"),
        ];
        let cells = cells.map(|(r, c, i)| json!({"row": r, "col": c, "input": i}));
        page.apply("plan", edits(json!([{"type": "set", "cells": cells}]))).unwrap();
        let range = json!({"top": 50, "left": 6, "bottom": 52, "right": 8});
        page.apply("plan", edits(json!([{"type": "table", "range": range, "headers": true}])))
            .unwrap();
        for at in [52, 51] {
            page.apply(
                "plan",
                edits(json!([{"type": "insert", "axis": "row", "at": at, "count": 1}])),
            )
            .unwrap();
        }
        let formulas = ["H51", "H52", "H53", "H54"].map(|at| input(&page, "plan", at));
        assert_eq!(formulas, ["=G51*2", "=G52*2", "=G53*2", "=G54*2"]);
        assert_eq!(input(&page, "plan", "F53"), "");
        // A table beside it has the row too.
        let cells = [(50, 10, "Kind"), (50, 11, "Half")].into_iter();
        let cells = cells
            .map(|(r, c, i)| json!({"row": r, "col": c, "input": i}))
            .chain((51..=54).map(|r| json!({"row": r, "col": 11, "input": format!("=G{r}/2")})));
        let cells: Vec<Value> = cells.collect();
        page.apply("plan", edits(json!([{"type": "set", "cells": cells}]))).unwrap();
        let range = json!({"top": 50, "left": 10, "bottom": 54, "right": 11});
        page.apply("plan", edits(json!([{"type": "table", "range": range, "headers": true}])))
            .unwrap();
        page.apply("plan", edits(json!([{"type": "insert", "axis": "row", "at": 52, "count": 1}])))
            .unwrap();
        assert_eq!(["H52", "K52"].map(|at| input(&page, "plan", at)), ["=G52*2", "=G52/2"]);
    }

    #[test]
    fn the_first_formula_of_a_table_column_fills_it() {
        let (mut page, _) = plan();
        let cells =
            [(50, 6, "Item"), (50, 7, "Price"), (50, 8, "Twice"), (51, 7, "2"), (52, 7, "3")];
        let cells = cells.map(|(r, c, i)| json!({"row": r, "col": c, "input": i}));
        page.apply("plan", edits(json!([{"type": "set", "cells": cells}]))).unwrap();
        let range = json!({"top": 50, "left": 6, "bottom": 52, "right": 8});
        page.apply("plan", edits(json!([{"type": "table", "range": range, "headers": true}])))
            .unwrap();
        let mut set = |row: u32, text: &str| {
            let cells = json!([{"row": row, "col": 8, "input": text}]);
            page.apply("plan", edits(json!([{"type": "set", "cells": cells}]))).unwrap();
            ["H51", "H52"].map(|at| input(&page, "plan", at))
        };
        assert_eq!(set(52, "=G52*2"), ["=G51*2", "=G52*2"]);
        // One that is there is somebody's.
        assert_eq!(set(51, "5"), ["5", "=G52*2"]);
        assert_eq!(set(52, ""), ["5", ""]);
        assert_eq!(set(52, "=G52*3"), ["5", "=G52*3"]);
    }

    #[test]
    fn what_is_printed_moves_with_its_rows() {
        let mut files = files(&[("plan", PLAN)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        let print = json!({"areas": ["A2:B4", "A6:B6"], "rows": "2:2", "columns": "A:A"});
        files.parts.insert("sheets/plan.json".into(), json!({"version": 1, "print": print}));
        let (mut page, _) = page_on(&files);
        let insert = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", edits(insert)).unwrap();
        let print = |page: &Page| part(page, "sheets/plan.json").get("print").cloned();
        let want = json!({"areas": ["A3:B5", "A7:B7"], "rows": "3:3", "columns": "A:A"});
        assert_eq!(print(&page), Some(want));
        page.apply("plan", edits(json!([{"type": "remove", "axis": "row", "from": 3, "to": 7}])))
            .unwrap();
        assert_eq!(print(&page), Some(json!({"columns": "A:A"})));
    }

    #[test]
    fn a_floating_chart_is_moved_resized_and_taken_away() {
        let (mut page, _) = plan();
        let floats = |page: &Page, sheet: &str| page.sheet(sheet).unwrap()["floats"].clone();
        let chart = json!({"kind": "column", "title": "Plan!B2", "labels": false, "someLabels": false,
            "series": [{"name": "", "color": null}],
            "reads": {"sheet": "plan", "range": {"top": 2, "left": 1, "bottom": 6, "right": 2}}});
        let float = json!({"id": "sales", "chart": chart, "label": "Plan!B2", "cell": {"row": 4, "col": 4},
            "width": 400.0, "height": 300.0});
        assert_eq!(floats(&page, "plan"), json!([float]));
        assert_eq!(floats(&page, "costs"), json!([]));

        let to = json!([{"type": "place", "float": "sales", "cell": {"row": 2, "col": 6},
            "width": 500.4, "height": 10}]);
        page.apply("plan", edits(to.clone())).unwrap();
        let place = json!({"sheet": "plan", "cell": "F2", "width": 500, "height": 80});
        assert_eq!(part(&page, "charts/sales.json")["place"], place);
        assert!(page.apply("costs", edits(to)).is_err());
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!(floats(&page, "plan"), json!([float]));

        page.apply("plan", edits(json!([{"type": "lift", "float": "sales"}]))).unwrap();
        assert!(!page.session.files().parts.contains_key("charts/sales.json"));
        page.undo();
        let board = json!([{"type": "lift", "float": "gone"}]);
        assert!(page.apply("plan", edits(board)).is_err());
    }

    #[test]
    fn a_chart_is_made_of_selected_cells_in_one_step() {
        let (mut page, _) = plan();
        let make = json!([{"type": "chart", "kind": "bar",
            "range": {"top": 1, "left": 2, "bottom": 7, "right": 2}}]);
        page.apply("plan", edits(json!([make[0], make[0]]))).unwrap();
        // A total is not a value beside those it adds up, and the second chart is not on the first.
        let (one, two) = (part(&page, "charts/sales-2.json"), part(&page, "charts/sales-3.json"));
        assert_eq!(one["series"], json!([{"name": {"ref": "Plan!B1"}, "values": "Plan!B2:B6"}]));
        assert_eq!((&one["type"], &one["title"]), (&json!("bar"), &json!("Sales")));
        assert_eq!((&one["place"]["cell"], &two["place"]["cell"]), (&json!("D1"), &json!("E2")));
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert!(!page.session.files().parts.contains_key("charts/sales-2.json"));
        let empty = json!([{"type": "chart", "kind": "bar",
            "range": {"top": 40, "left": 9, "bottom": 41, "right": 9}}]);
        assert!(page.apply("plan", edits(empty)).unwrap_err().0.contains("no numbers"));
    }

    #[test]
    fn a_chart_is_changed_and_changed_back() {
        let (mut page, _) = plan();
        let make = json!([{"type": "chart", "kind": "column",
            "range": {"top": 1, "left": 2, "bottom": 7, "right": 2}}]);
        page.apply("plan", edits(make)).unwrap();
        let id = "sales-2";
        let path = format!("charts/{id}.json");
        let first = part(&page, &path).clone();
        let to = |page: &mut Page, to: Value| {
            page.apply("plan", edits(json!([{"type": "rechart", "float": id, "to": to}])))
                .map(|()| part(page, &path).clone())
                .map_err(|why| why.0)
        };
        let now = to(
            &mut page,
            json!({"kind": "line", "title": "  Trips sold ", "labels": true,
            "color": {"series": 0, "color": "chart-3"}}),
        );
        let now = now.unwrap();
        assert_eq!((&now["type"], &now["title"]), (&json!("line"), &json!("Trips sold")));
        assert_eq!(now["series"][0]["color"], "chart-3");
        assert_eq!(now["series"][0]["labels"], true);
        assert_eq!((&now["place"], &now["categories"]), (&first["place"], &first["categories"]));
        // Names are no numbers, so there is nothing to go along the other direction.
        let refused = to(&mut page, json!({"kind": "scatter"})).unwrap_err();
        assert!(refused.contains("two columns of numbers"), "{refused}");
        assert!(to(&mut page, json!({"color": {"series": 0, "color": "nope"}})).is_err());
        assert!(to(&mut page, json!({"color": {"series": 4, "color": null}})).is_err());
        // Other cells keep the title that was typed, and the color.
        let range = json!({"top": 1, "left": 2, "bottom": 4, "right": 2});
        let now = to(&mut page, json!({"range": range, "kind": "bar"})).unwrap();
        assert_eq!((&now["type"], &now["title"]), (&json!("bar"), &json!("Trips sold")));
        assert_eq!(now["series"][0]["values"], "Plan!B2:B4");
        assert_eq!(now["series"][0]["color"], "chart-3");
        let plain = json!({"title": "", "labels": false, "color": {"series": 0, "color": null}});
        let now = to(&mut page, plain).unwrap();
        assert_eq!((now.get("title"), now["series"][0].get("color")), (None, None));
        for _ in 0..3 {
            page.undo();
        }
        assert_eq!(part(&page, &path), &first);
    }

    #[test]
    fn a_chart_is_turned_around_and_its_axes_and_legend_are_set() {
        let (mut page, _) = plan();
        for (at, text) in [
            ("H1", "Town"),
            ("I1", "Spring"),
            ("J1", "Fall"),
            ("H2", "Mill"),
            ("I2", "9"),
            ("J2", "3"),
            ("H3", "Gate"),
            ("I3", "30"),
            ("J3", "4"),
            ("H4", "Dock"),
            ("I4", "4"),
            ("J4", "5"),
        ] {
            page.apply("plan", typed(at, text)).unwrap();
        }
        let make = json!([{"type": "chart", "kind": "column",
            "range": {"top": 1, "left": 8, "bottom": 4, "right": 10}}]);
        page.apply("plan", edits(make)).unwrap();
        let path = "charts/chart.json";
        let first = part(&page, path).clone();
        let to = |page: &mut Page, to: Value| {
            page.apply("plan", edits(json!([{"type": "rechart", "float": "chart", "to": to}])))
                .map(|()| part(page, path).clone())
                .map_err(|why| why.0)
        };
        let now = to(&mut page, json!({"flip": true})).unwrap();
        let values = |file: &Value| {
            let series = file["series"].as_array().unwrap().iter();
            series.map(|s| s["values"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(values(&now), ["Plan!I2:J2", "Plan!I3:J3", "Plan!I4:J4"]);
        assert_eq!(now["categories"], "Plan!I1:J1");
        let now = to(&mut page, json!({"flip": true})).unwrap();
        assert_eq!((&now["series"], &now["categories"]), (&first["series"], &first["categories"]));

        // Columns take a colour for each side of zero, and give it back.
        for (way, says) in [("up", json!("up")), ("down", json!("down")), ("none", Value::Null)] {
            let now = to(&mut page, json!({"good": way})).unwrap();
            assert_eq!(now["series"][0]["good"], says);
        }
        to(&mut page, json!({"good": "down"})).unwrap();
        let now = to(&mut page, json!({"color": {"series": 0, "color": "chart-3"}})).unwrap();
        assert_eq!(now["series"][0].get("good"), None);
        to(&mut page, json!({"color": {"series": 0, "color": null}, "good": "down"})).unwrap();
        let now = to(&mut page, json!({"kind": "waterfall"})).unwrap();
        assert_eq!(now["series"][0].get("good"), None);
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I2"]));
        let now = to(&mut page, json!({"total": {"at": 2, "on": true}, "good": "down"})).unwrap();
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I2", "Plan!I4"]));
        assert_eq!(now["series"][0]["good"], "down");
        // Drawing one row less and that row again guesses nothing about the others.
        let area = |bottom: u32| json!({"top": 1, "left": 8, "bottom": bottom, "right": 9});
        let now = to(&mut page, json!({"range": area(3)})).unwrap();
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I2"]));
        let now = to(&mut page, json!({"total": {"at": 1, "on": true}})).unwrap();
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I2", "Plan!I3"]));
        let now = to(&mut page, json!({"range": area(4)})).unwrap();
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I2", "Plan!I3"]));
        to(&mut page, json!({"total": {"at": 1, "on": false}})).unwrap();
        to(&mut page, json!({"total": {"at": 2, "on": true}})).unwrap();
        let now = to(&mut page, json!({"total": {"at": 0, "on": false}, "good": "up"})).unwrap();
        assert_eq!(now["series"][0]["totals"], json!(["Plan!I4"]));
        assert_eq!(now["series"][0].get("good"), None);
        assert!(to(&mut page, json!({"total": {"at": 9, "on": true}})).is_err());

        let axis = json!({"which": "value", "title": " Bikes ", "min": 0, "max": 40});
        let now = to(&mut page, json!({"axis": axis, "legend": "bottom"})).unwrap();
        assert_eq!(now["axes"], json!({"value": {"title": "Bikes", "min": 0.0, "max": 40.0}}));
        assert_eq!(now["legend"], "bottom");
        let refused = to(&mut page, json!({"axis": {"which": "value", "min": 50}})).unwrap_err();
        assert!(refused.contains("above where it starts"), "{refused}");
        let axis = json!({"which": "value", "title": "", "min": null, "max": null});
        let now = to(&mut page, json!({"axis": axis, "legend": "automatic"})).unwrap();
        assert_eq!((now.get("axes"), now.get("legend")), (None, None));

        let slice = json!({"kind": "pie", "slice": {"at": 1, "color": "chart-4"}});
        let now = to(&mut page, slice).unwrap();
        assert_eq!(now["series"][0]["slices"], json!({"2": "chart-4"}));
        let now = to(&mut page, json!({"slice": {"at": 1, "color": null}})).unwrap();
        assert_eq!(now["series"][0].get("slices"), None);
    }

    #[test]
    fn a_copied_chart_is_put_on_a_sheet() {
        let (mut page, _) = plan();
        let make = json!([{"type": "chart", "kind": "bar",
            "range": {"top": 1, "left": 2, "bottom": 7, "right": 2}}]);
        page.apply("plan", edits(make)).unwrap();
        let file = page.chart_file("sales-2").unwrap().clone();
        let put = json!([{"type": "putChart", "chart": file, "cell": {"row": 9, "col": 3}}]);
        // Also one that was cut.
        page.apply("plan", edits(json!([{"type": "lift", "float": "sales-2"}]))).unwrap();
        page.apply("plan", edits(put.clone())).unwrap();
        page.apply("plan", edits(put)).unwrap();
        let (one, two) = (part(&page, "charts/sales-2.json"), part(&page, "charts/sales-3.json"));
        assert_eq!(one, two);
        assert_eq!((&one["series"], &one["place"]["cell"]), (&file["series"], &json!("C9")));
        assert_eq!(one["place"]["width"], file["place"]["width"]);
        let bad =
            json!([{"type": "putChart", "chart": {"type": "bar"}, "cell": {"row": 1, "col": 1}}]);
        assert!(page.apply("plan", edits(bad)).is_err());
    }

    #[test]
    fn a_chart_keeps_a_size_that_dragging_does_not_give_when_it_is_only_moved() {
        let mut files = files(&[("plan", PLAN)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        let place = json!({"sheet": "plan", "cell": "D4", "width": 5000, "height": 60});
        files.parts.insert(
            "charts/sales.json".into(),
            json!({"version": 1, "type": "column", "place": place, "series": [{"values": "Plan!B2:B6"}]}),
        );
        let (mut page, _) = page_on(&files);
        let mut place = |width: f64, height: f64| {
            let to = json!([{"type": "place", "float": "sales", "cell": {"row": 4, "col": 5},
                "width": width, "height": height}]);
            page.apply("plan", edits(to)).unwrap();
            page.session.files().parts["charts/sales.json"]["place"].clone()
        };
        let moved = json!({"sheet": "plan", "cell": "E4", "width": 5000, "height": 60});
        assert_eq!(place(5000.0, 60.0), moved);
        let resized = json!({"sheet": "plan", "cell": "E4", "width": 5000, "height": 80});
        assert_eq!(place(5000.0, 70.0), resized);
    }

    #[test]
    fn a_chart_that_a_dashboard_shows_stays_there_when_a_sheet_loses_it() {
        let mut files = files(&[("plan", PLAN)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        let mut part = |path: &str, value| files.parts.insert(path.to_string(), value);
        let place = json!({"sheet": "plan", "cell": "D4", "width": 400, "height": 300});
        part(
            "charts/sales.json",
            json!({"version": 1, "type": "column", "place": place, "series": [{"values": "Plan!B2:B6"}]}),
        );
        part(
            "dashboards/plan.json",
            json!({"version": 1, "tiles": [{"id": "sales", "type": "chart", "chart": "sales"}]}),
        );
        let (mut page, _) = page_on(&files);
        page.apply("plan", edits(json!([{"type": "lift", "float": "sales"}]))).unwrap();
        let chart = &page.session.files().parts["charts/sales.json"];
        assert_eq!((chart.get("place"), &chart["type"]), (None, &json!("column")));
    }
}
