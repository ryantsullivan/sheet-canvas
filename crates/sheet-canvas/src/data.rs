//! The tools for data files and pivots: what a file holds is read here, and shown to the person before
//! anything is built on it. The change itself is `sheet_live::data`'s.

use std::collections::HashSet;
use std::path::{Component, Path};
use std::sync::Arc;

use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use sheet_data::{Column, Reads};
use sheet_live::data::{in_file, same};
use sheet_live::route::Kind;
use sheet_live::{Session, blocks, data};
use sheet_model::files::{DataColumn, DataSource, DataType, DateOrder, SourceFile, SourceFormat};
use sheet_source::{Found, Unread};

use crate::tools::{book_path, object, path_schema, suggested, version_schema};
use crate::{SheetModule, blocking};

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec::new(
            "link_data",
            "Link a CSV, TSV, Parquet or .xlsx file of the project to the workbook, change how it is read, or remove the link. The rows stay in the file, so millions of them are fine, and results follow when the file changes. Returns each column with the type it seems to have, examples and any doubt. Show the types to the person and ask, before you build on them; then call it again with `confirmed` and their corrections in `columns`. Use the source by its name in add_pivot, or give it `at` to show its rows on a sheet, where formulas read them as `Trips[Fare]`.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "name": { "type": "string", "description": "What formulas and pivots call it, such as Trips. Without one, it is made from the file's name." },
                    "file": { "type": "string", "description": "The file, relative to the project, such as `data/trips.csv`. Needed for a new link." },
                    "sheet": { "type": ["string", "null"], "description": "The sheet of an Excel file. Without one, the first." },
                    "delimiter": { "type": ["string", "null"], "description": "What stands between the values of a CSV file. It is found without this." },
                    "decimal": { "type": ["string", "null"], "enum": [".", ",", null], "description": "The decimal mark in a CSV file. It is found without this, when the numbers show it." },
                    "skip": { "type": ["integer", "null"], "minimum": 0, "description": "The rows above the header that are not data." },
                    "empty": { "type": "array", "items": { "type": "string" }, "description": "Texts that stand for an empty value, such as n/a." },
                    "columns": {
                        "type": "array",
                        "description": "Only the columns to change. The others stay as they are.",
                        "items": object(
                            json!({
                                "name": { "type": "string", "description": "Its name in the workbook or in the file." },
                                "type": { "type": "string", "enum": ["number", "text", "boolean", "date"] },
                                "order": { "type": "string", "enum": ["dmy", "mdy"], "description": "What comes first in a date such as 03/04/2027." },
                                "format": { "type": ["string", "null"], "description": "A number format by its name." },
                                "rename": { "type": "string", "description": "What the workbook calls it from now on." },
                                "leaveOut": { "type": "boolean", "description": "true does not read the column, and false reads it again." }
                            }),
                            &["name"],
                        )
                    },
                    "confirmed": { "type": "boolean", "description": "true once the person has agreed to the types you showed them. Never say so for them." },
                    "at": { "type": ["string", "null"], "description": "The cell its header starts at, such as Trips!A1, to show its rows on a sheet. null shows them nowhere. A pivot does not need it." },
                    "rows": { "type": ["integer", "null"], "minimum": 1, "description": "The most rows to show there, 5000 without it. A pivot always reads all of them." },
                    "remove": { "type": "boolean", "description": "Takes the link away. The file stays." }
                }),
                &["path", "version"],
            ),
        ),
        ToolSpec::new(
            "add_pivot",
            "Summarise a table or a linked source by groups, on a sheet, or replace or remove a pivot by its name. It reads every row, however many there are, and follows when they change. Leave the cells below and to the right of `at` free, since it grows. Formulas and charts read it by name, such as `TripsByMonth[Fare]`. Returns its first rows. Give all of its fields each time; only `at` is kept when you leave it out.",
            object(
                json!({
                    "path": path_schema(),
                    "version": version_schema(),
                    "name": { "type": "string", "description": "What formulas call it, such as TripsByMonth." },
                    "source": { "type": "string", "description": "The name of a table or a linked source." },
                    "at": { "type": "string", "description": "The cell its header starts at, such as Summary!A3." },
                    "rows": { "type": "array", "items": field_schema(), "description": "What to group by, down the side." },
                    "columns": { "type": "array", "items": field_schema(), "description": "What to group by, across the top." },
                    "values": {
                        "type": "array",
                        "items": object(
                            json!({
                                "column": { "type": "string", "description": "Not needed for a count, which then counts rows." },
                                "as": { "type": "string", "enum": ["sum", "count", "distinct", "average", "min", "max", "share"] },
                                "label": { "type": "string", "description": "Its header." },
                                "format": { "type": "string", "description": "A number format by its name." }
                            }),
                            &["as"],
                        )
                    },
                    "filters": {
                        "type": "array",
                        "description": "Which rows of the source count.",
                        "items": object(
                            json!({
                                "column": { "type": "string" },
                                "op": { "type": "string", "enum": ["equal", "notEqual", "greater", "less", "greaterOrEqual", "lessOrEqual", "between", "notBetween"] },
                                "value": { "description": "A number, a text, true or false, {\"date\": \"2027-01-31\"}, a list to match any of them, or {\"ref\": \"Summary!B1\"} for what a cell holds. An empty cell turns the filter off." },
                                "to": { "description": "The upper end, for between and notBetween." }
                            }),
                            &["column", "op", "value"],
                        )
                    },
                    "totals": { "type": "boolean", "description": "Adds a row, and with `columns` a column, for everything together." },
                    "sort": object(
                        json!({
                            "by": { "type": "string", "description": "The header of the value to sort the rows by." },
                            "descending": { "type": "boolean" }
                        }),
                        &["by"],
                    ),
                    "top": { "type": "integer", "minimum": 1, "description": "The most rows to show. The others become one row named Other." },
                    "remove": { "type": "boolean", "description": "Takes the pivot with this name away." }
                }),
                &["path", "version", "name"],
            ),
        ),
    ]
}

