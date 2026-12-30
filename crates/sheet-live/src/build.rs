//! What Claude's building tools do. Each one takes the version its caller last read, changes the
//! workbook in one step, and answers with what came of it.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};
use serde_json::{Map as Json, Value, json};
use sheet_kit::Theme;
use sheet_model::address::{MAX_COLS, MAX_ROWS, col_name, col_number};
use sheet_model::calc::Lines;
use sheet_model::cells::{CellLine, Content, MAX_FILL};
use sheet_model::edit::Look;
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellPos, CellRange, CellStyle, CellValue, Color, ErrorCode, Mark, Role, Words};
use sheet_model::{formula, link};
use yrs::TransactionMut;

use crate::fit;
use crate::page::{Read, Run, Write, headers};
use crate::read;
use crate::route::{self, Call};
use crate::session::{self, Draft, Moved, Place, Refused, Session};
use crate::suggest::Impact;
use crate::target::{self, Target};

/// The cells one write may hold.
const MOST_WRITTEN: usize = 50_000;
/// The values and errors an answer lists.
pub const MOST_ANSWERED: usize = 60;

pub(crate) type Done = Result<Value, Refused>;

pub(crate) fn refuse<T>(message: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(message.into()))
}

/// Tells `null`, which clears, from a field that is not there, which leaves alone.
pub(crate) fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    from: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(from).map(Some)
}

pub(crate) fn read_args<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, Refused> {
    serde_path_to_error::deserialize(args).map_err(|e| {
        let at = e.path().to_string();
        let at = if at == "." { String::new() } else { format!(" at `{at}`") };
        Refused(format!("The arguments do not read{at}: {}.", e.inner()))
    })
}

/// The formulas that give an error, everywhere.
pub(crate) fn errors(session: &Session) -> BTreeMap<(String, CellPos), ErrorCode> {
    let mut out = BTreeMap::new();
    for id in session.order() {
        for (pos, line) in session.cells(id) {
            if matches!(line.content, Content::Formula(_))
                && let CellValue::Error { error } = session.value(id, *pos)
            {
                out.insert((id.clone(), *pos), error);
            }
        }
    }
    out
}

/// Runs a change, or suggests it, and puts the answer together: the new version, how the changed
/// formulas show, the formulas that began to give an error, and the watched outputs that moved. Gives
/// the workbook with the suggestions on it as well, when it was one.
pub(crate) fn run(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    touches: impl FnOnce(&Session) -> Result<Vec<Place>, Refused>,
    change: impl FnOnce(&mut Draft) -> Result<Vec<Target>, Refused>,
) -> Result<(Value, Option<Session>), Refused> {
    let version = &call.version;
    if call.suggests() {
        session.sync_in(txn);
        // What the open suggestions do already is not this one's doing.
        let before = errors(session.suggested().as_ref().unwrap_or(session));
        let (changed, made) =
            session.propose(txn, version, (&call.why, &call.stamp), touches, change)?;
        let after = session.suggested()?;
        let mut out = answer(&after, &before, &changed, &made.impact.watched);
        out["suggestion"] = made.id.into();
        let more = made.places.len().saturating_sub(MOST_ANSWERED);
        out["suggested"] = made.places.into_iter().take(MOST_ANSWERED).collect();
        if more > 0 {
            out["moreSuggested"] = more.into();
        }
        if !made.also.is_empty() {
            out["alsoIn"] = made.also.into();
        }
        checked(&made.impact, &mut out);
        session.last_suggested = (session.version(), before);
        return Ok((out, Some(after)));
    }
    let before = RefCell::new(BTreeMap::new());
    let touched = RefCell::new(Vec::new());
    let there = session.building_from();
    let (changed, moved) = session.edit(
        txn,
        version,
        |session| {
            before.replace(errors(session));
            let places = touches(session)?;
            let known = |place: &Place| (place.clone(), route::is_new(session, place));
            touched.replace(places.iter().map(known).collect());
            Ok(places)
        },
        |draft| {
            let out = change(draft)?;
            let places: Vec<Place> =
                touched.borrow().iter().map(|(place, _)| place.clone()).collect();
            call.decide(&places, draft)?;
            Ok(out)
        },
    )?;
    session.sign(txn);
    session.built(there, &touched.into_inner());
    let out = answer(session, &before.borrow(), &changed, &moved);
    session.last_edit.errors = before.into_inner();
    Ok((out, None))
}

pub(crate) fn answer(
    session: &Session,
    before: &BTreeMap<(String, CellPos), ErrorCode>,
    changed: &[Target],
    moved: &[Moved],
) -> Value {
    let mut out = json!({ "version": session.version() });
    if let Some(problem) = session.calc_problem() {
        out["notCalculated"] = problem.into();
    }
    if !changed.is_empty() {
        let ranges = changed.iter().take(MOST_ANSWERED);
        out["changed"] = ranges.map(|at| session.address(&at.sheet, at.range)).collect();
    }
    let mut values = Json::new();
    let mut more = 0;
    for at in changed {
        let cells = session.cells(&at.sheet).range(at.range.start..=at.range.end);
        for (pos, line) in cells.filter(|(pos, _)| at.range.contains(**pos)) {
            if !matches!(line.content, Content::Formula(_)) {
                continue;
            }
            if values.len() < MOST_ANSWERED {
                let shown = session.shown(&at.sheet, *pos).text;
                values.insert(session.address(&at.sheet, CellRange::cell(*pos)), shown.into());
            } else {
                more += 1;
            }
        }
    }
    if !values.is_empty() {
        out["values"] = values.into();
    }
    if more > 0 {
        out["moreValues"] = more.into();
    }
    if let Value::Object(out) = &mut out {
        fallout(session, before, moved, out);
    }
    out
}

/// The formulas that began to give an error, and the watched outputs that moved.
fn fallout(
    session: &Session,
    before: &BTreeMap<(String, CellPos), ErrorCode>,
    moved: &[Moved],
    out: &mut Json<String, Value>,
) {
    let new: Vec<_> =
        errors(session).into_iter().filter(|(at, error)| before.get(at) != Some(error)).collect();
    if !new.is_empty() {
        let list = new.iter().take(MOST_ANSWERED).map(|((sheet, pos), error)| {
            let mut entry = json!({
                "cell": session.address(sheet, CellRange::cell(*pos)),
                "error": error.as_str(),
            });
            let at =
                session.index(sheet).map(|sheet| sheet_model::calc::CellRef { sheet, cell: *pos });
            if let Some(why) = at.and_then(|at| session.failed().get(&at)) {
                entry["why"] = why.as_str().into();
            }
            entry
        });
        out.insert("errors".into(), list.collect());
        if new.len() > MOST_ANSWERED {
            out.insert("moreErrors".into(), (new.len() - MOST_ANSWERED).into());
        }
    }
    if !moved.is_empty() {
        let list = moved.iter();
        let list =
            list.map(|m| json!({ "output": m.name, "from": m.shown_before, "to": m.shown_after }));
        out.insert("watchedMoved".into(), list.collect());
    }
}

/// Adds to an answer the formulas that began to give an error with the last change here.
pub fn add_errors(session: &Session, out: &mut Value) {
    if let Value::Object(out) = out {
        fallout(session, &session.last_edit.errors, &[], out);
    }
}

/// The checks that a suggestion would make fail, and why its numbers are not known.
pub(crate) fn checked(impact: &Impact, out: &mut Value) {
    let checks = &impact.checks;
    if checks.count > 0 {
        out["failingChecks"] = json!({ "count": checks.count, "first": checks.first });
    }
    if let Some(problem) = &impact.problem {
        out["notCalculated"] = problem.as_str().into();
    }
}

/// The same as [`settle`], for a change that was only suggested.
fn settle_suggested(session: &Session, out: &mut Value) {
    let id = out.get("suggestion").and_then(Value::as_str);
    let also = out.get("alsoIn").and_then(Value::as_array).into_iter().flatten();
    let also = also.filter_map(Value::as_str).map(str::to_string).collect();
    let impact = session.impact_now_of(id, also);
    // What was said a moment ago stands when it cannot be worked out again.
    let Ok(after) = session.after_suggestion(id) else { return };
    let Ok(impact) = impact else { return };
    crate::show::settle(&after, out);
    let Value::Object(fields) = &mut *out else { return };
    show_again(&after, fields);
    for key in ["watchedMoved", "failingChecks", "notCalculated"] {
        fields.shift_remove(key);
    }
    let (version, before) = &session.last_suggested;
    let is_last = fields.get("version").and_then(Value::as_str) == Some(version);
    // Without what there was before this change, the errors stand as they were said.
    let before = match is_last {
        true => {
            fields.shift_remove("errors");
            fields.shift_remove("moreErrors");
            before
        }
        false => &errors(&after),
    };
    fallout(&after, before, &impact.watched, fields);
    checked(&impact, out);
}

