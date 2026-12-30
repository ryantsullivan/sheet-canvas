//! Tables as a person makes and changes them on the page.

use std::cell::Cell;
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_model::address::{MAX_COLS, MAX_ROWS};
use sheet_model::cells::{CellLine, Content};
use sheet_model::formula::{
    TableCells, escaped_column, grown, relocate, rename_table, shift, with_table, without_table,
};
use sheet_model::{CellPos, CellRange, CellValue};

use crate::filter;
use crate::follow::How;
use crate::limits::{Choice, without};
use crate::page::{
    Axis, Moving, Rect, Table, free_column, gone, insert, now, paths, relocate_cells,
};
use crate::page::{rewrite_all, tables};
use crate::session::{self, Draft, Refused, Session};
use crate::{merges, target};

/// What Excel offers for a cell of the total row, by the number that `SUBTOTAL` has for it. Rows that
/// are hidden do not count.
const TOTALS: [(&str, u32); 8] = [
    ("Sum", 109),
    ("Average", 101),
    ("Count", 103),
    ("Count numbers", 102),
    ("Highest", 104),
    ("Lowest", 105),
    ("Standard deviation", 107),
    ("Variance", 110),
];

fn total(function: u32, table: &str, column: &str) -> String {
    format!("=SUBTOTAL({function},{table}[{}])", escaped_column(column))
}

/// What a person changes about a table. What is left out stays.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Changed {
    #[serde(default)]
    pub name: Option<String>,
    /// All of its cells, which start at the same header row.
    #[serde(default)]
    pub range: Option<Rect>,
    #[serde(default)]
    pub totals: Option<bool>,
    #[serde(default)]
    pub banded: Option<bool>,
}

/// The tables on a sheet, each with its id and whether every other row is shaded.
pub(crate) fn on(session: &Session, sheet: &str) -> Vec<(String, session::Table, bool)> {
    let own = session.tables().into_iter().filter(|(_, table)| table.at.sheet == sheet);
    let shown = own.map(|(id, table)| {
        let file = session.files().parts.get(&format!("tables/{id}.json"));
        let banded = file.and_then(|file| file.get("banded")?.as_bool()).unwrap_or(false);
        (id, table, banded)
    });
    shown.collect()
}

/// The part of a table that cells of a range are in, which decides how they look under a look of their
/// own. The rows between the shaded ones are a `row`.
pub(crate) fn parts(
    session: &Session,
    sheet: &str,
    shown: CellRange,
) -> BTreeMap<CellPos, &'static str> {
    let mut out = BTreeMap::new();
    for (_, table, banded) in on(session, sheet) {
        let CellRange { start, end } = table.at.range;
        for row in start.row.max(shown.start.row)..=end.row.min(shown.end.row) {
            let part = match row {
                _ if row == start.row => "header",
                _ if table.totals && row == end.row => "total",
                _ if banded && (row - start.row).is_multiple_of(2) => "band",
                _ => "row",
            };
            let cols = start.col.max(shown.start.col)..=end.col.min(shown.end.col);
            out.extend(cols.map(|col| (CellPos::new(row, col), part)));
        }
    }
    out
}

/// The tables of a sheet, as `SheetTable` in `grid/src/model.ts` has them.
pub(crate) fn shown(session: &Session, sheet: &str) -> Vec<Value> {
    let all = on(session, sheet).into_iter().map(|(id, table, banded)| {
        let file = session.files().parts.get(&format!("tables/{id}.json"));
        let filters = file.and_then(|file| file.get("filters")).cloned();
        let filters = filters.filter(Value::is_array).unwrap_or_else(|| json!([]));
        json!({
            "id": id,
            "name": table.name,
            "range": Rect::of(table.at.range),
            "columns": table.columns,
            "totals": table.totals,
            "banded": banded,
            "filters": filters,
        })
    });
    all.collect()
}