fn field_schema() -> Value {
    object(
        json!({
            "column": { "type": "string" },
            "by": { "type": "string", "enum": ["day", "week", "month", "quarter", "year"], "description": "For a date: the length of the periods." },
            "label": { "type": "string", "description": "Its header. Without one, the column's name." }
        }),
        &["column"],
    )
}

/// Whether a change was only suggested. There is no new suggestion when it was suggested before.
fn waits(out: &Value) -> bool {
    out.get("suggestion").is_some()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Link {
    name: Option<String>,
    file: Option<String>,
    #[serde(default, deserialize_with = "given")]
    sheet: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    delimiter: Option<Option<char>>,
    #[serde(default, deserialize_with = "given")]
    decimal: Option<Option<char>>,
    #[serde(default, deserialize_with = "given")]
    skip: Option<Option<u32>>,
    empty: Option<Vec<String>>,
    #[serde(default)]
    columns: Vec<Change>,
    confirmed: Option<bool>,
    #[serde(default, deserialize_with = "given")]
    at: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    rows: Option<Option<u32>>,
    #[serde(default)]
    remove: bool,
}

/// A field that is there, also when it is null, which takes the setting away.
fn given<'de, D, T>(from: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(from).map(Some)
}

/// What to change about one column.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    name: String,
    #[serde(rename = "type")]
    kind: Option<DataType>,
    order: Option<DateOrder>,
    #[serde(default, deserialize_with = "given")]
    format: Option<Option<String>>,
    rename: Option<String>,
    leave_out: Option<bool>,
}

/// The source of the workbook that a call is about, if it is there. `first` is the first sheet of the
/// Excel file it names.
fn existing(
    session: &Session,
    link: &Link,
    file: Option<&str>,
    first: Option<&str>,
) -> Option<DataSource> {
    match (&link.name, file) {
        (Some(name), _) => blocks::source(session, name),
        // The same file and sheet again are the same source.
        (None, Some(file)) => blocks::all_sources(session).into_iter().find(|data| {
            let asked = link.sheet.as_ref().and_then(Option::as_deref);
            let sheet = |name: Option<&str>| name.or(first).map(str::to_lowercase);
            data.source.path == file && sheet(data.source.sheet.as_deref()) == sheet(asked)
        }),
        (None, None) => None,
    }
}

