//! Sorting a table, and choosing which of its rows show.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::PivotFilter;
use sheet_model::filter::{compare, passes};
use sheet_model::formula::{carried, shift};
use sheet_model::{CellPos, CellRange, CellValue};

use crate::page::{Table, gone, now, paths, tables};
use crate::session::{Draft, Refused, Session, hidden_rows};
use crate::tables::{check, find};
use crate::wire::Axes;

/// The most values that a column's menu lists.
const MOST_VALUES: usize = 2000;

/// The rows under a table's headers and above its totals.
pub(crate) fn data(range: CellRange, totals: bool) -> CellRange {
    let first = CellPos::new(range.start.row + 1, range.start.col);
    let last = (range.end.row - u32::from(totals)).max(first.row);
    CellRange::new(first, CellPos::new(last, range.end.col))
}

/// The filters of a table that can be read, with the place of the column each is on.
fn filters_of(part: Option<&Value>, columns: &[String]) -> Vec<(u32, PivotFilter)> {
    let list = part.and_then(|part| part.get("filters")?.as_array()).into_iter().flatten();
    let read = list.filter_map(|filter| {
        let filter: PivotFilter = serde_json::from_value(filter.clone()).ok()?;
        let lower = filter.column.to_lowercase();
        let at = columns.iter().position(|column| column.to_lowercase() == lower)?;
        Some((at as u32, filter))
    });
    read.collect()
}

/// Whether the filters let a row of a table show. `value` gives what a cell comes to.
fn shows(
    value: impl Fn(CellPos) -> CellValue,
    at: CellRange,
    row: u32,
    filters: &[(u32, PivotFilter)],
) -> bool {
    filters.iter().all(|(col, filter)| {
        passes(filter, &value(CellPos::new(row, at.start.col + col))).unwrap_or(true)
    })
}

/// Hides the rows from one to another that the filters of tables leave out, and shows the others again.
pub(crate) fn refresh(draft: &mut Draft, id: &str, rows: (u32, u32)) {
    let session = draft.session();
    refresh_with(draft, id, rows, &|pos| session.value(id, pos));
}

/// The same, where cells moved: `value` gives what the one that is now at a place comes to.
fn refresh_with(
    draft: &mut Draft,
    id: &str,
    (first, last): (u32, u32),
    value: &dyn Fn(CellPos) -> CellValue,
) {
    if first > last {
        return;
    }
    let mut hidden = vec![false; (last - first + 1) as usize];
    for table in tables(draft, id) {
        let filters = filters_of(now(draft, &table.path), &table.columns);
        if filters.is_empty() {
            continue;
        }
        let rows = data(table.range, table.totals);
        for row in rows.start.row.max(first)..=rows.end.row.min(last) {
            if !shows(value, table.range, row, &filters) {
                hidden[(row - first) as usize] = true;
            }
        }
    }
    let path = format!("sheets/{id}.json");
    let was = now(draft, &path).and_then(|settings| settings.get("rows")?.as_array());
    let was = was.cloned().unwrap_or_default();
    let new = marked(&was, first, &hidden);
    if new == was {
        return;
    }
    let settings = draft.part(&path);
    match new.is_empty() {
        true => settings.shift_remove("rows"),
        false => settings.insert("rows".into(), new.into()),
    };
}

/// The tables of a sheet that have filters: the file, the rows, and how many filters.
type Filtered = Vec<(String, (u32, u32), usize)>;

pub(crate) fn filtered(draft: &Draft, id: &str) -> Filtered {
    let all = tables(draft, id).into_iter().filter_map(|table| {
        let count = now(draft, &table.path)?.get("filters")?.as_array()?.len();
        let rows = data(table.range, table.totals);
        (count > 0).then_some((table.path, (rows.start.row, rows.end.row), count))
    });
    all.collect()
}

