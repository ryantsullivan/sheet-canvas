//! The scenarios of Excel's Scenario Manager.
//!
//! Excel keeps those of each sheet apart. Here one can change several sheets, so those of the same name
//! are one, as an export writes them.

use std::collections::{BTreeMap, BTreeSet};

use sheet_model::book::Book;
use sheet_model::cells::Content;
use sheet_model::files::{InputValue, Override, Scenario, V1};
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, Date, ErrorCode};

use crate::cells::{FROM_1904, Read};
use crate::workbook::{new_id, some};
use crate::xml::{Node, unescaped};

/// What the workbook as it stands is called beside its scenarios. No scenario can have the name.
const BASE: &str = "Base";
/// The note that an export gives its Base. The others then also hold what only sets a cell back.
const EXPORTED: &str = "The workbook as it was exported.";
/// The longest name of a scenario, in Excel as well.
const LONGEST: usize = 255;

/// A scenario of a sheet, as the file has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub name: String,
    pub note: Option<String>,
    /// The cells it changes, and what it types there.
    pub cells: Vec<(CellPos, String)>,
}

/// What a scenario does to a cell.
struct Change {
    at: CellPos,
    /// The value, or why there is none to give.
    value: Result<InputValue, &'static str>,
    /// Whether the cell holds it now.
    is_now: bool,
    /// What it types into a cell that was deleted, which has the address it had.
    gone: Option<String>,
    /// Whether the cell is among those in use, whose rows and columns have ids.
    is_used: bool,
}

struct Case {
    name: String,
    note: Option<String>,
    changes: Vec<Change>,
}

/// The scenarios of all sheets, while the file is read.
#[derive(Default)]
pub struct Scenarios {
    /// By the sheet's id, in the order of the file.
    sheets: Vec<(String, Vec<Case>)>,
    pub listed: BTreeMap<String, Vec<Listed>>,
}

impl Scenarios {
    /// Reads those of a sheet. `own` are its cells before any are filled.
    pub fn read(&mut self, sheet: &str, node: &Node, own: &Read, from_1904: bool) {
        let cells = &own.cells;
        let last_row = cells.keys().next_back().map_or(0, |at| at.row);
        let last_col = cells.keys().map(|at| at.col).max().unwrap_or(0);
        let mut cases = Vec::new();
        let mut listed = Vec::new();
        for one in node.all("scenario") {
            let name = unescaped(one.attr("name").unwrap_or_default());
            let name: String = name.split(char::is_control).collect::<Vec<_>>().join(" ");
            let name: String = name.trim().chars().take(LONGEST).collect();
            let note = one.attr("comment").map(unescaped).filter(|note| !note.trim().is_empty());
            let mut changes = Vec::new();
            let mut typed = Vec::new();
            for input in one.all("inputCells") {
                let text = unescaped(input.attr("val").unwrap_or_default());
                let at = input.attr("r").and_then(|at| at.parse::<CellPos>().ok());
                let is_gone = input.is_on("deleted") || at.is_none();
                let at = at.unwrap_or(CellPos::new(1, 1));
                if is_gone {
                    let value = Err("one of its cells is gone");
                    let gone = Some(text);
                    changes.push(Change { at, value, is_now: false, gone, is_used: false });
                    continue;
                }
                let now = cells.get(&at).map_or(&Content::Blank, |line| &line.content);
                let is_filled = |range: &CellRange| range.contains(at) && range.start != at;
                let is_filled = own.arrays.iter().any(is_filled);
                let is_day = matches!(now, Content::Date(_)) || own.days.contains(&at);
                let kind = match (is_day, own.texts.contains(&at)) {
                    (true, _) => Kind::Day { from_1904 },
                    (_, true) => Kind::Text,
                    _ => Kind::Any,
                };
                let value = match is_filled {
                    true => Err("it types over what a formula fills"),
                    false => value(&text, now, kind),
                };
                let is_now = match &value {
                    Ok(value) => is_same(value, now),
                    Err(_) if is_filled => false,
                    Err(_) if text.is_empty() => *now == Content::Blank,
                    Err(_) => ErrorCode::parse(&text).is_some_and(|e| *now == Content::Error(e)),
                };
                let is_used = at.row <= last_row && at.col <= last_col;
                changes.push(Change { at, value, is_now, gone: None, is_used });
                typed.push((at, number(&text).map_or(text, |n| n.to_string())));
            }
            listed.push(Listed { name: name.clone(), note: note.clone(), cells: typed });
            cases.push(Case { name, note, changes });
        }
        if !cases.is_empty() {
            self.sheets.push((sheet.to_string(), cases));
            self.listed.insert(sheet.to_string(), listed);
        }
    }