/// `data/bike-trips 2027.csv` as `BikeTrips2027`.
fn name_for(file: &str) -> String {
    let stem = Path::new(file).file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
    let mut name = String::new();
    for word in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut chars = word.chars();
        name.extend(chars.next().map(|c| c.to_ascii_uppercase()));
        name.extend(chars);
    }
    // A name starts with a letter, and must not look like a cell such as Q1.
    match sheet_live::target::check_name(&name) {
        Ok(()) => name,
        Err(_) => format!("Data_{name}"),
    }
}

/// A path the way the workbook keeps it.
pub(crate) fn file_path(given: &str) -> Result<String, ToolError> {
    let mut parts = Vec::new();
    for part in Path::new(given.trim()).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => {
                return Err(ToolError::new(format!(
                    "`{given}` must be a path inside the project, such as `data/trips.csv`. Copy the \
                     file into the project first."
                )));
            }
        }
    }
    Ok(parts.join("/"))
}

/// The source as a call leaves it, before its columns are looked at.
fn describe_file(
    old: Option<&DataSource>,
    link: &Link,
    file: Option<String>,
) -> Result<SourceFile, ToolError> {
    let mut source = match (old, file) {
        (Some(old), None) => old.source.clone(),
        (Some(old), Some(file)) if old.source.path == file => old.source.clone(),
        (old, Some(file)) => {
            let format = sheet_source::format_of(&file).ok_or_else(|| {
                ToolError::new(format!(
                    "`{file}` is not a CSV, TSV, Parquet or .xlsx file, going by its ending."
                ))
            })?;
            // The next file of its kind is read in the same way. Its delimiter is found again.
            match old.filter(|old| old.source.format == format) {
                Some(old) => SourceFile { path: file, delimiter: None, ..old.source.clone() },
                None => {
                    let new = json!({ "path": file, "format": format });
                    serde_json::from_value(new).map_err(|e| ToolError::new(e.to_string()))?
                }
            }
        }
        (None, None) => {
            return Err(ToolError::new(match &link.name {
                Some(name) => {
                    format!("There is no linked source `{name}`. Give its `file` to add it.")
                }
                None => "Give `file` to link one, or the `name` of a source that is there.".into(),
            }));
        }
    };
    // Another way to say what is there already changes nothing.
    let lower = |sheet: &Option<String>| sheet.as_ref().map(|sheet| sheet.to_lowercase());
    if let Some(sheet) = link.sheet.as_ref().filter(|sheet| lower(sheet) != lower(&source.sheet)) {
        source.sheet.clone_from(sheet);
    }
    if let Some(delimiter) = link.delimiter {
        source.delimiter = delimiter;
    }
    if let Some(decimal) = link.decimal {
        source.decimal = decimal;
    }
    if let Some(skip) = link.skip {
        source.skip = skip.filter(|skip| *skip > 0);
    }
    let text = matches!(source.format, SourceFormat::Csv | SourceFormat::Tsv);
    if !text && (source.delimiter.is_some() || source.decimal.is_some()) {
        return Err(ToolError::new(
            "Only a CSV or TSV file has a `delimiter` and a `decimal` mark.",
        ));
    }
    if source.format != SourceFormat::Xlsx && source.sheet.is_some() {
        return Err(ToolError::new("Only an Excel file has a `sheet`."));
    }
    Ok(source)
}

/// A column as the file has it, with the type it seems to have.
fn guessed(name: &str, column: &Column) -> DataColumn {
    DataColumn {
        name: name.to_string(),
        from: None,
        kind: column.kind,
        order: column.order,
        format: column.format.map(str::to_string),
        other: Default::default(),
    }
}

/// How a file is read this time, beside how it was before.
struct Again {
    /// Each text means what it did.
    same_reading: bool,
    /// The header is where it was.
    same_header: bool,
    /// What the file holds when it is read as before, if that is another way.
    before: Option<Found>,
}

/// Whether the reader made this name up for a column without one.
fn is_made_up(name: &str) -> bool {
    let number = name.strip_prefix("Column").map(str::trim_start);
    number.is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()))
}