/// Leaves out the filters of a table's file whose column is not one of these.
pub(crate) fn keep(part: &mut Json<String, Value>, columns: &[String]) {
    let Some(filters) = part.get_mut("filters").and_then(Value::as_array_mut) else { return };
    filters.retain(|filter| {
        let own = filter.get("column").and_then(Value::as_str).unwrap_or_default().to_lowercase();
        columns.iter().any(|column| column.to_lowercase() == own)
    });
    if filters.is_empty() {
        part.shift_remove("filters");
    }
}

/// Works out again which rows show, once the tables that had filters have other rows or fewer filters.
pub(crate) fn settle(
    draft: &mut Draft,
    id: &str,
    before: &Filtered,
    value: impl Fn(CellPos) -> CellValue,
) {
    let after = filtered(draft, id);
    for (path, was, count) in before {
        let own = after.iter().find(|(own, ..)| own == path);
        if own.is_some_and(|(_, rows, n)| (rows, n) == (was, count)) {
            continue;
        }
        refresh_with(draft, id, *was, &value);
        if let Some((_, rows, _)) = own {
            refresh_with(draft, id, *rows, &value);
        }
    }
}

/// The rows to take out when a person deletes some: a filter keeps the ones that it hides, unless the
/// whole table goes.
pub(crate) fn to_remove(draft: &Draft, id: &str, from: u32, to: u32) -> Vec<(u32, u32)> {
    let mut gone: Vec<(u32, u32)> = tables(draft, id)
        .iter()
        .map(|table| (table.range.start.row, table.range.end.row))
        .filter(|(first, last)| from <= *first && *last <= to)
        .collect();
    let rows = CellRange::new(CellPos::new(from, 1), CellPos::new(to, 1));
    gone.extend(seen(draft, id, rows).iter().map(|part| (part.start.row, part.end.row)));
    gone.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (first, last) in gone {
        match out.last_mut() {
            Some((_, end)) if first <= *end + 1 => *end = last.max(*end),
            _ => out.push((first, last)),
        }
    }
    out
}

/// The entries for a sheet's rows with `filtered` on these ones only, from the row `first` on.
fn marked(list: &[Value], first: u32, hidden: &[bool]) -> Vec<Value> {
    let last = first + hidden.len() as u32 - 1;
    let read = |band: &Value| {
        let range = band.get("range")?.as_str()?;
        let (a, b) = range.split_once(':').unwrap_or((range, range));
        let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        Some((a.min(b), a.max(b)))
    };
    let mut out: Vec<(u32, u32, Json<String, Value>)> = Vec::new();
    let mut unread = Vec::new();
    // What each of these rows has now: the place of its entry.
    let mut own: Vec<Option<usize>> = vec![None; hidden.len()];
    let mut entries = Vec::new();
    for band in list {
        let (Some((a, b)), Some(entry)) = (read(band), band.as_object()) else {
            unread.push(band.clone());
            continue;
        };
        if a < first {
            out.push((a, b.min(first - 1), entry.clone()));
        }
        if b > last {
            out.push((a.max(last + 1), b, entry.clone()));
        }
        for row in a.max(first)..=b.min(last) {
            own[(row - first) as usize].get_or_insert(entries.len());
        }
        let mut entry = entry.clone();
        entry.shift_remove("filtered");
        entries.push(entry);
    }
    let mut start = 0;
    for at in 1..=hidden.len() {
        if at < hidden.len() && (own[at], hidden[at]) == (own[start], hidden[start]) {
            continue;
        }
        let mut entry = own[start].map(|n| entries[n].clone()).unwrap_or_default();
        entry.entry("range").or_insert(Value::Null);
        if hidden[start] {
            entry.insert("filtered".into(), true.into());
        }
        if entry.len() > 1 {
            out.push((first + start as u32, first + at as u32 - 1, entry));
        }
        start = at;
    }
    out.sort_by_key(|band| band.0);
    // Neighbours that say the same become one.
    let mut joined: Vec<(u32, u32, Json<String, Value>)> = Vec::new();
    for (a, b, mut entry) in out {
        entry.insert("range".into(), Value::Null);
        match joined.last_mut() {
            Some((_, end, same)) if *end + 1 == a && *same == entry => *end = b,
            _ => joined.push((a, b, entry)),
        }
    }
    let written = joined.into_iter().map(|(a, b, mut entry)| {
        let range = if a == b { a.to_string() } else { format!("{a}:{b}") };
        entry.insert("range".into(), range.into());
        Value::Object(entry)
    });
    written.chain(unread).collect()
}