/// What the formulas of an answer show now.
fn show_again(session: &Session, out: &mut Json<String, Value>) {
    let Some(Value::Object(values)) = out.get_mut("values") else { return };
    for (at, text) in values {
        if let Ok(at) = target::resolve(session, at) {
            *text = session.shown(&at.sheet, at.range.start).text.into();
        }
    }
}

/// Brings an answer up to date, once the engine has read the data files that a change asks for.
pub fn settle(session: &Session, out: &mut Value) {
    if out.get("suggestion").is_some() {
        return settle_suggested(session, out);
    }
    crate::show::settle(session, out);
    // The version stays that of the edit: what a person did since is news to Claude.
    let Value::Object(out) = out else { return };
    show_again(session, out);
    // Another edit may have come in between, and then it is not known what this one did.
    let since = &session.last_edit;
    if out.get("version").and_then(Value::as_str) == Some(&since.version) {
        for key in ["errors", "moreErrors", "watchedMoved"] {
            out.shift_remove(key);
        }
        fallout(session, &since.errors, &session.moved(&since.watched), out);
    }
}

/// The parts of a look as a tool is given them.
#[derive(Debug, Default)]
struct Dress {
    role: Option<Option<String>>,
    format: Option<Option<String>>,
    style: Option<Option<String>>,
    link: Option<Option<String>>,
}

impl Dress {
    /// The look, once its names are known to exist. `made` holds the formats and styles that the same
    /// call defines.
    fn look(self, session: &Session, made: &Defined) -> Result<Look, Refused> {
        let role = match self.role {
            Some(Some(name)) => Some(Some(name.parse::<Role>().or_else(|()| {
                let all = Role::ALL.map(Role::name).join(", ");
                refuse(format!("`{name}` is not a role. The roles are {all}."))
            })?)),
            Some(None) => Some(None),
            None => None,
        };
        if let Some(Some(name)) = &self.format
            && !session.has_format(name)
            && !made.formats.contains_key(name)
        {
            let all: Vec<&str> = session.format_names().collect();
            return refuse(format!(
                "There is no number format `{name}`. Use one of {}, or name a new one with set_style's \
                 `formats`.",
                all.join(", ")
            ));
        }
        if let Some(Some(name)) = &self.style
            && !made.styles.contains_key(name)
        {
            let all: Vec<String> = session.styles().into_keys().collect();
            if !all.contains(name) {
                let has = match all.is_empty() {
                    true => "The workbook has none yet".to_string(),
                    false => format!("It has {}", all.join(", ")),
                };
                return refuse(format!(
                    "There is no style `{name}`. {has}; name a new one with set_style's `styles`."
                ));
            }
        }
        let link = match self.link {
            Some(Some(to)) => Some(Some(link::typed(&to).ok_or_else(|| {
                Refused(format!(
                    "`{to}` is not an address that a cell can link to. Give a web address, a mail \
                     address or cells such as `Plan!B4`."
                ))
            })?)),
            other => other,
        };
        // Words that were just written keep their looks, unless the whole cell leads somewhere now.
        let unlink = matches!(link, Some(Some(_)));
        Ok(Look { role, format: self.format, style: self.style, link, over: None, unlink })
    }
}

/// Number formats and styles that a call names.
#[derive(Debug, Default)]
struct Defined {
    formats: BTreeMap<String, String>,
    styles: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteRange {
    #[serde(default)]
    new_sheets: Vec<String>,
    #[serde(default)]
    blocks: Vec<Block>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    at: String,
    values: Value,
    #[serde(default, deserialize_with = "given")]
    role: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    format: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    style: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    link: Option<Option<String>>,
}

/// A value for a cell.
struct Given {
    content: Content,
    /// Whether the words of a cell that says the same already keep their looks. Markdown and `text` say
    /// that there are none.
    keeps: bool,
}

impl Given {
    fn read(value: &Value) -> Result<Option<Self>, String> {
        let content = read_value(value)?;
        Ok(content.map(|content| Self { content, keeps: value.is_string() }))
    }