/// The columns to read: those of the file, with what was settled about them before. What was left out
/// stays out as long as the file still has a column that was read.
fn columns(old: Option<&DataSource>, found: &Found, again: &Again) -> Vec<DataColumn> {
    let Some(old) = old else {
        return found.columns.iter().map(|(name, column)| guessed(name, column)).collect();
    };
    let settled = |name: &str| old.columns.iter().find(|column| same(in_file(column), name));
    if old.source.path == found.source.path
        && old.source.sheet == found.source.sheet
        && again.same_reading
    {
        return old.columns.clone();
    }
    let is_known = again.same_header
        && found.columns.iter().any(|(name, _)| !is_made_up(name) && settled(name).is_some());
    let each = found.columns.iter().filter(|(name, _)| !is_known || settled(name).is_some());
    let each = each.map(|(name, column)| match settled(name) {
        Some(was) if again.same_reading => was.clone(),
        // The texts are read in another way now. What someone chose stays, and so does what they agreed
        // to when there is no telling now. A guess makes way for a new one.
        Some(was) => {
            let before = again.before.iter().flat_map(|found| &found.columns);
            let before = before.map(|(name, column)| guessed(name, column));
            let is_guess = before.filter(|guess| same(&guess.name, name)).any(|guess| {
                (guess.kind, guess.order, &guess.format) == (was.kind, was.order, &was.format)
            });
            let new = DataColumn {
                name: was.name.clone(),
                from: was.from.clone(),
                ..guessed(name, column)
            };
            let is_open = old.confirmed && column.doubt.is_some();
            if !is_guess || is_open { was.clone() } else { new }
        }
        None => guessed(name, column),
    });
    each.collect()
}

/// Makes the changes that a call asks for. Every name in them is the one a column has before the call.
/// Gives whether a column came in with a type that the call does not name.
fn change(all: &mut Vec<DataColumn>, found: &Found, changes: &[Change]) -> Result<bool, ToolError> {
    let before = all.clone();
    let mut left = HashSet::new();
    let mut unseen = false;
    for change in changes {
        let lower = change.name.to_lowercase();
        let own = before.iter().position(|column| column.name.to_lowercase() == lower);
        let own = own.or_else(|| before.iter().position(|c| in_file(c).to_lowercase() == lower));
        // A column that is brought back is one that is not read, whoever has its name now.
        let is_unread = |name: &str| {
            same(name, &change.name) && !before.iter().any(|own| same(in_file(own), name))
        };
        let is_back = change.leave_out == Some(false)
            && found.columns.iter().any(|(name, _)| is_unread(name));
        let own = own.filter(|_| !is_back);
        let left_out = change.leave_out == Some(true);
        let at = match own {
            Some(at) if left_out => {
                left.insert(at);
                continue;
            }
            Some(at) => at,
            None => {
                let there = found.columns.iter().find(|(name, _)| name.to_lowercase() == lower);
                let Some((name, column)) = there else {
                    let names: Vec<&str> =
                        found.columns.iter().map(|(name, _)| name.as_str()).collect();
                    return Err(ToolError::new(format!(
                        "The file has no column `{}`. Its columns are {}.",
                        change.name,
                        names.join(", ")
                    )));
                };
                if left_out {
                    continue;
                }
                unseen |= change.kind.is_none();
                all.push(guessed(name, column));
                all.len() - 1
            }
        };
        let column = &mut all[at];
        if let Some(kind) = change.kind.filter(|kind| *kind != column.kind) {
            // What was found for one type means nothing for another.
            let guess = guess_of(found, column).filter(|guess| guess.kind == kind);
            column.kind = kind;
            column.order = guess.and_then(|guess| guess.order);
            column.format = guess.and_then(|guess| guess.format).map(str::to_string);
        }
        if change.order.is_some() {
            if column.kind != DataType::Date {
                return Err(ToolError::new(format!(
                    "`order` is for dates, and `{}` is not one. Give its `type` as well.",
                    change.name
                )));
            }
            column.order = change.order;
        }
        if let Some(format) = &change.format {
            column.format.clone_from(format);
        }
        if let Some(name) = change.rename.as_deref().map(str::trim) {
            if name.is_empty() {
                return Err(ToolError::new(format!(
                    "`{}` needs a name. To leave it out, use `leaveOut`.",
                    change.name
                )));
            }
            let from = in_file(column).to_string();
            column.from = (from != name).then_some(from);
            column.name = name.to_string();
        }
    }
    let mut at = 0..;
    all.retain(|_| at.next().is_none_or(|at| !left.contains(&at)));
    Ok(unseen)
}

