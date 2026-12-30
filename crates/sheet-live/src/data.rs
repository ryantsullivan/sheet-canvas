//! What Claude's tools for linked sources and pivots do to the workbook. Reading the files is the
//! engine's part.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sheet_model::files::{DataColumn, DataSource, FilterValue, Pivot};
use sheet_model::formula::escaped_column;
use sheet_model::{CellPos, CellRange};
use yrs::TransactionMut;

use crate::blocks::{self, Block};
use crate::build::{Done, refuse, run};
use crate::page;
use crate::route::Call;
use crate::session::{Place, Refused, Session};
use crate::target::{self, Target};

/// The rows of a result that an answer shows.
const SHOWN: u32 = 12;
const SHOWN_COLUMNS: u32 = 16;

/// The file in `folder` whose name this is.
fn file_of(session: &Session, folder: &str, name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let mut parts = session.files().parts.iter();
    parts.find_map(|(path, value)| {
        let own = path.split_once('/')?.0 == folder;
        let named = value.get("name")?.as_str()?.to_lowercase() == lower;
        (own && named).then(|| path.clone())
    })
}

/// A name for a new linked source: this one, or with a number behind it when it is taken.
pub fn free_name(session: &Session, name: &str) -> Option<String> {
    let is_free = |name: &String| {
        file_of(session, "data", name).is_none() && file_for(session, "data", name).is_ok()
    };
    // Jan2 is a cell, and 20272 is another number.
    let ends_in_digit = name.ends_with(|last: char| last.is_ascii_digit());
    let numbered = (2..1000).flat_map(|n| {
        let plain = (!ends_in_digit).then(|| format!("{name}{n}"));
        plain.into_iter().chain([format!("{name}_{n}")])
    });
    [name.to_string()].into_iter().chain(numbered).find(is_free)
}

/// The file for something with this name: its own, or a new one when the name is free.
fn file_for(session: &Session, folder: &str, name: &str) -> Result<String, Refused> {
    if let Some(path) = file_of(session, folder, name) {
        return Ok(path);
    }
    target::check_name(name)?;
    let lower = name.to_lowercase();
    let taken = match session.named(name) {
        Some(what) => Some(what),
        None => session
            .names()
            .iter()
            .any(|n| n.name.to_lowercase() == lower)
            .then_some("a defined name"),
    };
    if let Some(what) = taken {
        return refuse(format!("`{name}` is already the name of {what}. Choose another."));
    }
    // RidesByMonth has the file rides-by-month.json.
    let mut words = String::new();
    for c in name.chars() {
        if c.is_uppercase() && words.ends_with(|last: char| last.is_lowercase()) {
            words.push('-');
        }
        words.push(c);
    }
    let path = |id: &str| format!("{folder}/{id}.json");
    let id = target::new_id(&words, |id| session.files().parts.contains_key(&path(id)));
    Ok(path(&id))
}

/// Refuses to write over a file that someone has to repair.
fn readable<T: DeserializeOwned>(session: &Session, path: &str, name: &str) -> Result<(), Refused> {
    match session.files().parts.get(path).map(|part| serde_json::from_value::<T>(part.clone())) {
        Some(Err(why)) => refuse(format!(
            "{path} in the workbook already describes `{name}`, but does not read: {why}. Repair that \
             file first."
        )),
        _ => Ok(()),
    }
}

/// A cell as the files write it, with its sheet.
fn cell(session: &Session, text: &str) -> Result<(String, Place), Refused> {
    let at = target::plain(session, text)?;
    let start = CellRange::cell(at.range.start);
    Ok((session.address(&at.sheet, start), Place::Range(at.sheet, start)))
}

/// What one of these tools writes: a file of the workbook, or none in its place.
struct Change {
    path: String,
    value: Option<Value>,
    /// The cell it starts at.
    at: Option<Place>,
    /// The columns of the source with this name that go by another name now.
    renamed: (String, Vec<(String, String)>),
}