/// The parts of a range whose rows no filter hides.
pub(crate) fn seen(draft: &Draft, id: &str, range: CellRange) -> Vec<CellRange> {
    let (_, hidden) = hidden_rows(now(draft, &format!("sheets/{id}.json")));
    let mut out = Vec::new();
    let mut next = range.start.row;
    let part =
        |a, b| CellRange::new(CellPos::new(a, range.start.col), CellPos::new(b, range.end.col));
    for (first, last) in hidden {
        if last < next || first > range.end.row {
            continue;
        }
        if first > next {
            out.push(part(next, first - 1));
        }
        next = last + 1;
    }
    if next <= range.end.row {
        out.push(part(next, range.end.row));
    }
    out
}

/// A filter as the page has it: as in the file, without the column.
#[derive(Clone, Debug, Deserialize)]
pub struct NewFilter(Json<String, Value>);

fn column_of(table: &Table, column: &str) -> Result<u32, Refused> {
    let lower = column.to_lowercase();
    let at = table.columns.iter().position(|name| name.to_lowercase() == lower);
    at.map(|at| at as u32).ok_or_else(|| {
        Refused(format!("The table {} has no column {column} any more.", table.name))
    })
}

/// Sets the filter of a column, or takes it away. Without a column, takes them all away.
pub(crate) fn set(
    draft: &mut Draft,
    id: &str,
    table: &str,
    column: Option<&str>,
    filter: Option<NewFilter>,
) -> Result<(), Refused> {
    let table = find(draft, id, table)?;
    let mut list = Vec::new();
    if let Some(column) = column {
        let at = column_of(&table, column)? as usize;
        let name = &table.columns[at];
        let own = now(draft, &table.path).and_then(|part| part.get("filters")?.as_array());
        let others = own.into_iter().flatten().filter(|filter| {
            let column = filter.get("column").and_then(Value::as_str).unwrap_or_default();
            column.to_lowercase() != name.to_lowercase()
        });
        list.extend(others.cloned());
        if let Some(NewFilter(filter)) = filter {
            let mut new = Json::from_iter([("column".to_string(), json!(name))]);
            new.extend(filter);
            let new = Value::Object(new);
            let read: Option<PivotFilter> = serde_json::from_value(new.clone()).ok();
            if read.is_none_or(|filter| passes(&filter, &CellValue::Blank).is_none()) {
                return Err(Refused("This filter does not say what to compare with.".into()));
            }
            list.push(new);
        }
    }
    let part = draft.part(&table.path);
    match list.is_empty() {
        true => part.shift_remove("filters"),
        false => part.insert("filters".into(), list.into()),
    };
    let rows = data(table.range, table.totals);
    refresh(draft, id, (rows.start.row, rows.end.row));
    Ok(())
}

/// Puts the rows of a table in the order of its columns, the first one first. `true` is for descending. As in Excel, the cells move and what reads them
/// from elsewhere does not follow.
pub(crate) fn sort(
    draft: &mut Draft,
    id: &str,
    table: &str,
    by: &[(&str, bool)],
) -> Result<(), Refused> {
    let table = find(draft, id, table)?;
    let col = |(column, descending): &(&str, bool)| {
        Ok((table.range.start.col + column_of(&table, column)?, *descending))
    };
    let by: Vec<(u32, bool)> = by.iter().map(col).collect::<Result<_, Refused>>()?;
    order(draft, id, data(table.range, table.totals), &by, Some(&table.path))
}