/// What can be chosen in a cell of a total row. Nothing elsewhere.
pub(crate) fn totals(session: &Session, sheet: &str, pos: CellPos) -> Vec<Choice> {
    let found = on(session, sheet).into_iter().find(|(_, table, _)| {
        let range = table.at.range;
        table.totals && range.contains(pos) && pos.row == range.end.row
    });
    let Some((_, table, _)) = found else { return Vec::new() };
    let at = (pos.col - table.at.range.start.col) as usize;
    let Some(column) = table.columns.get(at) else { return Vec::new() };
    let choice = |(text, function): (&str, u32)| Choice {
        text: text.into(),
        input: total(function, &table.name, column),
        color: None,
    };
    TOTALS.into_iter().map(choice).collect()
}

/// Refuses cells that a table cannot have. `but` is the file of the table that they are for.
pub(crate) fn check(
    draft: &Draft,
    id: &str,
    range: CellRange,
    but: Option<&str>,
) -> Result<(), Refused> {
    let mut others = tables(draft, id).into_iter().filter(|table| Some(&*table.path) != but);
    if let Some(table) = others.find(|table| table.range.overlaps(&range)) {
        return Err(Refused(format!("Some of these cells are in the table {}.", table.name)));
    }
    let mut blocks = draft.session().blocks().iter();
    if let Some(block) = blocks.find(|b| b.at.sheet == id && b.at.range.overlaps(&range)) {
        return Err(draft.session().not_over(block));
    }
    if merges::on(draft, id).iter().any(|merge| merge.overlaps(&range)) {
        return Err(Refused(
            "Some of these cells are merged. Split them first, since each cell of a table stays by \
             itself."
                .into(),
        ));
    }
    Ok(())
}

/// Whether cells hold nothing, and nothing else has them.
fn is_free(draft: &mut Draft, id: &str, range: CellRange) -> Result<bool, Refused> {
    let free = range.end.row <= MAX_ROWS && check(draft, id, range, None).is_ok();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    // One that could not be read from its file holds something.
    let free = free && !sheet.broken().iter().any(|(pos, _)| range.contains(*pos));
    let blank = |(_, line): &(CellRange, CellLine)| line.content == Content::Blank;
    Ok(free && sheet.pieces(range).iter().all(blank))
}

/// Whether something reads only cells of this range, and would have nothing to read without them.
fn is_read(draft: &mut Draft, id: &str, range: CellRange) -> bool {
    let read = Cell::new(false);
    let name = draft.session().sheet_name(id).to_lowercase();
    rewrite_all(draft, How::Block, |own, formula| {
        relocate(formula, |sheet, at| {
            let here = sheet.map_or(own == Some(id), |sheet| sheet.to_lowercase() == name);
            if here && range.contains(at.start) && range.contains(at.end) {
                read.set(true);
            }
            Some(at)
        });
        formula.to_string()
    });
    read.get()
}

/// Whole rows and columns, as far as they hold something.
fn trimmed(draft: &mut Draft, id: &str, mut range: CellRange) -> Result<CellRange, Refused> {
    if range.end.row < MAX_ROWS && range.end.col < MAX_COLS {
        return Ok(range);
    }
    let pieces = draft.sheet(id).ok_or_else(gone)?.pieces(range).into_iter();
    let held = pieces.filter(|(_, line)| line.content != Content::Blank).map(|(at, _)| at.end);
    let first = (range.start.row, range.start.col);
    let (row, col) = held.fold(first, |(r, c), end| (r.max(end.row), c.max(end.col)));
    if range.end.row == MAX_ROWS {
        range.end.row = row;
    }
    if range.end.col == MAX_COLS {
        range.end.col = col;
    }
    Ok(range)
}

fn row(range: CellRange, row: u32) -> CellRange {
    CellRange::new(CellPos::new(row, range.start.col), CellPos::new(row, range.end.col))
}