impl Change {
    fn new(path: String, at: Option<Place>, value: Option<Value>) -> Result<Self, Refused> {
        Ok(Self { path, value, at, renamed: Default::default() })
    }
}

/// Writes a file into the workbook, or suggests it. What someone else has changed in the meantime stays.
/// `make` sees the workbook that the change is for, which can hold what Claude only suggested so far.
fn put(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    make: impl FnOnce(&Session) -> Result<Change, Refused>,
) -> Done {
    let ready = RefCell::new(None);
    let parts = &session.files().parts;
    let live: HashSet<String> =
        parts.keys().filter(|path| path.starts_with("data/")).cloned().collect();
    let (out, _) = run(
        session,
        txn,
        call,
        |session| {
            let change = make(session)?;
            let part = Place::Part(change.path.clone());
            let touches = [part].into_iter().chain(change.at.clone()).collect();
            ready.replace(Some(change));
            Ok(touches)
        },
        |draft| {
            let change = ready.take().expect("the change was made ready");
            let is_live = live.contains(&change.path);
            draft.parts.insert(change.path, change.value);
            let (source, columns) = change.renamed;
            if !columns.is_empty() {
                if call.suggests() && is_live {
                    return refuse(
                        "Renaming a column also changes the formulas, pivots and tiles that use it, all \
                         at once, so it cannot wait as a suggestion. Ask the person first, and then call \
                         again with `mode` direct. In a workbook that is in review or takes suggestions \
                         only, `mode` direct works once the person has said yes to set_mode with \
                         direct.",
                    );
                }
                page::columns_renamed(draft, &source, &columns);
                // Only Claude's own suggestions can use a source that is not there yet, and they are
                // rewritten here.
                draft.moved &= is_live;
            }
            Ok(Vec::new())
        },
    )?;
    Ok(out)
}

/// Adds a linked source, puts another in the place of the one with its name, or removes one. `source` is
/// the whole of its file, and `remove` a name.
pub fn link(session: &mut Session, txn: &mut TransactionMut, call: &Call, args: Value) -> Done {
    put(session, txn, call, |session| match args.get("remove").and_then(Value::as_str) {
        Some(name) => unlinked(session, name),
        None => linked(session, &args),
    })
}

fn linked(session: &Session, args: &Value) -> Result<Change, Refused> {
    let source = args.get("source").cloned().unwrap_or_default();
    let mut data: DataSource = serde_json::from_value(source)
        .map_err(|e| Refused(format!("The linked source does not read: {e}.")))?;
    let path = file_for(session, "data", &data.name)?;
    readable::<DataSource>(session, &path, &data.name)?;
    for column in &data.columns {
        if let Some(format) = column.format.as_ref().filter(|name| !session.has_format(name)) {
            return refuse(format!(
                "There is no number format `{format}`. Name a new one with set_style's `formats`."
            ));
        }
    }
    let mut names = HashSet::new();
    if let Some(twice) = data.columns.iter().find(|c| !names.insert(c.name.to_lowercase())) {
        return refuse(format!("Two columns would be called `{}`. Rename one.", twice.name));
    }
    if data.columns.is_empty() {
        return refuse("A linked source needs at least one column.");
    }
    let mut place = None;
    if let Some(at) = &data.at {
        let (at, range) = cell(session, at)?;
        (data.at, place) = (Some(at), Some(range));
    }
    let value = serde_json::to_value(&data).map_err(|e| Refused(e.to_string()))?;
    // A column keeps its place in the file, so what named it by its old name can follow.
    let old = blocks::source(session, &data.name);
    let renamed: Vec<(String, String)> = (old.iter().flat_map(|old| &old.columns))
        .filter_map(|was| {
            let own = data.columns.iter().find(|column| same(in_file(column), in_file(was)))?;
            (own.name != was.name).then(|| (was.name.clone(), own.name.clone()))
        })
        .collect();
    // Whatever named the column that is gone would mean the other one without a sign.
    let is_there = |was: &DataColumn| data.columns.iter().any(|c| same(in_file(c), in_file(was)));
    let old = old.iter().filter(|old| {
        (&old.source.path, &old.source.sheet) == (&data.source.path, &data.source.sheet)
    });
    let mut gone = old.flat_map(|old| &old.columns).filter(|was| !is_there(was));
    if let Some(was) = gone.find(|was| data.columns.iter().any(|c| same(&c.name, &was.name))) {
        return refuse(format!(
            "`{0}` was the name of a column that is left out now, and formulas and pivots with that name \
             would read the other one. Leave it out first, then give its name to another.",
            was.name
        ));
    }
    Ok(Change { renamed: (data.name, renamed), ..Change::new(path, place, Some(value))? })
}