/// Puts the rows of plain cells in the order of columns of the sheet.
pub(crate) fn sort_cells(
    draft: &mut Draft,
    id: &str,
    rows: CellRange,
    by: &[(u32, bool)],
) -> Result<(), Refused> {
    // As far as cells hold something: blank ones go last anyway, and there are a million rows.
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let held = sheet.pieces(rows).into_iter().filter(|(_, line)| line.content != Content::Blank);
    let Some(last) = held.map(|(at, _)| at.end.row).max() else { return Ok(()) };
    let rows = CellRange::new(rows.start, CellPos::new(last.min(rows.end.row), rows.end.col));
    if by.iter().any(|(col, _)| !rows.contains(CellPos::new(rows.start.row, *col))) {
        return Err(Refused("The column to sort by is not one of these cells.".into()));
    }
    order(draft, id, rows, by, None)
}

/// Puts rows in the order of columns. `but` is the file of the table that they are in.
fn order(
    draft: &mut Draft,
    id: &str,
    rows: CellRange,
    by: &[(u32, bool)],
    but: Option<&str>,
) -> Result<(), Refused> {
    check(draft, id, rows, but)?;
    let session = draft.session();
    let name = session.sheet_name(id);
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    if let Some((pos, _)) = sheet.broken().iter().find(|(pos, _)| rows.contains(*pos)) {
        return Err(Refused(format!(
            "{pos} could not be read from its file, so the rows cannot be sorted. Clear it or type it \
             again first."
        )));
    }
    let first = rows.start.row;
    let key =
        |col| (first..=rows.end.row).map(move |row| session.value(id, CellPos::new(row, col)));
    let keys: Vec<(Vec<CellValue>, bool)> =
        by.iter().map(|(col, descending)| (key(*col).collect(), *descending)).collect();
    let mut order: Vec<u32> = (first..=rows.end.row).collect();
    order.sort_by(|a, b| {
        let each = keys.iter().map(|(keys, descending)| {
            let (a, b) = (&keys[(a - first) as usize], &keys[(b - first) as usize]);
            match (a, b) {
                (CellValue::Blank, _) | (_, CellValue::Blank) => compare(a, b),
                _ if *descending => compare(b, a),
                _ => compare(a, b),
            }
        });
        each.fold(Ordering::Equal, Ordering::then)
    });

    let mut places = vec![0; order.len()];
    for (to, from) in (first..).zip(&order) {
        places[(from - first) as usize] = to;
    }
    let mut cells: BTreeMap<(u32, u32), CellLine> = BTreeMap::new();
    for (range, line) in sheet.pieces(rows) {
        for pos in range.cells() {
            let mut line = line.clone();
            let to = places[(pos.row - first) as usize];
            if let Content::Formula(formula) = &mut line.content {
                let start = range.start;
                let across = i64::from(pos.col) - i64::from(start.col);
                let own = shift(formula, i64::from(pos.row) - i64::from(start.row), across);
                let by = i64::from(to) - i64::from(pos.row);
                *formula = carried(&own, by, name, (first, rows.end.row));
            }
            cells.insert((pos.col, to), line);
        }
    }
    sheet.clear(rows);
    // Formulas that go on in the same way become one run again.
    let mut run: Vec<(CellPos, CellLine)> = Vec::new();
    let mut plain = Vec::new();
    let bare = |line: &CellLine| CellLine { content: Content::Blank, ..line.clone() };
    let mut lay = |run: &mut Vec<(CellPos, CellLine)>| {
        let (Some((start, line)), Some((end, _))) = (run.first(), run.last()) else { return };
        let (start, line) = (*start, line.clone());
        let formula = |pos: CellPos| match &run[(pos.row - start.row) as usize].1.content {
            Content::Formula(formula) => formula.clone(),
            _ => String::new(),
        };
        sheet.lay_formulas(&line, CellRange::new(start, *end), formula);
        run.clear();
    };
    for ((col, row), line) in cells {
        let pos = CellPos::new(row, col);
        if !matches!(line.content, Content::Formula(_)) {
            plain.push((pos, line));
            continue;
        }
        let goes_on = run.last().is_some_and(|(before, last)| {
            before.col == col && before.row + 1 == row && bare(last) == bare(&line)
        });
        if !goes_on {
            lay(&mut run);
        }
        run.push((pos, line));
    }
    lay(&mut run);
    let mut writer = sheet.writer(rows);
    for (pos, line) in plain {
        writer.put(pos, line);
    }
    refresh_with(draft, id, (first, rows.end.row), &|pos| {
        let was = if rows.contains(pos) { order[(pos.row - first) as usize] } else { pos.row };
        session.value(id, CellPos::new(was, pos.col))
    });
    carry_comments(draft, id, rows, &places);
    Ok(())
}