/// Puts a new row into the sheet, which must not go through another table.
fn new_row(
    draft: &mut Draft,
    id: &str,
    at: u32,
    ids: impl Iterator<Item = String>,
) -> Result<(), Refused> {
    if at > MAX_ROWS {
        return Err(Refused("There is no row left under the last one of the sheet.".into()));
    }
    let through = |table: &Table| table.range.start.row < at && at <= table.range.end.row;
    if let Some(table) = tables(draft, id).into_iter().find(through) {
        return Err(Refused(format!(
            "This needs another row, which would go through the table {} beside it.",
            table.name
        )));
    }
    insert(draft, id, Axis::Row, at, 1, ids)
}

/// The names of columns by their header cells, which hold them as text from then on.
fn name_columns(
    draft: &mut Draft,
    id: &str,
    header: CellRange,
    columns: &mut [String],
) -> Result<(), Refused> {
    let session = draft.session();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let broken: Vec<CellPos> = sheet.broken().into_iter().map(|(pos, _)| pos).collect();
    for (at, col) in (header.start.col..=header.end.col).enumerate() {
        if !columns[at].is_empty() {
            continue;
        }
        let pos = CellPos::new(header.start.row, col);
        if broken.contains(&pos) {
            return Err(Refused(format!(
                "{pos} could not be read from its file, so it cannot name a column. Clear it or type \
                 it again first."
            )));
        }
        let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
        let text = match &had.content {
            Content::Text(text) => text.to_string(),
            Content::Blank => String::new(),
            _ => session.shown(id, pos).text,
        };
        let name = free_column(columns, text.trim());
        sheet.put(pos, Some(CellLine { content: named(&had.content, &name), ..had }));
        columns[at] = name;
    }
    Ok(())
}

/// What a header holds that has this name. Its words keep their looks when they say it already.
pub(crate) fn named(had: &Content, name: &str) -> Content {
    match had {
        Content::Text(words) if **words == *name => had.clone(),
        _ => Content::Text(name.into()),
    }
}

pub(crate) fn is_taken(session: &Session, name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let defined = session.names().iter().any(|own| own.name.to_lowercase() == lower);
    session.named(name).or(defined.then_some("cells"))
}

/// Makes a table of cells, whose first row is its header, or gets one above it.
pub(crate) fn make(
    draft: &mut Draft,
    id: &str,
    mut range: CellRange,
    headers: bool,
    name: Option<&str>,
    ids: impl Iterator<Item = String>,
) -> Result<(), Refused> {
    if let Some(name) = name {
        target::check_name(name)?;
        if let Some(what) = is_taken(draft.session(), name) {
            return Err(Refused(format!("`{name}` is already the name of {what}.")));
        }
    }
    range = trimmed(draft, id, range)?;
    check(draft, id, range, None)?;
    let under = range.end.row + 1;
    if !headers {
        let below = row(range, under);
        if is_free(draft, id, below)? && !is_read(draft, id, below) {
            let to = CellPos::new(range.start.row + 1, range.start.col);
            relocate_cells(draft, id, range, to, Moving::Cells)?;
        } else {
            new_row(draft, id, range.start.row, ids)?;
        }
        range.end.row = under;
    } else if range.rows() == 1 {
        if !is_free(draft, id, row(range, under))? {
            return Err(Refused(
                "A table needs a row under its headers. Select the rows below them too.".into(),
            ));
        }
        range.end.row = under;
    }
    let mut columns = vec![String::new(); range.cols() as usize];
    name_columns(draft, id, row(range, range.start.row), &mut columns)?;

    let session = draft.session();
    let free = |name: &String| is_taken(session, name).is_none();
    let name = name.map(str::to_string);
    let name = name.or_else(|| (1..).map(|n| format!("Table{n}")).find(free));
    let name = name.expect("names never run out");
    let known = paths(draft);
    let file = target::new_id(&name, |id| known.contains(&format!("tables/{id}.json")));
    let part = draft.part(&format!("tables/{file}.json"));
    part.insert("name".into(), name.into());
    part.insert("ref".into(), session.address(id, range).into());
    part.insert("columns".into(), columns.into());
    part.insert("banded".into(), true.into());
    Ok(())
}

