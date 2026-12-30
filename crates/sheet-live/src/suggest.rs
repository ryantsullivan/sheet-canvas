//! Suggestions: changes that wait in `suggestions/<id>.json` until the person takes or leaves them.
//!
//! [`Session::propose`] runs a change as [`Session::edit`] would, and keeps what came out instead of
//! writing it. Each change holds what was there before, so it is taken only while the workbook still
//! says that, and nobody's later edit is written over. [`Session::preview`] tries suggestions on a
//! copy of the workbook and says what they do to the watched outputs.
//!
//! The addresses in a suggestion are those of its `frame`, the rows and columns as they were when it
//! was made. [`Session::suggestions`] brings them, and the formulas, to where those cells are now.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde_json::{Value, json};
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::{CellLine, Cells, Content, MAX_FILL, SheetCells};
use sheet_model::edit::Cutter;
use sheet_model::files::{Arrangement, Author, DefinedName, Frame, Item, Proposed, Suggestion, V1};
use sheet_model::formula::{Mention, mentions};
use sheet_model::ids::Ids;
use sheet_model::reference::{SheetRange, is_name};
use sheet_model::{CellPos, CellRange, CellValue, MAX_COLS, MAX_ROWS, Role};
use sheet_trace::Graph;
use yrs::TransactionMut;

use crate::arrange;
use crate::blocks::Block;
use crate::session::{
    Draft, Moved, Place, Refused, Session, Since as Compared, calls, different, hidden_rows,
    is_total, rectangles,
};
use crate::target::Target;
use crate::wire::{self, Axes, Moves, SHEETS, Wire};

const FOLDER: &str = "suggestions/";
/// The fields of the other files that can hold a name in place of a range. Texts such as a chart's
/// title only look like one.
const REFERENCES: [&str; 2] = ["ref", "watched"];
/// How many rows of a sheet a suggestion lists at most.
const MAX_LISTED: u32 = 200_000;
/// Why a change can no longer be taken once cells were cut and pasted.
pub(crate) const MOVED: &str =
    "Cells were cut and pasted, or a table column renamed, after this was suggested";
/// How many cells a preview names before it only counts.
const NAMED: usize = 8;

/// The file of a suggestion.
pub fn file(id: &str) -> String {
    format!("{FOLDER}{id}.json")
}

/// Who does something, when, and a number that no one else has, to make ids from.
#[derive(Clone, Debug)]
pub struct Stamp {
    pub author: Author,
    /// RFC 3339, UTC.
    pub now: String,
    pub seed: u64,
}

impl Stamp {
    /// An id that is not taken: a letter for its kind, and the seed in base 36.
    pub fn id(&self, kind: char, taken: impl Fn(&str) -> bool) -> String {
        let mut seed = self.seed;
        loop {
            let (mut n, mut digits) = (seed, Vec::new());
            while digits.len() < 6 {
                digits.push(char::from_digit((n % 36) as u32, 36).expect("below 36"));
                n /= 36;
            }
            let id = format!("{kind}-{}", digits.into_iter().collect::<String>());
            if !taken(&id) {
                return id;
            }
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        }
    }
}

/// Why a change is suggested.
#[derive(Clone, Debug, Default)]
pub struct Why {
    pub reason: String,
    pub batch: Option<String>,
}

/// A suggestion as it stands in the workbook now.
#[derive(Clone, Debug)]
pub struct Open {
    pub id: String,
    pub author: Author,
    pub created_at: String,
    pub reason: String,
    pub batch: Option<String>,
    /// What it still asks for. A new number format or style that its cells use comes with them, and is
    /// not listed.
    pub changes: Vec<Fit>,
    /// Those formats and styles.
    pub(crate) with: Vec<Proposed>,
    /// The defined names and tables it uses.
    names: Vec<String>,
    /// The sheets it uses, as they were called.
    sheets: Vec<String>,
}

impl Open {
    /// Whether it can change what some ranges hold, whose formulas use these names.
    pub(crate) fn reaches(
        &self,
        session: &Session,
        ranges: &[sheet_model::calc::RangeRef],
        names: &BTreeSet<String>,
    ) -> bool {
        self.changes.iter().any(|fit| match &fit.change {
            Change::Cells { sheet, ranges: own, .. } => {
                let on = ranges.iter().filter(|at| session.index(sheet) == Some(at.sheet));
                on.into_iter().any(|at| own.iter().any(|own| own.overlaps(&at.range)))
            }
            // Formulas that name what is not there yet have no ranges to tell of.
            Change::Sheet { .. } => false,
            Change::Other(Proposed::Name { before, after, .. }) => {
                let mut both = [before, after].into_iter().flatten();
                both.any(|name| names.contains(&name.name.to_lowercase()))
            }
            Change::Other(Proposed::Arrange { sheet, edit }) => {
                use Arrangement::{Delete, Insert, Move, Remove};
                matches!(edit, Insert { .. } | Delete { .. } | Move { .. } | Remove { .. })
                    && ranges.iter().any(|at| session.index(sheet) == Some(at.sheet))
            }
            Change::Other(what) => matches!(what, Proposed::Workbook { .. }),
        })
    }

    fn arranges(&self) -> bool {
        self.changes.iter().any(|fit| fit.change.arranges())
    }

    /// Whether it changes a file in one of these folders.
    pub(crate) fn changes_files(&self, folders: &[&str]) -> bool {
        self.changes.iter().any(|fit| match &fit.change {
            Change::Other(Proposed::File { file, .. }) => {
                folders.iter().any(|folder| file.starts_with(folder))
            }
            _ => false,
        })
    }
}

/// One change of a suggestion, where its cells are now.
#[derive(Clone, Debug)]
pub struct Fit {
    /// Names the change within its suggestion.
    pub key: String,
    pub change: Change,
    /// Why it can no longer be taken.
    pub stale: Option<String>,
    /// Whether no part of it can be taken either: what it stands on is gone, not only changed.
    lost: bool,
    /// Its place in the suggestion's list.
    at: usize,
}

type CellsBySheet = BTreeMap<String, BTreeMap<CellPos, Option<CellLine>>>;

#[derive(Clone, Debug)]
pub enum Change {
    /// The cells of one or more ranges of a sheet, which is more than one only when rows or columns
    /// were put between them.
    Cells {
        sheet: String,
        ranges: Vec<CellRange>,
        before: SheetCells,
        after: SheetCells,
    },
    Sheet {
        sheet: String,
        name: String,
        after: SheetCells,
    },
    /// Anything else, which moves with nothing.
    Other(Proposed),
}

/// Which changes of a suggestion are meant.
#[derive(Clone, Debug)]
pub enum Part {
    All,
    Key(String),
    /// The cells of a range, across the changes it meets.
    Range(Target),
}

/// A suggestion, or some of its changes.
#[derive(Clone, Debug)]
pub struct Pick {
    pub id: String,
    pub part: Part,
}

impl Pick {
    pub fn all(id: impl Into<String>) -> Self {
        Self { id: id.into(), part: Part::All }
    }
}

/// What suggestions do to the numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Impact {
    /// The watched outputs that move.
    pub watched: Vec<Moved>,
    /// How many watched outputs there are, moved or not.
    pub of: usize,
    /// With nothing watched, the cells with the output role that move.
    pub outputs: Vec<Moved>,
    /// With neither, the first totals that move, or else results that no other formula reads. The count
    /// is that of all formulas with another result.
    pub results: Vec<Moved>,
    pub results_count: usize,
    /// Checks that would fail and do not fail now.
    pub checks: Named,
    /// Cells that would show an error and do not now.
    pub errors: Named,
    /// Why the numbers could not be calculated, when they could not.
    pub problem: Option<String>,
}

/// Cells by their address: the first few, and how many there are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub first: Vec<String>,
    pub count: usize,
}

impl Named {
    fn add(&mut self, address: impl FnOnce() -> String) {
        self.count += 1;
        if self.first.len() < NAMED {
            self.first.push(address());
        }
    }
}

/// What became of a proposed change.
#[derive(Clone, Debug)]
pub struct Suggested {
    /// The new suggestion that holds it; none when it changed nothing, took back what was suggested,
    /// or only went on with what is in `also`.
    pub id: Option<String>,
    /// The open suggestions that hold some of it, since they add the sheet or the format it changes.
    pub also: Vec<String>,
    /// What it touches, such as `Plan!B4:D4`.
    pub places: Vec<String>,
    /// What it does together with the open suggestions of its batch, and those it cannot go without.
    pub impact: Impact,
}

/// What came of taking or leaving suggestions.
#[derive(Clone, Debug, Default)]
pub struct Settled {
    /// The changes settled, by suggestion and key.
    pub done: Vec<(String, String)>,
    /// The changes left as they were, and why.
    pub skipped: Vec<(String, String, String)>,
    /// The watched outputs that moved.
    pub moved: Vec<Moved>,
}

/// The lines of a `.cells` file for some cells.
fn write_lines(cells: &Cells) -> Vec<String> {
    cells.iter().map(|(pos, line)| line.text(*pos)).collect()
}

/// Reads lines back, or none when one of them does not read or lies outside the range.
fn read_lines(lines: &[String], range: Option<CellRange>) -> Option<SheetCells> {
    if lines.iter().any(|line| line.contains(['\n', '\r'])) {
        return None;
    }
    let (sheet, _) = SheetCells::read(&format!("# sheet: S\n{}\n", lines.join("\n")));
    let inside = sheet.cells.iter().all(|(pos, line)| {
        let covers = line.fill.map_or(CellRange::cell(*pos), |fill| fill.range(*pos));
        range.is_none_or(|range| range.contains(covers.start) && range.contains(covers.end))
    });
    // Every line has to give a cell, but one with an attribute that only a newer version knows still
    // reads.
    let small = range.is_none_or(|r| u64::from(r.rows()) * u64::from(r.cols()) <= MAX_FILL);
    let whole = small && sheet.cells.len() == lines.len() && sheet.unused_runs().is_empty();
    (whole && inside).then_some(sheet)
}

/// Whether a defined name can be called.
fn is_function(refers: &str) -> bool {
    mentions(refers).iter().any(|mention| match mention {
        Mention::Call(name) => name.to_uppercase().ends_with("LAMBDA"),
        _ => false,
    })
}

fn same_name(name: &DefinedName, other: &DefinedName) -> bool {
    name.sheet == other.sheet && name.name.to_lowercase() == other.name.to_lowercase()
}

/// The names of a `workbook.json`, each as it is there and as a type.
fn names(book: &serde_json::Map<String, Value>) -> Vec<(Value, Option<DefinedName>)> {
    let list = book.get("names").and_then(Value::as_array).into_iter().flatten();
    list.map(|name| (name.clone(), serde_json::from_value(name.clone()).ok())).collect()
}

impl Change {
    /// The place it changes, as a person reads it.
    pub fn place(&self, session: &Session) -> String {
        match self {
            Self::Cells { sheet, ranges, .. } => {
                let all: Vec<String> = ranges.iter().map(|r| session.address(sheet, *r)).collect();
                all.join(", ")
            }
            Self::Sheet { name, .. } => format!("the sheet {name}"),
            Self::Other(Proposed::Name { name, .. }) => format!("the name {name}"),
            Self::Other(Proposed::File { file, .. }) => file.clone(),
            Self::Other(Proposed::Style { list, name, .. }) => style_place(list, name),
            Self::Other(Proposed::Watched { output, .. }) => format!("the watched output {output}"),
            Self::Other(Proposed::Workbook { field, .. }) => format!("`{field}` in workbook.json"),
            Self::Other(Proposed::Arrange { sheet, edit }) => {
                arrange::words(session.sheet_name(sheet), edit)
            }
            Self::Other(_) => String::new(),
        }
    }

    pub(crate) fn touched(&self) -> Vec<Place> {
        match self {
            Self::Cells { sheet, ranges, .. } => {
                ranges.iter().map(|range| Place::Range(sheet.clone(), *range)).collect()
            }
            Self::Sheet { sheet, .. } => vec![Place::Sheet(sheet.clone())],
            Self::Other(Proposed::Name { name, .. }) => vec![Place::Name(name.to_lowercase())],
            Self::Other(Proposed::File { file, .. }) => vec![Place::Part(file.clone())],
            Self::Other(Proposed::Style { .. }) => vec![Place::Part("styles.json".into())],
            Self::Other(Proposed::Watched { .. }) => vec![Place::Part("watched".into())],
            Self::Other(Proposed::Workbook { field, .. }) => vec![Place::Part(field.clone())],
            Self::Other(Proposed::Arrange { sheet, edit }) => arrange::places(sheet, edit),
            Self::Other(_) => Vec::new(),
        }
    }

    /// Whether it can mean other cells after a cut and paste: it writes a formula or a reference, or
    /// goes where nothing was, which says nothing about whether that is still the place.
    fn moves_with_cells(&self) -> bool {
        let formula = |line: &CellLine| matches!(line.content, Content::Formula(_));
        match self {
            Self::Cells { ranges, before, after, .. } => {
                let before = before.expand();
                let has = |pos| before.get(&pos).is_some_and(|l| l.content != Content::Blank);
                after.cells.values().any(formula)
                    || !ranges.iter().flat_map(|range| range.cells()).all(has)
            }
            Self::Sheet { after, .. } => after.cells.values().any(formula),
            Self::Other(Proposed::Name { after, .. }) => after.is_some(),
            Self::Other(Proposed::File { after, .. }) => after.is_some(),
            Self::Other(Proposed::Watched { after, .. }) => *after,
            Self::Other(Proposed::Arrange { edit, .. }) => match edit {
                Arrangement::Insert { after, .. } => !after.is_empty(),
                Arrangement::Move { .. } => true,
                _ => false,
            },
            Self::Other(_) => false,
        }
    }

    /// Whether it puts in, takes out, moves or renames rows, columns or a sheet.
    fn arranges(&self) -> bool {
        matches!(self, Self::Other(Proposed::Arrange { .. }))
    }

    /// The order changes go in: what others stand on comes first.
    fn rank(&self) -> u8 {
        match self {
            Self::Sheet { .. } => 0,
            Self::Other(_) => 1,
            Self::Cells { .. } => 2,
        }
    }

    /// Why the workbook no longer takes this change.
    fn stale(&self, live: &mut Live) -> Option<String> {
        let session = live.session;
        let gone = "was changed after this was suggested";
        match self {
            Self::Cells { sheet, ranges, before, .. } => {
                let Some(now) = live.sheet(sheet) else {
                    return Some("Its sheet is no longer there".into());
                };
                let before = before.cutter();
                let read = |sheet: &Cutter, range| {
                    let mut out = SheetCells::new("");
                    out.cells = sheet.cut(range);
                    out.expand()
                };
                let changed = ranges.iter().find(|range| {
                    now.is_broken(**range) || read(now, **range) != read(&before, **range)
                })?;
                Some(format!("{} {gone}", session.address(sheet, *changed)))
            }
            Self::Sheet { sheet, name, .. } => {
                let lower = name.to_lowercase();
                let mut ids = session.order().iter();
                ids.any(|id| id == sheet || session.sheet_name(id).to_lowercase() == lower)
                    .then(|| format!("There is already a sheet named {name}"))
            }
            Self::Other(change) => {
                // What is there already as suggested can be taken as well: there is nothing to do.
                let fits = |now: Option<&Value>, before: &Option<Value>, after: &Option<Value>| {
                    now == before.as_ref() || now == after.as_ref()
                };
                if let Proposed::Arrange { sheet, edit } = change {
                    let now = live.sheet(sheet).map(|cells| arrange::held(cells, edit));
                    return arrange::stale(session, sheet, edit, now);
                }
                let files = &session.files;
                let same = match change {
                    Proposed::Name { before, after, .. } => {
                        let which = before.as_ref().or(after.as_ref())?;
                        let now = names(&files.book).into_iter().filter_map(|(_, name)| name);
                        let now = now.into_iter().find(|name| same_name(name, which));
                        now == *before || now == *after
                    }
                    Proposed::File { file, before, after } => {
                        fits(files.parts.get(file), before, after)
                    }
                    Proposed::Style { list, name, before, after } => {
                        fits(style(session, list, name), before, after)
                    }
                    Proposed::Workbook { field, before, after } => {
                        fits(files.book.get(field), before, after)
                    }
                    _ => true,
                };
                (!same).then(|| format!("{} {gone}", capital(&self.place(session))))
            }
        }
    }

    /// The lines that its cells get, or none when it changes no cells.
    fn cells(&self) -> SheetCells {
        let mut out = SheetCells::new("");
        match self {
            Self::Cells { ranges, after, .. } => {
                let after = after.cutter();
                out.cells = ranges.iter().flat_map(|range| after.cut(*range)).collect();
            }
            Self::Sheet { after, .. } => out.cells = after.cells.clone(),
            Self::Other(_) => {}
        }
        out
    }

    /// What it needs to be there.
    fn needs(&self) -> Uses {
        let mut out = Uses::default();
        match self {
            Self::Other(change) => out.add_after(change),
            _ => out.add_lines(&self.cells()),
        }
        out
    }

    /// What is used where it goes already, which may be broken there.
    fn used_before(&self) -> Uses {
        let mut out = Uses::default();
        match self {
            Self::Other(change) => out.add_before(change),
            Self::Cells { before, .. } => out.add_lines(before),
            Self::Sheet { .. } => {}
        }
        out
    }

    /// What a file in a folder will hold.
    pub(crate) fn new_file(&self, folder: &str) -> Option<&Value> {
        match self {
            Self::Other(Proposed::File { file, after, .. }) if file.starts_with(folder) => {
                after.as_ref()
            }
            _ => None,
        }
    }

    /// The sheet, name or table that is only there once this is taken.
    pub(crate) fn brings(&self) -> Vec<Need> {
        let word = |name: &str| vec![Need::Word(name.to_lowercase())];
        match self {
            Self::Sheet { sheet, name, .. } => {
                vec![Need::Sheet(name.to_lowercase()), Need::Id(sheet.clone())]
            }
            Self::Other(Proposed::Name { name, before: None, after: Some(new) }) => {
                let mut out = word(name);
                out.extend(is_function(&new.refers_to).then(|| Need::Call(name.to_lowercase())));
                out
            }
            Self::Other(Proposed::File { file, before, after: Some(table) }) if is_table(file) => {
                let name = |table: &Value| Some(table.get("name")?.as_str()?.to_lowercase());
                let new =
                    name(table).filter(|new| before.as_ref().and_then(name).as_ref() != Some(new));
                let mut out: Vec<Need> = new.map(Need::Word).into_iter().collect();
                out.extend(before.is_none().then(|| Need::File(file.clone())));
                out
            }
            Self::Other(Proposed::File { file, before: None, after: Some(_) }) => {
                vec![Need::File(file.clone())]
            }
            _ => Vec::new(),
        }
    }

    /// Makes the change, unless it is to cells.
    fn make(&self, draft: &mut Draft) -> Result<(), Refused> {
        match self {
            // These are put in together, a sheet at a time.
            Self::Cells { .. } => {}
            Self::Sheet { sheet, name, after } => {
                let mut cells = SheetCells::new(name.clone());
                cells.cells = after.cells.clone();
                draft.sheets.insert(sheet.clone(), Some(cells));
                let mut list = match draft.book.get("sheets") {
                    Some(Value::Array(list)) => list.clone(),
                    _ => Vec::new(),
                };
                list.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(sheet));
                list.push(json!({ "id": sheet }));
                draft.book.insert("sheets".into(), Value::Array(list));
            }
            Self::Other(change) => make_other(change, draft)?,
        }
        Ok(())
    }
}

fn style_place(list: &str, name: &str) -> String {
    match list {
        "formats" => format!("the number format {name}"),
        _ => format!("the style {name}"),
    }
}

pub(crate) fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |first| first.to_uppercase().chain(chars).collect())
}

fn style<'a>(session: &'a Session, list: &str, name: &str) -> Option<&'a Value> {
    session.files.parts.get("styles.json")?.get(list)?.get(name)
}

/// Whether formulas can use what a file holds as a table: a table, a pivot or a linked source.
pub(crate) fn is_table(file: &str) -> bool {
    ["tables/", "pivots/", "data/"].iter().any(|folder| file.starts_with(folder))
}

/// Whether a change to a table takes away a name or a column that formulas can use.
fn renames(file: &str, before: Option<&Value>, after: Option<&Value>) -> bool {
    let Some(before) = before.filter(|_| file.starts_with("tables/")) else { return false };
    let Some(after) = after else { return true };
    let columns = |table: &Value| table.get("columns").and_then(Value::as_array).cloned();
    let (was, now) = (columns(before).unwrap_or_default(), columns(after).unwrap_or_default());
    before.get("name") != after.get("name") || was.iter().any(|column| !now.contains(column))
}

/// The files of the tables, pivots and linked sources, with their names.
fn table_names(session: &Session) -> impl Iterator<Item = (&str, &str)> {
    let files = session.files.parts.iter().filter(|(file, _)| is_table(file));
    files.filter_map(|(file, table)| Some((file.as_str(), table.get("name")?.as_str()?)))
}