/// Comments on one row of a list go along with it.
fn carry_comments(draft: &mut Draft, id: &str, rows: CellRange, places: &[u32]) {
    let Some(axes) = draft.sheet(id).map(|sheet| Axes::of(sheet)) else { return };
    let first = rows.start.row;
    for path in paths(draft).into_iter().filter(|path| path.starts_with("comments/")) {
        let anchors = now(draft, &path).and_then(|part| part.get("anchors")?.as_array());
        let Some(mut anchors) = anchors.cloned() else { continue };
        let mut any = false;
        for anchor in &mut anchors {
            let end = |key: &str, at: usize| anchor.get(key)?.get(at)?.as_str();
            let on_it = anchor.get("sheet").and_then(Value::as_str) == Some(id);
            let row = end("from", 0).filter(|row| on_it && end("to", 0) == Some(*row));
            let Some(row) = row.and_then(|row| axes.rows.place(row)) else { continue };
            let cols = ["from", "to"].map(|key| axes.cols.place(end(key, 1)?));
            let [Some(a), Some(b)] = cols else { continue };
            let there = |col| rows.contains(CellPos::new(row, col));
            if !there(a) || !there(b) {
                continue;
            }
            let to = places[(row - first) as usize];
            if to == row {
                continue;
            }
            any = true;
            anchor["from"][0] = axes.rows.id(to).into();
            anchor["to"][0] = axes.rows.id(to).into();
            let at = CellRange::new(CellPos::new(to, a), CellPos::new(to, b));
            anchor["a1"] = at.to_string().into();
        }
        if any {
            draft.part(&path).insert("anchors".into(), anchors.into());
        }
    }
}

/// The day of a date that has a time.
fn timed(value: &CellValue) -> Option<i64> {
    match value {
        CellValue::Number(n) if n.fract() != 0.0 => Some(n.floor() as i64),
        _ => None,
    }
}