pub(crate) fn find(draft: &Draft, id: &str, table: &str) -> Result<Table, Refused> {
    let path = format!("tables/{table}.json");
    let found = tables(draft, id).into_iter().find(|table| table.path == path);
    found.ok_or_else(|| Refused("This table is not there any more.".into()))
}

pub(crate) fn change(
    draft: &mut Draft,
    id: &str,
    table: &str,
    to: Changed,
    ids: impl Iterator<Item = String>,
) -> Result<(), Refused> {
    let mut table = find(draft, id, table)?;
    let filtered = filter::filtered(draft, id);
    let session = draft.session();
    if let Some(name) = to.name.as_deref().map(str::trim).filter(|name| *name != table.name) {
        rename(draft, &table, name)?;
        table.name = name.to_string();
    }
    // The total row goes before the table gets other rows, and comes under the new last one.
    if to.totals == Some(false) && table.totals {
        draft.sheet(id).ok_or_else(gone)?.clear(row(table.range, table.range.end.row));
        table.range.end.row -= 1;
        table.totals = false;
        draft.part(&table.path).shift_remove("totals");
    }
    if let Some(range) = to.range {
        let range = trimmed(draft, id, range.range())?;
        if range != table.range {
            resize(draft, id, &mut table, range)?;
        }
    }
    if to.totals == Some(true) && !table.totals {
        add_totals(draft, id, &table, ids)?;
        table.range.end.row += 1;
        draft.part(&table.path).insert("totals".into(), true.into());
    }
    let place = session.address(id, table.range);
    draft.part(&table.path).insert("ref".into(), place.into());
    filter::settle(draft, id, &filtered, |pos| session.value(id, pos));
    if let Some(banded) = to.banded {
        draft.part(&table.path).insert("banded".into(), banded.into());
    }
    Ok(())
}

fn rename(draft: &mut Draft, table: &Table, name: &str) -> Result<(), Refused> {
    target::check_name(name)?;
    // The same name in other letters is still its own.
    if name.to_lowercase() != table.name.to_lowercase()
        && let Some(what) = is_taken(draft.session(), name)
    {
        return Err(Refused(format!("`{name}` is already the name of {what}.")));
    }
    // Open suggestions still have the old name.
    draft.moved = true;
    rewrite_all(draft, How::Sheets, |_, formula| rename_table(formula, &table.name, name));
    let is_it = |text: &Value| {
        text.as_str().is_some_and(|text| text.to_lowercase() == table.name.to_lowercase())
    };
    for item in draft.book.get_mut("watched").and_then(Value::as_array_mut).into_iter().flatten() {
        if is_it(item) {
            *item = name.into();
        }
    }
    for path in paths(draft).into_iter().filter(|path| path.starts_with("pivots/")) {
        if now(draft, &path).and_then(|pivot| pivot.get("source")).is_some_and(is_it) {
            draft.part(&path).insert("source".into(), name.into());
        }
    }
    draft.part(&table.path).insert("name".into(), name.into());
    Ok(())
}

/// Gives a table more or fewer rows and columns, around the cells as they are.
fn resize(draft: &mut Draft, id: &str, table: &mut Table, range: CellRange) -> Result<(), Refused> {
    let was = table.range;
    if range.start.row != was.start.row || !range.overlaps(&was) {
        return Err(Refused(format!(
            "The table's headers stay in row {}, so its cells start there.",
            was.start.row
        )));
    }
    if range.rows() < 2 {
        return Err(Refused("A table needs a row under its headers.".into()));
    }
    if table.totals && range.end.row != was.end.row {
        return Err(Refused(
            "Take the total row away first. It can be put back under the new last row.".into(),
        ));
    }
    if table.columns.len() != was.cols() as usize {
        return Err(Refused("The table's file does not name each of its columns.".into()));
    }
    check(draft, id, range, Some(&table.path))?;
    let own = |col: u32| match (was.start.col..=was.end.col).contains(&col) {
        true => table.columns[(col - was.start.col) as usize].clone(),
        false => String::new(),
    };
    let mut columns: Vec<String> = (range.start.col..=range.end.col).map(own).collect();
    name_columns(draft, id, row(range, range.start.row), &mut columns)?;
    // In the cells that leave, formulas went without the table's name.
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    for part in without(was, &[range]) {
        sheet.rewrite_in(part, |formula| with_table(formula, &table.name));
    }
    let part = draft.part(&table.path);
    filter::keep(part, &columns);
    part.insert("columns".into(), columns.clone().into());
    (table.range, table.columns) = (range, columns);
    Ok(())
}