/// The name that a change to a defined name or a table gives it, and whether it is a table.
fn named(change: &Proposed) -> Option<(&str, bool)> {
    match change {
        Proposed::Name { name, after: Some(_), .. } => Some((name, false)),
        Proposed::File { file, after: Some(table), .. } if is_table(file) => {
            Some((table.get("name")?.as_str()?, true))
        }
        _ => None,
    }
}

/// Why a change cannot be taken with those beside it: a new name or table has the name of something
/// else, or a linked source or a pivot fills the cells. What the changes beside it take away or call
/// something else is not in its way.
fn clash<'c>(
    session: &Session,
    change: &Change,
    beside: impl Iterator<Item = &'c Change> + Clone,
) -> Option<String> {
    let file = |change: &'c Change| match change {
        Change::Other(Proposed::File { file, after, .. }) => Some((file, after)),
        _ => None,
    };
    if let Change::Cells { sheet, ranges, after, .. } = change {
        let on = session.blocks().iter().filter(|block| {
            block.at.sheet == *sheet && ranges.iter().any(|range| range.overlaps(&block.at.range))
        });
        // One that is changed as well can end up anywhere. Where it still meets the cells it shows an
        // error, as it does after an edit, and the preview counts that.
        let on = on.filter(|block| {
            let own = format!("{}.json", block.id);
            !beside.clone().filter_map(file).any(|(file, _)| *file == own)
        });
        let mut on = on.peekable();
        on.peek()?;
        let after = after.expand();
        let types_over = |block: &&Block| {
            let mut cells = after.iter().filter(|(_, line)| line.content != Content::Blank);
            cells.any(|(pos, _)| {
                block.cells.contains_key(pos) && ranges.iter().any(|range| range.contains(*pos))
            })
        };
        let block = on.find(types_over)?;
        let place = session.address(sheet, block.at.range);
        return Some(format!("{place} is filled by {} now", block.name));
    }
    let Change::Other(change) = change else { return None };
    if let Proposed::File { file: gone, after: None, .. } = change
        && gone.starts_with("data/")
    {
        let name = session.files.parts.get(gone)?.get("name")?.as_str()?.to_lowercase();
        let reads = |pivot: &Value| {
            let source = pivot.get("source").and_then(Value::as_str);
            source.is_some_and(|source| source.to_lowercase() == name)
        };
        let new: BTreeMap<&String, Option<&Value>> = beside
            .filter_map(file)
            .filter(|(file, _)| file.starts_with("pivots/"))
            .map(|(file, after)| (file, after.as_ref()))
            .collect();
        let there = session.files.parts.iter().filter(|(file, _)| file.starts_with("pivots/"));
        let there = there.filter(|(file, _)| !new.contains_key(file)).map(|(_, pivot)| pivot);
        let mut pivots = there.chain(new.values().copied().flatten());
        let pivot = pivots.find(|pivot| reads(pivot))?;
        let by = pivot.get("name").and_then(Value::as_str).unwrap_or("a pivot");
        return Some(format!("It is the source of {by}"));
    }
    let (name, of_table) = named(change)?;
    let lower = name.to_lowercase();
    let is_it = |other: &str| other.to_lowercase() == lower;
    // A table is looked at with its own file, and a name with what it was.
    let table = table_names(session).any(|(own, table)| {
        let changed = beside.clone().filter_map(file).any(|(file, after)| {
            let new = after.as_ref().and_then(|table| table.get("name")?.as_str());
            file == own && !new.is_some_and(is_it)
        });
        let itself = matches!(change, Proposed::File { file, .. } if file == own);
        is_it(table) && !changed && !itself
    });
    let defined = of_table
        && names(&session.files.book).into_iter().filter_map(|(_, name)| name).any(|other| {
            let gone = beside.clone().any(|beside| match beside {
                Change::Other(Proposed::Name { before: Some(name), after: None, .. }) => {
                    same_name(name, &other)
                }
                _ => false,
            });
            is_it(&other.name) && !gone
        });
    (table || defined).then(|| format!("There is already a name or a table called {name}"))
}

/// The ids of the sheets that open suggestions add.
fn waiting(session: &Session) -> BTreeSet<String> {
    let parts = session.files.parts.iter().filter(|(path, _)| path.starts_with(FOLDER));
    let changes = parts.filter_map(|(_, part)| part.get("changes")?.as_array()).flatten();
    let sheets = changes.filter(|c| c.get("kind").and_then(Value::as_str) == Some("sheet"));
    sheets.filter_map(|sheet| Some(sheet.get("sheet")?.as_str()?.to_string())).collect()
}

/// The workbook as it is, to hold changes against.
struct Live<'a> {
    session: &'a Session,
    sheets: HashMap<String, Cutter<'a>>,
    /// The sheets that open suggestions add.
    waiting: BTreeSet<String>,
}

impl<'a> Live<'a> {
    fn new(session: &'a Session) -> Self {
        Self { session, sheets: HashMap::new(), waiting: waiting(session) }
    }

    fn sheet(&mut self, id: &str) -> Option<&Cutter<'a>> {
        if !self.sheets.contains_key(id) {
            self.sheets.insert(id.to_string(), self.session.files.sheets.get(id)?.cutter());
        }
        self.sheets.get(id)
    }
}

/// Something that a change stands on, by its name in lower case or a sheet's id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Need {
    Id(String),
    Sheet(String),
    /// A defined name or a table, or any other word of a formula.
    Word(String),
    /// Another file of the folder.
    File(String),
    /// A function, which can be a defined name for a `LAMBDA`.
    Call(String),
}

/// What is there to stand on.
fn there(session: &Session) -> BTreeSet<Need> {
    let ids = session.order().iter();
    let sheets = ids
        .flat_map(|id| [Need::Id(id.clone()), Need::Sheet(session.sheet_name(id).to_lowercase())]);
    let sheets = sheets.chain(session.files.parts.keys().map(|file| Need::File(file.clone())));
    let words = words(session).into_iter().map(|name| name.to_lowercase());
    sheets.chain(words.flat_map(|name| [Need::Word(name.clone()), Need::Call(name)])).collect()
}

/// The defined names and whatever a formula can use as a table.
fn words(session: &Session) -> Vec<String> {
    let names = session.names().into_iter().map(|name| name.name);
    names.chain(table_names(session).map(|(_, name)| name.to_string())).collect()
}

/// What the formulas and references of some changes name, and their number formats and styles.
#[derive(Default)]
pub(crate) struct Uses {
    pub(crate) named: BTreeSet<Need>,
    /// The list in `styles.json` and the name there.
    styles: BTreeSet<(&'static str, String)>,
}

impl Uses {
    fn of(changes: &[Item<Proposed>]) -> Self {
        let mut out = Self::default();
        changes.iter().filter_map(Item::known).for_each(|change| out.add_after(change));
        out
    }

    pub(crate) fn add_formula(&mut self, formula: &str) {
        self.named.extend(mentions(formula).into_iter().map(|mention| match mention {
            Mention::Sheet(name) => Need::Sheet(name.to_lowercase()),
            Mention::Word(name) => Need::Word(name.to_lowercase()),
            Mention::Call(name) => Need::Call(name.to_lowercase()),
        }));
    }

    pub(crate) fn add_lines(&mut self, sheet: &SheetCells) {
        for line in sheet.cells.values() {
            if let Content::Formula(formula) = &line.content {
                self.add_formula(formula);
            }
            self.styles.extend(line.format.iter().map(|name| ("formats", name.clone())));
            self.styles.extend(line.style.iter().map(|name| ("styles", name.clone())));
        }
    }

    /// `key` is the field that holds the value, or the list it is in.
    fn add_json(&mut self, key: &str, value: &Value) {
        match value {
            Value::String(text) if text.starts_with('=') => self.add_formula(text),
            Value::String(id) if key == "sheet" => {
                self.named.insert(Need::Id(id.clone()));
            }
            Value::String(name) if key == "style" => {
                self.styles.insert(("styles", name.clone()));
            }
            Value::String(name) if key == "format" => {
                self.styles.insert(("formats", name.clone()));
            }
            // A column of a table, as in `Trips[Region]`.
            Value::String(text)
                if key == "columns"
                    && text.ends_with(']')
                    && text.split_once('[').is_some_and(|(table, _)| is_name(table)) =>
            {
                self.add_formula(text);
            }
            Value::String(id) if key == "chart" => {
                self.named.insert(Need::File(format!("charts/{id}.json")));
            }
            Value::String(text) if text.parse::<SheetRange>().is_ok() => self.add_formula(text),
            Value::String(text) if REFERENCES.contains(&key) => {
                self.add_formula(text);
            }
            Value::Array(list) => list.iter().for_each(|value| self.add_json(key, value)),
            Value::Object(fields) => {
                fields.iter().for_each(|(key, value)| self.add_json(key, value));
            }
            _ => {}
        }
    }

    pub(crate) fn add_file(&mut self, file: &str, value: &Value) {
        if file.starts_with("data/") {
            // Its `source` is about the data file: the format and the sheet there are not the workbook's.
            let fields =
                value.as_object().into_iter().flatten().filter(|(key, _)| *key != "source");
            fields.for_each(|(key, value)| self.add_json(key, value));
            return;
        }
        self.add_json("", value);
        if file.starts_with("pivots/")
            && let Some(source) = value.get("source").and_then(Value::as_str)
        {
            self.named.insert(Need::Word(source.to_lowercase()));
        }
        let Some(("sheets" | "dashboards", id)) = file.split_once('/') else { return };
        self.named.extend(id.strip_suffix(".json").map(|id| Need::Id(id.into())));
        // A list to choose from and a table on a dashboard can be a name. A chart's source is a line
        // of text.
        let all = value.as_object().into_iter().flat_map(|fields| fields.values());
        for entry in all.filter_map(Value::as_array).flatten() {
            if let Some(source) = entry.get("source") {
                self.add_json("ref", source);
            }
        }
    }

    fn add_name(&mut self, name: &DefinedName) {
        self.add_formula(&name.refers_to);
        self.named.extend(name.sheet.clone().map(Need::Id));
    }

    fn add_before(&mut self, change: &Proposed) {
        match change {
            Proposed::Cells { before, .. } => self.add_written(before),
            Proposed::Name { before: Some(name), .. } => self.add_name(name),
            Proposed::File { file, before: Some(value), .. } => self.add_file(file, value),
            Proposed::Watched { output, before: true, .. } => {
                self.add_json("watched", &output.as_str().into());
            }
            Proposed::Workbook { field, before: Some(value), .. } => self.add_json(field, value),
            Proposed::Arrange { sheet, edit } => {
                self.named.insert(Need::Id(sheet.clone()));
                if let Arrangement::Delete { before, .. } | Arrangement::Remove { before } = edit {
                    self.add_written(before);
                }
            }
            _ => {}
        }
    }

    fn add_after(&mut self, change: &Proposed) {
        match change {
            Proposed::Cells { after, .. } | Proposed::Sheet { after, .. } => {
                self.add_written(after);
            }
            Proposed::Name { after: Some(name), .. } => self.add_name(name),
            Proposed::File { file, after: Some(value), .. } => self.add_file(file, value),
            Proposed::Watched { output, after: true, .. } => {
                self.add_json("watched", &output.as_str().into());
            }
            Proposed::Workbook { field, after: Some(value), .. } => self.add_json(field, value),
            Proposed::Arrange { sheet, edit } => {
                self.named.insert(Need::Id(sheet.clone()));
                if let Arrangement::Insert { after, .. } = edit {
                    self.add_written(after);
                }
            }
            _ => {}
        }
    }

    fn add_written(&mut self, lines: &[String]) {
        if let Some(lines) = read_lines(lines, None) {
            self.add_lines(&lines);
        }
    }

    fn sheet(&self, name: &str) -> bool {
        self.named.contains(&Need::Sheet(name.to_lowercase()))
    }

    fn id(&self, id: &str) -> bool {
        self.named.contains(&Need::Id(id.into()))
    }

    fn style(&self, list: &str, name: &str) -> bool {
        self.styles.iter().any(|(l, n)| *l == list && n == name)
    }
}

fn make_other(change: &Proposed, draft: &mut Draft) -> Result<(), Refused> {
    let json = |name: &DefinedName| serde_json::to_value(name).map_err(|e| Refused(e.to_string()));
    match change {
        Proposed::Name { before, after, .. } => {
            let Some(which) = before.as_ref().or(after.as_ref()) else { return Ok(()) };
            let mut list = Vec::new();
            let mut new = after.as_ref().map(json).transpose()?;
            for (value, name) in names(&draft.book) {
                match name.is_some_and(|name| same_name(&name, which)) {
                    true => list.extend(new.take()),
                    false => list.push(value),
                }
            }
            list.extend(new);
            match list.is_empty() {
                true => draft.book.shift_remove("names"),
                false => draft.book.insert("names".into(), Value::Array(list)),
            };
        }
        Proposed::File { file, before, after } => {
            draft.moved |= renames(file, before.as_ref(), after.as_ref());
            draft.parts.insert(file.clone(), after.clone());
        }
        Proposed::Style { list, name, after, .. } => {
            let styles = draft.part("styles.json");
            let entries = styles.entry(list.clone()).or_insert_with(|| json!({}));
            if let Some(entries) = entries.as_object_mut() {
                match after {
                    Some(after) => entries.insert(name.clone(), after.clone()),
                    None => entries.shift_remove(name),
                };
            }
        }
        Proposed::Watched { output, after, .. } => {
            let list = draft.book.entry("watched").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                let is_it = |entry: &Value| entry.as_str() == Some(output);
                if !after {
                    list.retain(|entry| !is_it(entry));
                } else if !list.iter().any(is_it) {
                    list.push(output.clone().into());
                }
            }
        }
        Proposed::Workbook { field, after, .. } => {
            match after {
                Some(after) => draft.book.insert(field.clone(), after.clone()),
                None => draft.book.shift_remove(field),
            };
        }
        // An arrangement is made on its own, after all the others.
        Proposed::Cells { .. } | Proposed::Sheet { .. } | Proposed::Arrange { .. } => {}
    }
    Ok(())
}

/// Whether the kit has a number format, which the workbook does not define another way. To do so
/// changes every cell with it.
fn built_in(session: &Session, list: &str, name: &str) -> bool {
    list == "formats" && style(session, list, name).is_none() && session.has_format(name)
}

/// The new number formats and styles of a suggestion that its cells use: they come with the cells.
fn come_along(session: &Session, changes: &[Item<Proposed>]) -> BTreeSet<(String, String)> {
    let uses = Uses::of(changes);
    let new = changes.iter().filter_map(|item| match item.known() {
        Some(Proposed::Style { list, name, before: None, .. })
            if uses.style(list, name) && !built_in(session, list, name) =>
        {
            Some((list.clone(), name.clone()))
        }
        _ => None,
    });
    new.collect()
}

fn is_style(item: &Item<Proposed>, of: &BTreeSet<(String, String)>) -> bool {
    match item.known() {
        Some(Proposed::Style { list, name, before: None, .. }) => {
            of.iter().any(|(l, n)| l == list && n == name)
        }
        _ => false,
    }
}

/// Takes out the formats and styles that came along with cells which are no longer there.
fn drop_unused(session: &Session, suggestion: &mut Suggestion, came: &BTreeSet<(String, String)>) {
    let still = come_along(session, &suggestion.changes);
    suggestion.changes.retain(|item| !is_style(item, came) || is_style(item, &still));
}

/// Where the cells of a suggestion went since it was made.
struct Since<'a> {
    frame: &'a BTreeMap<String, Frame>,
    then: Wire,
    moves: Moves,
    /// Sheets whose name in the formulas means nothing now, with why.
    lost: Vec<(String, String)>,
    /// The names of sheets that are gone. A part of a change that does not use them can be taken.
    gone: Vec<String>,
}

/// Cells after rows and columns moved: where they are, and their lines before and after the change.
type Brought = (Vec<CellRange>, SheetCells, SheetCells);

impl<'a> Since<'a> {
    /// `waiting` are the sheets that are only suggested so far.
    fn new(
        session: &Session,
        waiting: &BTreeSet<String>,
        frame: &'a BTreeMap<String, Frame>,
    ) -> Self {
        let mut then = Wire::default();
        let (mut lost, mut gone) = (Vec::new(), Vec::new());
        for (id, was) in frame {
            then.set(SHEETS, &format!("{id}/name"), was.name.clone());
            then.set(SHEETS, &format!("{id}/rows"), was.rows.clone());
            then.set(SHEETS, &format!("{id}/cols"), was.cols.clone());
            if waiting.contains(id) && !session.order().contains(id) {
                continue;
            }
            let lower = was.name.to_lowercase();
            if !session.order().contains(id) {
                let mut names = session.order().iter().map(|id| session.sheet_name(id));
                if !names.any(|name| name.to_lowercase() == lower) {
                    gone.push(was.name.clone());
                    continue;
                }
                // Another sheet has the name now, and the formulas do not mean that one.
                lost.push((was.name.clone(), format!("The sheet {} is no longer there", was.name)));
            } else if session.sheet_name(id) != was.name {
                let now = session.sheet_name(id);
                lost.push((was.name.clone(), format!("The sheet {} is now {now}", was.name)));
            }
        }
        let mut moves = Moves::new(&then, &session.wire);
        for (id, was) in
            frame.iter().filter(|(_, was)| !was.rows.is_empty() && !was.cols.is_empty())
        {
            let count = |prefix, text, most| Ids::parse(prefix, text, most).0.len() as u32;
            let own = (count('r', &was.rows, MAX_ROWS), count('c', &was.cols, MAX_COLS));
            moves.own.insert(id.clone(), own);
        }
        Self { frame, then, moves, lost, gone }
    }

    /// The lines where their cells are now, with formulas that read what they read. None when a row
    /// or column that they are on is gone.
    fn bring(
        &self,
        sheet: &str,
        range: CellRange,
        before: &SheetCells,
        after: &SheetCells,
        torn: &mut bool,
    ) -> Option<Brought> {
        if self.moves.still() {
            return Some((vec![range], before.clone(), after.clone()));
        }
        let to = |pos: CellPos| self.place(sheet, pos);
        let mut cells = Vec::new();
        for pos in range.cells() {
            cells.push(to(pos)?);
        }
        cells.sort();
        let bring = |lines: &SheetCells, torn: &mut bool| {
            let mut out = SheetCells::new("");
            for (pos, mut line) in lines.expand() {
                if let Content::Formula(formula) = &line.content {
                    line.content = Content::Formula(self.follow(sheet, formula, torn));
                }
                out.cells.insert(to(pos)?, line);
            }
            Some(out)
        };
        Some((rectangles(&cells), bring(before, &mut false)?, bring(after, torn)?))
    }

    /// Where a cell of the frame is now, or none when its row or column is gone.
    fn place(&self, sheet: &str, pos: CellPos) -> Option<CellPos> {
        self.moves.cell(sheet, pos)
    }

    /// A change to cells without some of them, which are given where they are now. What is left stays
    /// in the frame, with everything known about where it was.
    fn leave(&self, item: &Item<Proposed>, gone: &BTreeSet<CellPos>) -> Vec<Item<Proposed>> {
        let Some(Proposed::Cells { sheet, range, before, after }) = item.known() else {
            return vec![item.clone()];
        };
        // First, since a range that is too large does not read.
        let lines = (read_lines(before, Some(*range)), read_lines(after, Some(*range)));
        let (Some(before), Some(after)) = lines else { return vec![item.clone()] };
        let left = |pos: &CellPos| self.place(sheet, *pos).is_none_or(|now| !gone.contains(&now));
        let mut cells: Vec<CellPos> = range.cells().filter(left).collect();
        if cells.len() == range.cells().count() {
            return vec![item.clone()];
        }
        cells.sort();
        cell_changes(sheet, &before, &after, &cells).into_iter().map(Item::Known).collect()
    }

    /// Whether every row, column and sheet is still where the frame has it.
    fn is_now(&self) -> bool {
        self.moves.moved.is_empty() && self.lost.is_empty() && self.gone.is_empty()
    }

    fn lost(&self, change: &Proposed) -> Option<String> {
        let mut uses = Uses::default();
        if !self.lost.is_empty() {
            uses.add_after(change);
        }
        self.lost.iter().find(|(name, _)| uses.sheet(name)).map(|(_, why)| why.clone())
    }

    /// Why some of a change can no longer be taken.
    fn part_lost(&self, change: &Proposed) -> Option<String> {
        let mut uses = Uses::default();
        if !self.gone.is_empty() {
            uses.add_after(change);
        }
        let name = self.gone.iter().find(|name| uses.sheet(name))?;
        Some(format!("The sheet {name} is no longer there"))
    }

    /// Why a file's references no longer mean what they did. They are not followed: only the
    /// formulas of cells and names are.
    fn shifted(&self, change: &Proposed) -> Option<String> {
        let mut uses = Uses::default();
        if !self.moves.moved.is_empty() {
            uses.add_after(change);
        }
        let mut moved = self.moves.moved.iter();
        moved
            .any(|id| uses.id(id) || self.frame.get(id).is_some_and(|was| uses.sheet(&was.name)))
            .then(|| "Rows or columns it names have moved since".into())
    }

    /// A formula that reads what it read. Notes when a cell that it reads is gone.
    fn follow(&self, sheet: &str, formula: &str, torn: &mut bool) -> String {
        if self.moves.still() {
            return formula.to_string();
        }
        let errors = |formula: &str| formula.matches("#REF!").count();
        let out = self.moves.follow(sheet, formula);
        *torn |= errors(&out) > errors(formula);
        out
    }