    /// What a cell holds after this, given what it held.
    fn over(self, old: &Content) -> Content {
        match (&self.content, old) {
            (Content::Text(new), Content::Text(had)) if self.keeps && **new == **had => old.clone(),
            _ => self.content,
        }
    }
}

/// A block with its place found and its values read. No value leaves the cell alone.
struct Ready {
    at: Target,
    rows: Vec<Vec<Option<Given>>>,
    /// The one value is repeated over the whole range.
    repeat: bool,
    look: Look,
}

/// Where a block goes: a range of the workbook, or of a sheet the same call adds.
fn place(session: &Session, new: &[String], text: &str) -> Result<Target, Refused> {
    if let Some((Some(name), rest)) = target::split(text.trim())
        && let Some(sheet) = new.iter().find(|n| n.to_lowercase() == name.to_lowercase())
    {
        let Some(range) = target::range(rest) else {
            return refuse(format!("`{text}` is not a range. Write it such as Plan!B4:D9."));
        };
        return Ok(Target { sheet: new_sheet(sheet), range });
    }
    target::resolve(session, text)
}

/// Stands for a sheet that has no id yet. No id has a colon.
fn new_sheet(name: &str) -> String {
    format!("new:{}", name.to_lowercase())
}

pub(crate) fn read_value(value: &Value) -> Result<Option<Content>, String> {
    Ok(Some(match value {
        Value::Null => return Ok(None),
        Value::Bool(b) => Content::Bool(*b),
        Value::Number(n) => match n.as_f64().filter(|n| n.is_finite()) {
            Some(n) => Content::Number(n),
            None => return Err(format!("{n} is too large for a cell")),
        },
        Value::String(text) if text.is_empty() => Content::Blank,
        Value::String(text) if text.len() > 1 && text.starts_with('=') => {
            // Excel's files carry these prefixes, and its formula bar does not.
            Content::Formula(text.replace("_xlfn.", "").replace("_xlws.", ""))
        }
        Value::String(text) => match (text.parse(), ErrorCode::parse(text)) {
            (Ok(date), _) => Content::Date(date),
            (_, Some(error)) => Content::Error(error),
            _ => Content::Text(text.as_str().into()),
        },
        Value::Object(map) => match (map.len(), map.get("text"), map.get("md")) {
            (1, Some(Value::String(text)), _) => Content::Text(text.as_str().into()),
            (1, _, Some(Value::String(text))) => Content::Text(Words::from_markdown(text)?),
            _ => {
                return Err(format!(
                    "{value} is not a cell value; force text with {{\"text\": …}}, or give Markdown as \
                     {{\"md\": …}}"
                ));
            }
        },
        Value::Array(_) => return Err("a cell cannot hold a list".into()),
    }))
}

fn ready(session: &Session, new: &[String], block: Block) -> Result<Ready, Refused> {
    let Block { at: text, values, role, format, style, link } = block;
    let mut at = place(session, new, &text)?;
    let look = Dress { role, format, style, link }.look(session, &Defined::default())?;
    let wrong = |why: String| Refused(format!("The values for {text} do not read: {why}."));
    let rows = match values {
        Value::Array(list) if list.iter().any(Value::is_array) => list,
        Value::Array(list) => vec![Value::Array(list)],
        value => {
            let content = Given::read(&value).map_err(wrong)?;
            return Ok(Ready { at, rows: vec![vec![content]], repeat: true, look });
        }
    };
    let rows: Vec<Vec<Option<Given>>> = rows
        .iter()
        .map(|row| match row {
            Value::Array(row) => row.iter().map(Given::read).collect(),
            _ => Err("give either one list for a row, or a list of rows".to_string()),
        })
        .collect::<Result<_, _>>()
        .map_err(wrong)?;
    let (tall, wide) = (rows.len() as u32, rows.iter().map(Vec::len).max().unwrap_or(0) as u32);
    if wide == 0 {
        return Err(wrong("there are none".into()));
    }
    if at.range.start != at.range.end && (at.range.rows(), at.range.cols()) != (tall, wide) {
        return Err(wrong(format!(
            "they are {tall} high and {wide} wide, and the range is {} high and {} wide. Give only its \
             first cell to use the values' own size",
            at.range.rows(),
            at.range.cols()
        )));
    }
    let start = at.range.start;
    let (row, col) = (start.row.saturating_add(tall - 1), start.col.saturating_add(wide - 1));
    if row > MAX_ROWS || col > MAX_COLS {
        return Err(wrong("they go past the edge of the sheet".into()));
    }
    at.range = CellRange::new(start, CellPos::new(row, col));
    Ok(Ready { at, rows, repeat: false, look })
}

/// Whether a formula only brings one value from elsewhere.
fn is_reference(session: &Session, formula: &str) -> bool {
    let body = formula.trim_start_matches('=').trim();
    // Without quotes a sheet's name is one word, so `A1*Inputs!B2` is a calculation.
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
    let one = |name: &Option<String>| {
        body.starts_with('\'') || name.as_ref().is_none_or(|name| name.chars().all(word))
    };
    let cell = target::split(body).filter(|(name, _)| one(name));
    let cell = cell.and_then(|(_, rest)| target::range(rest));
    if let Some(range) = cell {
        return range.start == range.end;
    }
    let lower = body.to_lowercase();
    session.names().iter().any(|name| name.name.to_lowercase() == lower)
}

/// The role a cell gets when nobody says: the one it has, unless that no longer fits its content.
pub(crate) fn role_for(session: &Session, content: &Content, has: Option<Role>) -> Option<Role> {
    let fits = match content {
        Content::Blank => return has,
        Content::Formula(_) => has.is_some_and(|role| role != Role::Input),
        _ => has.is_some_and(|role| !matches!(role, Role::Calc | Role::Link | Role::Check)),
    };
    if fits {
        return has;
    }
    Some(match content {
        Content::Formula(formula) if is_reference(session, formula) => Role::Link,
        Content::Formula(_) => Role::Calc,
        Content::Text(_) => Role::Label,
        _ => Role::Input,
    })
}

/// A text that a person would read as a number, which formulas will not.
fn looks_like_a_number(content: &Content) -> bool {
    let Content::Text(text) = content else { return false };
    let bare: String = text.chars().filter(|c| !matches!(c, ',' | '$' | '%' | ' ')).collect();
    bare.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.'))
        && bare.parse::<f64>().is_ok()
}

/// Writes blocks of values and formulas, on new sheets too.
pub fn write_range(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let WriteRange { new_sheets, blocks } = read_args(args)?;
    if new_sheets.is_empty() && blocks.is_empty() {
        return refuse("Give `blocks` to write, or `new_sheets` to add.");
    }
    let blocks_ready: RefCell<Vec<Ready>> = RefCell::default();
    let numbers_as_text: RefCell<Vec<Target>> = RefCell::default();
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            let read: Vec<Ready> = blocks
                .into_iter()
                .map(|block| ready(session, &new_sheets, block))
                .collect::<Result<_, _>>()?;
            let cells: usize = read.iter().flat_map(|block| &block.rows).map(Vec::len).sum();
            if cells > MOST_WRITTEN {
                return refuse(format!(
                    "That is {cells} cells, and one write takes {MOST_WRITTEN}. Split it up."
                ));
            }
            let places =
                read.iter().map(|b| Place::Range(b.at.sheet.clone(), b.at.range)).collect();
            blocks_ready.replace(read);
            Ok(places)
        },
        |draft| {
            let mut ids = BTreeMap::new();
            for name in &new_sheets {
                ids.insert(new_sheet(name), draft.add_sheet(name)?);
            }
            let mut changed = Vec::new();
            for block in blocks_ready.take() {
                let Ready { mut at, rows, repeat, look } = block;
                if let Some(id) = ids.get(&at.sheet) {
                    at.sheet.clone_from(id);
                }
                let session = draft.session();
                let sheet = draft.sheet(&at.sheet).expect("the sheet was found");
                let blank = || CellLine::new(Content::Blank);
                let texts = |range| {
                    numbers_as_text.borrow_mut().push(Target { sheet: at.sheet.clone(), range });
                };
                if repeat {
                    let given = rows.into_iter().flatten().next().flatten();
                    if let Some(Given { content, keeps }) = given {
                        if looks_like_a_number(&content) {
                            texts(at.range);
                        }
                        // Each cell up to the last one in use is looked at.
                        let used = sheet.used().map_or(at.range.start, |used| used.end);
                        let reach = |end: u32, used: u32, start: u32| {
                            u64::from(end.min(used).max(start) - start + 1)
                        };
                        let (a, b) = (at.range.start, at.range.end);
                        let cells = reach(b.row, used.row, a.row) * reach(b.col, used.col, a.col);
                        if cells > MAX_FILL {
                            return refuse(format!(
                                "That range holds {cells} cells, and one value goes into {MAX_FILL} at \
                                 most. Give the range that is used."
                            ));
                        }
                        // Those that say the same already, in words with a look of their own.
                        let end = CellPos::new(b.row.min(used.row), b.col.min(used.col));
                        let area = (a.row <= end.row && a.col <= end.col && keeps)
                            .then(|| CellRange::new(a, end));
                        let same: Vec<CellPos> = match (&content, area) {
                            (Content::Text(text), Some(area)) => area
                                .cells()
                                .filter(|pos| {
                                    let held = sheet.at(*pos).map(|line| line.content);
                                    matches!(held, Some(Content::Text(had)) if had.is_marked() && *had == **text)
                                })
                                .collect(),
                            _ => Vec::new(),
                        };
                        let same: Vec<_> =
                            same.into_iter().map(|pos| (pos, sheet.at(pos))).collect();
                        // Every cell keeps its own look, as when each is typed into.
                        sheet.repeat(at.range, &content, |old| {
                            let mut cell = old.cloned().unwrap_or_else(blank);
                            cell.role = role_for(session, &content, cell.role);
                            cell
                        });
                        same.into_iter().for_each(|(pos, line)| sheet.put(pos, line));
                    }
                } else {
                    if u64::from(at.range.rows()) * u64::from(at.range.cols()) > 1000 {
                        sheet.open_up(at.range);
                    }
                    let mut writer = sheet.writer(at.range);
                    for (row, line) in (at.range.start.row..).zip(rows) {
                        for (col, content) in (at.range.start.col..).zip(line) {
                            let Some(given) = content else { continue };
                            let content = &given.content;
                            let pos = CellPos::new(row, col);
                            if looks_like_a_number(content) {
                                texts(CellRange::cell(pos));
                            }
                            let mut cell = writer.at(pos).unwrap_or_else(blank);
                            cell.role = role_for(session, content, cell.role);
                            cell.content = given.over(&cell.content);
                            writer.put(pos, cell);
                        }
                    }
                }
                draft.sheet(&at.sheet).expect("the sheet was found").restyle(at.range, &look);
                changed.push(at);
            }
            name_columns(draft, &changed)?;
            Ok(changed)
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    if !new_sheets.is_empty() {
        out["newSheets"] = new_sheets.into();
    }
    let texts = numbers_as_text.into_inner();
    if !texts.is_empty() {
        let list = texts.iter().take(MOST_ANSWERED);
        out["numbersAsText"] = list.map(|at| session.address(&at.sheet, at.range)).collect();
    }
    Ok(out)
}

/// Names the columns of a table as their headers say, once cells were typed over.
fn name_columns(draft: &mut Draft, changed: &[Target]) -> Result<(), Refused> {
    let places: Vec<Place> =
        changed.iter().map(|at| Place::Range(at.sheet.clone(), at.range)).collect();
    let formulas = route::changes_formulas(draft.session(), &places, draft);
    for at in changed {
        headers(draft, &at.sheet, at.range)?;
    }
    if draft.moved {
        draft.formulas = Some(formulas);
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FillRange {
    from: String,
    to: String,
}

/// Fills a cell, a row or a column over a range, as Excel's fill handle does.
pub fn fill(session: &mut Session, txn: &mut TransactionMut, call: &Call, args: Value) -> Done {
    let FillRange { from, to } = read_args(args)?;
    let found = RefCell::new(None);
    let (out, _) = run(
        session,
        txn,
        call,
        |session| {
            let source = target::resolve(session, &from)?;
            // `to` may leave the sheet out, since it is always the same one.
            let over = target::resolve_on(session, &source.sheet, &to)?;
            let (a, b) = (source.range, over.range);
            let fits = a.start == b.start
                && (a.start == a.end
                    || a.rows() == 1 && a.cols() == b.cols()
                    || a.cols() == 1 && a.rows() == b.rows());
            if source.sheet != over.sheet || !fits {
                return refuse(format!(
                    "{from} cannot be filled over {to}. `to` starts at the same cell as `from`, and \
                     `from` is one cell, the first row of `to` or its first column."
                ));
            }
            // The cells of a result hold nothing of their own to fill with, and none can be filled.
            let block = session
                .blocks()
                .iter()
                .find(|block| block.at.sheet == over.sheet && block.at.range.overlaps(&over.range));
            if let Some(block) = block {
                return Err(session.not_over(block));
            }
            let place = Place::Range(over.sheet.clone(), over.range);
            found.replace(Some((source, over)));
            Ok(vec![place])
        },
        |draft| {
            let (source, over) = found.take().expect("it was just found");
            let sheet = draft.sheet(&over.sheet).expect("the sheet was found");
            let end = over.range.end;
            for pos in source.range.cells() {
                let down = source.range.cols() > 1 || source.range.start == source.range.end;
                let across = source.range.rows() > 1 || source.range.start == source.range.end;
                let to = CellPos::new(
                    if down { end.row } else { pos.row },
                    if across { end.col } else { pos.col },
                );
                sheet.fill(CellRange::new(pos, to));
            }
            let changed = vec![over];
            name_columns(draft, &changed)?;
            Ok(changed)
        },
    )?;
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetStyle {
    #[serde(default)]
    cells: Vec<Styled>,
    #[serde(default)]
    formats: BTreeMap<String, String>,
    #[serde(default)]
    styles: BTreeMap<String, Value>,
    #[serde(default)]
    layout: Vec<Layout>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Styled {
    range: String,
    #[serde(default, deserialize_with = "given")]
    role: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    format: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    style: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    link: Option<Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    sheet: String,
    #[serde(default)]
    columns: Columns,
    #[serde(default)]
    rows: BTreeMap<String, f64>,
    freeze: Option<Freeze>,
    gridlines: Option<bool>,
}

/// The widths of columns: each its own, or all that hold something as wide as what they show.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Columns {
    All(Fit),
    Each(BTreeMap<String, Width>),
}

impl Default for Columns {
    fn default() -> Self {
        Self::Each(BTreeMap::new())
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
enum Width {
    Pixels(f64),
    Fit(Fit),
}

#[derive(Debug, Clone, Copy, Deserialize)]
enum Fit {
    #[serde(rename = "fit")]
    Fit,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Freeze {
    rows: Option<u32>,
    cols: Option<u32>,
}

/// Refuses a name that a cell line or `styles.json` could not hold.
fn check_word(name: &str, what: &str) -> Result<(), Refused> {
    let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.len() > 64
        || !name.starts_with(|c: char| c.is_ascii_lowercase())
        || !name.chars().all(word)
    {
        return refuse(format!(
            "`{name}` cannot name {what}. Start with a lowercase letter, then use lowercase letters, \
             digits and hyphens, such as `large-loss`."
        ));
    }
    Ok(())
}

/// Refuses direct formatting that would not draw.
pub(crate) fn check_style(session: &Session, name: &str, style: &Value) -> Result<(), Refused> {
    let read: CellStyle = serde_json::from_value(style.clone())
        .map_err(|e| Refused(format!("The style `{name}` does not read: {e}.")))?;
    if let Some(field) = read.unknown().first() {
        return refuse(format!("The style `{name}` has a field that styles do not have: {field}."));
    }
    let border = read.border.iter().flat_map(|b| [&b.top, &b.right, &b.bottom, &b.left]);
    let edges = border.flatten().filter_map(|edge| edge.color.as_ref());
    for color in read.color.iter().chain(&read.fill).chain(edges) {
        if matches!(color, Color::Token(_)) && session.kit().color(Theme::Light, color).is_none() {
            return refuse(format!(
                "The style `{name}` uses the color `{color}`, which the kit {} does not have. Use one \
                 of its tokens, such as accent, or #rrggbb.",
                session.kit().label
            ));
        }
    }
    Ok(())
}

/// Whole columns and rows are styled as far as the sheet is used, so they do not reach a million
/// blank cells.
fn within_use(session: &Session, mut at: Target) -> Target {
    let used = session.files().sheets[&at.sheet].used();
    let end = used.map_or(at.range.start, |used| used.end);
    if at.range.end.row == MAX_ROWS {
        at.range.end.row = end.row.max(at.range.start.row);
    }
    if at.range.end.col == MAX_COLS {
        at.range.end.col = end.col.max(at.range.start.col);
    }
    at
}

/// Changes how cells look, names number formats and styles, and sets sizes and frozen panes.
pub fn set_style(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let SetStyle { cells, formats, styles, layout } = read_args(args)?;
    if cells.is_empty() && formats.is_empty() && styles.is_empty() && layout.is_empty() {
        return refuse("Give `cells` to style, `formats` or `styles` to name, or a `layout`.");
    }
    for (name, code) in &formats {
        check_word(name, "a format")?;
        if let Err(why) = NumberFormat::parse(code) {
            return refuse(format!("The number format `{name}` does not read: {why}."));
        }
    }
    for name in styles.keys() {
        check_word(name, "a style")?;
    }
    let made = Defined { formats, styles };
    let (found_looks, found_sheets) = (RefCell::default(), RefCell::default());
    let (out, _) = run(
        session,
        txn,
        call,
        |session| {
            for (name, style) in &made.styles {
                check_style(session, name, style)?;
            }
            let mut places = Vec::new();
            let mut looks = Vec::new();
            for Styled { range, role, format, style, link } in cells {
                let at = within_use(session, target::resolve(session, &range)?);
                let mut look = Dress { role, format, style, link }.look(session, &made)?;
                look.unlink = look.link.is_some();
                look.over = look.style.as_ref().map(|name| match name {
                    Some(name) => {
                        let new = made.styles.get(name).cloned();
                        let new = new.and_then(|style| serde_json::from_value(style).ok());
                        new.or_else(|| session.styles().remove(name)).unwrap_or_default()
                    }
                    None => Mark::all(),
                });
                places.push(Place::Range(at.sheet.clone(), at.range));
                looks.push((at, look));
            }
            let mut sheets = Vec::new();
            for sheet in layout {
                let id = target::sheet(session, &sheet.sheet)?;
                places.push(Place::Part(format!("sheets/{id}.json")));
                sheets.push((id, sheet));
            }
            if !made.formats.is_empty() || !made.styles.is_empty() {
                places.push(Place::Part("styles.json".into()));
            }
            found_looks.replace(looks);
            found_sheets.replace(sheets);
            Ok(places)
        },
        |draft| {
            let looks: Vec<(Target, Look)> = found_looks.take();
            let sheets: Vec<(String, Layout)> = found_sheets.take();
            let formats = made.formats.iter().map(|(k, v)| ("formats", k, json!(v)));
            let styles = made.styles.iter().map(|(k, v)| ("styles", k, v.clone()));
            for (kind, name, value) in formats.chain(styles) {
                let list = draft.part("styles.json").entry(kind).or_insert_with(|| json!({}));
                match list.as_object_mut() {
                    Some(list) => list.insert(name.clone(), value),
                    None => {
                        return refuse(format!("`{kind}` in styles.json is not a list of names."));
                    }
                };
            }
            let mut fits = Vec::new();
            for (id, sheet) in sheets {
                let columns = lay_out(draft.part(&format!("sheets/{id}.json")), sheet)?;
                fits.extend(columns.into_iter().map(|columns| (id.clone(), columns)));
            }
            let mut changed = Vec::new();
            for (at, look) in looks {
                draft.sheet(&at.sheet).expect("the sheet was found").restyle(at.range, &look);
                changed.push(at);
            }
            // Last, as a look decides how much room a cell needs.
            for (id, columns) in fits {
                fit::columns(draft, &id, columns)?;
            }
            Ok(changed)
        },
    )?;
    Ok(out)
}

/// Puts a layout in the settings of a sheet, and gives the columns that are to fit what they show.
fn lay_out(settings: &mut Json<String, Value>, layout: Layout) -> Result<Vec<(u32, u32)>, Refused> {
    let mut fits = Vec::new();
    let columns = match layout.columns {
        Columns::Each(columns) => columns,
        Columns::All(Fit::Fit) => {
            fits.push((1, MAX_COLS));
            BTreeMap::new()
        }
    };
    let rows = layout.rows.into_iter().map(|(text, size)| (text, Width::Pixels(size))).collect();
    let row = |text: &str| text.parse().ok().filter(|row| (1..=MAX_ROWS).contains(row));
    let sizes = [
        (
            "columns",
            columns,
            &col_number as &dyn Fn(&str) -> Option<u32>,
            &col_name as &dyn Fn(u32) -> String,
        ),
        ("rows", rows, &row, &|row| row.to_string()),
    ];
    for (key, sizes, read, write) in sizes {
        for (text, size) in sizes {
            let upper = text.to_ascii_uppercase();
            let (a, b) = upper.split_once(':').unwrap_or((&upper, &upper));
            let (Some(a), Some(b)) = (read(a), read(b)) else {
                return refuse(format!(
                    "`{text}` does not name {key}. Write it such as B or B:D for columns, 4 or 4:9 for rows."
                ));
            };
            let lines = (a.min(b), a.max(b));
            let size = match size {
                Width::Fit(Fit::Fit) => {
                    fits.push(lines);
                    continue;
                }
                Width::Pixels(size) => size,
            };
            if !(size > 0.0 && size <= 2000.0) {
                return refuse(format!(
                    "The size of {text} is in pixels, above 0 and at most 2000."
                ));
            }
            let list = settings.entry(key).or_insert_with(|| json!([]));
            let Some(list) = list.as_array_mut() else {
                return refuse(format!("`{key}` in the sheet's settings is not a list."));
            };
            set_size(list, lines, size, read, write);
        }
    }
    if let Some(Freeze { rows, cols }) = layout.freeze {
        let now = |key: &str| settings.get("freeze")?.get(key)?.as_u64();
        let rows = rows.map(u64::from).or_else(|| now("rows")).unwrap_or(0);
        let cols = cols.map(u64::from).or_else(|| now("cols")).unwrap_or(0);
        if rows == 0 && cols == 0 {
            settings.shift_remove("freeze");
        } else {
            settings.insert("freeze".into(), json!({ "rows": rows, "cols": cols }));
        }
    }
    if let Some(gridlines) = layout.gridlines {
        settings.insert("gridlines".into(), gridlines.into());
    }
    Ok(fits)
}

/// Sets the size of some columns or rows in a list of `{range, size, …}`.
pub(crate) fn set_size(
    list: &mut Vec<Value>,
    lines: (u32, u32),
    size: f64,
    read: &dyn Fn(&str) -> Option<u32>,
    write: &dyn Fn(u32) -> String,
) {
    change_bands(list, lines, read, write, &|band| {
        let size = if size.fract() == 0.0 { json!(size as u64) } else { json!(size) };
        band.insert("size".into(), size);
        band.shift_remove("auto");
    });
}

/// Gives a column the size that what is typed in it needs. It may still grow, until someone sizes it.
pub(crate) fn set_auto(list: &mut Vec<Value>, col: u32, size: f64, read: Read, write: Write) {
    set_size(list, (col, col), size, read, write);
    change_bands(list, (col, col), read, write, &|band| {
        band.insert("auto".into(), true.into());
    });
}

/// Hides some columns or rows in such a list, or shows them again in the size they had.
pub(crate) fn set_hidden(
    list: &mut Vec<Value>,
    lines: (u32, u32),
    hidden: bool,
    read: &dyn Fn(&str) -> Option<u32>,
    write: &dyn Fn(u32) -> String,
) {
    change_bands(list, lines, read, write, &|band| {
        match hidden {
            true => band.insert("hidden".into(), true.into()),
            false => {
                // Also those of a filter, until it is applied again.
                band.shift_remove("filtered");
                band.shift_remove("hidden")
            }
        };
    });
}

/// Puts some columns or rows at a level of the outline, with whether their group is closed. Level 0
/// takes them out of every group.
pub(crate) fn set_level(
    list: &mut Vec<Value>,
    lines: (u32, u32),
    (level, closed): (u8, bool),
    read: &dyn Fn(&str) -> Option<u32>,
    write: &dyn Fn(u32) -> String,
) {
    change_bands(list, lines, read, write, &|band| {
        band.shift_remove("level");
        band.shift_remove("collapsed");
        if level > 0 {
            band.insert("level".into(), level.into());
        }
        if level > 0 && closed {
            band.insert("collapsed".into(), true.into());
        }
    });
}

/// The outline in such a list.
pub(crate) fn outline_of(list: &[Value], read: &dyn Fn(&str) -> Option<u32>) -> Vec<Run> {
    let runs = list.iter().filter_map(|band| {
        let Lines { first, last, level, collapsed, .. } = session::lines(band, read)?;
        (level > 0).then_some(Run { from: first, to: last, level, closed: collapsed })
    });
    runs.collect()
}

/// Changes what such a list says about some columns or rows, and leaves the others alone.
pub(crate) fn change_bands(
    list: &mut Vec<Value>,
    (a, b): (u32, u32),
    read: &dyn Fn(&str) -> Option<u32>,
    write: &dyn Fn(u32) -> String,
    change: &dyn Fn(&mut Json<String, Value>),
) {
    let text =
        |a: u32, b: u32| if a == b { write(a) } else { format!("{}:{}", write(a), write(b)) };
    let mut bands: Vec<(u32, u32, Value)> = Vec::new();
    let mut unread = Vec::new();
    for entry in list.drain(..) {
        let range = entry.get("range").and_then(Value::as_str).and_then(|range| {
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            Some((read(a)?, read(b)?))
        });
        let Some((x, y)) = range else {
            unread.push(entry);
            continue;
        };
        if y < a || b < x {
            bands.push((x, y, entry));
            continue;
        }
        if x < a {
            bands.push((x, a - 1, entry.clone()));
        }
        if b < y {
            bands.push((b + 1, y, entry.clone()));
        }
        bands.push((x.max(a), y.min(b), entry));
    }
    // What no entry covers yet.
    let mut next = a;
    bands.sort_by_key(|band| band.0);
    let mut gaps = Vec::new();
    for (x, y, _) in bands.iter().filter(|(x, y, _)| *y >= a && *x <= b) {
        if *x > next {
            gaps.push((next, x - 1, json!({ "range": "" })));
        }
        next = next.max(y + 1);
    }
    if next <= b {
        gaps.push((next, b, json!({ "range": "" })));
    }
    bands.extend(gaps);
    bands.sort_by_key(|band| band.0);
    for (x, y, entry) in &mut bands {
        entry["range"] = text(*x, *y).into();
        if *x >= a
            && *y <= b
            && let Some(entry) = entry.as_object_mut()
        {
            change(entry);
        }
    }
    // One that says nothing but its range is not needed.
    bands.retain(|(_, _, entry)| entry.as_object().is_none_or(|entry| entry.len() > 1));
    // Neighbours that say the same become one.
    let mut out: Vec<(u32, u32, Value)> = Vec::new();
    for (x, y, entry) in bands {
        if let Some((from, to, last)) = out.last_mut()
            && *to + 1 == x
        {
            let mut same = entry.clone();
            same["range"] = last["range"].clone();
            if same == *last {
                *to = y;
                last["range"] = text(*from, y).into();
                continue;
            }
        }
        out.push((x, y, entry));
    }
    list.extend(out.into_iter().map(|(_, _, entry)| entry));
    list.append(&mut unread);
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NameRange {
    names: Vec<Named>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
    #[serde(rename = "ref")]
    refers: Option<String>,
    /// The one sheet it can be used on.
    sheet: Option<String>,
    #[serde(default, deserialize_with = "given")]
    note: Option<Option<String>>,
    watch: Option<bool>,
    #[serde(default)]
    remove: bool,
}

/// `Inputs!$B$2:$B$9`: a name must not move with the cell that uses it.
pub(crate) fn fixed(session: &Session, at: &Target) -> String {
    let cell = |pos: CellPos| format!("${}${}", col_name(pos.col), pos.row);
    let sheet = target::quoted(session.sheet_name(&at.sheet));
    match at.range.start == at.range.end {
        true => format!("{sheet}!{}", cell(at.range.start)),
        false => format!("{sheet}!{}:{}", cell(at.range.start), cell(at.range.end)),
    }
}

/// Names cells, ranges and formulas, and chooses which outputs are watched.
pub fn name_range(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let NameRange { names } = read_args(args)?;
    if names.is_empty() {
        return refuse("Give at least one name in `names`.");
    }
    // For each name: what it stands for, and the sheet it is for.
    let read: RefCell<Vec<(Option<String>, Option<String>)>> = RefCell::default();
    let named: RefCell<Vec<(String, Option<String>)>> = RefCell::default();
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            for name in &names {
                let refers = match &name.refers {
                    Some(text) if text.starts_with('=') => {
                        // A formula that is only a range is that range.
                        Some(match target::plain(session, &text[1..]) {
                            Ok(at) => fixed(session, &at),
                            Err(_) => formula::pinned(text).ok_or_else(|| {
                                Refused(format!(
                                    "The formula of `{}` has a reference without its sheet. Write each \
                                     one such as Inputs!B2, since a name is used from everywhere.",
                                    name.name
                                ))
                            })?,
                        })
                    }
                    Some(text) => {
                        let same =
                            |b: &&crate::Block| b.name.to_lowercase() == text.trim().to_lowercase();
                        if let Some(block) = session.blocks().iter().find(same) {
                            // Its cells are others when it grows, and a name would not follow.
                            return refuse(format!(
                                "{} is a name that formulas can use already, such as {}[{}].",
                                block.name,
                                block.name,
                                block.columns.last().map_or("Column", String::as_str)
                            ));
                        }
                        Some(fixed(session, &target::resolve(session, text)?))
                    }
                    None => None,
                };
                let sheet = name.sheet.as_ref().map(|name| target::sheet(session, name));
                read.borrow_mut().push((refers, sheet.transpose()?));
            }
            Ok(names.iter().map(|name| Place::Name(name.name.to_lowercase())).collect())
        },
        |draft| {
            let list = |book: &Json<String, Value>, key: &str| match book.get(key) {
                Some(Value::Array(list)) => list.clone(),
                _ => Vec::new(),
            };
            let mut all = list(&draft.book, "names");
            let mut watched = list(&draft.book, "watched");
            let mut done = Vec::new();
            for (Named { name, note, watch, remove, .. }, (refers, sheet)) in
                names.iter().zip(read.take())
            {
                let is = |text: Option<&Value>| {
                    text.and_then(Value::as_str)
                        .is_some_and(|t| t.to_lowercase() == name.to_lowercase())
                };
                // Without a sheet, the name of the whole workbook is meant, or the only one there is.
                let on =
                    |entry: &Value| entry.get("sheet").and_then(Value::as_str).map(str::to_string);
                let same: Vec<usize> =
                    (0..all.len()).filter(|at| is(all[*at].get("name"))).collect();
                let at = match (same.iter().find(|at| on(&all[**at]) == sheet), &sheet, &same[..]) {
                    (Some(at), ..) => Some(*at),
                    (None, None, [only]) => Some(*only),
                    (None, None, [_, _, ..]) => {
                        let session = draft.session();
                        let on = same.iter().filter_map(|at| on(&all[*at]));
                        let on: Vec<String> = on.map(|id| session.sheet_name(&id).into()).collect();
                        return refuse(format!(
                            "Several sheets have their own `{name}`: {}. Say which with `sheet`.",
                            on.join(", ")
                        ));
                    }
                    _ => None,
                };
                // A name of one sheet is watched as `Plan!Total`, so it is never taken for another.
                let session = draft.session();
                let label = |on: Option<String>| match on {
                    Some(id) => format!("{}!{name}", target::quoted(session.sheet_name(&id))),
                    None => name.clone(),
                };
                let means = |entry: &Value, label: &str, only: bool| {
                    let spelled = |text: &str| {
                        entry.as_str().is_some_and(|e| e.to_lowercase() == text.to_lowercase())
                    };
                    spelled(label) || only && spelled(name)
                };
                if *remove {
                    let Some(at) = at else {
                        return refuse(format!("There is no name `{name}` to remove."));
                    };
                    let label = label(on(&all[at]));
                    all.remove(at);
                    watched.retain(|entry| !means(entry, &label, same.len() == 1));
                    continue;
                }
                let entry = match at {
                    Some(at) => &mut all[at],
                    None => {
                        target::check_name(name)?;
                        if let Some(what) = draft.session().named(name) {
                            return refuse(format!("`{name}` is already the name of {what}."));
                        }
                        if refers.is_none() {
                            return refuse(format!(
                                "There is no name `{name}` yet, so give its `ref`."
                            ));
                        }
                        all.push(match &sheet {
                            Some(sheet) => json!({ "name": name, "ref": "", "sheet": sheet }),
                            None => json!({ "name": name }),
                        });
                        all.last_mut().expect("it was just added")
                    }
                };
                if let Some(refers) = refers {
                    entry["ref"] = refers.into();
                }
                match note {
                    Some(Some(note)) => entry["note"] = note.as_str().into(),
                    Some(None) => {
                        entry.as_object_mut().map(|entry| entry.shift_remove("note"));
                    }
                    None => {}
                }
                done.push((name.to_lowercase(), on(entry)));
                let label = label(on(entry));
                let only = same.is_empty() || same.len() == 1 && at.is_some();
                let now = watched.iter().any(|entry| means(entry, &label, only));
                let refers = entry["ref"].as_str().unwrap_or_default();
                let refers = refers.strip_prefix('=').unwrap_or(refers);
                if watch.unwrap_or(now) && target::plain(session, refers).is_err() {
                    return refuse(format!(
                        "`{name}` is watched, and only cells can be, not a formula. Put the formula in a \
                         cell and name that, or set `watch` to false."
                    ));
                }
                match watch {
                    Some(true) if !now => watched.push(label.into()),
                    Some(false) => watched.retain(|entry| !means(entry, &label, only)),
                    _ => {}
                }
            }
            for (key, list) in [("names", all), ("watched", watched)] {
                if !list.is_empty() || draft.book.contains_key(key) {
                    draft.book.insert(key.into(), list.into());
                }
            }
            named.replace(done);
            Ok(Vec::new())
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    let named = named.into_inner();
    let now = session.names().into_iter();
    let now = now.filter(|now| named.contains(&(now.name.to_lowercase(), now.sheet.clone())));
    out["names"] = now.map(|now| read::name(session, now)).collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::Tool;
    use crate::session::tests::{files, open};
    use yrs::{Doc, Transact};

    fn start(cells: &str, book: Value) -> (Doc, Session) {
        let mut all = json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]});
        all.as_object_mut().unwrap().extend(book.as_object().unwrap().clone());
        open(&files(&[("plan", &format!("# sheet: Plan\n{cells}"))], all))
    }

    fn go((doc, session): &mut (Doc, Session), tool: Tool, args: Value) -> Done {
        let version = session.version();
        tool(session, &mut doc.transact_mut(), &Call::direct(&version), args)
    }

    fn text((doc, session): &mut (Doc, Session), sheet: &str) -> String {
        session.sync(doc);
        let text = session.files().sheets[sheet].write(None);
        text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_write_takes_every_kind_of_value_and_gives_roles() {
        let mut book = start("B1 =A1  @calc\nC1 9  @output fmt:integer\nD1 5\n", json!({}));
        let out = go(
            &mut book,
            write_range,
            json!({"blocks": [
            {"at": "Plan!A1", "values": [
                ["Bikes", 400, "=B1*2", null],
                ["2027-01-31", {"text": "=not a formula"}, "=Plan!B1", true],
                ["1,200", "", "#N/A", {"text": "2027-01-31"}]]}]}),
        )
        .unwrap();
        assert_eq!(
            text(&mut book, "plan"),
            "A1   \"Bikes\"  @label\nB1   400  @input\nC1   =B1*2  @output fmt:integer\nD1   5\n\
             A2   2027-01-31  @input\nB2   \"=not a formula\"  @label\nC2   =Plan!B1  @link\nD2   TRUE  @input\n\
             A3   \"1,200\"  @label\nC3   #N/A  @input\nD3   \"2027-01-31\"  @label"
        );
        assert_eq!(out["changed"], json!(["Plan!A1:D3"]));
        assert_eq!(out["numbersAsText"], json!(["Plan!A3"]));
        assert_eq!(out["values"]["Plan!C1"], "#UNSUPPORTED!");
        assert_eq!(out["errors"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn markdown_gives_some_words_a_look() {
        let mut book = start("A1 1\n", json!({}));
        let write = |book: &mut _, values: Value| {
            go(book, write_range, json!({"blocks": [{"at": "A1", "values": values}]}))
        };
        write(&mut book, json!({"md": "**Late**: [invoice](tea.example){danger}"})).unwrap();
        let late = r#"A1   md"**Late**: [invoice](https://tea.example){danger}"  @label"#;
        assert_eq!(text(&mut book, "plan"), late);
        // The same words keep their looks, unless it is said that they have none.
        write(&mut book, json!([["Late: invoice"]])).unwrap();
        write(&mut book, json!("Late: invoice")).unwrap();
        assert_eq!(text(&mut book, "plan"), late);
        // A look for the whole cell takes the same one off its words.
        let styles = json!({"loud": {"bold": false, "color": "accent"}});
        let args = json!({"styles": styles, "cells": [{"range": "A1", "style": "loud"}]});
        go(&mut book, set_style, args).unwrap();
        assert_eq!(
            text(&mut book, "plan"),
            r#"A1   md"Late: [invoice](https://tea.example)"  @label style:loud"#
        );
        go(&mut book, set_style, json!({"cells": [{"range": "A1", "link": "B2", "style": null}]}))
            .unwrap();
        assert_eq!(text(&mut book, "plan"), r##"A1   "Late: invoice"  @label link:#B2"##);
        write(&mut book, json!([[{"md": "*Late*: invoice"}]])).unwrap();
        write(&mut book, json!([[{"text": "Late: invoice"}]])).unwrap();
        assert_eq!(text(&mut book, "plan"), r##"A1   "Late: invoice"  @label link:#B2"##);
        for (values, why) in [
            (json!({"md": "[a](javascript:x)"}), "not an address"),
            (json!({"md": "[a]{Red}"}), "not a color"),
            (json!({"md": 5}), "Markdown"),
        ] {
            let error = write(&mut book, values).unwrap_err().0;
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn one_formula_over_a_range_is_one_run_on_a_new_sheet() {
        let mut book = start("A1 1\n", json!({}));
        let out = go(&mut book, write_range, json!({"new_sheets": ["Unit costs"], "blocks": [
            {"at": "'Unit costs'!B2:D2", "values": "=Plan!$A$1+B1", "role": "calc", "format": "currency0"},
            {"at": "unit costs!A2", "values": ["Cost"]}]}))
        .unwrap();
        assert_eq!(out["newSheets"], json!(["Unit costs"]));
        assert_eq!(
            text(&mut book, "unit-costs"),
            "A2   \"Cost\"  @label\nB2   =Plan!$A$1+B1  @calc fmt:currency0 fill:B2:D2"
        );
        assert_eq!(book.1.order(), ["plan", "unit-costs"]);
    }

    #[test]
    fn what_cannot_be_written_is_refused_whole() {
        let mut book = start("A1 1\n", json!({}));
        for (args, why) in [
            (json!({"blocks": [{"at": "A1:B1", "values": [[1]]}]}), "1 high and 1 wide"),
            (json!({"blocks": [{"at": "A1", "values": [[1], 2]}]}), "a list of rows"),
            (json!({"blocks": [{"at": "A1", "values": [[[1]]]}]}), "cannot hold a list"),
            (json!({"blocks": [{"at": "A1", "values": 1, "role": "sum"}]}), "not a role"),
            (json!({"blocks": [{"at": "A1", "values": 1, "format": "bps"}]}), "no number format"),
            (json!({"blocks": [{"at": "A1", "values": 1, "style": "loud"}]}), "no style"),
            (json!({"blocks": [{"at": "A1", "value": 1}]}), "do not read at `blocks[0]"),
            (json!({"new_sheets": ["plan"]}), "already a sheet"),
            (json!({"blocks": [{"at": "XFD1", "values": [1, 2]}]}), "past the edge"),
            (json!({}), "Give `blocks`"),
        ] {
            let error = go(&mut book, write_range, args).unwrap_err().0;
            assert!(error.contains(why), "{error}");
        }
        assert_eq!(text(&mut book, "plan"), "A1   1");
    }

    #[test]
    fn a_fill_goes_down_across_or_both() {
        let sheet = "A1 =X1\nA2 =X2\nC1 1  @input\nD1 =C1\n";
        let mut book = start(sheet, json!({}));
        go(&mut book, fill, json!({"from": "Plan!A1:A2", "to": "A1:B2"})).unwrap();
        go(&mut book, fill, json!({"from": "Plan!C1:D1", "to": "C1:D3"})).unwrap();
        go(&mut book, fill, json!({"from": "A2", "to": "A2:B4"})).unwrap();
        assert_eq!(
            text(&mut book, "plan"),
            "A1   =X1  fill:A1:B1\nC1   1  @input fill:C1:C3\nD1   =C1  fill:D1:D3\nA2   =X2  fill:A2:B4"
        );
        for (from, to) in [("A1", "B1:B4"), ("A1:B2", "A1:B9"), ("A1:A2", "A1:B3")] {
            let error = go(&mut book, fill, json!({"from": from, "to": to})).unwrap_err().0;
            assert!(error.contains("cannot be filled"), "{error}");
        }
    }

    #[test]
    fn styles_are_named_checked_and_put_on() {
        let mut book = start("A1 0.0125  @input\nB3 =A1\n", json!({}));
        go(&mut book, set_style, json!({
            "formats": {"bps": "0.0000"}, "styles": {"loud": {"bold": true, "color": "accent"}},
            "cells": [{"range": "Plan!A:B", "format": "bps"}, {"range": "A1", "role": null, "style": "loud"}],
            "layout": [{"sheet": "Plan", "columns": {"a": 180, "B:D": 90}, "freeze": {"rows": 1}}]
        }))
        .unwrap();
        assert_eq!(
            text(&mut book, "plan"),
            "A1   0.0125  fmt:bps style:loud\nB1   blank  fmt:bps\nA2   blank  fmt:bps fill:A2:B2\nA3   blank  fmt:bps\nB3   =A1  fmt:bps"
        );
        let parts = &book.1.files().parts;
        assert_eq!(
            parts["sheets/plan.json"],
            json!({"version": 1, "columns": [{"range": "A", "size": 180}, {"range": "B:D", "size": 90}],
                "freeze": {"rows": 1, "cols": 0}})
        );
        assert_eq!(parts["styles.json"]["formats"], json!({"bps": "0.0000"}));
        for (args, why) in [
            (json!({"styles": {"x": {"blink": true}}}), "blink"),
            (json!({"styles": {"x": {"color": "mauve-ish"}}}), "mauve-ish"),
            (json!({"formats": {"x": "[Nope"}}), "does not read"),
            (json!({"layout": [{"sheet": "Plan", "columns": {"4": 10}}]}), "does not name"),
        ] {
            let error = go(&mut book, set_style, args).unwrap_err().0;
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn sizes_split_and_join_the_bands_around_them() {
        let mut list = vec![
            json!({"range": "B:F", "size": 100, "hidden": true}),
            json!({"range": "H", "size": 50}),
        ];
        let mut set = |a, b, size| {
            set_size(&mut list, (a, b), size, &col_number, &col_name);
            Value::from(list.clone())
        };
        assert_eq!(
            set(4, 7, 50.0),
            json!([{"range": "B:C", "size": 100, "hidden": true}, {"range": "D:F", "size": 50, "hidden": true},
                {"range": "G:H", "size": 50}])
        );
        assert_eq!(
            set(1, 6, 100.0),
            json!([{"range": "A", "size": 100}, {"range": "B:F", "size": 100, "hidden": true},
                {"range": "G:H", "size": 50}])
        );
    }

    #[test]
    fn names_are_added_changed_watched_and_removed() {
        let mut book = start("B2 400  fmt:integer\n", json!({}));
        let out = go(
            &mut book,
            name_range,
            json!({"names": [
            {"name": "Bikes", "ref": "Plan!B2", "note": "At the start", "watch": true},
            {"name": "Rate", "ref": "=1+Plan!$B$2"}]}),
        )
        .unwrap();
        assert_eq!(
            out["names"],
            json!([{"name": "Bikes", "ref": "Plan!$B$2", "shows": "400", "note": "At the start"},
                {"name": "Rate", "ref": "=1+Plan!$B$2"}])
        );
        let out = go(&mut book, write_range, json!({"blocks": [{"at": "bikes", "values": 500}]}))
            .unwrap();
        assert_eq!(out["watchedMoved"], json!([{"output": "Bikes", "from": "400", "to": "500"}]));
        go(
            &mut book,
            name_range,
            json!({"names": [{"name": "BIKES", "note": null}, {"name": "rate", "remove": true}]}),
        )
        .unwrap();
        assert_eq!(book.1.files().book["names"], json!([{"name": "Bikes", "ref": "Plan!$B$2"}]));
        assert_eq!(book.1.files().book["watched"], json!(["Bikes"]));
        for (name, why) in [("Q1", "cannot be a name"), ("Cost", "give its `ref`")] {
            let error =
                go(&mut book, name_range, json!({"names": [{"name": name}]})).unwrap_err().0;
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn a_write_based_on_an_old_reading_is_refused() {
        let mut book = start("A1 1\nB1 2\n", json!({}));
        let old = book.1.version();
        go(&mut book, write_range, json!({"blocks": [{"at": "A1", "values": 5}]})).unwrap();
        let mut write = |at: &str| {
            let args = json!({"blocks": [{"at": at, "values": 7}]});
            write_range(&mut book.1, &mut book.0.transact_mut(), &Call::direct(&old), args)
        };
        assert!(write("A1").unwrap_err().0.contains("Plan!A1"));
        assert!(write("B1").is_ok());
    }

    #[test]
    fn only_a_formula_that_brings_one_value_is_a_link() {
        let (_, session) =
            start("A1 1\n", json!({"names": [{"name": "Growth", "ref": "Plan!A1"}]}));
        for link in ["=Plan!B2", "=$B$2", "='Q1 costs'!A1", "=growth"] {
            assert!(is_reference(&session, link), "{link}");
        }
        for calc in [
            "=B3*Plan!$B$5",
            "=Plan!B2*Costs!B3",
            "=-Plan!B2",
            "='A b'!B1*'A b'!B2",
            "=A1:A3",
            "=SUM(Plan!A1)",
        ] {
            assert!(!is_reference(&session, calc), "{calc}");
        }
    }

    #[test]
    fn one_value_over_a_range_leaves_the_looks() {
        let mut book = start(
            "B2 1  @input\nC2 2  @input fmt:percent1\nC3 3  @input fmt:percent1\n",
            json!({}),
        );
        go(&mut book, write_range, json!({"blocks": [{"at": "Plan!B2:C3", "values": ""}]}))
            .unwrap();
        let blank = "B2   blank  @input\nC2   blank  @input fmt:percent1 fill:C2:C3";
        assert_eq!(text(&mut book, "plan"), blank);
        go(&mut book, write_range, json!({"blocks": [{"at": "Plan!B2:C3", "values": 7}]})).unwrap();
        let seven = "B2   7  @input fill:B2:B3\nC2   7  @input fmt:percent1 fill:C2:C3";
        assert_eq!(text(&mut book, "plan"), seven);
    }

    #[test]
    fn a_full_write_is_quick_over_a_run_too() {
        let mut book = start("A1 =B1  fill:A1:A60000\n", json!({}));
        let rows: Vec<[u32; 2]> = (0..25_000).map(|n| [n, n]).collect();
        let began = std::time::Instant::now();
        go(&mut book, write_range, json!({"blocks": [{"at": "Plan!A1", "values": rows}]})).unwrap();
        // It takes well under a second. Looking for runs once per cell would take minutes.
        assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
        let sheet = &book.1.files().sheets["plan"];
        assert_eq!(
            sheet.at("A25001".parse().unwrap()).unwrap().content,
            Content::Formula("=B25001".into())
        );
    }

    #[test]
    fn names_belong_to_a_sheet_or_to_the_workbook() {
        let mut book = start(
            "A1 1\nA2 2\n",
            json!({"names": [{"name": "Total", "ref": "Plan!A1", "sheet": "plan"}, {"name": "Total", "ref": "Plan!A2"}]}),
        );
        let refs = |book: &(Doc, Session)| -> Vec<(String, Option<String>)> {
            book.1.names().into_iter().map(|n| (n.refers, n.sheet)).collect()
        };
        let set = |names: Value| json!({ "names": names });
        let out =
            go(&mut book, name_range, set(json!([{"name": "total", "ref": "Plan!B9"}]))).unwrap();
        assert_eq!(out["names"], json!([{"name": "Total", "ref": "Plan!$B$9", "shows": ""}]));
        go(
            &mut book,
            name_range,
            set(json!([{"name": "Total", "ref": "Plan!C1", "sheet": "Plan"}])),
        )
        .unwrap();
        let both = [("Plan!$C$1".into(), Some("plan".into())), ("Plan!$B$9".into(), None)];
        assert_eq!(refs(&book), both);
        go(&mut book, name_range, set(json!([{"name": "Total", "remove": true}]))).unwrap();
        assert_eq!(refs(&book), both[..1]);

        go(&mut book, name_range, set(json!([{"name": "Rate", "ref": "=1+Plan!A1"}]))).unwrap();
        assert_eq!(refs(&book)[1].0, "=1+Plan!$A$1");
        for (name, why) in [
            (json!({"name": "Rate", "ref": "=1+A1"}), "without its sheet"),
            (json!({"name": "Rate", "watch": true}), "only cells can be"),
        ] {
            let error = go(&mut book, name_range, set(json!([name]))).unwrap_err();
            assert!(error.0.contains(why), "{error}");
        }
    }

    #[test]
    fn freezing_rows_keeps_the_frozen_columns() {
        let mut book = start("A1 1\n", json!({}));
        for freeze in [json!({"rows": 1, "cols": 2}), json!({"rows": 3})] {
            let layout = json!({"layout": [{"sheet": "Plan", "freeze": freeze}]});
            go(&mut book, set_style, layout).unwrap();
        }
        let settings = &book.1.files().parts["sheets/plan.json"];
        assert_eq!(settings["freeze"], json!({"rows": 3, "cols": 2}));
        for style in ["loss red", "Loss", "2x"] {
            let error = go(&mut book, set_style, json!({"styles": {style: {"bold": true}}}));
            assert!(error.unwrap_err().0.contains("lowercase"), "{style}");
        }
    }

    #[test]
    fn a_watched_name_stays_the_one_that_was_meant() {
        let mut book = start(
            "A1 1\nA2 2\n",
            json!({"names": [{"name": "Total", "ref": "Plan!A1", "sheet": "plan"}, {"name": "Total", "ref": "=Plan!A2"}]}),
        );
        let args = |more: Value| {
            let mut name = json!({"name": "Total"});
            name.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({ "names": [name] })
        };
        let watched = |book: &(Doc, Session)| book.1.files().book["watched"].clone();
        go(&mut book, name_range, args(json!({"sheet": "Plan", "watch": true}))).unwrap();
        go(&mut book, name_range, args(json!({"watch": true}))).unwrap();
        assert_eq!(watched(&book), json!(["Plan!Total", "Total"]));
        let out = go(&mut book, write_range, json!({"blocks": [{"at": "Plan!A1", "values": 9}]}))
            .unwrap();
        assert_eq!(out["watchedMoved"], json!([{"output": "Plan!Total", "from": "1", "to": "9"}]));
        // It cannot turn into a formula while it is watched.
        let formula = json!({"ref": "=1+Plan!A2"});
        assert!(go(&mut book, name_range, args(formula)).unwrap_err().0.contains("watch"));
        go(&mut book, name_range, args(json!({"sheet": "Plan", "watch": false}))).unwrap();
        assert_eq!(watched(&book), json!(["Total"]));
    }
}