/// The values of a table's column for its menu, from the rows that its other filters let show.
/// With `words`, only those that show them.
pub(crate) fn column(
    session: &Session,
    id: &str,
    table: &str,
    column: &str,
    words: &str,
) -> Option<Value> {
    let (_, own) = session.tables().into_iter().find(|(own, _)| own == table)?;
    let part = session.files().parts.get(&format!("tables/{table}.json"));
    let lower = column.to_lowercase();
    let at = own.columns.iter().position(|name| name.to_lowercase() == lower)? as u32;
    let (mine, others): (Vec<_>, Vec<_>) =
        filters_of(part, &own.columns).into_iter().partition(|(col, _)| *col == at);
    let rows = data(own.at.range, own.totals);
    let value = |pos| session.value(id, pos);
    // As a filter tells them apart: by the value, and texts in any letter case.
    let mut found: HashMap<String, (CellValue, Value, String, bool)> = HashMap::new();
    for row in rows.start.row..=rows.end.row {
        if !shows(value, own.at.range, row, &others) {
            continue;
        }
        let pos = CellPos::new(row, rows.start.col + at);
        let value = match value(pos) {
            CellValue::Text(text) if text.is_empty() => CellValue::Blank,
            value => value,
        };
        let line = session.cells(id).get(&pos);
        let dated = line.is_some_and(|line| {
            let format = line.format.as_ref().and_then(|name| session.format(name));
            format.map_or(matches!(line.content, Content::Date(_)), |format| format.is_date())
        });
        let input = match &value {
            CellValue::Blank => json!(""),
            CellValue::Number(n) => match sheet_model::Date::from_serial(*n) {
                Some(date) if dated => json!({ "date": date }),
                _ => json!(n),
            },
            CellValue::Text(text) => json!(text),
            CellValue::Bool(yes) => json!(yes),
            CellValue::Error { error } => json!(error.to_string()),
        };
        found.entry(input.to_string().to_lowercase()).or_insert_with(|| {
            let on = shows(|pos| session.value(id, pos), own.at.range, row, &mine);
            let text = session.show(line, &value).text;
            (value, input, text, on)
        });
    }
    let mut all: Vec<_> = found.into_values().collect();
    all.sort_by(|a, b| compare(&a.0, &b.0));
    let is_blank = |value: &CellValue| *value == CellValue::Blank;
    let mut held = all.iter().filter(|(value, ..)| !is_blank(value)).peekable();
    let some = held.peek().is_some();
    let numbers = some && held.all(|(value, ..)| matches!(value, CellValue::Number(_)));
    let dates =
        numbers && all.iter().all(|(value, input, ..)| is_blank(value) || input.is_object());
    if dates {
        // A day alone is all of it, so where the day has other times, midnight is a number.
        let days: BTreeSet<i64> = all.iter().filter_map(|(value, ..)| timed(value)).collect();
        for (value, input, ..) in &mut all {
            if let CellValue::Number(n) = value
                && n.fract() == 0.0
                && days.contains(&(*n as i64))
            {
                *input = json!(n);
            }
        }
    }
    let own = mine.first().map(|(_, filter)| json!(filter));
    let filter = |key: &str| own.as_ref().and_then(|filter| filter.get(key));
    // What the column's own filter names without being listed, because the list is too long or other
    // filters hide it. A name can mean several values, such as a day all of its times, so the values
    // themselves are given where they are known.
    let named = match filter("value") {
        Some(Value::Array(all)) => all.clone(),
        Some(one) => vec![one.clone()],
        None => Vec::new(),
    };
    let is_there = |with: &Value| {
        let one = json!({ "column": column, "op": "equal", "value": with });
        let one = serde_json::from_value::<PivotFilter>(one).ok();
        one.is_some_and(|one| all.iter().any(|(value, ..)| passes(&one, value) == Some(true)))
    };
    let known: HashSet<String> =
        all.iter().map(|(_, input, ..)| input.to_string().to_lowercase()).collect();
    let mut unlisted: Vec<Value> = named
        .into_iter()
        .filter(|with| !known.contains(&with.to_string().to_lowercase()) && !is_there(with))
        .collect();
    let named_are_on = match filter("op").and_then(Value::as_str) {
        Some("equal") => Some(true),
        Some("notEqual") => Some(false),
        _ => None,
    };
    let words = words.to_lowercase();
    let mut values = Vec::new();
    let (mut more, mut more_on) = (false, 0);
    for (_, input, text, on) in all {
        let is_found = words.is_empty() || text.to_lowercase().contains(&words);
        if is_found && values.len() < MOST_VALUES {
            values.push(json!({ "text": text, "value": input, "on": on }));
            continue;
        }
        more |= is_found;
        more_on += u32::from(is_found && on);
        if named_are_on == Some(on) {
            unlisted.push(input);
        }
    }
    Some(json!({
        "values": values,
        "more": more,
        "moreOn": more_on,
        "kind": if dates { "date" } else if numbers { "number" } else { "text" },
        "filter": own,
        "unlisted": unlisted,
    }))
}