    /// Puts them in the workbook, once it has all its sheets and names, and says what there is to
    /// say. Gives the note about a Base that differs from the cells.
    pub fn put(self, book: &mut Book, notes: &mut Vec<String>) -> Option<String> {
        let mut made: Vec<(Scenario, Option<&'static str>)> = Vec::new();
        let mut moved = Vec::new();
        let is_taken = |name: &String| {
            let mut all = self.sheets.iter().flat_map(|(_, cases)| cases);
            all.any(|case| case.name.eq_ignore_ascii_case(name))
        };
        let plain = format!("{BASE} from Excel");
        let numbered = (2..).map(|n| format!("{BASE} from Excel {n}"));
        let mut names = std::iter::once(plain).chain(numbered);
        let other = names.find(|name| !is_taken(name)).expect("numbers never run out");
        for (sheet, mut cases) in self.sheets {
            let base = cases.iter().position(|case| is_base(&case.name));
            let is_ours = base.is_some_and(|at| cases[at].note.as_deref() == Some(EXPORTED));
            let mut is_left = false;
            if let Some(at) = base.filter(|_| is_ours) {
                // Every scenario of an export also sets back the cells of the others, so a deleted one
                // is in all of them.
                // Several can have one address, when what moved up was deleted as well.
                let gone = |case: &Case, at: CellPos| {
                    let own = case.changes.iter().filter(|change| change.at == at);
                    let mut own: Vec<_> = own.filter_map(|change| change.gone.clone()).collect();
                    own.sort();
                    own
                };
                let places = cases[at].changes.iter().filter(|own| own.gone.is_some());
                let places: BTreeSet<CellPos> = places.map(|own| own.at).collect();
                let set_back: Vec<_> =
                    places.into_iter().map(|own| (own, gone(&cases[at], own))).collect();
                for case in &mut cases {
                    for (at, texts) in &set_back {
                        if gone(case, *at) == *texts {
                            case.changes.retain(|own| own.at != *at || own.gone.is_none());
                        }
                    }
                }
            }
            if let Some(at) = base {
                if cases[at].changes.iter().all(|change| change.is_now) {
                    // It is the workbook itself.
                    cases.remove(at);
                    is_left = is_ours;
                } else {
                    moved.push(book.sheet_name(&sheet).to_string());
                    cases[at].name.clone_from(&other);
                }
            }
            for mut case in cases {
                if is_left && !case.changes.iter().all(|change| change.is_now) {
                    case.changes.retain(|change| !change.is_now);
                }
                add(&mut made, case, &sheet, book);
            }
        }
        let of_base = (!moved.is_empty()).then(|| {
            format!(
                "The scenario {BASE} has other values than the cells on {}. Somebody may have shown \
                 another scenario before the file was saved.",
                some(&moved)
            )
        });
        notes.extend(of_base.clone());
        let mut left = Vec::new();
        for (scenario, why) in made {
            let is_empty = scenario.overrides.is_empty();
            let why = why.or(is_empty.then_some("it changes nothing"));
            if let Some(why) = why {
                left.push(format!("{} ({why})", scenario.name));
                continue;
            }
            let id = new_id(&scenario.name, "scenario", |id| book.scenarios.contains_key(id));
            book.scenarios.insert(id, scenario);
        }
        if !left.is_empty() {
            notes.push(format!("Left out scenarios: {}.", some(&left)));
        }
        of_base
    }
}

/// Adds a sheet's part of a scenario, to the one of that name if another sheet has it.
fn add(made: &mut Vec<(Scenario, Option<&'static str>)>, case: Case, sheet: &str, book: &Book) {
    let name = if case.name.is_empty() { "Scenario".to_string() } else { case.name };
    let lower = name.to_lowercase();
    let at = made.iter().position(|(own, _)| own.name.to_lowercase() == lower);
    let at = at.unwrap_or_else(|| {
        let overrides = Vec::new();
        let new = Scenario {
            version: V1,
            name,
            note: None,
            order: None,
            overrides,
            other: Default::default(),
        };
        made.push((new, None));
        made.len() - 1
    });
    let (scenario, why) = &mut made[at];
    if scenario.note.is_none() {
        scenario.note = case.note;
    }
    for change in case.changes {
        let (cell, id) = place(book, sheet, &change);
        let value = match change.value {
            Ok(value) => value,
            // It empties an empty cell, or leaves an error as it is.
            Err(_) if change.is_now => continue,
            Err(reason) => {
                *why = why.or(Some(reason));
                continue;
            }
        };
        if scenario.overrides.iter().any(|own| own.cell == cell) {
            *why = why.or(Some("it gives a cell two values"));
        }
        scenario.overrides.push(Override { cell, id, value, other: Default::default() });
    }
}

fn is_base(name: &str) -> bool {
    name.eq_ignore_ascii_case(BASE)
}

/// How a scenario names a cell: by its defined name, or else by its address and ids.
fn place(book: &Book, sheet: &str, change: &Change) -> (String, Option<String>) {
    let at = change.at;
    let title = book.sheet_name(sheet);
    let names = &book.workbook.names;
    let named = names.iter().filter(|own| own.sheet.is_none()).find(|own| {
        let is_here = own.refers_to.parse::<SheetRange>().is_ok_and(|to| {
            to.sheet.eq_ignore_ascii_case(title) && to.range == CellRange::cell(at)
        });
        // A sheet can have a name of its own that is spelled the same.
        let is_it = |other: &&_| own.name.eq_ignore_ascii_case(other);
        is_here && names.iter().map(|other| &other.name[..]).filter(is_it).count() == 1
    });
    if let Some(own) = named {
        return (own.name.clone(), None);
    }
    let cell = SheetRange { sheet: title.to_string(), range: CellRange::cell(at) }.to_string();
    (cell, change.is_used.then(|| format!("{sheet}/r{}/c{}", at.row, at.col)))
}

fn number(text: &str) -> Option<f64> {
    let is_number =
        text.trim_start().starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    text.trim().parse().ok().filter(|n: &f64| is_number && n.is_finite())
}

/// What becomes of what is typed into a cell.
#[derive(Clone, Copy)]
enum Kind {
    Any,
    Day { from_1904: bool },
    Text,
}

/// What a scenario types into a cell, as Excel reads it there.
fn value(text: &str, now: &Content, kind: Kind) -> Result<InputValue, &'static str> {
    if matches!(now, Content::Formula(_)) {
        return Err("it types over a formula");
    }
    if text.is_empty() {
        return Err("it empties a cell");
    }
    let own = InputValue::Text(text.to_string());
    if matches!(kind, Kind::Text) {
        return Ok(own);
    }
    if ErrorCode::parse(text).is_some() {
        return Err("it types an error");
    }
    if let Some(n) = number(text) {
        return match (kind, now) {
            (Kind::Day { from_1904 }, _) => {
                let n = if from_1904 { n + FROM_1904 } else { n };
                let day = Date::from_serial(n);
                let day = day.map(|date| InputValue::Date { date, other: Default::default() });
                Ok(day.unwrap_or(InputValue::Number(n)))
            }
            // Files write TRUE as 1 as well.
            (_, Content::Bool(_)) => Ok(InputValue::Bool(n != 0.0)),
            _ => Ok(InputValue::Number(n)),
        };
    }
    let is = |word: &str| text.trim().eq_ignore_ascii_case(word);
    Ok(if is("true") || is("false") { InputValue::Bool(is("true")) } else { own })
}

fn is_same(value: &InputValue, now: &Content) -> bool {
    match (value, now) {
        (InputValue::Number(a), Content::Number(b)) => a == b,
        (InputValue::Bool(a), Content::Bool(b)) => a == b,
        (InputValue::Text(a), Content::Text(b)) => *b == *a,
        (InputValue::Date { date, .. }, Content::Date(b)) => date == b,
        _ => false,
    }
}