/// The pivots over a linked source that have no result, and why. For when its file has been read.
pub fn broken(session: &Session, source: &str) -> Vec<Value> {
    let over = pivots(session).filter(|pivot| same(&pivot.source, source));
    let each = over.filter_map(|pivot| {
        let block = session.blocks().iter().find(|block| block.name == pivot.name)?;
        let (_, why) = block.problem.as_ref().filter(|_| !block.waits())?;
        Some(json!({ "name": pivot.name, "why": why }))
    });
    each.collect()
}

/// Whether two names are the same, whatever their case.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The name a column has in its data file.
pub fn in_file(column: &DataColumn) -> &str {
    column.from.as_deref().unwrap_or(&column.name)
}

/// Takes a linked source out of the workbook. Its file stays.
fn unlinked(session: &Session, name: &str) -> Result<Change, Refused> {
    let Some(path) = file_of(session, "data", name) else {
        return refuse(format!("There is no linked source `{name}` to remove."));
    };
    let all = pivots(session).chain(suggested_pivots(session));
    let users: BTreeSet<String> =
        all.filter(|pivot| same(&pivot.source, name)).map(|pivot| pivot.name).collect();
    if !users.is_empty() {
        return refuse(format!(
            "`{name}` is the source of {}. Remove that first, or give it another source.",
            Vec::from_iter(users).join(" and ")
        ));
    }
    Change::new(path, None, None)
}

fn pivots(session: &Session) -> impl Iterator<Item = Pivot> {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with("pivots/"));
    parts.filter_map(|(_, value)| serde_json::from_value(value.clone()).ok())
}

/// The pivots that open suggestions add or change, as they would be.
pub(crate) fn suggested_pivots(session: &Session) -> impl Iterator<Item = Pivot> {
    let parts = session.files().parts.iter().filter(|(path, _)| path.starts_with("suggestions/"));
    let changes = parts.filter_map(|(_, part)| part.get("changes")?.as_array()).flatten();
    changes.filter_map(|change| {
        let is_pivot = change.get("file")?.as_str()?.starts_with("pivots/");
        is_pivot.then(|| serde_json::from_value(change.get("after")?.clone()).ok()).flatten()
    })
}

/// Adds a pivot, puts another in the place of the one with its name, or removes one.
pub fn add_pivot(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    put(session, txn, call, |session| pivoted(session, args))
}