/// The columns, by their names in the file, that kept a type which another file does not bear out.
fn differing(own: &[DataColumn], found: &Found, changes: &[Change]) -> Vec<String> {
    let differs = |own: &&DataColumn| {
        let guess = guess_of(found, own);
        let is_told = changes.iter().any(|change| {
            let name = change.name.to_lowercase();
            [&own.name, in_file(own)].iter().any(|own| own.to_lowercase() == name)
        });
        !is_told && guess.is_some_and(|g| (g.kind, g.order) != (own.kind, own.order))
    };
    own.iter().filter(differs).map(|own| in_file(own).to_string()).collect()
}

/// The columns whose type or date order the guess does not vouch for: it is another, or it is from the
/// first rows only. A text always fits.
fn chosen(own: &[DataColumn], found: &Found) -> Vec<String> {
    let is_sample =
        found.source.format == SourceFormat::Parquet && found.rows > sheet_source::LOOKED_AT;
    let differs = |own: &&DataColumn| {
        let guess = guess_of(found, own);
        own.kind != DataType::Text
            && guess.is_some_and(|guess| {
                is_sample || (guess.kind, guess.order) != (own.kind, own.order)
            })
    };
    own.iter().filter(differs).map(|own| own.name.clone()).collect()
}

fn guess_of<'a>(found: &'a Found, own: &DataColumn) -> Option<&'a Column> {
    found.columns.iter().find(|(name, _)| same(name, in_file(own))).map(|(_, column)| column)
}

/// What to show the person about each column. `misfits` has what does not fit a chosen type, by column,
/// and `differs` the columns whose type is from another file.
fn report(
    columns: &[DataColumn],
    found: &Found,
    misfits: &[(String, String)],
    differs: &[String],
) -> (Value, Vec<String>, Vec<String>) {
    let mut doubts = Vec::new();
    let list = columns.iter().map(|own| {
        let mut out = json!({ "name": own.name, "type": own.kind });
        if let Some(from) = &own.from {
            out["inFile"] = from.as_str().into();
        }
        if let Some(order) = own.order {
            out["order"] = json!(order);
        }
        if let Some(format) = &own.format {
            out["format"] = format.as_str().into();
        }
        let Some(guess) = guess_of(found, own) else {
            out["problem"] = "The file has no such column.".into();
            return out;
        };
        let misfit = misfits.iter().find(|(name, _)| *name == own.name);
        let doubt = if let Some((_, misfit)) = misfit {
            Some(format!("{misfit}."))
        } else if differs.iter().any(|name| name == in_file(own)) {
            let order = guess.order.map(|order| json!(order));
            let order = order.and_then(|order| Some(format!(" in {} order", order.as_str()?)));
            Some(format!(
                "This type was settled for another file. In this one it looks like {}{}.",
                json!(guess.kind).as_str().unwrap_or_default(),
                order.unwrap_or_default()
            ))
        } else {
            // A doubt of the guess is settled once the type is another.
            guess.doubt.as_ref().filter(|_| own.kind == guess.kind).map(ToString::to_string)
        };
        if let Some(doubt) = doubt {
            out["doubt"] = doubt.into();
            doubts.push(own.name.clone());
        }
        out["examples"] = guess.examples.clone().into();
        if guess.blanks > 0 {
            out["blanks"] = guess.blanks.into();
        }
        out
    });
    let list = list.collect();
    let read = |name: &String| columns.iter().any(|own| same(in_file(own), name));
    let left = found.columns.iter().map(|(name, _)| name).filter(|name| !read(name)).cloned();
    (list, doubts, left.collect())
}