/// Makes a table larger for what a person types right under it or right beside it, as Excel does. New
/// rows look like the last one, and calculated columns go on in them.
pub(crate) fn grow<'a>(
    draft: &mut Draft,
    id: &str,
    typed: CellRange,
    inputs: impl Iterator<Item = &'a str>,
) -> Result<(), Refused> {
    let within = |a: u32, b: u32, first: u32, last: u32| first <= a && b <= last;
    let found = tables(draft, id).into_iter().find_map(|table| {
        let CellRange { start, end } = table.range;
        let (a, b) = (typed.start, typed.end);
        let whole = table.columns.len() == table.range.cols() as usize;
        let under =
            !table.totals && a.row == end.row + 1 && within(a.col, b.col, start.col, end.col);
        let beside = a.col == end.col + 1 && within(a.row, b.row, start.row, end.row);
        let new = match () {
            () if !whole => return None,
            () if under => {
                CellRange::new(CellPos::new(a.row, start.col), CellPos::new(b.row, end.col))
            }
            () if beside => {
                CellRange::new(CellPos::new(start.row, a.col), CellPos::new(end.row, b.col))
            }
            () => return None,
        };
        Some((table, new, under))
    });
    let Some((table, new, under)) = found else { return Ok(()) };
    // Something that is there already is not part of the table.
    if !is_free(draft, id, new)? {
        return Ok(());
    }
    let session = draft.session();
    let sheet_name = session.sheet_name(id).to_lowercase();
    // A total that someone writes under a table stays under it. In the table it would read itself.
    if under && inputs.into_iter().any(|input| reads(input, &sheet_name, &table)) {
        return Ok(());
    }
    let range = CellRange::new(table.range.start, new.end);
    draft.part(&table.path).insert("ref".into(), session.address(id, range).into());
    if !under {
        let mut columns = table.columns;
        columns.resize(range.cols() as usize, String::new());
        name_columns(draft, id, row(range, range.start.row), &mut columns)?;
        draft.part(&table.path).insert("columns".into(), columns.into());
        return Ok(());
    }
    let data = filter::data(table.range, false);
    rewrite_all(draft, How::Block, |own, formula| {
        let here =
            |on: Option<&str>| on.map_or(own == Some(id), |on| on.to_lowercase() == sheet_name);
        grown(formula, here, data, new.rows())
    });
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    for col in new.start.col..=new.end.col {
        let (first, last) = (data.start.row, data.end.row);
        let own = CellRange::new(CellPos::new(first, col), CellPos::new(last, col));
        let to = CellRange::new(CellPos::new(new.start.row, col), CellPos::new(new.end.row, col));
        let Some(like) = sheet.at(own.end) else { continue };
        let pieces = sheet.pieces(own);
        // As the first row has it.
        let formula = |(at, line): &(CellRange, CellLine)| match &line.content {
            Content::Formula(formula) => {
                Some(shift(formula, i64::from(first) - i64::from(at.start.row), 0))
            }
            _ => None,
        };
        let one = pieces.first().and_then(formula);
        let all = pieces.iter().map(|(at, _)| at.rows()).sum::<u32>() == own.rows()
            && pieces.iter().all(|piece| formula(piece) == one);
        for pos in to.cells() {
            // How it looks where nothing has a look of its own yet.
            let had = sheet.at(pos);
            let content = match (&one, &like.content) {
                (Some(one), _) if all => {
                    Content::Formula(shift(one, i64::from(pos.row) - i64::from(first), 0))
                }
                _ => Content::Blank,
            };
            let dressed = had.filter(|line| {
                line.role.is_some() || line.format.is_some() || line.style.is_some()
            });
            let line = CellLine { content, ..dressed.unwrap_or_else(|| like.clone()) };
            sheet.put(pos, Some(line));
        }
    }
    Ok(())
}