    fn fit(&self, session: &Session, n: usize, item: &Item<Proposed>) -> Fit {
        let unknown = |key: String, change: Proposed| Fit {
            key,
            change: Change::Other(change),
            stale: Some("This version cannot read the change".into()),
            lost: true,
            at: n,
        };
        let Item::Known(change) = item else {
            let nothing =
                Proposed::Workbook { field: "suggestions".into(), before: None, after: None };
            return unknown(format!("unknown:{n}"), nothing);
        };
        let mut lost = self.lost(change);
        let part_lost = self.part_lost(change);
        let mut torn = false;
        let (key, change) = match change {
            Proposed::Cells { sheet, range, before, after } => {
                let axes = self.then.axes(sheet);
                let key = format!("cells:{sheet}/{}", axes.key(range.start));
                let read = (read_lines(before, Some(*range)), read_lines(after, Some(*range)));
                let (Some(was), Some(new)) = read else {
                    return unknown(key, change.clone());
                };
                if !session.order().contains(sheet) {
                    let name = self.frame.get(sheet).map_or(sheet, |frame| &frame.name);
                    lost = Some(format!("The sheet {name} is no longer there"));
                }
                let (ranges, before, after) = match self.bring(sheet, *range, &was, &new, &mut torn)
                {
                    Some(now) => now,
                    None => {
                        lost = lost.or(Some("Some of its rows or columns are gone".into()));
                        (Vec::new(), was, new)
                    }
                };
                (key, Change::Cells { sheet: sheet.clone(), ranges, before, after })
            }
            Proposed::Sheet { sheet, name, after } => {
                let key = format!("sheet:{sheet}");
                let Some(mut new) = read_lines(after, None) else {
                    return unknown(key, change.clone());
                };
                if !self.moves.still() {
                    let mut moved = SheetCells::new("");
                    for (pos, mut line) in new.expand() {
                        if let Content::Formula(formula) = &line.content {
                            line.content = Content::Formula(self.follow(sheet, formula, &mut torn));
                        }
                        moved.cells.insert(pos, line);
                    }
                    new = moved;
                }
                (key, Change::Sheet { sheet: sheet.clone(), name: name.clone(), after: new })
            }
            Proposed::Name { name, before, after } => {
                let follow = |defined: &DefinedName, torn: &mut bool| {
                    let refers_to = self.follow("", &defined.refers_to, torn);
                    DefinedName { refers_to, ..defined.clone() }
                };
                let on = before.as_ref().or(after.as_ref()).and_then(|name| name.sheet.clone());
                let key = format!("name:{}/{}", on.unwrap_or_default(), name.to_lowercase());
                let before = before.as_ref().map(|name| follow(name, &mut false));
                let after = after.as_ref().map(|name| follow(name, &mut torn));
                (key, Change::Other(Proposed::Name { name: name.clone(), before, after }))
            }
            Proposed::File { file, .. } => {
                lost = lost.or_else(|| self.shifted(change));
                (format!("file:{file}"), Change::Other(change.clone()))
            }
            Proposed::Style { list, name, .. } => {
                (format!("style:{list}/{name}"), Change::Other(change.clone()))
            }
            Proposed::Watched { output, before, after } => {
                let output = self.follow("", output, &mut torn);
                let key = format!("watched:{}", output.to_lowercase());
                let (before, after) = (*before, *after);
                (key, Change::Other(Proposed::Watched { output, before, after }))
            }
            Proposed::Workbook { field, .. } => {
                lost = lost.or_else(|| self.shifted(change));
                (format!("workbook:{field}"), Change::Other(change.clone()))
            }
            Proposed::Arrange { sheet, edit } => {
                if !session.order().contains(sheet) {
                    let name = self.frame.get(sheet).map_or(sheet, |frame| &frame.name);
                    lost = Some(format!("The sheet {name} is no longer there"));
                }
                let now = arrange::follow(
                    &self.moves,
                    sheet,
                    edit,
                    &|formula, torn| self.follow(sheet, formula, torn),
                    &mut torn,
                );
                if now.is_none() {
                    lost =
                        lost.or(Some("Some of its rows or columns are gone or were moved".into()));
                }
                let edit = now.unwrap_or_else(|| edit.clone());
                let key = format!("arrange:{sheet}/{}", arrange::kind(&edit));
                (key, Change::Other(Proposed::Arrange { sheet: sheet.clone(), edit }))
            }
        };
        let lost = lost.or(torn.then(|| "Some of the cells it reads are gone".into()));
        Fit { key, change, lost: lost.is_some(), stale: lost.or(part_lost), at: n }
    }
}

/// The sheets that some changes stand on: their own, and those that a formula or a range names.
fn frame(session: &Session, next: &Session, changes: &[Proposed]) -> BTreeMap<String, Frame> {
    let mut uses = Uses::default();
    for change in changes {
        uses.add_before(change);
        uses.add_after(change);
    }
    let own = |id: &str| {
        uses.id(id)
            || changes.iter().any(|c| matches!(c, Proposed::Cells { sheet, .. } if sheet == id))
    };
    let order = next.order().iter();
    let used = order.filter(|id| own(id) || uses.sheet(next.sheet_name(id)));
    used.map(|id| {
        let sheet = session.files.sheets.get(id).unwrap_or_else(|| &next.files.sheets[id]);
        let end = sheet.used().map_or(CellPos::new(1, 1), |used| used.end);
        let (mut rows, mut cols) = (sheet.rows.clone(), sheet.cols.clone());
        // A fill can go on to the sheet's edge, far past anything that has a row of its own.
        rows.extend_to(end.row.min(MAX_LISTED));
        cols.extend_to(end.col);
        let (rows, cols) = (rows.to_string(), cols.to_string());
        (id.clone(), Frame { name: next.sheet_name(id).into(), rows, cols, other: json_none() })
    })
    .collect()
}

fn json_none() -> serde_json::Map<String, Value> {
    serde_json::Map::new()
}

/// Changes to these cells of a sheet, one for each rectangle.
fn cell_changes(
    sheet: &str,
    before: &SheetCells,
    after: &SheetCells,
    cells: &[CellPos],
) -> Vec<Proposed> {
    let (before, after) = (before.cutter(), after.cutter());
    let change = |range: CellRange| Proposed::Cells {
        sheet: sheet.to_string(),
        range,
        before: write_lines(&before.cut(range)),
        after: write_lines(&after.cut(range)),
    };
    rectangles(cells).into_iter().map(change).collect()
}

fn part_json(suggestion: &Suggestion) -> Result<Value, Refused> {
    serde_json::to_value(suggestion).map_err(|e| Refused(e.to_string()))
}

impl Open {
    /// A number format or style that comes with its cells.
    fn along(&self, list: &str, name: &str) -> Option<&Value> {
        self.with.iter().find_map(|change| match change {
            Proposed::Style { list: l, name: n, after, .. } if l == list && n == name => {
                after.as_ref()
            }
            _ => None,
        })
    }

    fn take_in(id: &str, suggestion: &Suggestion, live: &mut Live) -> Self {
        let since = Since::new(live.session, &live.waiting, &suggestion.frame);
        let along = come_along(live.session, &suggestion.changes);
        let mut changes = Vec::new();
        let mut with = Vec::new();
        for (at, item) in suggestion.changes.iter().enumerate() {
            if is_style(item, &along) {
                with.extend(item.known().cloned());
                continue;
            }
            let mut fit = since.fit(live.session, at, item);
            if !fit.lost {
                fit.stale = fit.stale.or_else(|| fit.change.stale(live));
            }
            if suggestion.moves != live.session.moves() && fit.change.moves_with_cells() {
                fit.lost = true;
                fit.stale.get_or_insert_with(|| MOVED.into());
            }
            let arranges = fit.change.arranges();
            let same = |other: &&Fit| other.key.split(' ').next() == Some(&*fit.key);
            let before = if arranges { changes.iter().filter(same).count() } else { 0 };
            if before > 0 {
                fit.key = format!("{} {}", fit.key, before + 1);
            }
            changes.push(fit);
        }
        let clashes: Vec<Option<String>> = changes
            .iter()
            .map(|fit| clash(live.session, &fit.change, changes.iter().map(|fit| &fit.change)))
            .collect();
        for (fit, clash) in changes.iter_mut().zip(clashes) {
            fit.stale = fit.stale.take().or(clash);
        }
        Self {
            id: id.to_string(),
            author: suggestion.author.clone(),
            created_at: suggestion.created_at.clone(),
            reason: suggestion.reason.clone(),
            batch: suggestion.batch.clone(),
            changes,
            with,
            names: suggestion.names.clone(),
            sheets: suggestion.frame.values().map(|sheet| sheet.name.clone()).collect(),
        }
    }
}

/// The part of a change that lies in any of some ranges, or none.
fn inside(change: &Change, targets: &[&Target]) -> Option<Change> {
    let Change::Cells { sheet, ranges, before, after } = change else { return None };
    let targets: Vec<&&Target> = targets.iter().filter(|target| target.sheet == *sheet).collect();
    let cells = ranges.iter().copied().flat_map(CellRange::cells);
    let mut cells: Vec<CellPos> =
        cells.filter(|pos| targets.iter().any(|target| target.range.contains(*pos))).collect();
    cells.sort();
    let ranges = rectangles(&cells);
    let (before, after) = (before.clone(), after.clone());
    (!ranges.is_empty()).then(|| Change::Cells { sheet: sheet.clone(), ranges, before, after })
}

impl Session {
    /// A suggestion's file as it reads.
    fn suggestion(&self, id: &str) -> Option<Suggestion> {
        serde_json::from_value(self.files.parts.get(&file(id))?.clone()).ok()
    }

    /// The places that these changes to suggestions add to them or take out, with their author. A
    /// suggestion's own cells do not change in the workbook when it is left, but they do for whoever
    /// read the workbook with it.
    pub(crate) fn no_longer_held(&self, changes: &[wire::Change]) -> Vec<(Author, Place)> {
        let mut out = Vec::new();
        for change in changes.iter().filter(|c| c.map == wire::PARTS && c.key.starts_with(FOLDER)) {
            let read = |text: &Option<String>| -> Option<Suggestion> {
                serde_json::from_str(text.as_deref()?).ok()
            };
            let (before, after) = (read(&change.before), read(&change.after));
            let Some(author) = before.as_ref().or(after.as_ref()).map(|one| one.author.clone())
            else {
                continue;
            };
            let [before, after] = [&before, &after].map(|one| self.holds(one.as_ref()));
            let mut places: Vec<&Place> = Vec::new();
            for (one, other) in [(&before.1, &after.1), (&after.1, &before.1)] {
                let gone = one.iter().filter(|change| !other.contains(change));
                places.extend(gone.flat_map(|(_, places)| places));
            }
            let sheets: BTreeSet<&String> = before.0.keys().chain(after.0.keys()).collect();
            let none = BTreeMap::new();
            for sheet in sheets {
                let [was, now] = [&before, &after].map(|one| one.0.get(sheet).unwrap_or(&none));
                let cells: BTreeSet<&CellPos> = was.keys().chain(now.keys()).collect();
                let cells = cells.into_iter().filter(|pos| was.get(pos) != now.get(pos));
                let cells: Vec<CellPos> = cells.copied().collect();
                let ranges = rectangles(&cells).into_iter();
                out.extend(ranges.map(|r| (author.clone(), Place::Range(sheet.clone(), r))));
            }
            out.extend(places.into_iter().map(|place| (author.clone(), place.clone())));
        }
        out
    }

    /// What a suggestion asks for: the line for each cell by sheet, and the rest with its places.
    fn holds(
        &self,
        suggestion: Option<&Suggestion>,
    ) -> (CellsBySheet, Vec<(Proposed, Vec<Place>)>) {
        let (mut cells, mut rest) = (CellsBySheet::new(), Vec::new());
        let Some(suggestion) = suggestion else { return (cells, rest) };
        let since = Since::new(self, &BTreeSet::new(), &suggestion.frame);
        for item in &suggestion.changes {
            let change = since.fit(self, 0, item).change;
            if let Change::Cells { sheet, ranges, after, .. } = &change {
                let mut after = after.expand();
                let on = cells.entry(sheet.clone()).or_default();
                on.extend(
                    ranges.iter().flat_map(|range| range.cells()).map(|p| (p, after.remove(&p))),
                );
            } else if let Some(item) = item.known() {
                rest.push((item.clone(), change.touched()));
            }
        }
        (cells, rest)
    }

    /// The open suggestions, oldest first.
    pub fn suggestions(&self) -> Vec<Open> {
        let ids = self.files.parts.keys();
        let ids = ids.filter_map(|path| path.strip_prefix(FOLDER)?.strip_suffix(".json"));
        let mut live = Live::new(self);
        let open = ids.filter_map(|id| Some(Open::take_in(id, &self.suggestion(id)?, &mut live)));
        let mut open: Vec<Open> = open.collect();
        open.sort_by(|a, b| (&a.created_at, &a.id).cmp(&(&b.created_at, &b.id)));
        self.with_pivots_that_go(&mut open);
        open
    }

    /// A linked source can go once the pivots over it do, and those can be in another suggestion of the
    /// same author. Nothing changed in the workbook since, so it is not out of date.
    fn with_pivots_that_go(&self, open: &mut [Open]) {
        let changes = |open: &Open| -> Vec<Change> {
            open.changes.iter().map(|fit| fit.change.clone()).collect()
        };
        let mut free = Vec::new();
        for (i, one) in open.iter().enumerate() {
            let is_removal = |change: &Change| {
                matches!(change, Change::Other(Proposed::File { file, after: None, .. })
                    if file.starts_with("data/"))
            };
            for (j, fit) in one.changes.iter().enumerate() {
                if fit.lost || fit.stale.is_none() || !is_removal(&fit.change) {
                    continue;
                }
                let own: Vec<Change> = changes(one);
                let others = open
                    .iter()
                    .filter(|other| other.id != one.id && same_author(&other.author, &one.author));
                let all: Vec<Change> = others.flat_map(changes).chain(own.clone()).collect();
                if fit.stale == clash(self, &fit.change, own.iter())
                    && clash(self, &fit.change, all.iter()).is_none()
                {
                    free.push((i, j));
                }
            }
        }
        for (i, j) in free {
            open[i].changes[j].stale = None;
        }
    }

    /// The workbook as it will be with these suggestions, without what can no longer be taken.
    pub fn with(&self, picks: &[Pick]) -> Result<Session, Refused> {
        self.with_open(&self.suggestions(), picks)
    }

    pub(crate) fn with_open(&self, open: &[Open], picks: &[Pick]) -> Result<Session, Refused> {
        Ok(self.with_picks(open, picks)?.0)
    }

    /// The same, with what was left out of it.
    fn with_picks(&self, open: &[Open], picks: &[Pick]) -> Result<(Session, Taken), Refused> {
        let (mut shadow, mut taken) = self.with_content(open, picks)?;
        for later in std::mem::take(&mut taken.later) {
            let ready =
                shadow.arrangement(&later.id, nth(open, &later)).and_then(|(_, sheet, edit)| {
                    let mut draft = Draft::new(&shadow);
                    arrange::apply(&mut draft, &sheet, &edit).map_err(|Refused(why)| why)?;
                    Ok(draft.changes())
                });
            match ready {
                Ok(changes) => {
                    shadow.try_out(&changes);
                    taken.done.push(later);
                }
                Err(why) => taken.skipped.push((later.id, later.key, why)),
            }
        }
        Ok((shadow, taken))
    }

    /// The same without what puts in, takes out or moves rows, columns and sheets, so that every address
    /// stays the workbook's.
    fn with_content(&self, open: &[Open], picks: &[Pick]) -> Result<(Session, Taken), Refused> {
        let mut shadow = self.shadow()?;
        let mut draft = Draft::new(self);
        let taken = take_picks(&mut draft, open, picks, true)?;
        let changes = draft.changes();
        shadow.try_out(&changes);
        Ok((shadow, taken))
    }

    /// The arrangement that is number `nth` in a suggestion, with its place in the list of changes, as the
    /// workbook is now, or why it can no longer be made.
    fn arrangement(&self, id: &str, nth: usize) -> Result<(usize, String, Arrangement), String> {
        let open = self.suggestions();
        let open = open.iter().find(|open| open.id == id);
        let mut all = open.into_iter().flat_map(|open| &open.changes);
        let fit = all.by_ref().filter(|fit| fit.change.arranges()).nth(nth);
        let fit = fit.ok_or("It was settled already")?;
        if let Some(why) = &fit.stale {
            return Err(why.clone());
        }
        match &fit.change {
            Change::Other(Proposed::Arrange { sheet, edit }) => {
                Ok((fit.at, sheet.clone(), edit.clone()))
            }
            _ => Err("It is something else now".into()),
        }
    }

    /// The workbook with Claude's own open suggestions on it, which is what Claude's next one starts
    /// from. Its version is the workbook's, and so are the addresses: rows, columns and sheets are where
    /// they are now.
    pub fn suggested(&self) -> Result<Session, Refused> {
        let open = self.suggestions();
        Ok(self.with_content(&open, &own(&open, &Author::claude()))?.0)
    }

    /// The workbook as one of Claude's suggestions leaves it, which is what an answer about it tells of.
    pub(crate) fn after_suggestion(&self, id: Option<&str>) -> Result<Session, Refused> {
        let open = self.suggestions();
        let one = open.iter().find(|open| Some(&*open.id) == id);
        match one.filter(|open| open.arranges()) {
            Some(one) => {
                let ids = BTreeSet::from([one.id.clone()]);
                self.with_open(&open, &self.picks_of(&open, ids, one.batch.as_deref()))
            }
            None => self.suggested(),
        }
    }

    /// Suggests putting in, taking out, moving or renaming rows, columns or a sheet. It is kept as what to
    /// do, and done to the workbook as it is when it is taken. Gives its id and what it does.
    pub(crate) fn propose_arrangement(
        &mut self,
        txn: &mut TransactionMut,
        version: &str,
        (why, stamp): (&Why, &Stamp),
        (sheet, edit): (&str, &Arrangement),
    ) -> Result<(String, Impact), Refused> {
        let reason = needs_reason(why)?;
        let open = self.suggestions();
        let own: Vec<&Open> =
            open.iter().filter(|open| same_author(&open.author, &stamp.author)).collect();
        let held = own.iter().flat_map(|open| &open.changes);
        let held: Vec<_> = held.map(|fit| (fit.change.touched(), fit.stale.is_some())).collect();
        self.check_for(version, &arrange::places(sheet, edit), Some(&stamp.author), &held)?;
        let change = Proposed::Arrange { sheet: sheet.into(), edit: edit.clone() };
        let same = own.iter().find(|open| {
            open.changes.iter().any(|fit| matches!(&fit.change, Change::Other(c) if *c == change))
        });
        if let Some(open) = same {
            return Err(Refused(format!("`{}` suggests this already.", open.id)));
        }
        // It is tried first, so that what cannot be done is not suggested.
        let mut draft = Draft::new(self);
        arrange::apply(&mut draft, sheet, edit)?;
        draft.check_size()?;
        self.keep_results(&draft)?;
        if draft.changes().is_empty() {
            return Err(Refused("Nothing was suggested: it is like that already.".into()));
        }
        let id = stamp.id('s', |id| self.files.parts.contains_key(&file(id)));
        let changes = [change];
        let suggestion = Suggestion {
            version: V1,
            author: stamp.author.clone(),
            created_at: stamp.now.clone(),
            reason,
            batch: why.batch.clone(),
            frame: frame(self, self, &changes),
            names: Vec::new(),
            moves: self.moves(),
            changes: changes.into_iter().map(Item::Known).collect(),
            other: json_none(),
        };
        let mut draft = Draft::new(self);
        draft.parts.insert(file(&id), Some(part_json(&suggestion)?));
        let changes = draft.changes();
        wire::write(txn, &changes);
        self.take(&changes, true);
        let open = self.suggestions();
        let impact = self.impact_of(&open, BTreeSet::from([id.clone()]), why.batch.as_deref())?;
        Ok((id, impact))
    }

    /// What suggestions would do to the numbers, if they were taken now.
    pub fn preview(&self, picks: &[Pick]) -> Result<Impact, Refused> {
        Ok(self.preview_open(&self.suggestions(), picks)?.0)
    }

    /// The same, with how many changes it takes, and those that would stay.
    pub(crate) fn preview_open(
        &self,
        open: &[Open],
        picks: &[Pick],
    ) -> Result<(Impact, usize, Skipped), Refused> {
        let (after, taken) = self.with_picks(open, picks)?;
        Ok((self.impact(&after), taken.done.len(), taken.skipped))
    }

    /// The cells of a sheet with a line or a value.
    fn filled(&self, sheet: &str) -> impl Iterator<Item = CellPos> {
        let all = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
        self.cells(sheet).keys().copied().chain(self.spills(sheet, all))
    }

    /// What is different in the numbers of a changed copy of this workbook.
    pub fn impact(&self, after: &Session) -> Impact {
        // The day goes on without the change, so both sides are calculated now.
        let now = (self.at_this_moment(), after.at_this_moment());
        now.0.as_ref().unwrap_or(self).impact_now(now.1.as_ref().unwrap_or(after))
    }