fn pivoted(session: &Session, args: Value) -> Result<Change, Refused> {
    let Value::Object(mut args) = args else { return refuse("Give the pivot's fields.") };
    let Some(name) = args.get("name").and_then(Value::as_str).map(str::to_string) else {
        return refuse("Give the pivot a `name`, such as RidesByMonth.");
    };
    let own = file_of(session, "pivots", &name);
    if args.shift_remove("remove") == Some(Value::Bool(true)) {
        let Some(path) = own else {
            return refuse(format!("There is no pivot `{name}` to remove."));
        };
        return Change::new(path, None, None);
    }
    let path = file_for(session, "pivots", &name)?;
    readable::<Pivot>(session, &path, &name)?;
    if !args.contains_key("at") {
        // Another pivot in its place keeps the place.
        let was = own.and_then(|path| session.files().parts.get(&path)?.get("at").cloned());
        let Some(was) = was else {
            return refuse("Give `at`, the cell the pivot starts at, such as Summary!A3.");
        };
        args.insert("at".into(), was);
    }
    args.insert("version".into(), 1.into());
    let mut pivot: Pivot = serde_json::from_value(Value::Object(args))
        .map_err(|e| Refused(format!("The pivot does not read: {e}.")))?;
    if let Some(field) = unknown(&pivot) {
        return refuse(format!("A pivot has no field `{field}`. Nothing was added."));
    }
    let format = pivot.values.iter().filter_map(|value| value.format.as_ref());
    if let Some(format) = format.into_iter().find(|name| !session.has_format(name)) {
        return refuse(format!(
            "There is no number format `{format}`. Name a new one with set_style's `formats`."
        ));
    }
    let (at, place) = cell(session, &pivot.at)?;
    pivot.at = at;
    // A cell is written with its sheet, so that the filter follows it.
    for filter in &mut pivot.filters {
        for value in [Some(&mut filter.value), filter.to.as_mut()].into_iter().flatten() {
            if let FilterValue::Cell { cell: text } = value
                && text.replace('$', "").parse::<CellPos>().is_ok()
            {
                *text = cell(session, text)?.0;
            }
        }
    }
    blocks::check(session, &pivot).map_err(|why| Refused(format!("Nothing was added: {why}.")))?;
    let value = serde_json::to_value(&pivot).map_err(|e| Refused(e.to_string()))?;
    Change::new(path, Some(place), Some(value))
}

/// A field that no pivot has, wherever it is written.
fn unknown(pivot: &Pivot) -> Option<&String> {
    let fields = pivot.rows.iter().chain(&pivot.columns).flat_map(|field| field.other.keys());
    let values = pivot.values.iter().flat_map(|value| value.other.keys());
    let filters = pivot.filters.iter().flat_map(|filter| filter.other.keys());
    let sort = pivot.sort.iter().flat_map(|sort| sort.other.keys());
    pivot.other.keys().chain(fields).chain(values).chain(filters).chain(sort).next()
}

/// What a linked source or a pivot shows, for the answer of the tool that made it.
pub fn describe(session: &Session, name: &str) -> Option<Value> {
    let lower = name.to_lowercase();
    let block = session.blocks().iter().find(|block| block.name.to_lowercase() == lower)?;
    let mut out = blocks::entry(session, block);
    if block.problem.is_some() {
        return Some(out);
    }
    let Target { sheet, range } = &block.at;
    let last = CellPos::new(
        range.end.row.min(range.start.row + SHOWN),
        range.end.col.min(range.start.col + SHOWN_COLUMNS - 1),
    );
    let rows = (range.start.row..=last.row).map(|row| {
        let cells = (range.start.col..=last.col).map(|col| CellPos::new(row, col));
        cells.map(|pos| session.shown(sheet, pos).text).collect::<Vec<_>>()
    });
    out["firstRows"] = rows.collect::<Vec<_>>().into();
    if let Some(column) = block.columns.last().filter(|_| block.cut_from.is_none()) {
        out["inFormulas"] = format!("{}[{}]", block.name, escaped_column(column)).into();
    }
    if let Some(note) = unconfirmed(session, block) {
        out["typesNotConfirmed"] = note.into();
    }
    Some(out)
}

/// What to say about a pivot over a source whose types nobody has agreed to.
fn unconfirmed(session: &Session, block: &Block) -> Option<String> {
    let pivot = pivots(session).find(|pivot| pivot.name == block.name)?;
    let source = blocks::source(session, &pivot.source).filter(|source| !source.confirmed)?;
    Some(format!(
        "Nobody has agreed to the column types of {} yet. Show them to the person before you rely on \
         these numbers, and settle them with link_data.",
        source.name
    ))
}
