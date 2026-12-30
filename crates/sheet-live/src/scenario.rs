//! Scenarios: named sets of input overrides, kept in `scenarios/<id>.json`. A scenario never touches
//! the sheets. [`Session::with_scenario`] gives a copy of the workbook with its values typed in.

use std::cell::RefCell;

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_model::calc::CellRef;
use sheet_model::cells::{CellLine, Content};
use sheet_model::entry::{self, Locale};
use sheet_model::files::{self, InputValue};
use sheet_model::{CellPos, CellRange, CellValue, Role};
use sheet_trace::Case;
use yrs::TransactionMut;

use crate::build::{given, read_args, read_value, run};
use crate::route::Call;
use crate::session::{Draft, Place, Refused, Session};
use crate::target::{self, Target};

const FOLDER: &str = "scenarios/";
/// The inputs one scenario may change.
const MOST_INPUTS: usize = 200;
/// The longest name Excel takes for a scenario.
const LONGEST_NAME: usize = 255;
/// What the workbook as it stands is called beside its scenarios.
pub const BASE: &str = "Base";

/// The file of a scenario.
fn file(id: &str) -> String {
    format!("{FOLDER}{id}.json")
}

/// One input and the value a scenario gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub sheet: String,
    pub cell: CellPos,
    pub content: Content,
}

/// A scenario as it stands in the workbook now.
#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    pub id: String,
    pub name: String,
    pub note: Option<String>,
    pub inputs: Vec<Input>,
    /// Why it cannot be calculated as written, one line for each value that has no place.
    pub problems: Vec<String>,
}

pub(crate) fn content(value: &InputValue) -> Content {
    match value {
        InputValue::Number(n) => Content::Number(*n),
        InputValue::Bool(b) => Content::Bool(*b),
        InputValue::Text(text) => Content::Text(text.as_str().into()),
        InputValue::Date { date, .. } => Content::Date(*date),
    }
}

/// The value as the scenario's file has it, or none for what is not a value to type.
pub(crate) fn file_value(content: &Content) -> Option<Value> {
    Some(match content {
        Content::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => json!(*n as i64),
        Content::Number(n) => json!(n),
        Content::Bool(b) => json!(b),
        Content::Text(text) => json!(text.as_str()),
        Content::Date(date) => json!({ "date": date }),
        Content::Blank | Content::Error(_) | Content::Formula(_) => return None,
    })
}

impl Session {
    /// The one cell a text means, when a scenario can give it a value: it holds no formula.
    pub fn input(&self, text: &str) -> Result<Target, Refused> {
        self.as_input(text, target::resolve(self, text)?)
    }

    /// The cell of an override. One that is kept by the ids of its row and column is followed when they
    /// move.
    fn overridden(&self, text: &str, id: Option<&str>) -> Result<Target, Refused> {
        if text.contains("#REF!") {
            return Err(Refused(
                "The cell of an input is no longer there. Take the input out by giving `#REF!` the \
                 value null."
                    .into(),
            ));
        }
        let Some(id) = id else { return target::resolve(self, text) };
        let gone = || Refused(format!("The cell that was {text} is no longer there."));
        let (sheet, key) = id.split_once('/').ok_or_else(gone)?;
        self.index(sheet).ok_or_else(gone)?;
        let pos = self.wire.axes(sheet).pos(key).ok_or_else(gone)?;
        Ok(Target { sheet: sheet.to_string(), range: CellRange::cell(pos) })
    }

    fn as_input(&self, text: &str, at: Target) -> Result<Target, Refused> {
        let place = self.address(&at.sheet, at.range);
        if at.range.start != at.range.end {
            return Err(Refused(format!("`{text}` is {place}, and an input is one cell.")));
        }
        let pos = at.range.start;
        // What a linked source or a pivot shows looks typed, and is typed nowhere.
        let mut blocks = self.blocks().iter().filter(|block| block.at.sheet == at.sheet);
        if let Some(block) = blocks.find(|block| block.cells.contains_key(&pos)) {
            return Err(self.not_over(block));
        }
        let line = self.cells(&at.sheet).get(&pos);
        let blank = line.is_none_or(|line| line.content == Content::Blank);
        if let Some(CellLine { content: Content::Formula(formula), .. }) = line {
            return Err(Refused(format!(
                "{place} holds the formula {formula}, not an input. Change the inputs it reads: explain \
                 lists them."
            )));
        }
        if blank && self.value(&at.sheet, pos) != CellValue::Blank {
            return Err(Refused(format!(
                "{place} is filled by a formula elsewhere, so it is not an input."
            )));
        }
        Ok(at)
    }