    /// The cells of a changed copy whose content is not what it was, or could read otherwise.
    fn changed(&self, after: &Session) -> Vec<CellRef> {
        let same = |a: &Session, b: &Session| {
            let tables = |s: &Session| -> Vec<Value> {
                let parts = s.files.parts.iter().filter(|(path, _)| path.starts_with("tables/"));
                parts.map(|(_, table)| table.clone()).collect()
            };
            a.files.book.get("names") == b.files.book.get("names") && tables(a) == tables(b)
        };
        // SUBTOTAL is the one function that reads which rows are hidden.
        let hidden = |s: &Session| -> BTreeMap<String, _> {
            let rows = |id: &String| hidden_rows(s.files.parts.get(&format!("sheets/{id}.json")));
            s.order().iter().map(|id| (id.clone(), rows(id))).collect()
        };
        let rows = hidden(self) != hidden(after);
        let totals = |formula: &str| rows && calls(formula, &["SUBTOTAL"]);
        let all = !same(self, after) || after.names().iter().any(|name| totals(&name.refers));
        let mut out = Vec::new();
        for (sheet, id) in (0..).zip(after.order()) {
            let cells = match all {
                true => after.cells(id).keys().copied().collect(),
                false => {
                    let (was, now) = (self.cells(id), after.cells(id));
                    let content = |cells: &Cells, pos: &CellPos| {
                        cells.get(pos).map_or(Content::Blank, |line| line.content.clone())
                    };
                    let mut cells = different(was, now);
                    cells.retain(|pos| content(was, pos) != content(now, pos));
                    let formulas = now.iter().filter(|(_, line)| match &line.content {
                        Content::Formula(formula) => totals(formula),
                        _ => false,
                    });
                    cells.extend(formulas.map(|(pos, _)| *pos));
                    cells
                }
            };
            out.extend(cells.into_iter().map(|cell| CellRef { sheet, cell }));
        }
        out
    }

    fn impact_now(&self, after: &Session) -> Impact {
        let of = after.watched().len();
        // Only what people look at together is read from the data files, not every mix of changes.
        let waits = |s: &Session, id: &str| s.blocks().iter().any(|b| b.id == id && b.waits());
        let unread = after.blocks().iter().any(|b| b.waits() && !waits(self, &b.id));
        let problem = after.calc_problem().or(self.calc_problem()).map(str::to_string);
        let problem = problem.or_else(|| {
            unread.then(|| "a data file has not been read for just these changes".to_string())
        });
        if problem.is_some() {
            return Impact { of, problem, ..Impact::default() };
        }
        let restless = (self.restless(), after.restless());
        let reached = match restless.0.is_empty() || restless.1.is_empty() {
            true => BTreeSet::new(),
            false => after.reached(self.changed(after)),
        };
        // A random number or the time is another one now, which the change has to do with only where
        // the cell reads something that it changes.
        let by_itself = |sheet: &str, was: CellPos, now: CellPos| {
            let at = |s: &Session, cell| Some(CellRef { sheet: s.index(sheet)?, cell });
            at(self, was).is_some_and(|at| restless.0.contains(&at))
                && at(after, now)
                    .is_some_and(|at| restless.1.contains(&at) && !reached.contains(&at))
        };
        let watched = after.moved_since(&self.watched_cells(), by_itself);
        let mut out = Impact { watched, of, ..Impact::default() };
        let mut results = Vec::new();
        for (sheet, id) in (0..).zip(after.order()) {
            // A cell is followed by its row and column, wherever they are.
            let (then, now) = (self.wire.axes(id), after.wire.axes(id));
            let ids = |axes: &Axes| (axes.rows.ids().clone(), axes.cols.ids().clone());
            let still = ids(&then) == ids(&now);
            let was = |pos| if still { Some(pos) } else { then.pos(&now.key(pos)) };
            let is = |pos| if still { Some(pos) } else { now.pos(&then.key(pos)) };
            // Every cell with something in it before or after, also when a formula elsewhere fills it.
            let mut cells: Vec<CellPos> = self.filled(id).filter_map(is).collect();
            cells.extend(after.filled(id));
            cells.sort_unstable();
            cells.dedup();
            for pos in cells {
                let was = was(pos);
                let value = after.value(id, pos);
                let before = was.map_or(CellValue::Blank, |was| self.value(id, was));
                let line = after.cells(id).get(&pos);
                let line_before = was.and_then(|was| self.cells(id).get(&was));
                let address = || after.address(id, CellRange::cell(pos));
                if was.is_some_and(|was| by_itself(id, was, pos)) {
                    continue;
                }
                if line.is_some_and(|line| line.fails(&value))
                    && !line_before.is_some_and(|line| line.fails(&before))
                {
                    out.checks.add(address);
                }
                if value == before {
                    continue;
                }
                if matches!(value, CellValue::Error { .. })
                    && !matches!(before, CellValue::Error { .. })
                {
                    out.errors.add(address);
                }
                if of > 0 {
                    continue;
                }
                let role = line.or(line_before).and_then(|line| line.role);
                let is_formula = |line: Option<&CellLine>| {
                    line.is_some_and(|line| matches!(line.content, Content::Formula(_)))
                };
                if role == Some(Role::Output) {
                    if out.outputs.len() < NAMED {
                        out.outputs.push(self.turned(after, id, was, pos));
                    }
                } else if before != CellValue::Blank
                    && (is_formula(line) || is_formula(line_before))
                {
                    // A formula in a cell that was empty is new, and changes no result there was.
                    results.push((CellRef { sheet, cell: pos }, was));
                }
            }
        }
        if out.outputs.is_empty() && !results.is_empty() {
            out.results_count = results.len();
            let order = after.order();
            // The totals count most, then what no other formula reads.
            let total = |(at, was): &(CellRef, Option<CellPos>)| {
                let sheet = &order[at.sheet as usize];
                after.cells(sheet).get(&at.cell).is_some_and(is_total)
                    || was.and_then(|was| self.cells(sheet).get(&was)).is_some_and(is_total)
            };
            let (mut first, rest): (Vec<_>, Vec<_>) = results.into_iter().partition(total);
            if first.is_empty() {
                let graph = Graph::build(&after.calc_book());
                let is_read = |at: &CellRef| {
                    graph.is_read(RangeRef { sheet: at.sheet, range: CellRange::cell(at.cell) })
                };
                let (ends, others): (Vec<_>, Vec<_>) =
                    rest.into_iter().partition(|(at, _)| !is_read(at));
                first = if ends.is_empty() { others } else { ends };
            }
            let first = first.iter().take(NAMED);
            out.results = first
                .map(|(at, was)| self.turned(after, &order[at.sheet as usize], *was, at.cell))
                .collect();
        }
        out
    }

    /// What a cell shows before and after a change.
    fn turned(&self, after: &Session, sheet: &str, was: Option<CellPos>, now: CellPos) -> Moved {
        Moved {
            name: after.address(sheet, CellRange::cell(now)),
            before: was.map_or(CellValue::Blank, |was| self.value(sheet, was)),
            after: after.value(sheet, now),
            shown_before: was.map(|was| self.shown(sheet, was).text).unwrap_or_default(),
            shown_after: after.shown(sheet, now).text,
        }
    }

    /// Runs a change as [`edit`](Self::edit) does, and keeps it as a suggestion instead of making it.
    /// It runs on the workbook with the author's own open suggestions on it. Where it changes what
    /// one of those asked for, that part moves to the new one.
    pub fn propose<R>(
        &mut self,
        txn: &mut TransactionMut,
        version: &str,
        (why, stamp): (&Why, &Stamp),
        touches: impl FnOnce(&Self) -> Result<Vec<Place>, Refused>,
        change: impl FnOnce(&mut Draft) -> Result<R, Refused>,
    ) -> Result<(R, Suggested), Refused> {
        self.sync_in(txn);
        let reason = needs_reason(why)?;
        // What Claude names can be something it only suggested so far. Whether anybody changed it since
        // is for the workbook itself to say.
        let open = self.suggestions();
        let own = own(&open, &stamp.author);
        let (base, taken) = self.with_content(&open, &own)?;
        let of_author = open.iter().filter(|open| same_author(&open.author, &stamp.author));
        let held = of_author.flat_map(|open| open.changes.iter().map(move |fit| (&open.id, fit)));
        let held = held.map(|(id, fit)| {
            let out = taken.skipped.iter().any(|(of, key, _)| of == id && *key == fit.key);
            (fit.change.touched(), out || fit.stale.is_some())
        });
        let held: Vec<_> = held.collect();
        self.check_for(version, &touches(&base)?, Some(&stamp.author), &held)?;
        let mut next = base.shadow()?;
        let mut draft = Draft::new(&base);
        let out = change(&mut draft)?;
        draft.check_size()?;
        base.keep_results(&draft)?;
        let changes = draft.changes();
        next.take(&changes, true);

        let own = own.into_iter();
        let mut own: BTreeMap<String, Suggestion> =
            own.filter_map(|pick| Some((pick.id.clone(), self.suggestion(&pick.id)?))).collect();
        let came: Vec<_> = own.values().map(|s| come_along(self, &s.changes)).collect();
        let mut also = Also::default();
        let changes = self.compare(&base, &next, &mut own, &mut also)?;
        for (suggestion, came) in own.values_mut().zip(&came) {
            drop_unused(self, suggestion, came);
        }
        let mut places: Vec<String> = {
            let here = BTreeMap::new();
            let fits = Since::new(self, &BTreeSet::new(), &here);
            let along = come_along(self, &changes);
            let listed = changes.iter().filter(|item| !is_style(item, &along));
            listed.map(|item| fits.fit(self, 0, item).change.place(self)).collect()
        };
        // What moved on to the new suggestion since is not there any more.
        also.held
            .retain(|(id, change)| own[id].changes.iter().any(|item| item.known() == Some(change)));
        for (_, change) in &also.held {
            let place = match change {
                Proposed::Sheet { name, .. } => format!("the sheet {name}"),
                change => Change::Other(change.clone()).place(self),
            };
            if !places.contains(&place) {
                places.push(place);
            }
        }
        let also: BTreeSet<String> = also.held.into_iter().map(|(id, _)| id).collect();
        let functions: BTreeSet<String> = next
            .names()
            .iter()
            .filter(|name| is_function(&name.refers))
            .map(|name| name.name.to_lowercase())
            .collect();
        let used = |changes: &[Item<Proposed>]| -> Vec<String> {
            let uses = Uses::of(changes);
            let mut out = Vec::new();
            for name in words(&next) {
                let lower = name.to_lowercase();
                if uses.named.contains(&Need::Call(lower.clone())) && functions.contains(&lower) {
                    out.push(format!("{name}()"));
                }
                if uses.named.contains(&Need::Word(lower)) {
                    out.push(name);
                }
            }
            out.sort();
            out.dedup();
            out
        };
        for (_, suggestion) in own.iter_mut().filter(|(id, _)| also.contains(*id)) {
            let mut names = used(&suggestion.changes);
            names.retain(|name| !suggestion.names.contains(name));
            suggestion.names.extend(names);
        }
        let taken = |id: &str| self.files.parts.contains_key(&file(id));
        let id = (!changes.is_empty()).then(|| stamp.id('s', taken));
        let mut draft = Draft::new(self);
        for (id, suggestion) in &own {
            let json = part_json(suggestion)?;
            draft.parts.insert(file(id), (!suggestion.changes.is_empty()).then_some(json));
        }
        if let Some(id) = &id {
            let suggestion = Suggestion {
                version: V1,
                author: stamp.author.clone(),
                created_at: stamp.now.clone(),
                reason,
                batch: why.batch.clone(),
                frame: frame(self, &next, &known(&changes)),
                names: used(&changes),
                moves: self.moves(),
                changes,
                other: json_none(),
            };
            draft.parts.insert(file(id), Some(part_json(&suggestion)?));
        }
        let changes = draft.changes();
        wire::write(txn, &changes);
        self.take(&changes, true);

        let open = self.suggestions();
        let mut ids = also.clone();
        ids.extend(id.clone());
        let impact = self.impact_of(&open, ids, why.batch.as_deref())?;
        Ok((out, Suggested { id, also: also.into_iter().collect(), places, impact }))
    }

    /// What suggestions do to the numbers, with the others of their batch.
    fn impact_of(
        &self,
        open: &[Open],
        ids: BTreeSet<String>,
        batch: Option<&str>,
    ) -> Result<Impact, Refused> {
        Ok(self.impact(&self.with_open(open, &self.picks_of(open, ids, batch))?))
    }

    /// Suggestions with the others of their batch, and those that they cannot go without.
    fn picks_of(&self, open: &[Open], mut ids: BTreeSet<String>, batch: Option<&str>) -> Vec<Pick> {
        if !ids.is_empty() && batch.is_some() {
            ids.extend(open.iter().filter(|o| o.batch.as_deref() == batch).map(|o| o.id.clone()));
        }
        with_needed(self, open, ids)
    }

    /// What a change that Claude suggested does to the numbers now.
    /// `also` are the earlier suggestions that it went on in.
    pub(crate) fn impact_now_of(
        &self,
        id: Option<&str>,
        also: BTreeSet<String>,
    ) -> Result<Impact, Refused> {
        let open = self.suggestions();
        let new = open.iter().find(|open| Some(&*open.id) == id);
        let batch = new.and_then(|open| open.batch.clone());
        let ids = also.into_iter().chain(id.map(str::to_string)).collect();
        self.impact_of(&open, ids, batch.as_deref())
    }

    /// What `next` changes, as changes to this workbook. What it changes in the open suggestions
    /// `own`, which `base` has on it, is taken out of them.
    fn compare(
        &self,
        base: &Session,
        next: &Session,
        own: &mut BTreeMap<String, Suggestion>,
        also: &mut Also,
    ) -> Result<Vec<Item<Proposed>>, Refused> {
        let cannot = |what: &str| {
            Refused(format!(
                "Nothing was changed: {what} cannot be a suggestion, and this workbook takes \
                 suggestions now. Ask the person to do it, or to let you change the workbook directly."
            ))
        };
        let waiting = waiting(self);
        let mut out = Vec::new();
        if base.order().iter().any(|id| !next.order().contains(id)) {
            return Err(cannot("removing a sheet"));
        }
        // One that no list names stands after the new ones.
        if !next.order().iter().filter(|id| base.order().contains(id)).eq(base.order()) {
            return Err(cannot("moving a sheet"));
        }
        for id in next.order() {
            // How the workbook lists a sheet, such as hidden.
            let entry = |s: &Session| {
                let list = s.files.book.get("sheets").and_then(Value::as_array)?;
                list.iter().find(|e| e.get("id").and_then(Value::as_str) == Some(id)).cloned()
            };
            let plain = || (!base.files.sheets.contains_key(id)).then(|| json!({ "id": id }));
            if entry(next) != entry(base).or_else(plain) {
                return Err(cannot("hiding or showing a sheet"));
            }
            let after = &next.files.sheets[id];
            let was = base.files.sheets.get(id);
            if was == Some(after) {
                continue;
            }
            let live = self.files.sheets.get(id);
            if live.is_some() && was.is_some_and(|was| was.name != after.name) {
                return Err(cannot("renaming a sheet"));
            }
            let Some(live) = live else {
                let (name, after) = (after.name.clone(), write_lines(&after.cells));
                let new = Proposed::Sheet { sheet: id.clone(), name, after };
                let mut new = Some(new);
                for (key, suggestion) in own.iter_mut() {
                    let Some(sheet) = new.take() else { break };
                    let written = sheet.clone();
                    new = self.write_on(next, suggestion, id, sheet);
                    if new.is_none() {
                        also.held.push((key.clone(), written));
                    }
                }
                out.extend(new);
                continue;
            };
            let axes = |s: &Session| {
                let Axes { rows, cols } = s.wire.axes(id);
                (rows.ids().clone(), cols.ids().clone())
            };
            if axes(base) != axes(next) {
                return Err(Refused(
                    "Nothing was changed: this needs new rows or columns, which a suggestion of cells \
                     cannot bring. Suggest those on their own with edit_rows, or use cells that are free."
                        .into(),
                ));
            }
            // What a pivot shows changes by itself with what it reads.
            let now = next.own_cells(id);
            let touched = different(&base.own_cells(id), &now);
            let gone: BTreeSet<CellPos> = touched.iter().copied().collect();
            for suggestion in own.values_mut() {
                let since = Since::new(self, &waiting, &suggestion.frame);
                let changes = suggestion.changes.iter().flat_map(|item| match item.known() {
                    Some(Proposed::Cells { sheet, .. }) if sheet == id => since.leave(item, &gone),
                    _ => vec![item.clone()],
                });
                let changes = changes.collect();
                suggestion.changes = changes;
            }
            let then = self.own_cells(id);
            let new: Vec<CellPos> =
                touched.into_iter().filter(|pos| then.get(pos) != now.get(pos)).collect();
            if let Some((pos, _)) = live.broken().iter().find(|(pos, _)| new.contains(pos)) {
                let at = self.address(id, CellRange::cell(*pos));
                return Err(Refused(format!(
                    "Nothing was changed: the line of {at} in the sheet's file cannot be read, so it \
                     cannot be suggested over. Mend the line first."
                )));
            }
            out.extend(cell_changes(id, live, after, &new));
        }
        self.compare_rest(base, next, own, &mut out);
        let mut out: Vec<Item<Proposed>> = out.into_iter().map(Item::Known).collect();
        self.compare_styles(base, next, own, &mut out, also);
        Ok(out)
    }

    /// The part of [`compare`](Self::compare) that is not cells.
    fn compare_rest(
        &self,
        base: &Session,
        next: &Session,
        own: &mut BTreeMap<String, Suggestion>,
        out: &mut Vec<Proposed>,
    ) {
        let waiting = waiting(self);
        let typed = |s: &Session| -> Vec<DefinedName> {
            names(&s.files.book).into_iter().filter_map(|(_, name)| name).collect()
        };
        let (live, was, now) = (typed(self), typed(base), typed(next));
        let mut seen: Vec<&DefinedName> = Vec::new();
        for name in was.iter().chain(&now) {
            if seen.iter().any(|other| same_name(other, name)) {
                continue;
            }
            seen.push(name);
            let find = |list: &[DefinedName]| list.iter().find(|n| same_name(n, name)).cloned();
            let (before, after) = (find(&live), find(&now));
            if find(&was) == after {
                continue;
            }
            take_out(own, &|c| match c {
                Proposed::Name { before, after, .. } => {
                    before.as_ref().or(after.as_ref()).is_some_and(|n| same_name(n, name))
                }
                _ => false,
            });
            if before != after {
                out.push(Proposed::Name { name: name.name.clone(), before, after });
            }
        }
        let fields: BTreeSet<&String> =
            base.files.book.keys().chain(next.files.book.keys()).collect();
        let watched = |s: &Session| -> Vec<String> {
            let list = s.files.book.get("watched").and_then(Value::as_array).into_iter().flatten();
            list.filter_map(|output| Some(output.as_str()?.to_string())).collect()
        };
        let (live, was, now) = (watched(self), watched(base), watched(next));
        let all: BTreeSet<&String> = was.iter().chain(&now).collect();
        let mut listed = true;
        for output in all {
            let (before, after) = (live.contains(output), now.contains(output));
            if was.contains(output) == after {
                continue;
            }
            listed = false;
            for suggestion in own.values_mut() {
                // As it reads now, wherever its rows and columns went.
                let since = Since::new(self, &waiting, &suggestion.frame);
                suggestion.changes.retain(|item| match item.known() {
                    Some(Proposed::Watched { output: other, .. }) => {
                        since.follow("", other, &mut false) != *output
                    }
                    _ => true,
                });
            }
            if before != after {
                out.push(Proposed::Watched { output: output.clone(), before, after });
            }
        }
        // Another order alone is a change to the list.
        let whole = |field: &str| match field {
            // That cells went elsewhere is for each edit to say.
            "names" | "sheets" | "moves" => false,
            "watched" => listed,
            _ => true,
        };
        for field in fields.into_iter().filter(|field| whole(field)) {
            let get = |s: &Session| s.files.book.get(field).cloned();
            let (before, after) = (get(self), get(next));
            if get(base) == after {
                continue;
            }
            take_out(own, &|c| matches!(c, Proposed::Workbook { field: f, .. } if f == field));
            if before != after {
                out.push(Proposed::Workbook { field: field.clone(), before, after });
            }
        }
        let files: BTreeSet<&String> =
            base.files.parts.keys().chain(next.files.parts.keys()).collect();
        // Comments go with their cells once those do.
        let others = |path: &&String| {
            !path.starts_with(FOLDER) && !path.starts_with("comments/") && *path != "styles.json"
        };
        for path in files.into_iter().filter(others) {
            let get = |s: &Session| s.files.parts.get(path).cloned();
            let (before, after) = (get(self), get(next));
            if get(base) == after {
                continue;
            }
            take_out(own, &|c| matches!(c, Proposed::File { file, .. } if file == path));
            if before != after {
                out.push(Proposed::File { file: path.clone(), before, after });
            }
        }
    }