/// Whether what is typed on a sheet is a formula that reads a table there, by its cells or its name.
/// What reads only its own row of the table, as in `[@Load]`, does not count.
fn reads(input: &str, sheet_name: &str, table: &Table) -> bool {
    if !input.starts_with('=') {
        return false;
    }
    let found = Cell::new(false);
    relocate(input, |sheet, range| {
        if sheet.is_none_or(|sheet| sheet.to_lowercase() == sheet_name) {
            found.set(found.get() || range.overlaps(&table.range));
        }
        Some(range)
    });
    let (input, name) = (input.to_lowercase(), table.name.to_lowercase());
    let by_name = input.match_indices(&name).any(|(at, _)| {
        let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
        let after = &input[at + name.len()..];
        !input[..at].ends_with(part)
            && !after.starts_with(part)
            && !after.starts_with("[@")
            && !after.starts_with("[[#this row]")
    });
    found.get() || by_name
}

/// Puts a total row under a table: the word, and what the last column comes to, as in Excel.
fn add_totals(
    draft: &mut Draft,
    id: &str,
    table: &Table,
    ids: impl Iterator<Item = String>,
) -> Result<(), Refused> {
    let CellRange { start, end } = table.range;
    let under = row(table.range, end.row + 1);
    if !is_free(draft, id, under)? {
        new_row(draft, id, under.start.row, ids)?;
    }
    let session = draft.session();
    let data = CellRange::new(CellPos::new(start.row + 1, end.col), end);
    let held = session.held(id, data).into_keys().map(|pos| session.value(id, pos));
    let held: Vec<CellValue> = held.filter(|value| *value != CellValue::Blank).collect();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    if start.col < end.col {
        sheet.put(under.start, Some(CellLine::new(Content::Text("Total".into()))));
    }
    if let (false, Some(column)) = (held.is_empty(), table.columns.last()) {
        // Anything but a number is only counted.
        let sum = held.iter().all(|v| matches!(v, CellValue::Number(_) | CellValue::Error { .. }));
        let format = sheet.at(end).and_then(|line| line.format).filter(|_| sum);
        let formula = total(if sum { 109 } else { 103 }, &table.name, column);
        let line = CellLine { format, ..CellLine::new(Content::Formula(formula)) };
        sheet.put(under.end, Some(line));
    }
    Ok(())
}