    /// The scenarios, in the order they were made. Those that say none come first, by their files.
    pub fn scenarios(&self) -> Vec<Scenario> {
        let parts = self.files().parts.iter();
        let parts = parts.filter_map(|(path, value)| {
            Some((path.strip_prefix(FOLDER)?.strip_suffix(".json")?, value))
        });
        let mut all: Vec<_> = parts.collect();
        all.sort_by_key(|(_, value)| order(value));
        all.into_iter().map(|(id, value)| self.read_scenario(id, value)).collect()
    }

    /// The scenarios for an export, with the place and the value of each input.
    pub fn cases(&self) -> Vec<Case> {
        let value = |content| match content {
            Content::Number(n) => CellValue::Number(n),
            Content::Bool(b) => CellValue::Bool(b),
            Content::Text(text) => CellValue::Text(text.into()),
            Content::Date(date) => CellValue::Number(date.serial()),
            Content::Error(error) => CellValue::Error { error },
            Content::Blank | Content::Formula(_) => CellValue::Blank,
        };
        let case = |one: Scenario| {
            let inputs = one.inputs.into_iter().filter_map(|input| {
                let sheet = self.index(&input.sheet)?;
                Some((CellRef { sheet, cell: input.cell }, value(input.content)))
            });
            Case {
                name: one.name,
                note: one.note,
                inputs: inputs.collect(),
                problem: (!one.problems.is_empty()).then(|| one.problems.join(" ")),
            }
        };
        self.scenarios().into_iter().map(case).collect()
    }

    fn read_scenario(&self, id: &str, value: &Value) -> Scenario {
        let mut out = Scenario {
            id: id.to_string(),
            name: value.get("name").and_then(Value::as_str).unwrap_or(id).to_string(),
            note: value.get("note").and_then(Value::as_str).map(str::to_string),
            inputs: Vec::new(),
            problems: Vec::new(),
        };
        let read: files::Scenario = match serde_json::from_value(value.clone()) {
            Ok(read) => read,
            Err(why) => {
                out.problems.push(format!("{} does not read: {why}.", file(id)));
                return out;
            }
        };
        for item in &read.overrides {
            let at = self.overridden(&item.cell, item.id.as_deref());
            match at.and_then(|at| self.as_input(&item.cell, at)) {
                Ok(Target { sheet, range }) => {
                    let cell = range.start;
                    if out.inputs.iter().any(|i| i.sheet == sheet && i.cell == cell) {
                        let place = self.address(&sheet, range);
                        out.problems.push(format!("It gives {place} two values."));
                        continue;
                    }
                    out.inputs.push(Input { sheet, cell, content: content(&item.value) });
                }
                Err(why) => out.problems.push(why.0),
            }
        }
        out
    }

    /// The scenario with this name, whatever the case, or with this id.
    pub fn scenario(&self, name: &str) -> Result<Scenario, Refused> {
        if let Some(found) = self.scenario_named(name) {
            return Ok(found);
        }
        let all = self.scenarios();
        if let Some(found) = all.iter().find(|s| s.id == name.trim()) {
            return Ok(found.clone());
        }
        Err(self.no_scenario(name))
    }

    /// By its name alone. An id keeps the first name of a scenario, which another may have now.
    fn scenario_named(&self, name: &str) -> Option<Scenario> {
        let lower = name.trim().to_lowercase();
        self.scenarios().into_iter().find(|s| s.name.to_lowercase() == lower)
    }

    fn no_scenario(&self, name: &str) -> Refused {
        let all = self.scenarios();
        let names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
        Refused(match names.is_empty() {
            true => format!(
                "There is no scenario `{name}`; the workbook has none yet. Make one with set_scenario."
            ),
            false => {
                format!("There is no scenario `{name}`. The scenarios are {}.", names.join(", "))
            }
        })
    }