    /// The part of [`compare`](Self::compare) that is number formats and styles. One that is new goes
    /// into every suggestion whose cells use it: either may be taken without the other.
    fn compare_styles(
        &self,
        base: &Session,
        next: &Session,
        own: &mut BTreeMap<String, Suggestion>,
        out: &mut Vec<Item<Proposed>>,
        also: &mut Also,
    ) {
        for list in ["formats", "styles"] {
            let get = |s: &Session| {
                let styles = s.files.parts.get("styles.json").and_then(|styles| styles.get(list));
                styles.and_then(Value::as_object).cloned().unwrap_or_default()
            };
            let (live, was, now) = (get(self), get(base), get(next));
            let all: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
            for name in all {
                let (before, after) = (live.get(name).cloned(), now.get(name).cloned());
                let changed = was.get(name) != after.as_ref();
                let is_it = |item: &Item<Proposed>| matches!(item.known(), Some(Proposed::Style { list: l, name: n, .. }) if l == list && n == name);
                let same = before == after;
                let new = Proposed::Style {
                    list: list.into(),
                    name: name.clone(),
                    before,
                    after: after.clone(),
                };
                let is_new = matches!(&new, Proposed::Style { before: None, after: Some(_), .. })
                    && !built_in(self, list, name);
                if !is_new {
                    if changed {
                        own.values_mut().for_each(|s| s.changes.retain(|item| !is_it(item)));
                        if !same {
                            out.push(Item::Known(new));
                        }
                    }
                    continue;
                }
                let mut held = false;
                let all = own.iter_mut().map(|(id, s)| (Some(id), &mut s.changes));
                for (id, changes) in all.chain([(None, &mut *out)]) {
                    if let Some(item) = changes.iter_mut().find(|item| is_it(item)) {
                        *item = Item::Known(new.clone());
                        if let Some(id) = id.filter(|_| changed) {
                            also.held.push((id.clone(), new.clone()));
                        }
                    } else if Uses::of(changes).style(list, name) {
                        changes.push(Item::Known(new.clone()));
                    } else {
                        continue;
                    }
                    held = true;
                }
                if !held {
                    out.push(Item::Known(new));
                }
            }
        }
    }

    /// Writes on in a sheet that a suggestion adds. Gives the change back when it is not the one, or
    /// when rows have moved since: then the sheet goes to the new suggestion, whose addresses are
    /// those of now.
    fn write_on(
        &self,
        next: &Session,
        suggestion: &mut Suggestion,
        id: &str,
        new: Proposed,
    ) -> Option<Proposed> {
        let is_it = |item: &Item<Proposed>| matches!(item.known(), Some(Proposed::Sheet { sheet, .. }) if sheet == id);
        let Some(at) = suggestion.changes.iter().position(is_it) else { return Some(new) };
        let is_now = Since::new(self, &waiting(self), &suggestion.frame).is_now();
        if !is_now || suggestion.moves != self.moves() {
            suggestion.changes.remove(at);
            return Some(new);
        }
        for (id, sheet) in frame(self, next, std::slice::from_ref(&new)) {
            suggestion.frame.entry(id).or_insert(sheet);
        }
        suggestion.changes[at] = Item::Known(new);
        None
    }

    /// Takes suggestions, or leaves them, in one step. A change that no longer fits is skipped when it
    /// is to be taken, and stays; leaving always works.
    pub fn settle(
        &mut self,
        txn: &mut TransactionMut,
        picks: &[Pick],
        take: bool,
    ) -> Result<Settled, Refused> {
        self.sync_in(txn);
        let open = self.suggestions();
        for pick in picks {
            if !open.iter().any(|o| o.id == pick.id) {
                return Err(Refused(format!(
                    "There is no open suggestion `{}`; it may have been settled already.",
                    pick.id
                )));
            }
        }
        let errors = crate::build::errors(self);
        let watched = self.watched_cells();
        let first = self.recorded.as_ref().map(Vec::len);
        let (out, mut written) = self.change(txn, |draft| {
            let done = take_picks(draft, &open, picks, take)?;
            strike(draft, &open, &done.done)?;
            Ok(done)
        })?;
        let Taken { mut done, mut skipped, later } = out;
        // Each of these moves what the next one is about, so they go in one by one.
        // Each is found by its number among those left, since the list gets shorter with each one.
        let mut later: VecDeque<(usize, Done)> =
            later.into_iter().map(|one| (nth(&open, &one), one)).collect();
        while let Some((nth, mut one)) = later.pop_front() {
            let made = self.arrangement(&one.id, nth).and_then(|(at, sheet, edit)| {
                one.at = at;
                let open = self.suggestions();
                let change = self.change(txn, |draft| {
                    arrange::apply(draft, &sheet, &edit)?;
                    strike(draft, &open, std::slice::from_ref(&one))
                });
                change.map_err(|Refused(why)| why)
            });
            match made {
                Ok(((), changes)) => {
                    written.extend(changes);
                    let after = later.iter_mut().filter(|(n, next)| next.id == one.id && *n > nth);
                    after.for_each(|(n, _)| *n -= 1);
                    done.push(one);
                }
                Err(why) => skipped.push((one.id, one.key, why)),
            }
        }
        if let (Some(first), Some(all)) = (first, &mut self.recorded) {
            let own = all.split_off(first);
            all.extend(as_one(own));
        }
        self.wrote = as_one(written).len();
        let moved = self.moved(&watched);
        self.last_edit = Compared { version: self.version(), watched, errors };
        let done = done.into_iter().map(|d| (d.id, d.key)).collect();
        Ok(Settled { done, skipped, moved })
    }
}

/// Takes settled changes out of their suggestions, and a suggestion with none left out of the workbook.
fn strike(draft: &mut Draft, open: &[Open], done: &[Done]) -> Result<(), Refused> {
    let session = draft.session();
    let waiting = waiting(session);
    for open in open {
        let own = done.iter().filter(|done| done.id == open.id);
        let settled: BTreeMap<usize, &Change> = own.map(|done| (done.at, &done.change)).collect();
        if settled.is_empty() {
            continue;
        }
        let Some(mut suggestion) = session.suggestion(&open.id) else { continue };
        let came = come_along(session, &suggestion.changes);
        let since = Since::new(session, &waiting, &suggestion.frame);
        let changes = suggestion.changes.iter().enumerate();
        let changes = changes.flat_map(|(at, item)| match settled.get(&at) {
            None => vec![item.clone()],
            Some(Change::Cells { ranges, .. }) if !ranges.is_empty() => {
                let cells = ranges.iter().copied().flat_map(CellRange::cells);
                since.leave(item, &cells.collect())
            }
            Some(_) => Vec::new(),
        });
        let changes = changes.collect();
        suggestion.changes = changes;
        drop_unused(session, &mut suggestion, &came);
        let json = part_json(&suggestion)?;
        let stays = !suggestion.changes.is_empty();
        draft.parts.insert(file(&open.id), stays.then_some(json));
    }
    Ok(())
}

/// The line that a person reads with a suggestion.
fn needs_reason(why: &Why) -> Result<String, Refused> {
    match why.reason.trim() {
        "" => Err(Refused(
            "This change arrives as a suggestion, which needs a `reason`: one plain line shown with it."
                .into(),
        )),
        reason => Ok(reason.to_string()),
    }
}

/// One change for each entry of the document, from what was there first to what is there last, so that
/// steps made one after another can be taken back as one.
fn as_one(changes: Vec<wire::Change>) -> Vec<wire::Change> {
    let mut places: HashMap<(String, String), usize> = HashMap::new();
    let mut out: Vec<wire::Change> = Vec::new();
    for change in changes {
        let key = (change.map.clone(), change.key.clone());
        match places.get(&key) {
            Some(at) => out[*at].after = change.after,
            None => {
                places.insert(key, out.len());
                out.push(change);
            }
        }
    }
    out.retain(|change| change.before != change.after);
    out
}

fn known(changes: &[Item<Proposed>]) -> Vec<Proposed> {
    changes.iter().filter_map(Item::known).cloned().collect()
}

/// Takes changes out of suggestions.
fn take_out(own: &mut BTreeMap<String, Suggestion>, same: &dyn Fn(&Proposed) -> bool) {
    for suggestion in own.values_mut() {
        suggestion.changes.retain(|item| !item.known().is_some_and(same));
    }
}

pub(crate) fn same_author(a: &Author, b: &Author) -> bool {
    a == b || a.is_claude() && b.is_claude()
}

/// Suggestions, together with those of the same author that add what they need.
pub(crate) fn with_needed(
    session: &Session,
    open: &[Open],
    mut ids: BTreeSet<String>,
) -> Vec<Pick> {
    let there = there(session);
    loop {
        let (inside, others): (Vec<&Open>, Vec<&Open>) =
            open.iter().partition(|open| ids.contains(&open.id));
        let brings = |open: &&Open| -> Vec<Need> {
            open.changes.iter().flat_map(|fit| fit.change.brings()).collect()
        };
        let has: BTreeSet<Need> = inside.iter().flat_map(brings).collect();
        let needs = inside.iter().flat_map(|open| {
            let needs = open.changes.iter().flat_map(|fit| fit.change.needs().named);
            needs.map(|need| (&open.author, need))
        });
        let needs: Vec<_> =
            needs.filter(|(_, need)| !has.contains(need) && !there.contains(need)).collect();
        let more = others.iter().filter(|other| {
            let brings = brings(other);
            needs
                .iter()
                .any(|(author, need)| same_author(author, &other.author) && brings.contains(need))
        });
        let more: Vec<String> = more.map(|open| open.id.clone()).collect();
        if more.is_empty() {
            return ids.into_iter().map(Pick::all).collect();
        }
        ids.extend(more);
    }
}

/// Where a change went on with what an open suggestion adds.
#[derive(Default)]
struct Also {
    /// The suggestions by id, with what each holds of it now.
    held: Vec<(String, Proposed)>,
}

/// The open suggestions of an author, whole.
fn own(open: &[Open], author: &Author) -> Vec<Pick> {
    let own = open.iter().filter(|open| same_author(&open.author, author));
    own.map(|open| Pick::all(open.id.clone())).collect()
}

/// A change that was settled, whole or for some of its cells.
struct Done {
    id: String,
    key: String,
    /// Its place in the suggestion's list.
    at: usize,
    /// What was settled of it.
    change: Change,
}

/// Which one a settled change is among those of its suggestion that put in, take out or move something.
fn nth(open: &[Open], one: &Done) -> usize {
    let open = open.iter().find(|open| open.id == one.id);
    let before = open.into_iter().flat_map(|open| &open.changes).filter(|fit| fit.at < one.at);
    before.filter(|fit| fit.change.arranges()).count()
}

/// Changes that were left, by suggestion and key, each with the reason.
pub(crate) type Skipped = Vec<(String, String, String)>;

#[derive(Default)]
struct Taken {
    done: Vec<Done>,
    skipped: Skipped,
    /// What puts in, takes out or moves rows, columns or sheets. It is made after the others, one by one.
    later: Vec<Done>,
}

/// A change that is wanted, or the part of it that is.
struct Wanted<'a> {
    open: &'a Open,
    fit: &'a Fit,
    change: Change,
}

/// Makes the picked changes in a draft when `take` is set, and says which are settled.
fn take_picks(
    draft: &mut Draft,
    open: &[Open],
    picks: &[Pick],
    take: bool,
) -> Result<Taken, Refused> {
    let mut wanted: Vec<Wanted> = Vec::new();
    for open in open {
        let parts = || picks.iter().filter(|pick| pick.id == open.id).map(|pick| &pick.part);
        let ranges: Vec<&Target> = parts()
            .filter_map(|part| match part {
                Part::Range(target) => Some(target),
                _ => None,
            })
            .collect();
        for fit in &open.changes {
            let whole = parts().any(|part| match part {
                Part::All => true,
                Part::Key(key) => *key == fit.key,
                Part::Range(_) => false,
            });
            let change =
                if whole { Some(fit.change.clone()) } else { inside(&fit.change, &ranges) };
            wanted.extend(change.map(|change| Wanted { open, fit, change }));
        }
    }
    wanted.sort_by_key(|wanted| wanted.change.rank());
    let mut out = Taken::default();
    let done = |Wanted { open, fit, change }: Wanted| Done {
        id: open.id.clone(),
        key: fit.key.clone(),
        at: fit.at,
        change,
    };
    if take {
        let (later, now): (Vec<_>, Vec<_>) =
            wanted.into_iter().partition(|wanted| wanted.change.arranges());
        wanted = now;
        let session = draft.session();
        let there = there(session);
        let styles;
        (wanted, styles) = fitting(session, open, wanted, &mut out.skipped);
        for change in &styles {
            make_other(change, draft)?;
        }
        // They come after the others, and use only what is there then.
        let coming: BTreeSet<Need> = wanted.iter().flat_map(|one| one.change.brings()).collect();
        let mut skip = |one: &Wanted, why| {
            out.skipped.push((one.open.id.clone(), one.fit.key.clone(), why));
        };
        let later = later.into_iter().map(|one| {
            let uses = one.change.needs();
            (one, uses)
        });
        let later = needed(open, &there, &coming, later.collect(), &mut skip);
        out.later = later.into_iter().map(|(one, _)| done(one)).collect();
        let mut cells: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for Wanted { change, .. } in &wanted {
            change.make(draft)?;
            if let Change::Cells { sheet, ranges, after, .. } = change {
                let after = after.cutter();
                let lines = ranges.iter().map(|range| (*range, after.cut(*range)));
                cells.entry(sheet).or_default().extend(lines);
            }
        }
        for (sheet, lines) in cells {
            let sheet = draft.sheet(sheet).ok_or_else(|| Refused("The sheet is gone.".into()))?;
            sheet.paste(&lines);
        }
    }
    out.done.extend(wanted.into_iter().map(done));
    Ok(out)
}

/// Those of the wanted changes that can be taken together, and the new number formats and styles that
/// come with them. The others go to `skipped`, with why.
fn fitting<'a>(
    session: &Session,
    open: &[Open],
    wanted: Vec<Wanted<'a>>,
    skipped: &mut Vec<(String, String, String)>,
) -> (Vec<Wanted<'a>>, Vec<Proposed>) {
    let mut skip = |wanted: &Wanted, why: String| {
        skipped.push((wanted.open.id.clone(), wanted.fit.key.clone(), why));
    };
    let mut live = Live::new(session);
    let known_styles = session.styles();
    let mut fits: Vec<(Wanted, Uses)> = Vec::new();
    for one in wanted {
        // A change that is stale as a whole can still fit in the part that is wanted. One whose place
        // is lost cannot.
        let lost = one.fit.stale.clone().filter(|_| one.fit.lost);
        if let Some(why) = lost.or_else(|| one.change.stale(&mut live)) {
            skip(&one, why);
            continue;
        }
        let uses = one.change.needs();
        let before = one.change.used_before();
        let gone = uses.styles.iter().find(|(list, name)| {
            let there = match *list {
                "formats" => session.has_format(name),
                _ => known_styles.contains_key(name),
            };
            !there && !before.style(list, name) && one.open.along(list, name).is_none()
        });
        if let Some((list, name)) = gone {
            let what = style_place(list, name);
            skip(&one, format!("It uses {what}, which is not there"));
            continue;
        }
        let other = uses.styles.iter().find(|(list, name)| {
            let there = style(session, list, name);
            there.is_some() && one.open.along(list, name).is_some_and(|new| there != Some(new))
        });
        if let Some((list, name)) = other {
            let what = capital(&style_place(list, name));
            skip(&one, format!("{what} means something else now"));
            continue;
        }
        fits.push((one, uses));
    }
    // One that is left out can take others with it: what it adds is not there for them. Only what is
    // left then can be in the way of another.
    let there = there(session);
    loop {
        loop {
            let before = fits.len();
            fits = needed(open, &there, &BTreeSet::new(), fits, &mut skip);
            if fits.len() == before {
                break;
            }
        }
        let before = fits.len();
        let clashes: Vec<Option<String>> = {
            let beside = fits.iter().map(|(one, _)| &one.change);
            fits.iter().map(|(one, _)| clash(session, &one.change, beside.clone())).collect()
        };
        let mut clashes = clashes.into_iter();
        fits.retain(|(one, _)| match clashes.next().flatten() {
            Some(why) => {
                skip(one, why);
                false
            }
            None => true,
        });
        let mut taken = InUse::default();
        fits.retain(|(one, uses)| {
            let free = taken.add(one, uses);
            if !free {
                let place = one.change.place(session);
                skip(one, format!("Another suggestion taken with it changes {place} as well"));
            }
            free
        });
        if fits.len() == before {
            break;
        }
    }
    let mut styles: BTreeMap<(&str, &str), &Value> = BTreeMap::new();
    for (one, uses) in &fits {
        for (list, name) in &uses.styles {
            if let Some(new) = one.open.along(list, name)
                && style(session, list, name).is_none()
            {
                styles.insert((list, name), new);
            }
        }
    }
    let styles = styles.into_iter().map(|((list, name), new)| Proposed::Style {
        list: list.into(),
        name: name.into(),
        before: None,
        after: Some(new.clone()),
    });
    let styles = styles.collect();
    (fits.into_iter().map(|(one, _)| one).collect(), styles)
}

/// Leaves out the changes that stand on something that is neither there nor comes with them. `beside` is
/// what comes in another way.
fn needed<'a>(
    open: &[Open],
    there: &BTreeSet<Need>,
    beside: &BTreeSet<Need>,
    fits: Vec<(Wanted<'a>, Uses)>,
    skip: &mut impl FnMut(&Wanted, String),
) -> Vec<(Wanted<'a>, Uses)> {
    let mut coming: BTreeSet<Need> = fits.iter().flat_map(|(one, _)| one.change.brings()).collect();
    coming.extend(beside.iter().cloned());
    let offered = |open: &Open, need: &Need| {
        open.changes.iter().any(|fit| fit.change.brings().contains(need))
    };
    let missing = |one: &Wanted, uses: &Uses| -> Option<String> {
        let before = one.change.used_before();
        uses.named.iter().filter(|need| !coming.contains(need)).find_map(|need| {
            let here = there.contains(need);
            // The one of its own suggestion is meant, even when the workbook has another.
            if offered(one.open, need) || !here && open.iter().any(|open| offered(open, need)) {
                return Some(format!(
                    "It uses {}, which is only suggested so far",
                    proper(open, need)
                ));
            }
            // A word is a name only when it was one.
            let was = match need {
                Need::Word(word) => one.open.names.iter().any(|name| name.to_lowercase() == *word),
                Need::Call(word) => one
                    .open
                    .names
                    .iter()
                    .filter_map(|name| name.strip_suffix("()"))
                    .any(|name| name.to_lowercase() == *word),
                _ => true,
            };
            (was && !here && !before.named.contains(need))
                .then(|| format!("It uses {}, which is not there", proper(open, need)))
        })
    };
    let mut left = Vec::new();
    for (one, uses) in fits {
        match missing(&one, &uses) {
            Some(why) => skip(&one, why),
            None => left.push((one, uses)),
        }
    }
    left
}

/// What the changes that are taken together change, so that none changes it once more.
#[derive(Default)]
struct InUse {
    others: BTreeSet<String>,
    /// The names that names get, and those that tables get, in lower case.
    names: BTreeSet<String>,
    tables: BTreeSet<String>,
    cells: BTreeMap<String, BTreeSet<CellPos>>,
    /// What each number format and style is to be.
    styles: BTreeMap<(String, String), Option<Value>>,
}

impl InUse {
    /// Adds what a change changes, or says that something of it is taken.
    fn add(&mut self, one: &Wanted, uses: &Uses) -> bool {
        let mut styles: Vec<((String, String), Option<Value>)> = Vec::new();
        for (list, name) in &uses.styles {
            let new = one.open.along(list, name);
            styles.extend(new.map(|new| ((list.to_string(), name.clone()), Some(new.clone()))));
        }
        if let Change::Other(Proposed::Style { list, name, after, .. }) = &one.change {
            styles.push(((list.clone(), name.clone()), after.clone()));
        }
        if styles.iter().any(|(key, new)| self.styles.get(key).is_some_and(|other| other != new)) {
            return false;
        }
        let free = match &one.change {
            Change::Cells { sheet, ranges, .. } => {
                let taken = self.cells.entry(sheet.clone()).or_default();
                let own = || ranges.iter().copied().flat_map(CellRange::cells);
                let free = !own().any(|pos| taken.contains(&pos));
                if free {
                    taken.extend(own());
                }
                free
            }
            Change::Sheet { sheet, name, .. } => {
                let keys =
                    [format!("sheet:{sheet}"), format!("sheet named:{}", name.to_lowercase())];
                let free = !keys.iter().any(|key| self.others.contains(key));
                if free {
                    self.others.extend(keys);
                }
                free
            }
            // The same twice was found not to differ.
            Change::Other(Proposed::Style { .. }) => true,
            Change::Other(change) => {
                let name = named(change).map(|(name, of_table)| (name.to_lowercase(), of_table));
                let clash = name.as_ref().is_some_and(|(name, of_table)| {
                    self.tables.contains(name) || *of_table && self.names.contains(name)
                });
                let free = !clash && self.others.insert(one.fit.key.clone());
                if let Some((name, of_table)) = name.filter(|_| free) {
                    let list = if of_table { &mut self.tables } else { &mut self.names };
                    list.insert(name);
                }
                free
            }
        };
        if free {
            self.styles.extend(styles);
        }
        free
    }
}