/// Whether two descriptions read the same cells of the same file in the same way.
fn alike(a: &SourceFile, b: &SourceFile) -> bool {
    let told = |source: &SourceFile| {
        let usual = match source.format {
            SourceFormat::Csv => Some(','),
            SourceFormat::Tsv => Some('\t'),
            _ => None,
        };
        SourceFile { delimiter: source.delimiter.or(usual), ..source.clone() }
    };
    told(a) == told(b)
}

impl SheetModule {
    /// Answers `link_data` and `add_pivot`, or none for another tool.
    pub(crate) async fn data_call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: &Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        match name {
            "link_data" => Some(self.link_data(engine, args.clone()).await),
            "add_pivot" => Some(self.add_pivot(engine, args.clone()).await),
            _ => None,
        }
    }

    async fn add_pivot(&self, engine: &Arc<Engine>, args: Value) -> Result<ToolOutput, ToolError> {
        let name = args.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let removes = args.get("remove") == Some(&Value::Bool(true));
        let path = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        let out = self.build(engine, "add_pivot", (data::add_pivot, Kind::Around), args).await?;
        let mut out = out.structured.unwrap_or_default();
        match removes {
            true => out["removed"] = name.into(),
            false => out["pivot"] = self.described(engine, &path, name, waits(&out)).await,
        }
        Ok(ToolOutput::json(out))
    }

    async fn link_data(
        &self,
        engine: &Arc<Engine>,
        mut args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let given = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        let path = book_path(&given)?;
        // What is about the call itself goes on with the change.
        let mut about = json!({ "path": given.clone() });
        if let Some(args) = args.as_object_mut() {
            args.shift_remove("path");
            for key in ["version", "mode", "reason", "batch"] {
                if let Some(value) = args.shift_remove(key) {
                    about[key] = value;
                }
            }
        }
        let is_direct = about["mode"] == "direct";
        let link: Link = serde_json::from_value(args)
            .map_err(|e| ToolError::new(format!("The arguments do not read: {e}.")))?;
        let change_to = |mut about: Value, key: &str, value: Value| {
            about[key] = value;
            about
        };
        if link.remove {
            let Some(name) = &link.name else {
                return Err(ToolError::new("Give the `name` of the linked source to remove."));
            };
            let args = change_to(about, "remove", name.as_str().into());
            let out = self.build(engine, "link_data", (data::link, Kind::Around), args).await?;
            let mut out = out.structured.unwrap_or_default();
            out["removed"] = name.as_str().into();
            return Ok(ToolOutput::json(out));
        }

        let file = link.file.as_deref().map(file_path).transpose()?;
        let unread = |why: Unread| ToolError::new(format!("Nothing was linked: {}.", why.why));
        let excel = file.clone().filter(|_| link.name.is_none());
        let excel = excel.filter(|file| sheet_source::format_of(file) == Some(SourceFormat::Xlsx));
        let first = match excel {
            Some(file) => {
                let root = self.root.clone();
                let read = blocking(move || sheet_source::first_sheet(&root, &file)).await?;
                Some(read.map_err(unread)?)
            }
            None => None,
        };
        let mut link = link;
        let (link, old, is_suggested) = self
            .on(engine, &path, {
                let file = file.clone();
                move |session, _| {
                    // A source can be one that is only suggested so far.
                    let with = suggested(session, !is_direct && !session.suggestions().is_empty())?;
                    let live = &*session;
                    let session = with.as_ref().unwrap_or(live);
                    let old = existing(session, &link, file.as_deref(), first.as_deref());
                    if let (None, None, Some(file)) = (&old, &link.name, &file) {
                        let name = data::free_name(session, &name_for(file));
                        link.name = Some(name.ok_or_else(|| {
                            ToolError::new(
                                "Give the source a `name`. None made from the file is free.",
                            )
                        })?);
                    }
                    let settled = |old: &DataSource| {
                        blocks::source(live, &old.name)
                            .is_some_and(|live| json!(live) == json!(old))
                    };
                    let is_suggested = old.as_ref().is_some_and(|old| !settled(old));
                    Ok((link, old, is_suggested))
                }
            })
            .await?;
        if is_suggested {
            // Going on from a suggestion does not put it into the workbook.
            about["mode"] = "suggest".into();
        }
        if old.is_none() && link.confirmed == Some(true) {
            return Err(ToolError::new(
                "Nobody can have agreed to types that were not shown yet. Link the file without \
                 `confirmed`, show the person the columns, and confirm them after that.",
            ));
        }
        let mut source = describe_file(old.as_ref(), &link, file)?;
        // A file with one sheet is kept without its name, which can still be given.
        if let Some(old) = &old
            && (old.source.sheet.is_none() && old.source.path == source.path)
            && let Some(sheet) = &source.sheet
        {
            let (root, file) = (self.root.clone(), source.path.clone());
            let first = blocking(move || sheet_source::first_sheet(&root, &file)).await?;
            if same(&first.map_err(unread)?, sheet) {
                source.sheet = None;
            }
        }
        let empty = match (&link.empty, &old) {
            (Some(empty), _) => empty.clone(),
            (None, Some(old)) => old.empty.clone(),
            (None, None) => Vec::new(),
        };
        let discover = |source: &SourceFile, empty: &[String]| {
            let (root, asked, texts) = (self.root.clone(), source.clone(), empty.to_vec());
            blocking(move || sheet_source::discover(&root, &asked, &texts))
        };
        let mut read = discover(&source, &empty).await?;
        // The sheet of the last file, which this one need not have.
        let is_other = old.as_ref().is_some_and(|old| old.source.path != source.path);
        if read.is_err() && is_other && link.sheet.is_none() && source.sheet.is_some() {
            source.sheet = None;
            read = discover(&source, &empty).await?;
        }
        // The file may have been saved with another delimiter since.
        let knows = |found: &Found| {
            let mut own = old.iter().flat_map(|old| &old.columns);
            own.any(|own| found.columns.iter().any(|(name, _)| same(name, in_file(own))))
        };
        let is_lost = !read.as_ref().is_ok_and(knows);
        if old.is_some() && link.delimiter.is_none() && source.delimiter.is_some() && is_lost {
            let any = SourceFile { delimiter: None, ..source.clone() };
            read = match discover(&any, &empty).await? {
                Ok(other) if knows(&other) => Ok(other),
                _ => read,
            };
        }
        let found = read.map_err(unread)?;

        // The same reading gives each text the same meaning, so what was settled about it holds.
        let read_alike = old.as_ref().is_none_or(|old| {
            let here = SourceFile {
                path: found.source.path.clone(),
                sheet: found.source.sheet.clone(),
                ..old.source.clone()
            };
            alike(&here, &found.source)
        });
        let is_same = read_alike && old.as_ref().is_none_or(|old| old.empty == empty);
        let source = match &old {
            // Nothing about the file was changed, so its description stays as it is written. The file
            // itself can have changed: its delimiter is looked up each time.
            Some(old) if old.source == source && read_alike => source,
            _ => found.source.clone(),
        };
        let before = match old.as_ref().filter(|_| !is_same) {
            Some(old) => discover(&old.source, &old.empty).await?.ok(),
            None => None,
        };
        let again = Again {
            same_reading: is_same,
            same_header: old.as_ref().is_none_or(|old| {
                let delimiter = match link.delimiter {
                    Some(_) => source.delimiter,
                    None => old.source.delimiter,
                };
                let here = SourceFile {
                    skip: source.skip,
                    sheet: source.sheet.clone(),
                    delimiter,
                    ..old.source.clone()
                };
                alike(&here, &old.source)
            }),
            before,
        };
        let mut own = columns(old.as_ref(), &found, &again);
        // Types that this call found are for the person to see first, whatever the call says of them,
        // and so is another file or sheet.
        let is_other = old.as_ref().is_some_and(|old| {
            (&old.source.path, &old.source.sheet) != (&source.path, &source.sheet)
        });
        let news = is_other || old.as_ref().is_some_and(|old| old.columns != own);
        let differs = match is_other {
            true => differing(&own, &found, &link.columns),
            false => Vec::new(),
        };
        let earlier = own.clone();
        let unseen = change(&mut own, &found, &link.columns)? || news;
        let unchanged = old.as_ref().is_some_and(|old| {
            alike(&old.source, &source) && old.empty == empty && old.columns == own
        });
        let was = old.as_ref().is_some_and(|old| old.confirmed);
        // The types that the guess does not bear out are held against every row.
        let chosen = chosen(&own, &found);
        let misfits = match chosen.is_empty() {
            true => Vec::new(),
            false => {
                let from =
                    Reads { source: source.clone(), columns: own.clone(), empty: empty.clone() };
                let root = self.root.clone();
                let read = blocking(move || sheet_source::misfits(&root, &from, &chosen)).await?;
                read.map_err(unread)?
            }
        };
        let (list, doubts, left) = report(&own, &found, &misfits, &differs);
        let is_short = own.iter().any(|own| guess_of(&found, own).is_none());
        // When this call brings in a type that does not fit, the person has not seen that yet.
        let is_doubtful = own.iter().any(|own| {
            let was = earlier.iter().find(|was| in_file(was) == in_file(own));
            let is_new = was.is_none_or(|was| (was.kind, was.order) != (own.kind, own.order));
            (is_new || !is_same) && misfits.iter().any(|(name, _)| *name == own.name)
        });
        let confirmed =
            link.confirmed.map_or(was && unchanged, |yes| yes && !unseen && !is_doubtful);

        let mut data = match old {
            Some(old) => old,
            None => {
                let name = link.name.clone().unwrap_or_default();
                let new = json!({ "version": 1, "name": name, "source": source, "columns": [] });
                serde_json::from_value(new).map_err(|e| ToolError::new(e.to_string()))?
            }
        };
        (data.source, data.columns, data.empty, data.confirmed) = (source, own, empty, confirmed);
        if let Some(at) = link.at {
            data.at = at;
        }
        if let Some(rows) = link.rows {
            data.rows = rows;
        }
        let name = data.name.clone();
        let out = self
            .build(
                engine,
                "link_data",
                (data::link, Kind::Around),
                change_to(about, "source", json!(data)),
            )
            .await?;
        let mut out = out.structured.unwrap_or_default();
        out["source"] = name.as_str().into();
        out["rows"] = found.rows.into();
        out["columns"] = list;
        if !left.is_empty() {
            out["notRead"] = left.into();
        }
        if !found.notes.is_empty() {
            out["notes"] = found.notes.clone().into();
        }
        let waits = waits(&out);
        let broken = self.on(engine, &path, {
            let name = name.clone();
            move |session, _| {
                let with = suggested(session, waits)?;
                Ok(data::broken(with.as_ref().unwrap_or(session), &name))
            }
        });
        let broken = broken.await?;
        if !broken.is_empty() {
            out["brokenPivots"] = broken.into();
        }
        if data.at.is_some() {
            out["shown"] = self.described(engine, &given, name.clone(), waits).await;
        }
        if confirmed && (is_short || !misfits.is_empty()) {
            out["tellThePerson"] =
                "The types stay as they were agreed, but the file does not fit them \
                                    now. Say which values or columns do not, going by `columns`."
                    .into();
        }
        if !confirmed {
            out["askThePerson"] = match doubts.is_empty() {
                true => format!(
                    "Show the person the columns and their types, and ask if they are right. Then call \
                     link_data with name {name} and confirmed."
                ),
                false => format!(
                    "Show the person the columns and their types, and ask first about {}, whose doubt is \
                     given. Then call link_data with name {name}, their corrections and confirmed.",
                    doubts.join(", ")
                ),
            }
            .into();
        }
        Ok(ToolOutput::json(out))
    }

    /// What a source or a pivot shows now, or null when that cannot be told.
    async fn described(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        name: String,
        waits: bool,
    ) -> Value {
        let Ok(path) = book_path(path) else { return Value::Null };
        let shown = self.on(engine, &path, move |session, _| {
            let with = suggested(session, waits)?;
            Ok(data::describe(with.as_ref().unwrap_or(session), &name))
        });
        shown.await.ok().flatten().unwrap_or_default()
    }
}