    /// A copy of the workbook with these values typed in, calculated.
    pub fn with_inputs(&self, inputs: &[Input]) -> Result<Session, Refused> {
        let mut copy = self.shadow()?;
        let mut draft = Draft::new(self);
        for Input { sheet, cell, content } in inputs {
            let mut line = self.cells(sheet).get(cell).cloned();
            let line = line.get_or_insert_with(|| CellLine::new(Content::Blank));
            line.content = content.clone();
            let sheet = draft.sheet(sheet).ok_or_else(|| Refused("Its sheet is gone.".into()))?;
            sheet.put(*cell, Some(line.clone()));
        }
        let changes = draft.changes();
        copy.try_out(&changes);
        Ok(copy)
    }

    /// The workbook as a scenario has it. Refused when one of its values has no place any more, since
    /// the numbers would then be another case than its name says.
    pub fn with_scenario(&self, scenario: &Scenario) -> Result<Session, Refused> {
        if !scenario.problems.is_empty() {
            return Err(Refused(format!(
                "The scenario {} cannot be calculated: {}",
                scenario.name,
                scenario.problems.join(" ")
            )));
        }
        self.with_inputs(&scenario.inputs)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetScenario {
    name: String,
    rename: Option<String>,
    #[serde(default, deserialize_with = "given")]
    note: Option<Option<String>>,
    #[serde(default)]
    inputs: Vec<Given>,
    #[serde(default)]
    remove: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Given {
    cell: String,
    value: Value,
}

/// What the call changes, once it is read against the workbook.
struct Ready {
    /// The id of the scenario, and whether it is there already.
    id: String,
    there: bool,
    /// Each input, how the file names it, and its value there. No value takes the override away.
    inputs: Vec<(Target, String, Option<Value>)>,
}

/// How the file names an input: by its defined name, which follows the cell when rows move.
fn spelled(session: &Session, at: &Target) -> String {
    let named = session.names().into_iter().filter(|name| name.sheet.is_none()).find(|name| {
        let refers = name.refers.strip_prefix('=').unwrap_or(&name.refers);
        target::plain(session, refers).is_ok_and(|to| to == *at)
            // A sheet can have a name of its own that is spelled the same.
            && target::resolve(session, &name.name).is_ok_and(|to| to == *at)
    });
    named.map_or_else(|| session.address(&at.sheet, at.range), |name| name.name)
}

/// The value for an input, refused where it would not mean what the cell holds now.
fn value_for(session: &Session, at: &Target, given: &Given) -> Result<Option<Value>, Refused> {
    match read_value(&given.value) {
        Ok(None) => Ok(None),
        Ok(Some(content)) => fitting(session, at, &given.cell, &content).map(Some),
        Err(why) => Err(Refused(format!("The value for `{}` does not read: {why}.", given.cell))),
    }
}

/// A value as the file has it, when it is of the kind that the cell holds now.
fn fitting(session: &Session, at: &Target, cell: &str, new: &Content) -> Result<Value, Refused> {
    let wrong = |why: &str| Err(Refused(format!("The value for `{cell}` {why}.")));
    let Some(value) = file_value(new) else {
        return wrong(
            "has to be a number, a date, a text or true or false, not a formula, an error or nothing",
        );
    };
    let now = session.cells(&at.sheet).get(&at.range.start).map(|line| &line.content);
    match (now, new) {
        (Some(Content::Number(_)), Content::Number(_) | Content::Date(_))
        | (Some(Content::Date(_)), Content::Date(_))
        | (Some(Content::Text(_)), Content::Text(_))
        | (Some(Content::Bool(_)), Content::Bool(_))
        | (Some(Content::Blank | Content::Error(_)) | None, _) => Ok(value),
        (Some(Content::Number(_)), _) => {
            wrong("has to be a number, as the cell holds: 0.05, not \"5%\"")
        }
        (Some(Content::Date(_)), _) => {
            wrong("has to be a date such as 2027-01-31, as the cell holds")
        }
        (Some(Content::Bool(_)), _) => wrong("has to be true or false, as the cell holds"),
        (Some(_), _) => wrong("has to be a text, as the cell holds"),
    }
}

fn check_name(session: &Session, id: Option<&str>, name: &str) -> Result<(), Refused> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > LONGEST_NAME || name.contains(char::is_control) {
        return Err(Refused(format!(
            "A scenario's name is one line of 1 to {LONGEST_NAME} characters."
        )));
    }
    let lower = name.to_lowercase();
    if lower == BASE.to_lowercase() {
        return Err(Refused(format!(
            "{BASE} is the workbook as it stands, so a scenario needs another name."
        )));
    }
    let mut all = session.scenarios().into_iter();
    if let Some(other) = all.find(|s| Some(s.id.as_str()) != id && s.name.to_lowercase() == lower) {
        return Err(Refused(format!("There is already a scenario named {}.", other.name)));
    }
    Ok(())
}

/// Makes a scenario, changes one or takes one away. Its other inputs stay as they are.
pub fn set_scenario(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Result<Value, Refused> {
    let SetScenario { name, rename, note, inputs, remove } = read_args(args)?;
    let name = name.trim().to_string();
    if remove && (rename.is_some() || note.is_some() || !inputs.is_empty()) {
        return Err(Refused("Give `remove` alone with the scenario's name.".into()));
    }
    let ready: RefCell<Option<Ready>> = RefCell::default();
    let done = RefCell::new(String::new());
    let (mut out, with) = run(
        session,
        txn,
        call,
        |session| {
            let found = session.scenario_named(&name);
            if remove && found.is_none() {
                return Err(session.no_scenario(&name));
            }
            if found.is_none() || rename.is_some() {
                let id = found.as_ref().map(|s| s.id.as_str());
                check_name(session, id, rename.as_ref().unwrap_or(&name))?;
            }
            if found.is_none() && !inputs.iter().any(|input| !input.value.is_null()) {
                return Err(Refused(format!(
                    "There is no scenario `{name}` yet, so give the `inputs` it changes."
                )));
            }
            let mut places = Vec::new();
            let mut read: Vec<(Target, String, Option<Value>)> = Vec::new();
            for given in &inputs {
                // One that is no input any more can still be taken out.
                let at = match given.value.is_null() {
                    true => target::resolve(session, &given.cell),
                    false => session.input(&given.cell),
                };
                let at = match at {
                    Ok(at) => at,
                    Err(_) if given.value.is_null() => {
                        // It has no place any more, so its text in the file is all there is of it.
                        let nowhere = Target {
                            sheet: String::new(),
                            range: CellRange::cell(CellPos::new(1, 1)),
                        };
                        read.push((nowhere, given.cell.clone(), None));
                        continue;
                    }
                    Err(why) => return Err(why),
                };
                if read.iter().any(|(other, ..)| *other == at) {
                    let place = session.address(&at.sheet, at.range);
                    return Err(Refused(format!("The call gives {place} two values.")));
                }
                let value = value_for(session, &at, given)?;
                places.push(Place::Range(at.sheet.clone(), at.range));
                let spelled = match value {
                    Some(_) => spelled(session, &at),
                    None => given.cell.clone(),
                };
                read.push((at, spelled, value));
            }
            let taken = |id: &str| session.files().parts.contains_key(&file(id));
            let there = found.is_some();
            let id = found.map_or_else(|| target::new_id(&name, taken), |found| found.id);
            places.push(Place::Part(file(&id)));
            ready.replace(Some(Ready { id, there, inputs: read }));
            Ok(places)
        },
        |draft| {
            let Ready { id, there, inputs } = ready.take().expect("it was just read");
            if remove {
                draft.parts.insert(file(&id), None);
                return Ok(Vec::new());
            }
            let session = draft.session();
            let part = draft.part(&file(&id));
            if let Some(name) = rename.as_ref().or((!there).then_some(&name)) {
                part.insert("name".into(), name.trim().into());
            }
            if !there {
                part.insert("order".into(), last(session));
            }
            match &note {
                Some(Some(text)) if !text.trim().is_empty() => {
                    part.insert("note".into(), text.trim().into());
                }
                Some(_) => {
                    part.shift_remove("note");
                }
                None => {}
            }
            change_overrides(session, part, inputs)?;
            done.replace(id);
            Ok(Vec::new())
        },
    )?;
    let id = done.into_inner();
    let session = with.as_ref().unwrap_or(session);
    match session.scenarios().into_iter().find(|s| s.id == id) {
        Some(scenario) => out["scenario"] = describe(session, &scenario),
        None => out["removed"] = name.into(),
    }
    Ok(out)
}

fn change_overrides(
    session: &Session,
    part: &mut Json<String, Value>,
    inputs: Vec<(Target, String, Option<Value>)>,
) -> Result<(), Refused> {
    let list = part.entry("overrides").or_insert_with(|| json!([]));
    let Some(list) = list.as_array_mut() else {
        return Err(Refused(
            "`overrides` in the scenario's file is not a list. Repair the file.".into(),
        ));
    };
    for (at, spelled, value) in inputs {
        let text = |entry: &Value| {
            entry.get("ref").and_then(Value::as_str).unwrap_or_default().to_string()
        };
        let cell = |entry: &Value| {
            session.overridden(&text(entry), entry.get("id").and_then(Value::as_str)).ok()
        };
        let same = |entry: &Value| cell(entry).as_ref() == Some(&at);
        let Some(value) = value else {
            let before = list.len();
            if list.iter().any(same) {
                list.retain(|entry| !same(entry));
            } else {
                // One whose cell is gone has only its text in the file to go by.
                let lost = |entry: &Value| {
                    cell(entry).is_none() && text(entry).eq_ignore_ascii_case(&spelled)
                };
                list.retain(|entry| !lost(entry));
            }
            if list.len() == before {
                return Err(Refused(format!("The scenario does not change `{spelled}`.")));
            }
            continue;
        };
        let has_ids = session.files().sheets.get(&at.sheet).is_some_and(|sheet| {
            // Past the end of the sheet the address is all there is, as in a formula.
            crate::page::has_ids(sheet, at.range.start)
        });
        let id = (has_ids && spelled == session.address(&at.sheet, at.range))
            .then(|| format!("{}/{}", at.sheet, session.wire.axes(&at.sheet).key(at.range.start)));
        let mut new = json!({ "ref": spelled });
        if let Some(id) = id {
            new["id"] = id.into();
        }
        new["value"] = value;
        match list.iter_mut().find(|entry| same(entry)) {
            // Fields that only a newer version knows stay.
            Some(entry) => {
                let known = ["ref", "id", "value"];
                for (key, field) in entry.as_object().into_iter().flatten() {
                    if !known.contains(&key.as_str()) {
                        new[key] = field.clone();
                    }
                }
                *entry = new;
            }
            None => list.push(new),
        }
    }
    if list.is_empty() {
        return Err(Refused(
            "That leaves the scenario without inputs. Take it away with `remove` instead.".into(),
        ));
    }
    if list.len() > MOST_INPUTS {
        return Err(Refused(format!("A scenario changes {MOST_INPUTS} inputs at most.")));
    }
    Ok(())
}

/// A scenario for an answer: its inputs, each with what it is in the workbook and in the scenario.
pub fn describe(session: &Session, scenario: &Scenario) -> Value {
    let inputs = scenario.inputs.iter().map(|input| {
        let Input { sheet, cell, content } = input;
        let at = Target { sheet: sheet.clone(), range: CellRange::cell(*cell) };
        json!({
            "cell": spelled(session, &at),
            "at": session.address(sheet, at.range),
            "base": session.shown(sheet, *cell).text,
            "value": shows(session, input, content),
        })
    });
    let mut out = json!({ "name": scenario.name, "inputs": inputs.collect::<Vec<_>>() });
    if let Some(note) = &scenario.note {
        out["note"] = note.as_str().into();
    }
    if !scenario.problems.is_empty() {
        out["problems"] = json!(scenario.problems);
    }
    out
}

/// How a value shows once it is typed into its cell.
fn shows(session: &Session, at: &Input, content: &Content) -> String {
    let mut line = session.cells(&at.sheet).get(&at.cell).cloned();
    let line = line.get_or_insert_with(|| CellLine::new(Content::Blank));
    line.content = content.clone();
    let value = crate::wire::plain_value(content).unwrap_or_default();
    session.show(Some(line), &value).text
}

/// What a person does to scenarios on the page.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ScenarioEdit {
    /// Makes one with its first value. `at` is the input's cell, as [`Session::cell_key`] gives it.
    Add {
        name: String,
        at: String,
        text: String,
    },
    Rename {
        id: String,
        name: String,
    },
    /// An empty note takes it away.
    Note {
        id: String,
        note: String,
    },
    /// Gives an input a value, as typed. Nothing typed gives it back the workbook's own.
    Set {
        id: String,
        at: String,
        text: String,
    },
    /// Takes out the values that have no place any more.
    Clean {
        id: String,
    },
    Copy {
        id: String,
        name: String,
    },
    Remove {
        id: String,
    },
    /// Watches a result, or no longer.
    Follow {
        at: String,
        on: bool,
    },
}

/// The value typed for an input, or none when nothing is.
fn typed(
    session: &Session,
    at: &str,
    text: &str,
    locale: Locale,
) -> Result<(Target, String, Option<Value>), Refused> {
    let Some((sheet, cell)) = session.cell_at(at) else {
        return Err(Refused("The cell of this input is not there any more.".into()));
    };
    let at = Target { sheet, range: CellRange::cell(cell) };
    let address = session.address(&at.sheet, at.range);
    let spelled = spelled(session, &at);
    if text.trim().is_empty() {
        return Ok((at, spelled, None));
    }
    let at = session.as_input(&address, at)?;
    let line = session.cells(&at.sheet).get(&at.range.start);
    let content = match line.map(|line| &line.content) {
        // What looks like a number is a text here as well. The mark that says so is not part of it.
        Some(Content::Text(_)) => Content::Text(text.strip_prefix('\'').unwrap_or(text).into()),
        _ => {
            let format = line.and_then(|line| line.format.as_ref());
            entry::read(text, format.and_then(|name| session.format(name)), locale).content
        }
    };
    let value = fitting(session, &at, &address, &content)?;
    Ok((at, spelled, Some(value)))
}

fn order(value: &Value) -> u64 {
    value.get("order").and_then(Value::as_u64).unwrap_or(0)
}

/// The place after all the others, so that a new one never comes in between.
fn last(session: &Session) -> Value {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with(FOLDER));
    (parts.map(|(_, value)| order(value)).max().unwrap_or(0) + 1).into()
}

fn unread(id: &str, why: &dyn std::fmt::Display) -> Refused {
    Refused(format!("{} does not read: {why}. Repair the file, or delete the scenario.", file(id)))
}

/// The first formulas with the output role, which are followed while nothing is watched.
fn by_role(session: &Session) -> Vec<Target> {
    let is_output = |line: &CellLine| {
        line.role == Some(Role::Output) && matches!(line.content, Content::Formula(_))
    };
    let on = |sheet: &String| {
        let cells = session.cells(sheet).iter().filter(|(_, line)| is_output(line));
        cells
            .map(|(pos, _)| Target { sheet: sheet.clone(), range: CellRange::cell(*pos) })
            .collect()
    };
    session.order().iter().flat_map(|sheet| -> Vec<Target> { on(sheet) }).take(12).collect()
}

/// Does one thing to the scenarios for a person.
pub(crate) fn edit(draft: &mut Draft, edit: ScenarioEdit, locale: Locale) -> Result<(), Refused> {
    let session = draft.session();
    let find = |id: &str| {
        let found = session.scenarios().into_iter().find(|s| s.id == id);
        found.ok_or_else(|| Refused("This scenario is not there any more.".into()))
    };
    let taken = |id: &str| session.files().parts.contains_key(&file(id));
    match edit {
        ScenarioEdit::Add { name, at, text } => {
            check_name(session, None, &name)?;
            let input = typed(session, &at, &text, locale)?;
            if input.2.is_none() {
                return Err(Refused("A new scenario needs a value for one input.".into()));
            }
            let part = draft.part(&file(&target::new_id(&name, taken)));
            part.insert("name".into(), name.trim().into());
            part.insert("order".into(), last(session));
            change_overrides(session, part, vec![input])?;
        }
        ScenarioEdit::Rename { id, name } => {
            find(&id)?;
            check_name(session, Some(&id), &name)?;
            draft.part(&file(&id)).insert("name".into(), name.trim().into());
        }
        ScenarioEdit::Note { id, note } => {
            find(&id)?;
            let part = draft.part(&file(&id));
            match note.trim() {
                "" => drop(part.shift_remove("note")),
                note => drop(part.insert("note".into(), note.into())),
            }
        }
        ScenarioEdit::Set { id, at, text } => {
            let scenario = find(&id)?;
            let input = typed(session, &at, &text, locale)?;
            let (at, _, value) = &input;
            let is = |i: &Input| i.sheet == at.sheet && i.cell == at.range.start;
            if value.is_none() {
                if !scenario.inputs.iter().any(is) {
                    return Ok(());
                }
                if scenario.inputs.len() == 1 && scenario.problems.is_empty() {
                    return Err(Refused(format!(
                        "{} changes only this input. Delete the scenario instead.",
                        scenario.name
                    )));
                }
            }
            change_overrides(session, draft.part(&file(&id)), vec![input])?;
        }
        ScenarioEdit::Clean { id } => {
            let scenario = find(&id)?;
            let part = draft.part(&file(&id));
            if let Some(list) = part.get_mut("overrides").and_then(Value::as_array_mut) {
                let mut seen = Vec::new();
                list.retain(|entry| {
                    let text = entry.get("ref").and_then(Value::as_str).unwrap_or_default();
                    let id = entry.get("id").and_then(Value::as_str);
                    let at = session.overridden(text, id).and_then(|at| session.as_input(text, at));
                    let Ok(at) = at else { return false };
                    let value = entry.get("value").cloned().unwrap_or_default();
                    let kept =
                        serde_json::from_value::<InputValue>(value).is_ok() && !seen.contains(&at);
                    if kept {
                        seen.push(at);
                    }
                    kept
                });
                if list.is_empty() {
                    return Err(Refused(format!(
                        "None of the inputs of {} can be used any more. Delete the scenario instead.",
                        scenario.name
                    )));
                }
            }
            if let Err(why) = serde_json::from_value::<files::Scenario>(part.clone().into()) {
                return Err(unread(&id, &why));
            }
        }
        ScenarioEdit::Copy { id, name } => {
            find(&id)?;
            check_name(session, None, &name)?;
            let mut copy = session.files().parts[&file(&id)].clone();
            let Some(fields) = copy.as_object_mut() else {
                return Err(unread(&id, &"it holds no scenario"));
            };
            fields.insert("name".into(), name.trim().into());
            fields.insert("order".into(), last(session));
            draft.parts.insert(file(&target::new_id(&name, taken)), Some(copy));
        }
        ScenarioEdit::Remove { id } => {
            find(&id)?;
            draft.parts.insert(file(&id), None);
        }
        ScenarioEdit::Follow { at, on } => {
            let Some((sheet, cell)) = session.cell_at(&at) else {
                return Err(Refused("The cell of this output is not there any more.".into()));
            };
            let at = Target { sheet, range: CellRange::cell(cell) };
            let watched = session.watched();
            let mut list = draft.book.get("watched").and_then(Value::as_array).cloned();
            let list = list.get_or_insert_default();
            if on {
                if watched.iter().any(|(_, to)| *to == at) {
                    return Err(Refused(format!(
                        "{} is an output already.",
                        spelled(session, &at)
                    )));
                }
                // The cells with the role stood in the list as long as nothing was watched.
                let role = if watched.is_empty() { by_role(session) } else { Default::default() };
                let others = role.into_iter().filter(|other| *other != at);
                list.extend(others.map(|other| spelled(session, &other).into()));
                list.push(spelled(session, &at).into());
            } else {
                let gone = |name: &str| watched.iter().any(|(had, to)| had == name && *to == at);
                list.retain(|item| !item.as_str().is_some_and(gone));
            }
            draft.book.insert("watched".into(), std::mem::take(list).into());
        }
    }
    Ok(())
}

impl Session {
    /// Names a cell by the ids of its sheet, row and column, so that it is still the same one after
    /// others moved.
    pub fn cell_key(&self, sheet: &str, cell: CellPos) -> String {
        format!("{sheet}/{}", self.wire.axes(sheet).key(cell))
    }

    /// Where the cell with this key is now, if it is.
    pub fn cell_at(&self, key: &str) -> Option<(String, CellPos)> {
        let (sheet, key) = key.split_once('/')?;
        self.index(sheet)?;
        Some((sheet.to_string(), self.wire.axes(sheet).pos(key)?))
    }

    /// A value of a scenario as it shows in its cell, and as a person would type it.
    pub fn input_texts(&self, input: &Input) -> (String, String) {
        let line = self.cells(&input.sheet).get(&input.cell);
        let format = line.and_then(|line| line.format.as_ref()).and_then(|name| self.format(name));
        (shows(self, input, &input.content), entry::show(&input.content, format))
    }
}