/// A sheet, name or table as a person reads it.
fn proper(open: &[Open], need: &Need) -> String {
    let fits = || open.iter().flat_map(|open| &open.changes);
    let (Need::Sheet(lower)
    | Need::Word(lower)
    | Need::Call(lower)
    | Need::Id(lower)
    | Need::File(lower)) = need;
    let named = fits().filter_map(|fit| match &fit.change {
        Change::Sheet { sheet, name, .. } if matches!(need, Need::Id(id) if id == sheet) => {
            Some((name, true))
        }
        Change::Sheet { name, .. } | Change::Other(Proposed::Name { name, .. }) => {
            Some((name, name.to_lowercase() == *lower))
        }
        _ => None,
    });
    let listed = open.iter().flat_map(|open| open.names.iter().chain(&open.sheets));
    let listed = listed.map(|name| (name, name.trim_end_matches("()").to_lowercase() == *lower));
    named
        .chain(listed)
        .find(|(_, is_it)| *is_it)
        .map_or(lower.as_str(), |(name, _)| name.trim_end_matches("()"))
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_kit::SheetKit;
    use sheet_model::cells::Content;
    use yrs::{Doc, Transact};

    use sheet_model::calc::{CalcBook, CalcEngine, CalcError, CellEdit, RangeRef, Recalculation};

    use crate::session::tests::files;
    use crate::wire::Files;

    const PLAN: &str = "# sheet: Plan\n# rows: r1..r5\n# cols: c1..c4\nA1 100  @input\nA2 0.5  @input\n\
        A3 =A1*A2  @calc\nB3 =A3*2  @calc fill:B3:D3\nA5 =A3>10  @check\n";

    struct Room {
        doc: Doc,
        session: Session,
        seed: u64,
    }

    fn room(files: &Files) -> Room {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let calc = Box::new(sheet_calc::Engine::new());
        let mut session = Session::new("t", SheetKit::neutral(), calc);
        session.sync(&doc);
        Room { doc, session, seed: 7 }
    }

    fn plan() -> Room {
        room(&files(
            &[("plan", PLAN)],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "names": [{"name": "Total", "ref": "Plan!$D$3"}], "watched": ["Total", "Plan!A1"]}),
        ))
    }

    fn at(a1: &str) -> CellPos {
        a1.parse().unwrap()
    }

    /// Puts lines of a `.cells` file on a sheet, as a write does.
    fn lines(text: &str) -> impl FnOnce(&mut Draft) -> Result<(), Refused> + use<> {
        let (sheet, problems) = SheetCells::read(&format!("# sheet: S\n{text}\n"));
        assert_eq!(problems, [], "{text}");
        let cells = sheet.cells;
        move |draft| {
            let sheet = draft.sheet("plan").unwrap();
            for (pos, line) in cells {
                let range = line.fill.map_or(CellRange::cell(pos), |fill| fill.range(pos));
                sheet.paste(&[(range, Cells::from([(pos, line)]))]);
            }
            Ok(())
        }
    }

    impl Room {
        fn propose(
            &mut self,
            batch: Option<&str>,
            change: impl FnOnce(&mut Draft) -> Result<(), Refused>,
        ) -> Result<Suggested, Refused> {
            self.seed += 1;
            let now = format!("2026-12-22T10:00:{:02}Z", self.seed);
            let stamp = Stamp { author: Author::claude(), now, seed: self.seed };
            let why = Why { reason: "Start slower".into(), batch: batch.map(str::to_string) };
            let version = self.session.version();
            let mut txn = self.doc.transact_mut();
            let out =
                self.session.propose(&mut txn, &version, (&why, &stamp), |_| Ok(vec![]), change);
            Ok(out?.1)
        }

        fn edit(&mut self, change: impl FnOnce(&mut Draft) -> Result<(), Refused>) {
            let version = self.session.version();
            let mut txn = self.doc.transact_mut();
            self.session.edit(&mut txn, &version, |_| Ok(vec![]), change).unwrap();
        }

        fn settle(&mut self, picks: &[Pick], take: bool) -> Settled {
            let out = self.session.settle(&mut self.doc.transact_mut(), picks, take).unwrap();
            // The document and the session never drift apart.
            assert!(!self.session.sync(&self.doc));
            out
        }

        fn number(&self, a1: &str) -> CellValue {
            self.session.value("plan", at(a1))
        }

        fn formula(&self, a1: &str) -> Content {
            self.session.cells("plan")[&at(a1)].content.clone()
        }

        fn set_rows(&mut self, rows: &str) {
            // As the page does: the ids in their new order, and the formulas after them.
            let mut wire = self.session.wire.clone();
            wire.set(SHEETS, "plan/rows", rows.to_string());
            let moves = Moves::new(&self.session.wire, &wire);
            let map = wire::cells_map("plan");
            for (key, text) in wire.0[&map].clone() {
                let mut cell: Value = serde_json::from_str(&text).unwrap();
                if let Some(f) = cell.get("f").and_then(Value::as_str) {
                    cell["f"] = moves.follow("plan", f).into();
                    wire.set(&map, &key, cell.to_string());
                }
            }
            let changes = Wire::changes(&self.session.wire, &wire);
            wire::write(&mut self.doc.transact_mut(), &changes);
            assert!(self.session.sync(&self.doc));
        }
    }

    fn number(n: f64) -> CellValue {
        CellValue::Number(n)
    }

    #[test]
    fn a_suggestion_changes_nothing_and_shows_what_it_would_do() {
        let mut room = plan();
        let before = room.session.files().sheets.clone();
        let out = room.propose(None, lines("A2 0.05  @input")).unwrap();
        assert_eq!(out.places, ["Plan!A2"]);
        assert_eq!(room.session.files().sheets, before);
        assert_eq!(room.number("A3"), number(50.0));
        let [total] = &out.impact.watched[..] else { panic!("{:?}", out.impact) };
        assert_eq!(
            (&*total.name, &total.before, &total.after),
            ("Total", &number(400.0), &number(40.0))
        );
        assert_eq!(out.impact.of, 2);
        assert_eq!(out.impact.checks, Named { first: vec!["Plan!A5".into()], count: 1 });

        let open = room.session.suggestions();
        assert_eq!((open.len(), open[0].reason.as_str()), (1, "Start slower"));
        assert_eq!(room.session.preview(&[Pick::all(open[0].id.clone())]).unwrap(), out.impact);

        let done = room.settle(&[Pick::all(open[0].id.clone())], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 0));
        assert_eq!(done.moved, out.impact.watched);
        assert_eq!(room.number("D3"), number(40.0));
        assert!(room.session.suggestions().is_empty());
        assert!(room.session.files().parts.is_empty());
    }

    #[test]
    fn leaving_a_suggestion_leaves_the_workbook() {
        let mut room = plan();
        let before = room.session.files().clone();
        let id = room.propose(None, lines("A3 =A1  @calc")).unwrap().id.unwrap();
        assert_ne!(*room.session.files(), before);
        room.settle(&[Pick::all(id)], false);
        assert_eq!(*room.session.files(), before);
    }

    #[test]
    fn a_reason_is_needed() {
        let mut room = plan();
        let version = room.session.version();
        let stamp = Stamp { author: Author::claude(), now: String::new(), seed: 1 };
        let mut txn = room.doc.transact_mut();
        let why = Why { reason: "  ".into(), batch: None };
        let out =
            room.session.propose(&mut txn, &version, (&why, &stamp), |_| Ok(vec![]), lines("A1 1"));
        assert!(out.unwrap_err().0.contains("reason"));
    }

    #[test]
    fn a_cell_the_person_changed_since_is_never_written_over() {
        let mut room = plan();
        let id =
            room.propose(None, lines("A1 90  @input\nA3 =A1*A2+1  @calc")).unwrap().id.unwrap();
        room.edit(lines("A1 120  @input"));
        let open = &room.session.suggestions()[0];
        let stale: Vec<bool> = open.changes.iter().map(|fit| fit.stale.is_some()).collect();
        assert_eq!(stale, [true, false]);
        assert_eq!(
            open.changes[0].stale.as_deref(),
            Some("Plan!A1 was changed after this was suggested")
        );
        let done = room.settle(&[Pick::all(id.clone())], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));
        assert_eq!((room.number("A1"), room.number("A3")), (number(120.0), number(61.0)));
        // What could not go in stays, to be left.
        assert_eq!(room.session.suggestions()[0].changes.len(), 1);
        room.settle(&[Pick::all(id)], false);
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn changes_are_taken_one_by_one_and_cell_by_cell() {
        let mut room = plan();
        let id = room
            .propose(None, lines("A1 90  @input\nB3 =A3*3  @calc fill:B3:D3"))
            .unwrap()
            .id
            .unwrap();
        let pick = |part| [Pick { id: id.clone(), part }];
        let key = room.session.suggestions()[0].changes[0].key.clone();
        room.settle(&pick(Part::Key(key)), true);
        assert_eq!((room.number("A1"), room.number("B3")), (number(90.0), number(90.0)));
        let range = Target { sheet: "plan".into(), range: "C3".parse().unwrap() };
        room.settle(&pick(Part::Range(range)), true);
        assert_eq!(room.formula("C3"), Content::Formula("=B3*3".into()));
        assert_eq!(room.formula("D3"), Content::Formula("=C3*2".into()));
        let ranges: Vec<String> = room.session.suggestions()[0]
            .changes
            .iter()
            .map(|fit| fit.change.place(&room.session))
            .collect();
        assert_eq!(ranges, ["Plan!B3", "Plan!D3"]);
        room.settle(&pick(Part::All), true);
        assert_eq!(room.formula("D3"), Content::Formula("=C3*3".into()));
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn suggestions_stay_on_their_cells_when_rows_move() {
        let mut room = plan();
        let id =
            room.propose(None, lines("A2 =A1/4  @calc\nA3 =A1*A2*2  @calc")).unwrap().id.unwrap();
        room.set_rows("r1 r2 r6 r3..r5 next=r7");
        assert_eq!(room.formula("A4"), Content::Formula("=A1*A2".into()));
        let open = &room.session.suggestions()[0];
        assert!(open.changes.iter().all(|fit| fit.stale.is_none()), "{open:?}");
        assert_eq!(open.changes[0].change.place(&room.session), "Plan!A2, Plan!A4");
        // Taking one half writes the other again, on the rows as they are now.
        let half = Target { sheet: "plan".into(), range: "A2".parse().unwrap() };
        room.settle(&[Pick { id: id.clone(), part: Part::Range(half) }], true);
        assert_eq!(room.formula("A2"), Content::Formula("=A1/4".into()));
        room.set_rows("r7 r1 r2 r6 r3..r5 next=r8");
        assert_eq!(room.session.suggestions()[0].changes[0].change.place(&room.session), "Plan!A5");
        room.settle(&[Pick::all(id)], true);
        assert_eq!(room.formula("A5"), Content::Formula("=A2*A3*2".into()));
        assert_eq!(room.number("A5"), number(5000.0));

        let id = room.propose(None, lines("A3 1  @input")).unwrap().id.unwrap();
        room.set_rows("r7 r1 r6 r3..r5 next=r8");
        let done = room.settle(&[Pick::all(id)], true);
        assert_eq!(done.skipped[0].2, "Some of its rows or columns are gone");
    }

    #[test]
    fn suggestions_stay_on_their_cells_when_the_disk_uses_the_same_numbers() {
        // The page put `r6` in, and so did somebody in the file.
        let mut room = plan();
        let base = room.session.wire.clone();
        room.set_rows("r1..r5 r6 next=r7");
        room.edit(lines("A6 1  @input"));
        room.propose(None, lines("A6 2  @input\nB6 =A6")).unwrap();
        let disk = files(
            &[("plan", &PLAN.replace("r1..r5", "r6 r1..r5"))],
            Value::Object(room.session.files().book.clone()),
        );
        let changes = wire::merge(&base, &room.session.wire, &disk.wire());
        wire::write(&mut room.doc.transact_mut(), &changes);
        room.session.sync(&room.doc);
        let open = &room.session.suggestions()[0];
        assert_eq!(open.changes[0].change.place(&room.session), "Plan!A7:B7");
        assert_eq!(open.changes[0].stale, None);
        room.settle(&[Pick::all(open.id.clone())], true);
        assert_eq!(room.formula("B7"), Content::Formula("=A7".into()));
    }

    #[test]
    fn claude_builds_on_what_it_suggested() {
        let mut room = plan();
        let first = room.propose(Some("slow"), lines("A1 90  @input\nA2 0.4  @input")).unwrap();
        let second =
            room.propose(Some("slow"), lines("A2 0.3  @input\nA3 =A1*A2+1  @calc")).unwrap();
        // The second takes over A2, and its numbers count the first in.
        let open = room.session.suggestions();
        let places = |n: usize| -> Vec<String> {
            open[n].changes.iter().map(|fit| fit.change.place(&room.session)).collect()
        };
        assert_eq!(
            (places(0), places(1)),
            (vec!["Plan!A1".into()], vec!["Plan!A2:A3".to_string()])
        );
        assert_eq!(second.impact.watched[0].after, number(224.0));
        assert_eq!(room.session.suggested().unwrap().value("plan", at("A3")), number(28.0));
        // Going back to what is there takes the suggestion back.
        let back = room.propose(None, lines("A1 100  @input")).unwrap();
        assert_eq!((back.id, back.places.len()), (None, 0));
        assert!(room.session.suggestions().iter().all(|open| Some(&open.id) != first.id.as_ref()));
    }

    #[test]
    fn names_files_and_new_sheets_can_be_suggested() {
        let mut room = plan();
        let out = room
            .propose(None, |draft| {
                draft.book.insert(
                    "names".into(),
                    json!([{"name": "Total", "ref": "Plan!$C$3"}, {"name": "Rate", "ref": "Plan!$A$2"}]),
                );
                draft.part("charts/profit.json").insert("type".into(), "line".into());
                let id = draft.add_sheet("Costs")?;
                let sheet = draft.sheet(&id).unwrap();
                sheet.put(at("A1"), Some(CellLine::new(Content::Formula("=Plan!A1*Rate".into()))));
                lines("B1 =Costs!A1  fmt:rides")(draft)?;
                draft.part("styles.json").insert("formats".into(), json!({"rides": "0.0"}));
                Ok(())
            })
            .unwrap();
        let places =
            ["the sheet Costs", "Plan!B1", "the name Total", "the name Rate", "charts/profit.json"];
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        assert_eq!(sorted(out.places), sorted(places.map(String::from).to_vec()));
        assert_eq!(out.impact.watched[0].after, number(200.0));
        // Writing on in a sheet that is only suggested changes the suggestion.
        let more = room.propose(None, |draft| {
            let sheet = draft.sheet("costs").unwrap();
            sheet.put(at("A2"), Some(CellLine::new(Content::Number(1.0))));
            Ok(())
        });
        assert_eq!(more.unwrap().id, None);
        room.settle(&[Pick::all(out.id.unwrap())], true);
        assert!(room.session.suggestions().is_empty());
        assert_eq!(room.number("B1"), number(50.0));
        assert_eq!(room.session.shown("plan", at("B1")).text, "50.0");
        assert_eq!(room.session.value("costs", at("A2")), number(1.0));
        assert_eq!(room.session.names().len(), 2);
    }

    #[test]
    fn what_cannot_be_suggested_is_refused() {
        let mut room = plan();
        let rename = room.propose(None, |draft| {
            draft.sheet("plan").unwrap().name = "Model".into();
            Ok(())
        });
        assert!(rename.unwrap_err().0.contains("renaming a sheet"));
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn a_renamed_sheet_makes_formulas_that_name_it_stale() {
        let mut room = plan();
        room.propose(None, lines("A1 1\nD5 =Plan!A1")).unwrap();
        room.edit(|draft| {
            draft.sheet("plan").unwrap().name = "Model".into();
            Ok(())
        });
        let open = &room.session.suggestions()[0];
        let stale: Vec<Option<&str>> = open.changes.iter().map(|f| f.stale.as_deref()).collect();
        assert_eq!(stale, [None, Some("The sheet Plan is now Model")]);
    }

    #[test]
    fn a_change_that_does_not_read_can_only_be_left() {
        let mut room = plan();
        let id = room.propose(None, lines("A1 1  @input")).unwrap().id.unwrap();
        room.edit(|draft| {
            let list = draft.part(&file(&id))["changes"].as_array_mut().unwrap();
            list.push(json!({"kind": "later", "x": 1}));
            Ok(())
        });
        let done = room.settle(&[Pick::all(id.clone())], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));
        room.settle(&[Pick::all(id)], false);
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn taking_all_of_it_is_the_same_as_the_edit_itself() {
        // Random writes, with a generator of its own so that a failure comes back.
        let mut state = 42_u64;
        let mut next = |most: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040);
            (state >> 33) % most
        };
        for round in 0..150 {
            let mut text = String::new();
            let mut taken: Vec<CellRange> = Vec::new();
            for _ in 0..=next(4) {
                let start = CellPos::new(next(5) as u32 + 1, next(4) as u32 + 1);
                let end = CellPos::new(start.row + next(3) as u32, start.col + next(3) as u32);
                let range = CellRange::new(start, end);
                if taken.iter().any(|other| other.overlaps(&range)) {
                    continue;
                }
                taken.push(range);
                let what = ["7  @input", "=$A$1+F9  @calc", "\"x\"", "blank  @input"];
                let line = what[next(4) as usize];
                let gap = if line.contains('@') { " " } else { "  " };
                text += &format!("{start} {line}{gap}fill:{range}\n");
            }
            let (mut direct, mut whole, mut pieces) = (plan(), plan(), plan());
            let before = direct.session.cells("plan").clone();
            direct.edit(lines(&text));
            let Some(id) = whole.propose(None, lines(&text)).unwrap().id else { continue };
            pieces.propose(None, lines(&text)).unwrap();
            whole.settle(&[Pick::all(id.clone())], true);
            assert_eq!(
                whole.session.cells("plan"),
                direct.session.cells("plan"),
                "{round}: {text}"
            );
            // Cell by cell, some of them left as they are.
            let mut expected = direct.session.cells("plan").clone();
            for row in 1..=8 {
                for col in 1..=7 {
                    let pos = CellPos::new(row, col);
                    if pieces.session.suggestions().is_empty() {
                        break;
                    }
                    let range = Target { sheet: "plan".into(), range: CellRange::cell(pos) };
                    let take = next(3) > 0;
                    if !take {
                        match before.get(&pos) {
                            Some(line) => expected.insert(pos, line.clone()),
                            None => expected.remove(&pos),
                        };
                    }
                    pieces.settle(&[Pick { id: id.clone(), part: Part::Range(range) }], take);
                }
            }
            assert!(pieces.session.suggestions().is_empty(), "{round}: {text}");
            assert_eq!(*pieces.session.cells("plan"), expected, "{round}: {text}");
        }
    }

    fn rename(name: &str) -> impl FnOnce(&mut Draft) -> Result<(), Refused> + use<> {
        let name = name.to_string();
        move |draft| {
            draft.sheet("plan").unwrap().name = name;
            Ok(())
        }
    }

    fn range(a1: &str) -> Part {
        Part::Range(Target { sheet: "plan".into(), range: a1.parse().unwrap() })
    }

    fn format(name: &str, code: &str) -> impl FnOnce(&mut Draft) -> Result<(), Refused> + use<> {
        let (name, code) = (name.to_string(), code.to_string());
        move |draft| {
            let styles = draft.part("styles.json").entry("formats").or_insert(json!({}));
            styles[name] = code.into();
            Ok(())
        }
    }

    impl Room {
        fn places(&self, n: usize) -> Vec<String> {
            let open = &self.session.suggestions()[n];
            open.changes.iter().map(|fit| fit.change.place(&self.session)).collect()
        }

        fn stale(&self, n: usize) -> Vec<Option<String>> {
            self.session.suggestions()[n].changes.iter().map(|fit| fit.stale.clone()).collect()
        }
    }

    #[test]
    fn a_format_alone_is_a_suggestion_and_goes_where_it_is_used() {
        let mut room = plan();
        let alone = room.propose(None, format("rides", "0.0")).unwrap();
        assert_eq!(alone.places, ["the number format rides"]);
        // The cells that use it bring it along, so either may be taken first.
        let cells = room.propose(None, lines("A1 90  @input fmt:rides")).unwrap();
        assert_eq!(cells.places, ["Plan!A1"]);
        // Defined another way while it is only suggested, it changes where it stands.
        assert_eq!(room.propose(None, format("rides", "0.00")).unwrap().id, None);
        room.settle(&[Pick::all(cells.id.unwrap())], true);
        assert_eq!(room.session.shown("plan", at("A1")).text, "90.00");
        assert_eq!(room.stale(0), [None]);
        room.settle(&[Pick::all(alone.id.unwrap())], true);
        assert!(room.session.suggestions().is_empty());

        // Writing on in a suggested sheet with a new format.
        let sheet = room.propose(None, |draft| {
            draft.add_sheet("Costs")?;
            Ok(())
        });
        let on = room.propose(None, |draft| {
            let line =
                CellLine { format: Some("trips".into()), ..CellLine::new(Content::Number(1.0)) };
            draft.sheet("costs").unwrap().put(at("A1"), Some(line));
            format("trips", "0.000")(draft)
        });
        assert_eq!(on.unwrap().id, None);
        room.settle(&[Pick::all(sheet.unwrap().id.unwrap())], true);
        assert_eq!(room.session.shown("costs", at("A1")).text, "1.000");
    }

    #[test]
    fn a_format_that_means_something_else_now_is_not_used() {
        let mut room = plan();
        let id = room
            .propose(None, |draft| {
                lines("A1 90  @input fmt:rides\nA2 0.4  @input")(draft)?;
                format("rides", "0.0")(draft)
            })
            .unwrap()
            .id
            .unwrap();
        room.propose(None, lines("A2 0.4  @input fmt:rides")).unwrap();
        room.edit(format("rides", "0%"));
        let done = room.settle(&[Pick::all(id)], true);
        assert_eq!(done.skipped[0].2, "The number format rides means something else now");
        assert_eq!(room.number("A1"), number(100.0));
    }

    #[test]
    fn a_suggested_sheet_is_written_on_after_rows_have_moved() {
        let mut room = plan();
        let costs = |formula: &'static str| {
            move |draft: &mut Draft| {
                if draft.sheet("costs").is_none() {
                    draft.sheets.remove("costs");
                    draft.add_sheet("Costs")?;
                }
                let line = CellLine::new(Content::Formula(formula.into()));
                draft.sheet("costs").unwrap().put(at("B1"), Some(line));
                Ok(())
            }
        };
        room.propose(None, costs("=Plan!A1")).unwrap();
        room.set_rows("r6 r1..r5 next=r7");
        // Row 1 is row 2 now, for the suggestion as well as for who writes on in it.
        let next = room.propose(None, costs("=Plan!A2+1")).unwrap();
        assert_eq!(room.session.suggestions().len(), 1);
        room.settle(&[Pick::all(next.id.unwrap())], true);
        assert_eq!(room.session.value("costs", at("B1")), number(101.0));
    }

    #[test]
    fn what_is_stale_stays_stale_when_the_rest_is_taken() {
        let mut room = plan();
        let id = room
            .propose(None, |draft| {
                lines("A1 90  @input\nA2 0.4  @input\nA5 7")(draft)?;
                draft.part("charts/profit.json").insert("ref".into(), "Plan!A1:A3".into());
                draft.book.insert("watched".into(), json!(["Plan!A3"]));
                Ok(())
            })
            .unwrap()
            .id
            .unwrap();
        room.set_rows("r6 r1..r4 next=r7");
        let why = Some("Rows or columns it names have moved since".to_string());
        let gone = Some("Some of its rows or columns are gone".to_string());
        assert_eq!(room.stale(0), [None, gone.clone(), None, None, None, why.clone()]);
        room.settle(&[Pick { id: id.clone(), part: range("A2") }], true);
        assert_eq!(room.number("A2"), number(90.0));
        assert_eq!(room.stale(0), [None, gone, None, None, None, why]);
        // Nothing of it is lost until it is left.
        assert_eq!(room.places(0)[0], "Plan!A3");
        assert_eq!(room.settle(&[Pick::all(id.clone())], true).skipped.len(), 2);
        room.settle(&[Pick::all(id)], false);
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn only_a_formula_that_names_a_renamed_sheet_is_stale() {
        let mut room = plan();
        room.edit(rename("Ann's \"plan\""));
        let id = room
            .propose(
                None,
                lines("A1 \"Ann's \\\"plan\\\"\"\nC5 ='Ann''s \"plan\"'!A2*2\nA2 0.4  @input"),
            )
            .unwrap()
            .id
            .unwrap();
        room.propose(None, lines("D5 =SUM(Ann,1)  @calc")).unwrap();
        room.edit(rename("Calc"));
        let why = Some("The sheet Ann's \"plan\" is now Calc".to_string());
        assert_eq!(room.stale(0), [None, why.clone()]);
        assert_eq!(room.stale(1), [None]);
        // Not even a part of it can be taken, also when the cell changed as well.
        room.edit(lines("C5 1"));
        let done = room.settle(&[Pick { id, part: range("C5") }], true);
        assert_eq!((done.done.len(), Some(done.skipped[0].2.clone())), (0, why));
    }

    #[test]
    fn a_change_waits_for_the_sheet_and_the_name_it_uses() {
        let mut room = plan();
        let first = room
            .propose(None, |draft| {
                draft.book.insert(
                    "names".into(),
                    json!([{"name": "Total", "ref": "Plan!$D$3"}, {"name": "Rate", "ref": "Costs!$A$1"}]),
                );
                let id = draft.add_sheet("Costs")?;
                draft.sheet(&id).unwrap().put(at("A1"), Some(CellLine::new(Content::Number(2.0))));
                lines("C5 =Rate*2")(draft)
            })
            .unwrap()
            .id
            .unwrap();
        let second = room.propose(None, lines("D5 =Costs!A1")).unwrap().id.unwrap();
        let pick = |id: &str, key: &str| [Pick { id: id.into(), part: Part::Key(key.into()) }];
        let done = room.settle(&[Pick::all(second.clone())], true);
        assert_eq!(done.skipped[0].2, "It uses Costs, which is only suggested so far");
        let done = room.settle(&[Pick { id: first.clone(), part: range("C5") }], true);
        assert_eq!(done.skipped[0].2, "It uses Rate, which is only suggested so far");
        // The name waits for the sheet, and so the cell does too.
        let both =
            [&pick(&first, "name:/rate")[..], &[Pick { id: first.clone(), part: range("C5") }]];
        assert_eq!(room.settle(&both.concat(), true).skipped.len(), 2);
        room.settle(&pick(&first, "sheet:costs"), true);
        room.settle(&[Pick::all(first), Pick::all(second)], true);
        assert_eq!((room.number("C5"), room.number("D5")), (number(4.0), number(2.0)));
    }

    #[test]
    fn two_suggestions_for_one_cell_are_not_both_taken() {
        let mut room = plan();
        let ours = room.propose(None, lines("A1 90  @input")).unwrap().id.unwrap();
        // Another writer's, on the same cell.
        room.edit(|draft| {
            let mut other = draft.session().files().parts[&file(&ours)].clone();
            other["author"] = json!({"kind": "person", "name": "Ana"});
            draft.parts.insert(file("s-other"), Some(other));
            Ok(())
        });
        let done = room.settle(&[Pick::all(ours), Pick::all("s-other")], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));
        assert!(done.skipped[0].2.contains("changes Plan!A1 as well"));
    }

    #[test]
    fn several_ranges_of_one_change_are_taken_together() {
        let mut room = plan();
        let id = room.propose(None, lines("B3 =A3*3  @calc fill:B3:D3")).unwrap().id.unwrap();
        let picks = ["B3", "D3"].map(|a1| Pick { id: id.clone(), part: range(a1) });
        room.settle(&picks, true);
        let formulas = ["B3", "C3", "D3"].map(|a1| room.formula(a1));
        assert_eq!(formulas, ["=A3*3", "=B3*2", "=C3*3"].map(|f| Content::Formula(f.into())));
        assert_eq!(room.places(0), ["Plan!C3"]);
    }

    #[test]
    fn a_check_fails_on_anything_but_true() {
        let mut room = plan();
        let fails = |room: &mut Room, line: &str| {
            let out = room.propose(None, lines(line)).unwrap();
            room.settle(&[Pick::all(out.id.unwrap())], false);
            out.impact.checks.first
        };
        assert_eq!(fails(&mut room, "A5 =A3-49  @check"), ["Plan!A5"]);
        assert_eq!(fails(&mut room, "A5 =1/0  @check"), ["Plan!A5"]);
        assert_eq!(fails(&mut room, "B5 \"Rides add up\"  @check"), Vec::<String>::new());
        // One that fails already is not news.
        room.edit(lines("A5 =A3>60  @check"));
        assert_eq!(fails(&mut room, "A5 =A3-49  @check"), Vec::<String>::new());
    }

    #[test]
    fn claude_can_name_what_it_only_suggested() {
        let mut room = plan();
        room.propose(None, |draft| draft.add_sheet("Costs").map(|_| ())).unwrap();
        let version = room.session.version();
        let stamp = Stamp { author: Author::claude(), now: String::new(), seed: 99 };
        let why = Why { reason: "Costs".into(), batch: None };
        let mut txn = room.doc.transact_mut();
        let touches = |session: &Session| {
            let at = crate::target::resolve(session, "Costs!A1")?;
            Ok(vec![Place::Range(at.sheet, at.range)])
        };
        let write = |draft: &mut Draft| {
            draft.sheet("costs").unwrap().put(at("A1"), Some(CellLine::new(Content::Number(1.0))));
            Ok(())
        };
        room.session.propose(&mut txn, &version, (&why, &stamp), touches, write).unwrap();
        drop(txn);
        assert_eq!(room.session.suggested().unwrap().value("costs", at("A1")), number(1.0));
    }

    #[test]
    fn a_suggestion_that_was_left_is_not_what_claude_read_any_more() {
        let mut room = plan();
        let id = room.propose(None, lines("A1 90  @input")).unwrap().id.unwrap();
        let version = room.session.version();
        room.settle(&[Pick::all(id)], false);
        let again = |room: &mut Room, author: Author, a1: &str| {
            let stamp = Stamp { author, now: String::new(), seed: 99 };
            let why = Why { reason: "More rides".into(), batch: None };
            let touched = vec![Place::Range("plan".into(), a1.parse().unwrap())];
            let write = lines(&format!("{a1} 91  @input"));
            let mut txn = room.doc.transact_mut();
            let done =
                room.session.propose(&mut txn, &version, (&why, &stamp), |_| Ok(touched), write);
            done.map(|_| ()).map_err(|refused| refused.0)
        };
        let refused = again(&mut room, Author::claude(), "A1").unwrap_err();
        assert!(refused.contains("changed after you read it: Plan!A1"), "{refused}");
        // The same goes for the rest of a change that an edit of one cell takes away.
        let id = room.propose(None, lines("B9 90\nC9 95")).unwrap().id.unwrap();
        let version_then = room.session.version();
        room.edit(lines("C9 1"));
        let open = room.session.suggestions();
        assert!(open.iter().any(|open| open.id == id && open.changes[0].stale.is_some()));
        let held: Vec<_> =
            open[0].changes.iter().map(|f| (f.change.touched(), f.stale.is_some())).collect();
        let b9 = [Place::Range("plan".into(), "B9".parse().unwrap())];
        let claude = Author::claude();
        assert!(room.session.check_for(&version_then, &b9, Some(&claude), &held).is_err());
        assert!(room.session.check(&version_then, &b9).is_ok());
        // It is news for nobody else, and the cells beside it are as they were read.
        let ana = serde_json::from_value(json!({"kind": "person", "name": "Ana"})).unwrap();
        again(&mut room, ana, "A1").unwrap();
        again(&mut room, Author::claude(), "A5").unwrap();
    }

    #[test]
    fn only_the_cells_that_moved_to_another_suggestion_are_news() {
        let mut room = plan();
        room.propose(None, lines("A5 90\nA6 90\nA7 90")).unwrap();
        let version = room.session.version();
        room.propose(None, lines("A5 91")).unwrap();
        let claude = Author::claude();
        let check = |a1: &str| {
            let touched = [Place::Range("plan".into(), a1.parse().unwrap())];
            room.session.check_for(&version, &touched, Some(&claude), &[]).is_ok()
        };
        assert_eq!(["A5", "A6", "A7"].map(check), [false, true, true]);
    }

    #[test]
    fn a_formula_follows_a_new_sheet_name_also_when_nothing_moved() {
        let mut room = room(&files(
            &[("plan", "# sheet: Plan\nB1 =Costs!A1\n"), ("costs", "# sheet: Costs\nA1 1\n")],
            json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "costs"}]}),
        ));
        let id = room.propose(None, lines("B1 5")).unwrap().id.unwrap();
        room.edit(|draft| {
            draft.sheet("costs").unwrap().name = "Prices".into();
            lines("B1 =Prices!A1")(draft)
        });
        assert_eq!(room.settle(&[Pick::all(id)], true).skipped, []);
    }

    #[test]
    fn the_impact_keeps_what_indirect_reads_beside_a_random_number() {
        let mut room = room(&files(
            &[("plan", "# sheet: Plan\nA1 1\nB1 =RAND()+INDIRECT(\"A1\")\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "watched": ["Plan!B1"]}),
        ));
        let out = room.propose(None, lines("A1 1000")).unwrap();
        assert_eq!(out.impact.watched.len(), 1, "{:?}", out.impact);
    }

    #[test]
    fn lines_with_attributes_of_a_newer_version_are_kept() {
        let mut room = plan();
        let id = room.propose(None, lines("A1 90  @input")).unwrap().id.unwrap();
        room.edit(|draft| {
            draft.part(&file(&id))["changes"][0]["after"] = json!(["A1 90  @input glow:3"]);
            Ok(())
        });
        assert_eq!(room.settle(&[Pick::all(id)], true).done.len(), 1);
        assert_eq!(room.session.cells("plan")[&at("A1")].other, ["glow:3"]);
    }

    #[test]
    fn the_frame_has_every_sheet_that_a_change_stands_on() {
        let mut room = plan();
        room.edit(rename("Ann's \"plan\""));
        let file = |file: &str, after: Value| Proposed::File {
            file: file.into(),
            before: None,
            after: Some(after),
        };
        let has =
            |change: Proposed| frame(&room.session, &room.session, &[change]).contains_key("plan");
        assert!(has(file("sheets/plan.json", json!({"frozen": {"rows": 1}}))));
        assert!(has(file("charts/a.json", json!({"series": [{"ref": "'Ann''s \"plan\"'!A1"}]}))));
        assert!(!has(file("charts/a.json", json!({"title": "Ann's \"plan\""}))));
    }

    fn put(
        sheet: &str,
        a1: &str,
        content: Content,
    ) -> impl FnOnce(&mut Draft) -> Result<(), Refused> + use<> {
        let (sheet, pos) = (sheet.to_string(), at(a1));
        move |draft| {
            draft.sheet(&sheet).unwrap().put(pos, Some(CellLine::new(content)));
            Ok(())
        }
    }

    /// The name Rate and the sheet Costs, with 2 in its first cell.
    fn rate_and_costs(draft: &mut Draft) -> Result<(), Refused> {
        draft.book["names"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "Rate", "ref": "Plan!$A$2"}));
        draft.add_sheet("Costs")?;
        put("costs", "A1", Content::Number(2.0))(draft)
    }

    impl Room {
        fn suggest(&mut self, change: impl FnOnce(&mut Draft) -> Result<(), Refused>) -> String {
            self.propose(None, change).unwrap().id.unwrap()
        }

        /// Another writer's suggestion, made from one of Claude's.
        fn by_ana(&mut self, id: &str, change: impl FnOnce(&mut Value)) {
            self.edit(|draft| {
                let mut other = draft.session().files().parts[&file(id)].clone();
                other["author"] = json!({"kind": "person", "name": "Ana"});
                change(&mut other);
                draft.parts.insert(file("s-ana"), Some(other));
                Ok(())
            });
        }
    }

    #[test]
    fn going_on_in_a_suggested_sheet_says_so_and_shows_what_it_does() {
        let mut room = plan();
        let first = room.suggest(|draft| {
            rate_and_costs(draft)?;
            lines("A2 =Costs!A1")(draft)
        });
        let on = room.propose(None, put("costs", "A1", Content::Number(3.0))).unwrap();
        assert_eq!(
            (on.id, on.also, on.places),
            (None, vec![first], vec!["the sheet Costs".into()])
        );
        assert_eq!(on.impact.watched[0].after, number(2400.0));
    }

    #[test]
    fn the_impact_counts_in_what_a_suggestion_needs() {
        let mut room = plan();
        room.suggest(rate_and_costs);
        let next = room.propose(None, lines("A2 =Costs!A1")).unwrap();
        assert_eq!(next.impact.watched[0].after, number(1600.0));
    }

    #[test]
    fn a_change_is_not_taken_once_what_it_uses_was_left_or_is_gone() {
        let mut room = plan();
        let first = room.suggest(rate_and_costs);
        let second = room.suggest(lines("C5 =Rate*9\nD5 =Costs!A1\nB5 =Total*2\nA4 =SUM(A1:A2)"));
        room.settle(&[Pick::all(first)], false);
        room.edit(|draft| {
            draft.book.insert("names".into(), json!([]));
            Ok(())
        });
        let done = room.settle(&[Pick::all(second.clone())], true);
        let why: BTreeSet<&str> = done.skipped.iter().map(|(_, _, why)| why.as_str()).collect();
        assert_eq!(done.done.len(), 1);
        assert_eq!(room.number("A4"), number(100.5));
        // They are one change, so the first of them speaks for it.
        assert_eq!(why.len(), 1);
        for (a1, why) in [
            ("B5", "It uses Total, which is not there"),
            ("C5", "It uses Rate, which is not there"),
            ("D5", "It uses Costs, which is not there"),
        ] {
            let done = room.settle(&[Pick { id: second.clone(), part: range(a1) }], true);
            assert_eq!(done.skipped[0].2, why);
        }
    }

    #[test]
    fn a_format_that_is_gone_is_said() {
        let mut room = plan();
        room.edit(format("rides", "0.0"));
        let id = room.suggest(lines("A1 90  @input fmt:rides"));
        room.edit(|draft| {
            draft.parts.insert("styles.json".into(), None);
            Ok(())
        });
        let done = room.settle(&[Pick::all(id)], true);
        assert_eq!(done.skipped[0].2, "It uses the number format rides, which is not there");
    }

    #[test]
    fn a_suggestion_below_the_last_row_stays_there_when_the_file_gets_a_row() {
        let mut room = plan();
        let id = room.suggest(lines("B6 7"));
        let base = room.session.wire.clone();
        let mut disk = room.session.files().clone();
        let text = PLAN.replace("r1..r5", "r6 r1..r5");
        disk.sheets.insert("plan".into(), SheetCells::read(&text).0);
        let changes = wire::merge(&base, &room.session.wire, &disk.wire());
        wire::write(&mut room.doc.transact_mut(), &changes);
        room.session.sync(&room.doc);
        assert_eq!(room.places(0), ["Plan!B7"]);
        assert_eq!(room.settle(&[Pick::all(id)], true).done.len(), 1);
    }

    #[test]
    fn each_author_builds_on_their_own_suggestions() {
        let mut room = plan();
        let ours = room.suggest(lines("A1 5  @input"));
        let ana: Author = serde_json::from_value(json!({"kind": "person", "name": "Ana"})).unwrap();
        let stamp = Stamp { author: ana, now: String::new(), seed: 99 };
        let why = Why { reason: "Higher".into(), batch: None };
        let version = room.session.version();
        let mut txn = room.doc.transact_mut();
        let new = lines("A2 0.7  @input\nA1 7  @input");
        room.session.propose(&mut txn, &version, (&why, &stamp), |_| Ok(vec![]), new).unwrap();
        drop(txn);
        let open = room.session.suggestions();
        assert!(open.iter().any(|open| open.id == ours));
        assert_eq!(open.len(), 2);
    }

    #[test]
    fn the_settings_and_names_of_a_suggested_sheet_go_with_it() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            draft.add_sheet("Costs")?;
            draft.part("sheets/costs.json").insert("gridlines".into(), false.into());
            let name = json!({"name": "Fuel", "ref": "Plan!$A$1", "sheet": "costs"});
            draft.book["names"].as_array_mut().unwrap().push(name);
            Ok(())
        });
        room.edit(|draft| draft.add_sheet("Costs").map(|_| ()));
        let done = room.settle(&[Pick::all(id)], true);
        assert_eq!((done.done.len(), done.skipped.len()), (0, 3));
        assert!(
            done.skipped
                .iter()
                .any(|(_, _, why)| why == "It uses Costs, which is only suggested so far")
        );
    }

    #[test]
    fn hiding_a_sheet_is_refused() {
        let mut room = plan();
        let hide = room.propose(None, |draft| {
            draft.book.insert("sheets".into(), json!([{"id": "plan", "hidden": true}]));
            Ok(())
        });
        assert!(hide.unwrap_err().0.contains("hiding or showing"));
    }

    #[test]
    fn the_impact_sees_cleared_and_spilled_cells() {
        let mut room = room(&files(
            &[("plan", "# sheet: Plan\nA1 4\nA2 0\nB1 400  @output\nC2 blank  @check\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        ));
        let out = room
            .propose(None, |draft| {
                draft.sheet("plan").unwrap().clear("B1".parse().unwrap());
                lines("D1 =8/A1:A2\nC1 =A1:A2>1")(draft)
            })
            .unwrap();
        let [cleared] = &out.impact.outputs[..] else { panic!("{:?}", out.impact) };
        assert_eq!((&cleared.before, &cleared.after), (&number(400.0), &CellValue::Blank));
        assert_eq!(out.impact.errors.first, ["Plan!D2"]);
        assert_eq!(out.impact.checks.first, ["Plan!C2"]);
    }

    #[test]
    fn the_impact_names_results_where_no_output_is_watched() {
        let mut room = room(&files(
            &[("plan", "# sheet: Plan\nA1 4\nA2 6\nB1 =A1*2\nB2 =SUM(B1,A1)\nB3 =A2+1\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        ));
        let out = room.propose(None, lines("A1 5\nC1 =A2")).unwrap();
        // B1 is no total, and C1 is new.
        let [total] = &out.impact.results[..] else { panic!("{:?}", out.impact) };
        assert_eq!((total.name.as_str(), out.impact.results_count), ("Plan!B2", 2));
        assert_eq!((&total.before, &total.after), (&number(12.0), &number(15.0)));
        assert!(out.impact.outputs.is_empty());
        let out = room.propose(None, lines("B2 =SUM(B1,A1:A2)")).unwrap();
        assert_eq!(out.impact.results[0].name, "Plan!B2");
    }

    #[test]
    fn trying_out_changes_keeps_the_version_of_the_workbook() {
        let mut room = plan();
        room.suggest(lines("A1 5  @input"));
        let version = room.session.suggested().unwrap().version();
        assert_eq!(version, room.session.version());
        room.edit(lines("A1 6  @input"));
        let touched = [Place::Range("plan".into(), "A1".parse().unwrap())];
        assert!(room.session.check(&version, &touched).is_err());
    }

    #[test]
    fn a_change_that_is_left_out_is_in_nobody_s_way() {
        let mut room = plan();
        let first = room.suggest(rate_and_costs);
        let ours = room.suggest(lines("A1 =Costs!A1  @input"));
        room.by_ana(&ours, |other| other["changes"][0]["after"] = json!(["A1 8  @input"]));
        let done = room.settle(&[Pick::all(ours.clone()), Pick::all("s-ana")], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));
        assert_eq!(room.number("A1"), number(8.0));
        room.settle(&[Pick::all(first), Pick::all(ours)], false);
    }

    #[test]
    fn a_formula_whose_cells_are_gone_is_stale() {
        let mut room = plan();
        room.suggest(|draft| {
            rate_and_costs(draft)?;
            put("costs", "A2", Content::Formula("=Plan!A2".into()))(draft)?;
            lines("D1 =A2*2\nD5 =A1:A3")(draft)
        });
        room.set_rows("r1 r3..r5 next=r6");
        let why = Some("Some of the cells it reads are gone".to_string());
        let stale: BTreeMap<String, Option<String>> =
            room.places(0).into_iter().zip(room.stale(0)).collect();
        for (place, is_stale) in [
            ("the sheet Costs", true),
            ("the name Rate", true),
            ("Plan!D1", true),
            ("Plan!D4", false),
        ] {
            assert_eq!(stale[place], why.clone().filter(|_| is_stale), "{place}");
        }
    }

    #[test]
    fn two_sheets_or_formats_that_get_the_same_id_are_not_both_taken() {
        let mut room = plan();
        let ours = room.suggest(|draft| draft.add_sheet("Unit costs").map(|_| ()));
        room.by_ana(&ours, |other| other["changes"][0]["name"] = "Unit-costs".into());
        let done = room.settle(&[Pick::all(ours), Pick::all("s-ana")], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));

        let mut room = plan();
        let ours = room.suggest(|draft| {
            format("rides", "0.0")(draft)?;
            lines("A1 2  @input fmt:rides")(draft)
        });
        let style = json!({"kind": "style", "list": "formats", "name": "rides", "after": "0%"});
        room.by_ana(&ours, |other| other["changes"] = json!([style]));
        let done = room.settle(&[Pick::all(ours), Pick::all("s-ana")], true);
        assert_eq!((done.done.len(), done.skipped.len()), (1, 1));
    }

    #[test]
    fn a_title_is_not_a_name() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            rate_and_costs(draft)?;
            let chart = draft.part("charts/a.json");
            chart.insert("title".into(), "Rate".into());
            chart.insert("categories".into(), "Plan!A1:A3".into());
            Ok(())
        });
        let chart = Pick { id, part: Part::Key("file:charts/a.json".into()) };
        assert_eq!(room.settle(&[chart], true).done.len(), 1);
    }

    #[test]
    fn a_range_that_is_too_large_does_not_read() {
        let mut room = plan();
        let id = room.suggest(lines("A1 1  @input"));
        room.edit(|draft| {
            draft.part(&file(&id))["changes"][0]["range"] = "A1:XFD1048576".into();
            Ok(())
        });
        assert_eq!(room.stale(0), [Some("This version cannot read the change".into())]);
    }

    #[test]
    fn a_formula_follows_a_sheet_that_was_only_suggested_with_it() {
        let mut room = plan();
        let first = room.suggest(|draft| {
            draft.add_sheet("Costs")?;
            put("costs", "A2", Content::Number(7.0))(draft)
        });
        let second = room.suggest(lines("D1 =Costs!A2"));
        assert_eq!(room.stale(1), [None]);
        room.settle(&[Pick::all(first)], true);
        let rows = Wire(BTreeMap::from([(
            SHEETS.to_string(),
            crate::wire::Entries::from([(
                "costs/rows".to_string(),
                "r1 r3 r2 next=r4".to_string(),
            )]),
        )]));
        wire::write(&mut room.doc.transact_mut(), &Wire::changes(&Wire::default(), &rows));
        room.session.sync(&room.doc);
        room.settle(&[Pick::all(second)], true);
        assert_eq!(room.number("D1"), number(7.0));
    }

    #[test]
    fn a_style_stays_for_the_file_that_uses_it() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            let rule =
                json!([{"range": "A1:A3", "rule": "formula", "formula": "=A1>1", "style": "warn"}]);
            draft.part("sheets/plan.json").insert("conditional".into(), rule);
            draft.part("styles.json").insert("styles".into(), json!({"warn": {"bold": true}}));
            lines("D1 1  style:warn")(draft)
        });
        room.settle(&[Pick { id: id.clone(), part: range("D1") }], false);
        assert_eq!(room.places(0), ["sheets/plan.json"]);
        room.settle(&[Pick::all(id)], true);
        assert!(room.session.styles().contains_key("warn"));
    }

    #[test]
    fn a_function_is_not_a_name_and_an_error_is_not_a_sheet() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            let names = draft.book["names"].as_array_mut().unwrap();
            names.push(json!({"name": "Year", "ref": "Plan!$A$1"}));
            names.push(json!({"name": "Twice", "ref": "=LAMBDA(x,x*2)"}));
            lines("D1 =YEAR(45000)\nD5 =IF(A1=1,#DIV/0!,2)\nC1 =Twice(4)")(draft)
        });
        let done = room
            .settle(&["D1", "D5", "C1"].map(|a1| Pick { id: id.clone(), part: range(a1) }), true);
        let why: Vec<&str> = done.skipped.iter().map(|(_, _, why)| why.as_str()).collect();
        assert_eq!(
            (done.done.len(), why),
            (1, vec!["It uses Twice, which is only suggested so far"])
        );
        assert_eq!(room.number("D5"), number(2.0));
        for name in ["name:/year", "name:/twice"] {
            room.settle(&[Pick { id: id.clone(), part: Part::Key(name.into()) }], false);
        }
        room.settle(&[Pick { id, part: range("D1") }], true);
        assert_eq!(room.number("D1"), number(2023.0));
    }

    #[test]
    fn writing_over_a_suggestion_with_a_range_that_is_too_large_is_quick() {
        let mut room = plan();
        let id = room.suggest(lines("A1 1  @input"));
        room.edit(|draft| {
            draft.part(&file(&id))["changes"][0]["range"] = "A1:XFD1048576".into();
            Ok(())
        });
        room.suggest(lines("A1 2  @input"));
        assert_eq!(room.session.suggestions().len(), 2);
    }

    #[test]
    fn a_suggestion_that_is_gone_is_not_named() {
        let mut room = plan();
        room.suggest(|draft| {
            format("rides", "0.0")(draft)?;
            lines("A1 90  @input fmt:rides")(draft)
        });
        let next = room.propose(None, |draft| {
            format("rides", "0.00")(draft)?;
            lines("A1 91  @input fmt:rides")(draft)
        });
        let next = next.unwrap();
        assert_eq!((next.also.len(), next.places), (0, vec!["Plan!A1".into()]));
        assert_eq!(room.session.suggestions().len(), 1);
    }

    #[test]
    fn random_numbers_are_not_what_a_suggestion_does() {
        let mut room = room(&files(
            &[(
                "plan",
                "# sheet: Plan\nA1 =RAND()\nA2 =Chance+1\nA3 =A2*2  @check\nA4 =NOW()\nA5 1\nA6 =A5\n",
            )],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "names": [{"name": "Chance", "ref": "=RAND()"}],
                "watched": ["Plan!A1", "Plan!A3", "Plan!A4", "Plan!A6"]}),
        ));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let out = room.propose(None, lines("B1 1")).unwrap();
        assert_eq!(out.impact.watched, []);
        let out = room.propose(None, lines("A5 2")).unwrap();
        assert_eq!(out.impact.watched.len(), 1, "{:?}", out.impact);
    }

    #[test]
    fn a_name_and_a_table_never_share_a_name() {
        let table = |name: &str| json!({"version": 1, "name": name, "ref": "Plan!A1:B3", "columns": ["a", "b"]});
        let mut room = plan();
        let name = room.suggest(|draft| {
            draft.book["names"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "Trips", "ref": "Plan!$A$1"}));
            Ok(())
        });
        room.by_ana(&name, |other| {
            other["changes"] =
                json!([{"kind": "file", "file": "tables/t.json", "after": table("trips")}]);
        });
        let both = [Pick::all(name.clone()), Pick::all("s-ana")];
        assert_eq!(room.settle(&both, true).done.len(), 1);
        let left = room.session.suggestions();
        assert_eq!(
            left[0].changes[0]
                .stale
                .as_deref()
                .map(|why| why.starts_with("There is already a name or a table called")),
            Some(true)
        );
    }

    #[test]
    fn each_suggestion_watches_its_own_outputs() {
        let mut room = plan();
        let watch = |name: &'static str| {
            move |draft: &mut Draft| {
                let list = draft.book["names"].as_array_mut().unwrap();
                list.push(json!({"name": name, "ref": "Plan!$A$1"}));
                draft.book["watched"].as_array_mut().unwrap().push(name.into());
                Ok(())
            }
        };
        let first = room.suggest(watch("Alpha"));
        let second = room.suggest(watch("Beta"));
        assert_eq!(room.places(0), ["the name Alpha", "the watched output Alpha"]);
        room.settle(&[Pick::all(first)], false);
        assert_eq!(room.settle(&[Pick::all(second)], true).skipped, []);
        assert_eq!(room.session.files().book["watched"], json!(["Total", "Plan!A1", "Beta"]));
    }

    #[test]
    fn a_new_row_never_takes_the_place_of_one_below_the_last() {
        let mut before = plan();
        before.suggest(lines("C6 9\nD1 =C6"));
        // The file got a row while nothing had it open.
        let mut disk = before.session.files().clone();
        let text = PLAN.replace("r1..r5", "r1 r6 r2..r5");
        disk.sheets.insert("plan".into(), SheetCells::read(&text).0);
        let room = room(&disk);
        assert!(room.stale(0).iter().all(Option::is_some), "{:?}", room.stale(0));
    }

    #[test]
    fn a_dashboard_waits_for_its_chart_and_its_sheet() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            draft.add_sheet("Costs")?;
            draft.part("charts/profit.json").insert("categories".into(), "Plan!A1:A3".into());
            let tiles = json!([{"id": "a", "type": "chart", "chart": "profit"},
                {"id": "b", "type": "table", "source": "Total"}]);
            draft.part("dashboards/costs.json").insert("tiles".into(), tiles);
            Ok(())
        });
        let key = |key: &str| Pick { id: id.clone(), part: Part::Key(key.into()) };
        let board = "file:dashboards/costs.json";
        let why = |done: Settled| done.skipped.into_iter().map(|(_, _, why)| why).next();
        let done = room.settle(&[key("sheet:costs"), key(board)], true);
        let chart = "It uses charts/profit.json, which is only suggested so far";
        assert_eq!(why(done).as_deref(), Some(chart));
        assert_eq!(room.settle(&[key("file:charts/profit.json"), key(board)], true).skipped, []);
    }

    #[test]
    fn a_range_can_name_its_sheet_twice() {
        let mut room = plan();
        let id = room.suggest(lines("D1 =SUM(Plan!A1:Plan!A2)"));
        assert_eq!(room.settle(&[Pick::all(id)], true).skipped, []);
    }

    #[test]
    fn a_suggested_watched_output_can_be_taken_back_after_rows_moved() {
        let mut room = plan();
        let watch = |outputs: Value| {
            move |draft: &mut Draft| {
                draft.book.insert("watched".into(), outputs);
                Ok(())
            }
        };
        room.suggest(watch(json!(["Total", "Plan!A1", "Plan!A3"])));
        room.set_rows("r1 r2 r6 r3..r5 next=r7");
        assert_eq!(room.places(0), ["the watched output Plan!A4"]);
        let back = room.propose(None, watch(json!(["Total", "Plan!A1"]))).unwrap();
        assert_eq!(back.id, None);
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn another_code_for_a_format_of_the_kit_is_a_change_of_its_own() {
        let mut room = plan();
        room.suggest(lines("A1 90  @input fmt:integer"));
        let next = room.propose(None, format("integer", "0.00")).unwrap();
        assert_eq!(next.places, ["the number format integer"]);
        assert!(next.id.is_some());
        assert_eq!(room.places(0), ["Plan!A1"]);
    }

    #[test]
    fn a_sheet_can_be_suggested_beside_one_that_no_list_names() {
        let extra = "# sheet: Extra\nA1 1\n";
        let mut room = room(&files(
            &[("plan", PLAN), ("zebra", extra)],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        ));
        let out = room.propose(None, |draft| draft.add_sheet("Costs").map(|_| ())).unwrap();
        assert_eq!(out.places, ["the sheet Costs"]);
    }

    #[test]
    fn the_impact_keeps_the_moves_beside_a_random_cell_and_those_of_the_time() {
        let mut room = room(&files(
            &[(
                "plan",
                "# sheet: Plan\nA1 1\nB1 =A1*2\nB2 =RAND()\nB3 =INT(NOW ())*A1\nB4 =NOW()\n",
            )],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "watched": ["Plan!B1:B4"]}),
        ));
        let moved = |out: Suggested| -> Vec<String> {
            out.impact.watched.into_iter().map(|moved| moved.name).collect()
        };
        assert_eq!(moved(room.propose(None, lines("A1 3")).unwrap()), ["Plan!B1", "Plan!B3"]);
        let look = room.propose(None, lines("D9 1  @input")).unwrap();
        assert_eq!(moved(look), Vec::<String>::new());
    }

    #[test]
    fn the_impact_sees_what_hidden_rows_do_beside_the_time() {
        let room = room(&files(
            &[(
                "plan",
                "# sheet: Plan\nA1 1\nA2 2\nB1 =SUBTOTAL(109,A1:A2)*(1+0*NOW())\nB2 =NOW()\n",
            )],
            // A name that only looks like the function makes nothing move.
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}],
                "names": [{"name": "Label", "ref": "=\"Subtotals\""}],
                "watched": ["Plan!B1:B2"]}),
        ));
        let mut after = room.session.shadow().unwrap();
        let mut draft = Draft::new(&room.session);
        let settings = json!({"version": 1, "rows": [{"range": "2", "hidden": true}]});
        draft.parts.insert("sheets/plan.json".into(), Some(settings));
        after.try_out(&draft.changes());
        let moved = room.session.impact(&after).watched;
        assert_eq!(moved.iter().map(|moved| &moved.name).collect::<Vec<_>>(), ["Plan!B1"]);
        assert_eq!(moved[0].after, CellValue::Number(1.0));
    }

    #[test]
    fn a_table_and_what_uses_its_new_name_are_taken_together() {
        let table = |name: &str| json!({"version": 1, "name": name, "ref": "Plan!A1:B3", "columns": ["a", "b"]});
        let mut room = plan();
        room.edit(|draft| {
            draft.parts.insert("tables/t.json".into(), Some(table("Trips")));
            Ok(())
        });
        let id = room.suggest(|draft| {
            draft.parts.insert("tables/t.json".into(), Some(table("Rides")));
            lines("D1 =SUM(Rides[a])")(draft)
        });
        assert_eq!(room.settle(&[Pick::all(id)], true).skipped, []);

        // A name can go to a table that takes its place.
        let id = room.suggest(|draft| {
            draft.book["names"].as_array_mut().unwrap().clear();
            draft.book["watched"].as_array_mut().unwrap().remove(0);
            draft.parts.insert("tables/total.json".into(), Some(table("Total")));
            Ok(())
        });
        assert!(room.stale(0).iter().all(Option::is_none), "{:?}", room.stale(0));
        let alone = Pick { id: id.clone(), part: Part::Key("file:tables/total.json".into()) };
        let why = "There is already a name or a table called Total";
        assert_eq!(room.settle(&[alone], true).skipped[0].2, why);
        assert_eq!(room.settle(&[Pick::all(id)], true).skipped, []);
    }

    #[test]
    fn a_name_that_is_called_has_to_be_there() {
        let mut room = plan();
        let twice = json!([{"name": "Twice", "ref": "=LAMBDA(x,x*2)"}]);
        let names = |names: Value| {
            move |draft: &mut Draft| {
                draft.book.insert("names".into(), names);
                Ok(())
            }
        };
        room.edit(names(twice));
        let id = room.suggest(lines("C1 =Twice(4)"));
        room.edit(names(json!([])));
        let done = room.settle(&[Pick::all(id)], true);
        assert_eq!(done.skipped[0].2, "It uses Twice, which is not there");
    }

    #[test]
    fn a_dashboard_waits_for_the_table_of_its_filter() {
        let mut room = plan();
        let id = room.suggest(|draft| {
            let table =
                json!({"version": 1, "name": "Trips", "ref": "Plan!A1:B3", "columns": ["a", "b"]});
            draft.parts.insert("tables/t.json".into(), Some(table));
            let filter = json!([{"cell": "Plan!D1", "control": "choice", "columns": ["Trips[a]"]}]);
            draft.part("dashboards/plan.json").insert("filters".into(), filter);
            Ok(())
        });
        let board = Pick { id, part: Part::Key("file:dashboards/plan.json".into()) };
        let done = room.settle(&[board], true);
        assert_eq!(done.skipped[0].2, "It uses Trips, which is only suggested so far");
    }

    /// Fails for good on a formula, as the library can, until it is loaded without it.
    struct Fragile {
        inner: Box<dyn CalcEngine>,
        broken: bool,
    }

    impl CalcEngine for Fragile {
        fn load(&mut self, book: &CalcBook) -> Result<(), CalcError> {
            let mut cells = book.sheets.iter().flat_map(|sheet| &sheet.cells);
            self.broken = cells.any(|(_, input)| format!("{input:?}").contains("BREAK"));
            self.inner.load(book)
        }

        fn set_cells(&mut self, edits: &[CellEdit]) -> Result<(), CalcError> {
            self.broken |= edits.iter().any(|edit| format!("{edit:?}").contains("BREAK"));
            self.inner.set_cells(edits)
        }

        fn recalculate(&mut self) -> Result<Recalculation, CalcError> {
            match self.broken {
                true => Err(CalcError::Engine("It failed.".into())),
                false => self.inner.recalculate(),
            }
        }

        fn value(&self, at: CellRef) -> Result<CellValue, CalcError> {
            self.inner.value(at)
        }

        fn precedents(&self, at: CellRef) -> Result<Vec<RangeRef>, CalcError> {
            self.inner.precedents(at)
        }

        fn dependents(&self, at: CellRef) -> Result<Vec<CellRef>, CalcError> {
            self.inner.dependents(at)
        }

        fn shadow(&self) -> Result<Box<dyn CalcEngine>, CalcError> {
            let inner = match self.broken {
                true => Box::new(sheet_calc::Engine::new()),
                false => self.inner.shadow()?,
            };
            Ok(Box::new(Self { inner, broken: self.broken }))
        }

        fn another(&self) -> Box<dyn CalcEngine> {
            self.inner.another()
        }
    }

    #[test]
    fn what_mends_a_workbook_that_cannot_be_calculated_can_be_suggested() {
        let text = "# sheet: Plan\nA1 =BREAK()\nA2 =TODAY()\n";
        let files = files(
            &[("plan", text)],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}], "watched": ["Plan!A1"]}),
        );
        let mut room = room(&files);
        let inner = Box::new(sheet_calc::Engine::new());
        let calc = Box::new(Fragile { inner, broken: false });
        room.session = Session::new("t", SheetKit::neutral(), calc);
        room.session.sync(&room.doc);
        assert!(room.session.calc_problem().is_some());
        let out = room.propose(None, lines("A1 5  @input")).unwrap();
        // There is nothing to compare with, and it says so.
        assert_eq!((out.impact.problem.is_some(), out.impact.watched.len()), (true, 0));
        assert_eq!(room.session.suggested().unwrap().value("plan", at("A1")), number(5.0));
        room.settle(&[Pick::all(out.id.unwrap())], true);
        assert_eq!((room.session.calc_problem(), room.number("A1")), (None, number(5.0)));
    }
}