/// Leaves the cells of a table, which is one no more. What read it by name reads the same cells.
pub(crate) fn release(draft: &mut Draft, id: &str, table: &str) -> Result<(), Refused> {
    let table = find(draft, id, table)?;
    let lower = table.name.to_lowercase();
    let reads = |path: &String| {
        let part = now(draft, path)?;
        let text = |value: &Value| value.as_str().map(str::to_lowercase);
        let (folder, _) = path.split_once('/')?;
        let filters = part.get("filters").and_then(Value::as_array).into_iter().flatten();
        let mut columns = filters.filter_map(|filter| filter.get("columns")?.as_array()).flatten();
        match folder {
            "pivots" if text(part.get("source")?)? == lower => {
                Some(format!("The pivot {}", part.get("name")?.as_str()?))
            }
            "dashboards"
                if columns.any(|column| {
                    text(column).is_some_and(|column| column.starts_with(&format!("{lower}[")))
                }) =>
            {
                Some("A filter of a dashboard".to_string())
            }
            _ => None,
        }
    };
    let session = draft.session();
    let cells = TableCells {
        name: &table.name,
        sheet: session.sheet_name(id),
        range: table.range,
        columns: &table.columns,
        totals: table.totals,
    };
    // A name has no row of its own, so none that reads the one of its reader can be written.
    let errors = |formula: &str| formula.matches("#VALUE!").count();
    let named = session.names().into_iter().find(|name| {
        errors(&without_table(&name.refers, &cells, None, false)) > errors(&name.refers)
    });
    let named = named.map(|name| format!("The name {}", name.name));
    if let Some(what) = named.or_else(|| paths(draft).iter().find_map(reads)) {
        return Err(Refused(format!(
            "{what} needs the table {}. Change or remove that first.",
            table.name
        )));
    }
    // Those that read their own row first, since what they say depends on where they are.
    for on in session.order() {
        let new = |at: CellPos, formula: &str| {
            let inside = on == id && table.range.contains(at);
            without_table(formula, &cells, Some(at), inside)
        };
        let sheet = match draft.sheets.get(on) {
            Some(sheet) => sheet.as_ref(),
            None => session.files().sheets.get(on),
        };
        let reads = |line: &CellLine| {
            matches!(&line.content, Content::Formula(formula)
                if formula.contains('[') || formula.to_lowercase().contains(&lower))
        };
        if sheet.is_some_and(|sheet| sheet.cells.values().any(reads)) {
            draft.sheet(on).ok_or_else(gone)?.rewrite_at(false, new);
        }
    }
    for on in session.order() {
        let path = format!("sheets/{on}.json");
        for list in ["conditional", "validation"] {
            let own = now(draft, &path).and_then(|part| part.get(list)).and_then(Value::as_array);
            let Some(was) = own.cloned() else { continue };
            let new: Vec<Value> = was.iter().map(|rule| rule_without(rule, &cells)).collect();
            if new != was {
                draft.part(&path).insert(list.into(), new.into());
            }
        }
    }
    draft.moved = true;
    // These show the headers too, unlike a formula that has the name alone.
    let last = CellPos::new(table.range.end.row - u32::from(table.totals), table.range.end.col);
    let whole = session.address(id, CellRange::new(table.range.start, last));
    let is_it = |text: &Value| text.as_str().is_some_and(|text| text.to_lowercase() == lower);
    for path in paths(draft).into_iter().filter(|path| path.starts_with("dashboards/")) {
        let shows = |tile: &Value| tile.get("source").is_some_and(is_it);
        let tiles = now(draft, &path).and_then(|part| part.get("tiles")?.as_array());
        if !tiles.is_some_and(|tiles| tiles.iter().any(shows)) {
            continue;
        }
        let tiles = draft.part(&path).get_mut("tiles").and_then(Value::as_array_mut);
        for tile in tiles.into_iter().flatten().filter(|tile| shows(tile)) {
            tile["source"] = whole.clone().into();
        }
    }
    for item in draft.book.get_mut("watched").and_then(Value::as_array_mut).into_iter().flatten() {
        if is_it(item) {
            *item = whole.clone().into();
        }
    }
    rewrite_all(draft, How::Sheets, |_, formula| without_table(formula, &cells, None, false));
    draft.drop_part(&table.path);
    let rows = filter::data(table.range, table.totals);
    filter::refresh(draft, id, (rows.start.row, rows.end.row));
    Ok(())
}

/// A conditional format or a validation, whose formulas are written for the first cell of its range.
fn rule_without(rule: &Value, table: &TableCells) -> Value {
    let mut new = rule.clone();
    let range = rule.get("range").and_then(Value::as_str);
    let at = range.and_then(|range| range.parse::<CellRange>().ok()).map(|range| range.start);
    for value in new.as_object_mut().into_iter().flat_map(|rule| rule.values_mut()) {
        if let Some(formula) = value.as_str().filter(|text| text.starts_with('=')) {
            *value = without_table(formula, table, at, false).into();
        }
    }
    new
}
