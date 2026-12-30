//! Rows, columns and whole sheets put in, taken out, moved or renamed for Claude. The page does the same
//! with [`SheetEdit`](crate::page::SheetEdit); here it can also wait as a suggestion, which holds what to
//! do and not what comes out, so that it is done to the workbook as it is when it is taken.

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_model::address::{col_name, col_number};
use sheet_model::cells::{CellLine, Content, SheetCells};
use sheet_model::edit::Cutter;
use sheet_model::files::{Arrangement, Line, SortBy, TableChange};
use sheet_model::formula;
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};
use yrs::TransactionMut;

use crate::build::{self, Done, answer, checked, read_args, read_value, refuse, role_for, run};
use crate::page::{
    self, Axis, Moving, Rect, SheetsEdit, bands, gone, headers, lines, now, paths, relocate_cells,
};
use crate::route::Call;
use crate::session::{Draft, Place, Refused, Session};
use crate::target::{self, Target};
use crate::wire::{Axes, Moves};
use crate::{extend, filter, tables};

const EVERYTHING: CellRange =
    CellRange { start: CellPos { row: 1, col: 1 }, end: CellPos { row: MAX_ROWS, col: MAX_COLS } };

/// The rows or columns that one call puts in.
const MOST_LINES: u32 = 10_000;

fn axis_of(line: Line) -> Axis {
    match line {
        Line::Rows => Axis::Row,
        Line::Columns => Axis::Col,
    }
}

/// What a line is called: `5`, or `C`.
fn called(line: Line, at: u32) -> String {
    match line {
        Line::Rows => at.to_string(),
        Line::Columns => col_name(at),
    }
}

/// Lines as a person names them: `row 5`, or `columns B to D`.
fn named(line: Line, from: u32, to: u32) -> String {
    let one = if line == Line::Rows { "row" } else { "column" };
    match from == to {
        true => format!("{one} {}", called(line, from)),
        false => format!("{one}s {} to {}", called(line, from), called(line, to)),
    }
}

/// What a change does to a sheet of this name, in words that go on from "This is".
pub(crate) fn words(sheet: &str, edit: &Arrangement) -> String {
    let before = |line: Line, at: u32| {
        let side = if line == Line::Rows { "above" } else { "before" };
        format!("{side} {}", named(line, at, at))
    };
    match edit {
        Arrangement::Insert { lines, at, count, .. } => {
            let one = if *lines == Line::Rows { "row" } else { "column" };
            let what = match count {
                1 => format!("a {one}"),
                n => format!("{n} {one}s"),
            };
            format!("inserting {what} {} of {sheet}", before(*lines, *at))
        }
        Arrangement::Delete { lines, from, to, .. } => {
            format!("deleting {} of {sheet}", named(*lines, *from, *to))
        }
        Arrangement::Move { lines, from, to, at } => {
            format!("moving {} of {sheet} {}", named(*lines, *from, *to), before(*lines, *at))
        }
        Arrangement::Rename { before, after } => format!("renaming the sheet {before} to {after}"),
        Arrangement::Place { to } => format!("moving the sheet {sheet} to place {to}"),
        Arrangement::Hide { hidden: true } => format!("hiding the sheet {sheet}"),
        Arrangement::Hide { hidden: false } => format!("showing the sheet {sheet}"),
        Arrangement::Remove { .. } => format!("removing the sheet {sheet}"),
        Arrangement::Sort { range, by, .. } => {
            let by = by.iter().map(|SortBy { column, descending }| match descending {
                true => format!("{column}, largest first"),
                false => column.clone(),
            });
            let by = by.collect::<Vec<_>>().join(", then ");
            format!("sorting {range} of {sheet} by {by}")
        }
        Arrangement::Table { name, to, .. } if to.remove => {
            format!("making the table {name} plain cells")
        }
        Arrangement::Table { name, to, .. } => {
            let mut words = Vec::new();
            words.extend(to.name.as_ref().map(|new| format!("renaming the table {name} to {new}")));
            words
                .extend(to.range.map(|range| format!("giving the table {name} the cells {range}")));
            words.extend(to.totals.map(|on| match on {
                true => format!("adding a total row to the table {name}"),
                false => format!("removing the total row of the table {name}"),
            }));
            words.extend(to.banded.map(|on| match on {
                true => format!("shading every other row of the table {name}"),
                false => format!("removing the shading of the table {name}"),
            }));
            words.join(" and ")
        }
    }
}

/// A word for each kind of change, to tell those of one suggestion apart.
pub(crate) fn kind(edit: &Arrangement) -> &'static str {
    match edit {
        Arrangement::Insert { .. } => "insert",
        Arrangement::Delete { .. } => "delete",
        Arrangement::Move { .. } => "move",
        Arrangement::Rename { .. } => "rename",
        Arrangement::Place { .. } => "place",
        Arrangement::Hide { .. } => "hide",
        Arrangement::Remove { .. } => "remove",
        Arrangement::Sort { .. } => "sort",
        Arrangement::Table { .. } => "table",
    }
}

/// What a change to a sheet touches.
pub(crate) fn places(id: &str, edit: &Arrangement) -> Vec<Place> {
    let over = |line: Line, from, to| Place::Range(id.into(), lines(axis_of(line), from, to));
    match edit {
        Arrangement::Insert { lines, at, .. } => vec![over(*lines, *at, *at)],
        Arrangement::Delete { lines, from, to, .. } => vec![over(*lines, *from, *to)],
        Arrangement::Move { lines, from, to, at } => {
            vec![over(*lines, *from, *to), over(*lines, *at, *at)]
        }
        Arrangement::Sort { range, .. } => vec![Place::Range(id.into(), *range)],
        Arrangement::Table { table, range, .. } => {
            vec![Place::Range(id.into(), *range), Place::Part(format!("tables/{table}.json"))]
        }
        _ => vec![Place::Sheet(id.into())],
    }
}

/// The cells that a change takes away, as they are now.
pub(crate) fn held(cells: &Cutter, edit: &Arrangement) -> Vec<String> {
    let range = match edit {
        Arrangement::Delete { lines: line, from, to, .. } => lines(axis_of(*line), *from, *to),
        Arrangement::Remove { .. } => EVERYTHING,
        _ => return Vec::new(),
    };
    cells.cut(range).iter().map(|(pos, line)| line.text(*pos)).collect()
}

/// Cells as lines of a `.cells` file, read back.
fn read_back(lines: &[String]) -> SheetCells {
    SheetCells::read(&format!("# sheet: S\n{}\n", lines.join("\n"))).0
}

/// How many cells with something in them the lines hold, each cell of a filled run counted.
pub(crate) fn filled(lines: &[String]) -> usize {
    read_back(lines).expand().values().filter(|line| line.content != Content::Blank).count()
}

/// Whether two lists of lines mean the same cells, however they are filled.
fn same(a: &[String], b: &[String]) -> bool {
    a == b || read_back(a).expand() == read_back(b).expand()
}

/// Why a change can no longer be made as it was meant. `now` is what it takes away, as it is now.
pub(crate) fn stale(
    session: &Session,
    id: &str,
    edit: &Arrangement,
    now: Option<Vec<String>>,
) -> Option<String> {
    let Some(now) = now else { return Some("Its sheet is no longer there".into()) };
    let name = session.sheet_name(id);
    match edit {
        Arrangement::Delete { lines, from, to, before } if !same(&now, before) => {
            let mut what = named(*lines, *from, *to);
            what[..1].make_ascii_uppercase();
            Some(format!("{what} of {name} changed after this was suggested"))
        }
        Arrangement::Table { to, .. } if *to == TableChange::default() => {
            Some("It does not say what to change".into())
        }
        Arrangement::Remove { before } if !same(&now, before) => {
            Some(format!("{name} was changed after this was suggested"))
        }
        Arrangement::Rename { before, .. } if name != before => {
            Some(format!("The sheet {before} is now {name}"))
        }
        Arrangement::Rename { after, .. } => {
            let mut others = session.order().iter().filter(|other| *other != id);
            others
                .any(|other| session.sheet_name(other).to_lowercase() == after.to_lowercase())
                .then(|| format!("There is already a sheet named {after}"))
        }
        Arrangement::Sort { table: Some(table), .. } => {
            let there = tables::on(session, id).into_iter().any(|(own, ..)| own == *table);
            (!there).then(|| "The table is no longer there".into())
        }
        Arrangement::Table { table, name, .. } => {
            let now = tables::on(session, id).into_iter().find(|(own, ..)| own == table);
            match now {
                None => Some(format!("The table {name} is no longer there")),
                Some((_, now, _)) if now.name != *name => {
                    Some(format!("The table {name} is now {}", now.name))
                }
                Some(_) => None,
            }
        }
        _ => None,
    }
}

/// The change where its rows and columns are now, or none when they are gone or no longer side by side.
/// `formula` brings a formula along.
pub(crate) fn follow(
    moves: &Moves,
    id: &str,
    edit: &Arrangement,
    formula: &dyn Fn(&str, &mut bool) -> String,
    torn: &mut bool,
) -> Option<Arrangement> {
    if moves.still() {
        return Some(edit.clone());
    }
    let one = |line: Line, n: u32| {
        let line = match line {
            Line::Rows => formula::Line::Row,
            Line::Columns => formula::Line::Col,
        };
        moves.line(id, line, n)
    };
    let all = |line: Line, from: u32, to: u32| {
        let first = one(line, from)?;
        (from..=to).zip(first..).all(|(n, now)| one(line, n) == Some(now)).then_some(first)
    };
    // The lines of cells, each brought to its own place.
    let brought = |text: &[String], torn: &mut bool, to: &dyn Fn(CellPos) -> Option<CellPos>| {
        let sheet = read_back(text);
        let mut out = SheetCells::new("");
        for (pos, mut line) in sheet.expand() {
            if let Content::Formula(text) = &line.content {
                line.content = Content::Formula(formula(text, torn));
            }
            out.cells.insert(to(pos)?, line);
        }
        Some(out.cells.iter().map(|(pos, line)| line.text(*pos)).collect())
    };
    let ends = |range: CellRange| {
        Some(CellRange::new(moves.cell(id, range.start)?, moves.cell(id, range.end)?))
    };
    let block = |range: CellRange| {
        let now = ends(range)?;
        (now.rows() == range.rows() && now.cols() == range.cols()).then_some(now)
    };
    let mut nothing = false;
    Some(match edit {
        Arrangement::Insert { lines, at, count, after } => {
            let now = one(*lines, *at)?;
            let new = |pos: CellPos| match lines {
                Line::Rows => Some(CellPos::new(pos.row - at + now, one(Line::Columns, pos.col)?)),
                Line::Columns => Some(CellPos::new(one(Line::Rows, pos.row)?, pos.col - at + now)),
            };
            // Its formulas are for the sheet with the new lines in it, which nothing here follows.
            let typed = read_back(after);
            if typed.cells.values().any(|line| matches!(line.content, Content::Formula(_))) {
                return None;
            }
            let after = brought(after, torn, &new)?;
            Arrangement::Insert { lines: *lines, at: now, count: *count, after }
        }
        Arrangement::Delete { lines, from, to, before } => {
            let now = all(*lines, *from, *to)?;
            let before = brought(before, &mut nothing, &|pos| moves.cell(id, pos))?;
            Arrangement::Delete { lines: *lines, from: now, to: now + to - from, before }
        }
        Arrangement::Move { lines, from, to, at } => {
            let now = all(*lines, *from, *to)?;
            let at = one(*lines, *at)?;
            Arrangement::Move { lines: *lines, from: now, to: now + to - from, at }
        }
        // A row or column that is gone since was seen to go, and what is left is compared.
        Arrangement::Remove { before } => Arrangement::Remove {
            before: brought(before, &mut nothing, &|pos| moves.cell(id, pos))?,
        },
        Arrangement::Sort { range, table, by } => {
            let column = |by: &SortBy| {
                let letter = col_number(&by.column).filter(|_| table.is_none());
                let column = match letter {
                    Some(col) => col_name(one(Line::Columns, col)?),
                    None => by.column.clone(),
                };
                Some(SortBy { column, ..by.clone() })
            };
            Arrangement::Sort {
                range: block(*range)?,
                table: table.clone(),
                by: by.iter().map(column).collect::<Option<_>>()?,
            }
        }
        Arrangement::Table { table, name, range, to } => {
            let resized = match to.range {
                Some(range) => Some(block(range)?),
                None => None,
            };
            // Rows that went into it or out of it are no reason against another name.
            Arrangement::Table {
                table: table.clone(),
                name: name.clone(),
                range: ends(*range).unwrap_or(*range),
                to: TableChange { range: resized, ..to.clone() },
            }
        }
        other => other.clone(),
    })
}

/// How many references to cells that are gone the formulas of a sheet hold.
fn torn(sheet: &SheetCells) -> usize {
    let count = |line: &CellLine| match &line.content {
        Content::Formula(formula) => formula.matches("#REF!").count(),
        _ => 0,
    };
    sheet.cells.values().map(count).sum()
}

/// Whether a formula of the workbook lost cells that it read.
fn tears(draft: &Draft) -> bool {
    draft.sheets.iter().any(|(id, new)| {
        let was = draft.session().files().sheets.get(id);
        new.as_ref().is_some_and(|new| torn(new) > was.map_or(0, torn))
    })
}

fn has_formula(sheet: &SheetCells, range: CellRange) -> bool {
    sheet.pieces(range).iter().any(|(_, line)| matches!(line.content, Content::Formula(_)))
}

/// Does it to the workbook.
pub(crate) fn apply(draft: &mut Draft, id: &str, edit: &Arrangement) -> Result<(), Refused> {
    match edit {
        Arrangement::Insert { lines, at, count, after } => {
            draft.insert_lines(id, axis_of(*lines), *at, *count)?;
            if *lines == Line::Rows {
                extend::calculated(draft, id, *at, *count)?;
            }
            fill(draft, id, after)?;
            draft.formulas = Some(false);
        }
        Arrangement::Delete { lines: line, from, to, .. } => {
            let sheet = draft.sheet(id).ok_or_else(gone)?;
            let formulas = has_formula(sheet, lines(axis_of(*line), *from, *to));
            draft.remove_lines(id, axis_of(*line), *from, *to)?;
            draft.formulas = Some(formulas || tears(draft));
        }
        Arrangement::Move { lines, from, to, at } => {
            move_lines(draft, id, axis_of(*lines), (*from, *to), *at)?;
            draft.formulas = Some(tears(draft));
        }
        Arrangement::Rename { after, .. } => {
            page::arrange(draft, SheetsEdit::Rename { id: id.into(), name: after.clone() })?;
            draft.formulas = Some(false);
        }
        Arrangement::Place { to } => {
            let to = to.saturating_sub(1) as usize;
            page::arrange(draft, SheetsEdit::Move { id: id.into(), to })?;
        }
        Arrangement::Hide { hidden } => {
            page::arrange(draft, SheetsEdit::Hide { id: id.into(), hidden: *hidden })?;
        }
        Arrangement::Remove { .. } => {
            let formulas = draft.sheet(id).is_some_and(|sheet| has_formula(sheet, EVERYTHING));
            page::arrange(draft, SheetsEdit::Remove { id: id.into() })?;
            draft.formulas = Some(formulas || tears(draft));
        }
        Arrangement::Sort { range, table, by } => {
            match table {
                Some(table) => {
                    let by: Vec<(&str, bool)> =
                        by.iter().map(|by| (by.column.as_str(), by.descending)).collect();
                    filter::sort(draft, id, table, &by)?;
                }
                None => {
                    let col = |by: &SortBy| {
                        let col = col_number(&by.column).filter(|col| *col <= MAX_COLS);
                        let none = || Refused(format!("There is no column {}.", by.column));
                        Ok((col.ok_or_else(none)?, by.descending))
                    };
                    let by: Vec<(u32, bool)> =
                        by.iter().map(col).collect::<Result<_, Refused>>()?;
                    filter::sort_cells(draft, id, *range, &by)?;
                }
            }
            // Each formula goes along with its row.
            draft.formulas = Some(tears(draft));
        }
        Arrangement::Table { table, range, to, .. } => {
            if to.remove {
                tables::release(draft, id, table)?;
                draft.formulas = Some(tears(draft));
                return Ok(());
            }
            let last = CellRange::new(CellPos::new(range.end.row, range.start.col), range.end);
            let sum = to.totals == Some(false)
                && draft.sheet(id).is_some_and(|sheet| has_formula(sheet, last));
            let new = tables::Changed {
                name: to.name.clone(),
                range: to.range.map(Rect::of),
                totals: to.totals,
                banded: to.banded,
            };
            let ids = draft.new_lines(id, Axis::Row);
            tables::change(draft, id, table, new, ids)?;
            draft.formulas = Some(sum || tears(draft));
        }
    }
    Ok(())
}

/// Types into new lines, whose cells look like those beside them.
fn fill(draft: &mut Draft, id: &str, after: &[String]) -> Result<(), Refused> {
    if after.is_empty() {
        return Ok(());
    }
    let typed = read_back(after);
    let session = draft.session();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let mut last = CellPos::new(1, 1);
    let mut first = CellPos::new(MAX_ROWS, MAX_COLS);
    for (pos, line) in typed.cells {
        let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
        let role = role_for(session, &line.content, had.role);
        sheet.put(pos, Some(CellLine { content: line.content, role, ..had }));
        first = CellPos::new(first.row.min(pos.row), first.col.min(pos.col));
        last = CellPos::new(last.row.max(pos.row), last.col.max(pos.col));
    }
    let moved = draft.moved;
    if first.row <= last.row {
        headers(draft, id, CellRange::new(first, last))?;
    }
    // A new column of a table had no name that anything could use.
    draft.moved = moved;
    Ok(())
}

/// Refuses to move rows so that a table begins or ends with another row than its header or its total.
fn keep_ends(draft: &Draft, id: &str, (from, to): (u32, u32), at: u32) -> Result<(), Refused> {
    for table in page::tables(draft, id) {
        let (first, last) = (table.range.start.row, table.range.end.row);
        let part = from <= last && first <= to && !(from <= first && last <= to);
        let is_end = |row: u32| (from..=to).contains(&row);
        let what = match () {
            () if !part => continue,
            () if is_end(first) || at == first => "header as its first row",
            () if table.totals && (is_end(last) || at == last + 1) => "total as its last row",
            () => continue,
        };
        return Err(Refused(format!(
            "The table {} keeps its {what}. Move rows between them, or the whole table.",
            table.name
        )));
    }
    Ok(())
}

/// Moves whole lines in front of another one, as cutting them and inserting them there does in Excel.
fn move_lines(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    (mut from, mut to): (u32, u32),
    at: u32,
) -> Result<(), Refused> {
    if (from..=to + 1).contains(&at) {
        return Err(Refused("They are there already.".into()));
    }
    if axis == Axis::Row {
        keep_ends(draft, id, (from, to), at)?;
    }
    let count = to - from + 1;
    draft.insert_lines(id, axis, at, count)?;
    if at <= from {
        (from, to) = (from + count, to + count);
    }
    let start = match axis {
        Axis::Row => CellPos::new(at, 1),
        Axis::Col => CellPos::new(1, at),
    };
    relocate_cells(draft, id, lines(axis, from, to), start, Moving::Lines)?;
    sizes_along(draft, id, axis, (from, to), at)?;
    comments_along(draft, id, axis, (from, to), at);
    draft.remove_lines(id, axis, from, to)
}

/// Gives lines the size of others, and whether they are hidden or in a group.
fn sizes_along(
    draft: &mut Draft,
    id: &str,
    axis: Axis,
    (from, to): (u32, u32),
    at: u32,
) -> Result<(), Refused> {
    let path = format!("sheets/{id}.json");
    let key = if axis == Axis::Row { "rows" } else { "columns" };
    let has = now(draft, &path).and_then(|settings| settings.get(key)).is_some();
    if !has {
        return Ok(());
    }
    bands(draft, id, axis, |list, _, read, write| {
        let ends = |band: &Value| {
            let range = band.get("range")?.as_str()?;
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            Some((read(a)?.max(from), read(b)?.min(to)))
        };
        let own: Vec<(u32, u32, Value)> = list
            .iter()
            .filter_map(|band| Some((ends(band)?, band.clone())))
            .filter(|((a, b), _)| a <= b)
            .map(|((a, b), band)| (a - from + at, b - from + at, band))
            .collect();
        for (a, b, band) in own {
            build::change_bands(list, (a, b), read, write, &|new| {
                for (key, value) in band.as_object().into_iter().flatten() {
                    if key != "range" {
                        new.insert(key.clone(), value.clone());
                    }
                }
            });
        }
    })
}

/// Takes the comments on lines along to where the lines go. A comment keeps to the ids of its rows and
/// columns, and moved lines get new ones.
fn comments_along(draft: &mut Draft, id: &str, axis: Axis, (from, to): (u32, u32), at: u32) {
    let Some(sheet) = draft.sheet(id) else { return };
    let axes = Axes::of(sheet);
    let (ids, part) = match axis {
        Axis::Row => (&axes.rows, 0),
        Axis::Col => (&axes.cols, 1),
    };
    let new = |was: &str| {
        let place = ids.place(was).filter(|n| (from..=to).contains(n))?;
        Some(ids.id(place - from + at))
    };
    let comments = |path: &String| path.starts_with("comments/");
    for path in paths(draft).into_iter().filter(comments) {
        let Some(mut thread) = now(draft, &path).cloned() else { continue };
        let mut moved = false;
        for anchor in thread.get_mut("anchors").and_then(Value::as_array_mut).into_iter().flatten()
        {
            if anchor.get("sheet").and_then(Value::as_str) != Some(id) {
                continue;
            }
            let corner = |key: &str| new(anchor.get(key)?.get(part)?.as_str()?);
            // One that is on more than what moves stays with the rest.
            if let (Some(first), Some(last)) = (corner("from"), corner("to")) {
                anchor["from"][part] = first.into();
                anchor["to"][part] = last.into();
                let text = anchor.get("a1").and_then(Value::as_str);
                if let Some(mut range) = text.and_then(|text| text.parse::<CellRange>().ok()) {
                    let across = [&mut range.start, &mut range.end].map(|corner| match axis {
                        Axis::Row => &mut corner.row,
                        Axis::Col => &mut corner.col,
                    });
                    for n in across {
                        *n = n.saturating_sub(from) + at;
                    }
                    anchor["a1"] = range.to_string().into();
                }
                moved = true;
            }
        }
        if moved {
            draft.parts.insert(path, Some(thread));
        }
    }
}

// ---- Claude's tools

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LineAction {
    Insert,
    Delete,
    Move,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditRows {
    sheet: String,
    action: LineAction,
    rows: Option<Value>,
    columns: Option<String>,
    to: Option<Value>,
    #[serde(default)]
    values: Vec<Vec<Value>>,
}

/// Reads `5`, `"5"` or `"5:7"`, and `C` or `C:D` for columns.
fn read_lines(line: Line, given: &Value) -> Result<(u32, u32), Refused> {
    let text = match given {
        Value::String(text) => text.trim().replace('$', "").to_uppercase(),
        other => other.to_string(),
    };
    let one = |text: &str| match line {
        Line::Rows => text.parse().ok().filter(|row| (1..=MAX_ROWS).contains(row)),
        Line::Columns => col_number(text).filter(|col| *col <= MAX_COLS),
    };
    let (a, b) = text.split_once(':').unwrap_or((&text, &text));
    match (one(a.trim()), one(b.trim())) {
        (Some(a), Some(b)) => Ok((a.min(b), a.max(b))),
        _ => refuse(match line {
            Line::Rows => format!("`{text}` names no rows. Write them such as 5 or 5:7."),
            Line::Columns => format!("`{text}` names no columns. Write them such as C or C:D."),
        }),
    }
}

impl EditRows {
    fn read(self) -> Result<(String, Arrangement), Refused> {
        let (line, given) = match (self.rows, self.columns) {
            (Some(rows), None) => (Line::Rows, rows),
            (None, Some(columns)) => (Line::Columns, columns.into()),
            _ => return refuse("Give `rows` or `columns`, one of the two."),
        };
        let (from, to) = read_lines(line, &given)?;
        if !matches!(self.action, LineAction::Move) && self.to.is_some() {
            return refuse("`to` is only for moving.");
        }
        if !matches!(self.action, LineAction::Insert) && !self.values.is_empty() {
            return refuse("`values` are only for new rows or columns.");
        }
        let edit = match self.action {
            LineAction::Insert => {
                let count = to - from + 1;
                if count > MOST_LINES {
                    return refuse(format!("One call puts in {MOST_LINES} of them at most."));
                }
                let after = typed(line, from, count, &self.values)?;
                Arrangement::Insert { lines: line, at: from, count, after }
            }
            LineAction::Delete => Arrangement::Delete { lines: line, from, to, before: Vec::new() },
            LineAction::Move => {
                let to_line = self.to.ok_or_else(|| {
                    Refused("Say in `to` which row or column they go in front of.".into())
                })?;
                let (at, _) = read_lines(line, &to_line)?;
                Arrangement::Move { lines: line, from, to, at }
            }
        };
        Ok((self.sheet, edit))
    }
}

/// The lines for what goes into new rows or columns, given as one list for each.
fn typed(line: Line, at: u32, count: u32, values: &[Vec<Value>]) -> Result<Vec<String>, Refused> {
    if values.len() > count as usize {
        return refuse(format!(
            "There are {} lists of values for {count} new {}. Give one list for each.",
            values.len(),
            if line == Line::Rows { "rows" } else { "columns" },
        ));
    }
    let mut out = SheetCells::new("");
    for (n, list) in (at..).zip(values) {
        for (across, value) in (1..).zip(list) {
            let content = read_value(value)
                .map_err(|why| Refused(format!("The values do not read: {why}.")))?;
            let Some(content) = content.filter(|content| *content != Content::Blank) else {
                continue;
            };
            let pos = match line {
                Line::Rows => CellPos::new(n, across),
                Line::Columns => CellPos::new(across, n),
            };
            if pos.col > MAX_COLS || pos.row > MAX_ROWS {
                return refuse("The values go past the end of the sheet.");
            }
            out.cells.insert(pos, CellLine::new(content));
        }
    }
    Ok(out.cells.iter().map(|(pos, line)| line.text(*pos)).collect())
}

/// Puts in, takes out or moves rows or columns.
pub fn edit_rows(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let (sheet, edit) = read_args::<EditRows>(args)?.read()?;
    arrange(session, txn, call, &sheet, edit)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SheetAction {
    Rename,
    Move,
    Copy,
    Hide,
    Show,
    Remove,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditSheet {
    sheet: Option<String>,
    action: SheetAction,
    name: Option<String>,
    to: Option<u32>,
}

/// Renames, moves, copies, hides, shows or removes a sheet.
pub fn edit_sheet(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let EditSheet { sheet, action, name, to } = read_args(args)?;
    let named = |action: &SheetAction| matches!(action, SheetAction::Rename | SheetAction::Copy);
    if name.is_some() != named(&action) {
        return refuse("Give `name` to rename or copy a sheet, and only then.");
    }
    if to.is_some() != matches!(action, SheetAction::Move) {
        return refuse("Give `to`, the sheet's new place from 1, to move it, and only then.");
    }
    let name = name.map(|name| name.trim().to_string()).unwrap_or_default();
    let Some(sheet) = sheet else {
        return match action {
            SheetAction::Rename => entitle(session, txn, call, &name),
            _ => refuse("Give `sheet`, the sheet's name now."),
        };
    };
    let edit = match action {
        SheetAction::Copy => return copy(session, txn, call, &sheet, &name),
        SheetAction::Rename => Arrangement::Rename { before: String::new(), after: name },
        SheetAction::Move => Arrangement::Place { to: to.unwrap_or(1).max(1) },
        SheetAction::Hide => Arrangement::Hide { hidden: true },
        SheetAction::Show => Arrangement::Hide { hidden: false },
        SheetAction::Remove => Arrangement::Remove { before: Vec::new() },
    };
    arrange(session, txn, call, &sheet, edit)
}

/// Gives the workbook its title. Its folder keeps its name.
fn entitle(session: &mut Session, txn: &mut TransactionMut, call: &Call, title: &str) -> Done {
    if title.is_empty() {
        return refuse("Give `name`, the workbook's new title.");
    }
    if call.suggests() {
        return refuse(
            "Nothing was changed: a title cannot be a suggestion, and this workbook has one already or \
             takes only suggestions now. Tell the person the title you have in mind, and use `mode` \
             direct once they agree.",
        );
    }
    let give = |draft: &mut Draft| {
        draft.book.insert("name".into(), title.into());
        Ok(Vec::new())
    };
    let title_of_book = |_: &Session| Ok(vec![Place::Part("name".into())]);
    let (mut out, _) = run(session, txn, call, title_of_book, give)?;
    out["done"] = format!("The workbook is called “{title}”.").into();
    Ok(out)
}

/// A copy of a sheet, which is a new sheet like any other.
fn copy(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    sheet: &str,
    name: &str,
) -> Done {
    let from = std::cell::RefCell::new(String::new());
    let (mut out, _) = run(
        session,
        txn,
        call,
        |session| {
            from.replace(target::sheet(session, sheet)?);
            Ok(Vec::new())
        },
        |draft| {
            let all = draft.session();
            let id = target::new_id(name, |id| all.files().sheets.contains_key(id));
            let from = from.borrow().clone();
            page::arrange(draft, SheetsEdit::Duplicate { from, id, name: name.into() })?;
            Ok(Vec::new())
        },
    )?;
    out["newSheets"] = json!([name]);
    Ok(out)
}

/// Fills in what the change needs to know of the workbook, and says which places it touches.
fn ready(session: &Session, id: &str, edit: &mut Arrangement) -> Result<Vec<Place>, Refused> {
    let cells = session.files().sheets.get(id).ok_or_else(gone)?;
    let now = held(&cells.cutter(), edit);
    match edit {
        Arrangement::Delete { before, .. } | Arrangement::Remove { before } => *before = now,
        Arrangement::Rename { before, .. } => *before = session.sheet_name(id).to_string(),
        _ => {}
    }
    Ok(places(id, edit))
}

/// Whether the table that a change is about, if it is about one, is in the workbook.
fn has_table(session: &Session, edit: &Arrangement) -> bool {
    match edit {
        Arrangement::Sort { table: Some(table), .. } | Arrangement::Table { table, .. } => {
            session.files().parts.contains_key(&format!("tables/{table}.json"))
        }
        _ => true,
    }
}

/// Makes the change, or suggests it.
pub(crate) fn arrange(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    sheet: &str,
    edit: Arrangement,
) -> Done {
    let edit = std::cell::RefCell::new(edit);
    let find = |session: &Session| {
        let id = target::sheet(session, sheet)?;
        ready(session, &id, &mut edit.borrow_mut()).map(|places| (id, places))
    };
    session.sync_in(txn);
    // A sheet that is only suggested so far is written again as it should be, like any other new sheet.
    // So is a table.
    if call.suggests()
        && let Ok(id) = target::sheet(session, sheet)
        && has_table(session, &edit.borrow())
    {
        ready(session, &id, &mut edit.borrow_mut())?;
        let edit = edit.into_inner();
        let before = build::errors(session);
        let why = (&call.why, &call.stamp);
        let (made, impact) = session.propose_arrangement(txn, &call.version, why, (&id, &edit))?;
        let after = session.after_suggestion(Some(&made))?;
        let mut out = answer(&after, &before, &[], &impact.watched);
        out["suggestion"] = made.into();
        out["suggested"] = json!([words(session.sheet_name(&id), &edit)]);
        out["note"] =
            "Until this is accepted every address stays as it is, also for what you write \
                       next. What you suggest beside it follows its cells when they move."
                .into();
        checked(&impact, &mut out);
        session.last_suggested = (session.version(), before);
        return Ok(out);
    }
    let id = std::cell::RefCell::new(String::new());
    let (mut out, _) = run(
        session,
        txn,
        call,
        |session| {
            let (found, places) = find(session)?;
            id.replace(found);
            Ok(places)
        },
        |draft| {
            let id = id.borrow();
            let edit = edit.borrow();
            apply(draft, &id, &edit)?;
            let Arrangement::Insert { lines: line, at, count, after } = &*edit else {
                return Ok(Vec::new());
            };
            if after.is_empty() {
                return Ok(Vec::new());
            }
            let range = lines(axis_of(*line), *at, at + count - 1);
            Ok(vec![Target { sheet: id.clone(), range }])
        },
    )?;
    let done = words(session.sheet_name(&id.borrow()), &edit.borrow());
    out["done"] = done.into();
    if out.get("changed").is_some() {
        out.as_object_mut().expect("an answer is an object").shift_remove("changed");
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use sheet_kit::SheetKit;
    use sheet_model::CellValue;
    use sheet_model::files::Author;
    use yrs::{Doc, Transact};

    use super::*;
    use crate::build::{name_range, write_range};
    use crate::route::{Kind, Tool, land};
    use crate::session::tests::files;
    use crate::shape::set_table;
    use crate::suggest::{Pick, Stamp};
    use crate::wire::{self, Wire};

    const PLAN: &str = "# sheet: Plan\nA1 \"Item\"  @header\nB1 \"Cost\"  @header\nA2 \"Rent\"\nB2 100  @input\n\
        A3 \"Power\"\nB3 20  @input\nA4 \"Food\"\nB4 50  @input\nA5 \"Total\"\nB5 =SUM(B2:B4)  @total\n";
    const SUMMARY: &str = "# sheet: Summary\nA1 =Plan!B5*2\n";

    /// A line without the spaces that put lines in columns.
    fn plain(line: &str) -> String {
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub(crate) struct Room {
        pub(crate) doc: Doc,
        pub(crate) session: Session,
        seed: u64,
    }

    pub(crate) fn room() -> Room {
        with(PLAN)
    }

    /// The same with other cells on the first sheet.
    pub(crate) fn with(plan: &str) -> Room {
        let book = json!({"version": 1, "name": "Home", "sheets": [{"id": "plan"}, {"id": "summary"}],
            "watched": ["Summary!A1"]});
        let files = files(&[("plan", plan), ("summary", SUMMARY)], book);
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session =
            Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
        session.sync(&doc);
        Room { doc, session, seed: 0 }
    }

    impl Room {
        pub(crate) fn call(&mut self, tool: Tool, args: Value) -> Done {
            self.seed += 1;
            let now = format!("2026-12-22T10:00:{:02}Z", self.seed);
            let stamp = Stamp { author: Author::claude(), now, seed: self.seed };
            let Value::Object(mut args) = args else { panic!() };
            args.insert("version".into(), self.session.version().into());
            let call = Call::read(Kind::Content, &mut args, stamp)?;
            land(&mut self.session, &mut self.doc.transact_mut(), tool, &call, args.into())
        }

        /// Makes a change and gives its answer, which is a suggestion when `mode` says so.
        pub(crate) fn make(&mut self, tool: Tool, mode: &str, mut args: Value) -> Value {
            args["mode"] = mode.into();
            args["reason"] = "Because".into();
            self.call(tool, args).unwrap_or_else(|Refused(why)| panic!("{why}"))
        }

        /// Takes suggestions, checks that taking them can be undone as one step, and gives why some stayed.
        pub(crate) fn take(&mut self, ids: &[&Value]) -> Vec<String> {
            let picks: Vec<Pick> = ids.iter().map(|id| Pick::all(id.as_str().unwrap())).collect();
            let was = self.session.wire().clone();
            self.session.recorded = Some(Vec::new());
            let out = self.session.settle(&mut self.doc.transact_mut(), &picks, true).unwrap();
            let changes = self.session.recorded.take().unwrap();
            assert_eq!(changes.len(), self.session.wrote);
            let mut back = self.session.wire().clone();
            let turned =
                changes.into_iter().map(|c| wire::Change { before: c.after, after: c.before, ..c });
            back.apply(&turned.collect::<Vec<_>>());
            assert!(Wire::changes(&back, &was).is_empty());
            out.skipped.into_iter().map(|(_, _, why)| why).collect()
        }

        pub(crate) fn lines(&self, id: &str) -> Vec<String> {
            let sheet = &self.session.files().sheets[id];
            sheet.cells.iter().map(|(pos, line)| plain(&line.text(*pos))).collect()
        }

        pub(crate) fn value(&self, id: &str, at: &str) -> CellValue {
            self.session.value(id, at.parse().unwrap())
        }
    }

    /// The same change made at once, and suggested and then taken, leaves the same workbook.
    pub(crate) fn both_ways(tool: Tool, args: Value) -> Room {
        both_ways_with(PLAN, tool, args)
    }

    pub(crate) fn both_ways_with(plan: &str, tool: Tool, args: Value) -> Room {
        let mut direct = with(plan);
        direct.make(tool, "direct", args.clone());
        let mut waited = with(plan);
        let was = waited.lines("plan");
        let out = waited.make(tool, "suggest", args);
        assert_eq!(waited.lines("plan"), was);
        assert_eq!(waited.take(&[&out["suggestion"]]), [""; 0]);
        assert!(waited.session.suggestions().is_empty());
        assert_eq!(direct.session.order(), waited.session.order());
        for id in direct.session.order() {
            assert_eq!(direct.lines(id), waited.lines(id));
        }
        let parts = |room: &Room| {
            let mut parts = room.session.files().parts.clone();
            parts.retain(|path, _| !path.starts_with("suggestions/"));
            parts
        };
        assert_eq!(parts(&direct), parts(&waited));
        {}
        waited
    }

    #[test]
    fn rows_go_in_with_what_is_typed_in_them() {
        let new = json!({"sheet": "Plan", "action": "insert", "rows": "4:5",
            "values": [["Water", 30], ["Phone", "=B4/2"]]});
        let room = both_ways(edit_rows, new);
        assert_eq!(room.value("plan", "B7"), CellValue::Number(215.0));
        assert_eq!(room.value("summary", "A1"), CellValue::Number(430.0));
        // They look like the row above them.
        assert!(room.lines("plan").contains(&"B4 30 @input".to_string()));
        assert!(room.lines("plan").iter().any(|line| line.starts_with("B5 =B4/2 @calc")));
    }

    #[test]
    fn a_new_column_is_given_as_a_column() {
        let new = json!({"sheet": "Plan", "action": "insert", "columns": "B",
            "values": [["Note", null, "Winter"]]});
        let room = both_ways(edit_rows, new);
        assert!(room.lines("plan").iter().any(|line| line.starts_with("B1 \"Note\"")));
        assert!(room.lines("plan").iter().any(|line| line.starts_with("B3 \"Winter\"")));
        assert_eq!(room.value("summary", "A1"), CellValue::Number(340.0));
    }

    #[test]
    fn rows_that_go_say_what_they_do_to_the_numbers() {
        let mut waits = room();
        let gone = json!({"sheet": "Plan", "action": "delete", "rows": 3});
        let out = waits.make(edit_rows, "suggest", gone.clone());
        assert_eq!(out["suggested"], json!(["deleting row 3 of Plan"]));
        assert_eq!(out["watchedMoved"][0]["to"], "300");
        assert_eq!(both_ways(edit_rows, gone).value("plan", "B4"), CellValue::Number(150.0));
        // A row that others read from leaves them without it, and the answer says so.
        let out = waits.make(
            edit_rows,
            "suggest",
            json!({"sheet": "Plan", "action": "delete", "rows": "5"}),
        );
        assert_eq!(out["errors"][0]["cell"], "Summary!A1");
        assert_eq!(out["errors"][0]["error"], "#REF!");
    }

    #[test]
    fn rows_move_with_everything_that_reads_them() {
        let up = json!({"sheet": "Plan", "action": "move", "rows": "4", "to": 2});
        let room = both_ways(edit_rows, up);
        assert!(room.lines("plan").iter().any(|line| line.starts_with("A2 \"Food\"")));
        let down = json!({"sheet": "Plan", "action": "move", "rows": "2:3", "to": "7"});
        let room = both_ways(edit_rows, down);
        assert!(room.lines("plan").iter().any(|line| line.starts_with("A5 \"Rent\"")));
        let mut room = both_ways(
            edit_rows,
            json!({"sheet": "Plan", "action": "move", "columns": "B", "to": "A"}),
        );
        assert!(room.lines("plan").contains(&"A5 =SUM(A2:A4) @total".to_string()));
        assert_eq!(room.value("summary", "A1"), CellValue::Number(340.0));
        let stay = json!({"sheet": "Plan", "action": "move", "rows": "2:3", "to": 4});
        assert!(room.call(edit_rows, stay).unwrap_err().0.contains("there already"));
    }

    #[test]
    fn a_total_keeps_all_of_its_rows_when_their_order_changes() {
        // The last one up, the first one down, and both ends to the other one.
        for (rows, to) in [("4", "3"), ("4", "2"), ("2", "4"), ("2", "5"), ("3:4", "2")] {
            let args = json!({"sheet": "Plan", "action": "move", "rows": rows, "to": to});
            let room = both_ways(edit_rows, args);
            assert!(room.lines("plan").contains(&"B5 =SUM(B2:B4) @total".into()), "{rows} to {to}");
            assert_eq!(room.value("plan", "B5"), CellValue::Number(170.0));
        }
        // One that comes with a line from outside the block stays in it as well.
        let args = json!({"sheet": "Plan", "action": "move", "rows": "1:2", "to": "5"});
        let room = both_ways(edit_rows, args);
        assert_eq!(room.value("plan", "B5"), CellValue::Number(170.0));
        // One that leaves the block is no longer in its total.
        let args = json!({"sheet": "Plan", "action": "move", "rows": "4", "to": "7"});
        let room = both_ways(edit_rows, args);
        assert_eq!(room.value("plan", "B4"), CellValue::Number(120.0));
    }

    #[test]
    fn a_table_keeps_its_header_and_its_total() {
        let mut room = room();
        room.make(set_table, "direct", json!({"at": "Plan!A1:B4", "name": "Costs"}));
        for (rows, to) in [("3", "1"), ("1", "4")] {
            let args = json!({"sheet": "Plan", "action": "move", "rows": rows, "to": to});
            let Refused(why) = room.call(edit_rows, args).unwrap_err();
            assert!(why.contains("Costs keeps its header"), "{why}");
        }
        let args = json!({"sheet": "Plan", "action": "move", "rows": "4", "to": "2"});
        room.make(edit_rows, "direct", args);
        assert_eq!(room.session.files().parts["tables/costs.json"]["ref"], "Plan!A1:B4");
        assert!(room.lines("plan").contains(&"A2 \"Food\"".into()), "{:?}", room.lines("plan"));
    }

    #[test]
    fn rows_that_use_what_is_only_suggested_wait_for_it() {
        let mut room = room();
        let name = room.make(
            name_range,
            "suggest",
            json!({"names": [{"name": "Rate", "ref": "Plan!B2"}]}),
        );
        let args =
            json!({"sheet": "Plan", "action": "insert", "rows": 4, "values": [["Tax", "=Rate*2"]]});
        let row = room.make(edit_rows, "suggest", args);
        let (name, row) = (&name["suggestion"], &row["suggestion"]);
        assert_eq!(room.take(&[row]), ["It uses Rate, which is only suggested so far"]);
        assert_eq!(room.value("plan", "B5"), CellValue::Number(170.0));
        assert_eq!(room.take(&[name, row]), [""; 0]);
        assert_eq!(room.value("plan", "B4"), CellValue::Number(200.0));
    }

    #[test]
    fn a_workbook_gets_its_title() {
        let mut room = room();
        let args = json!({"action": "rename", "name": " Two vans "});
        let name = wire::Change {
            map: wire::BOOK.into(),
            key: "name".into(),
            before: None,
            after: Some(json!(crate::route::UNTITLED).to_string()),
        };
        wire::write(&mut room.doc.transact_mut(), &[name]);
        room.session.sync(&room.doc);
        let out = room.call(edit_sheet, args).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
        assert_eq!(room.session.files().book["name"], "Two vans");
        assert!(room.call(edit_sheet, json!({"action": "hide"})).is_err());
        let args =
            json!({"action": "rename", "name": "Vans", "mode": "suggest", "reason": "Shorter"});
        assert!(room.call(edit_sheet, args).unwrap_err().0.contains("title"));
        // One that is there stays, unless the person agreed to another.
        let mut args = json!({"action": "rename", "name": "Vans"});
        let why = room.call(edit_sheet, args.clone()).unwrap_err().0;
        assert!(why.contains("title"), "{why}");
        assert_eq!(room.session.files().book["name"], "Two vans");
        args["mode"] = "direct".into();
        room.call(edit_sheet, args).unwrap();
        assert_eq!(room.session.files().book["name"], "Vans");
    }

    #[test]
    fn sheets_are_renamed_moved_hidden_and_removed() {
        let rename = json!({"sheet": "Plan", "action": "rename", "name": "Budget 2027"});
        let room = both_ways(edit_sheet, rename);
        assert_eq!(room.lines("summary"), ["A1 ='Budget 2027'!B5*2"]);
        let room = both_ways(edit_sheet, json!({"sheet": "Summary", "action": "move", "to": 1}));
        assert_eq!(room.session.order(), ["summary", "plan"]);
        let room = both_ways(edit_sheet, json!({"sheet": "Summary", "action": "hide"}));
        assert_eq!(room.session.files().book["sheets"][1]["hidden"], true);
        // Its formula goes with it, which waits for the person even here.
        let mut room = self::room();
        let gone = json!({"sheet": "Summary", "action": "remove"});
        let gone = room.make(edit_sheet, "direct", gone);
        assert_eq!(gone["suggested"], json!(["removing the sheet Summary"]));
        assert_eq!(room.take(&[&gone["suggestion"]]), [""; 0]);
        assert_eq!(room.session.order(), ["plan"]);
    }

    #[test]
    fn a_formula_that_goes_is_never_taken_out_unasked() {
        let mut room = room();
        let total = json!({"sheet": "Plan", "action": "delete", "rows": 5, "mode": "direct",
            "reason": "Not needed"});
        assert!(room.call(edit_rows, total).unwrap().get("suggestion").is_some());
        // One that only reads less now is no formula that changed.
        let rent = json!({"sheet": "Plan", "action": "delete", "rows": 2, "mode": "direct",
            "reason": "Not needed"});
        assert!(room.call(edit_rows, rent).unwrap().get("suggestion").is_none());
    }

    #[test]
    fn a_suggested_change_follows_its_rows() {
        let mut room = room();
        let gone = json!({"sheet": "Plan", "action": "delete", "rows": 4});
        let gone = room.make(edit_rows, "suggest", gone);
        let new = json!({"sheet": "Plan", "action": "insert", "rows": 5, "values": [["Water", 5]]});
        let new = room.make(edit_rows, "suggest", new);
        room.make(edit_rows, "direct", json!({"sheet": "Plan", "action": "insert", "rows": "2:3"}));
        let places: Vec<String> = room
            .session
            .suggestions()
            .iter()
            .map(|open| open.changes[0].change.place(&room.session))
            .collect();
        assert_eq!(places, ["deleting row 6 of Plan", "inserting a row above row 7 of Plan"]);
        assert_eq!(room.take(&[&gone["suggestion"], &new["suggestion"]]), [""; 0]);
        assert_eq!(room.value("plan", "B7"), CellValue::Number(120.0));
        assert!(room.lines("plan").contains(&"B6 5 @input".to_string()));
    }

    #[test]
    fn what_changed_since_is_not_taken_away() {
        let mut room = room();
        let gone = json!({"sheet": "Plan", "action": "delete", "rows": 4});
        let gone = room.make(edit_rows, "suggest", gone);
        let write = json!({"blocks": [{"at": "Plan!B4", "values": [[60]]}]});
        room.make(write_range, "direct", write);
        assert_eq!(
            room.take(&[&gone["suggestion"]]),
            ["Row 4 of Plan changed after this was suggested"]
        );
        assert_eq!(room.session.suggestions().len(), 1);
    }

    #[test]
    fn cells_suggested_beside_new_rows_go_along() {
        let mut room = room();
        let new = json!({"sheet": "Plan", "action": "insert", "rows": 2});
        let new = room.make(edit_rows, "suggest", new);
        // Its addresses are still those of the workbook.
        let write = json!({"blocks": [{"at": "Plan!B4", "values": [[60]]}]});
        let cells = room.make(write_range, "suggest", write);
        assert_eq!(cells["suggested"], json!(["Plan!B4"]));
        assert_eq!(room.take(&[&new["suggestion"]]), [""; 0]);
        assert_eq!(room.take(&[&cells["suggestion"]]), [""; 0]);
        assert_eq!(room.value("plan", "B5"), CellValue::Number(60.0));
        assert_eq!(room.value("plan", "B6"), CellValue::Number(180.0));
    }

    #[test]
    fn the_same_is_not_suggested_twice() {
        let mut room = room();
        let mut gone = json!({"sheet": "Plan", "action": "delete", "rows": 4});
        room.make(edit_rows, "suggest", gone.clone());
        gone["mode"] = "suggest".into();
        gone["reason"] = "Again".into();
        assert!(room.call(edit_rows, gone).unwrap_err().0.contains("suggests this already"));
    }

    #[test]
    fn a_sheet_that_is_only_suggested_is_written_again() {
        let mut room = room();
        let write = json!({"new_sheets": ["Notes"], "blocks": [{"at": "Notes!A1", "values": [["One"], ["Two"]]}]});
        room.make(write_range, "suggest", write);
        let new = json!({"sheet": "Notes", "action": "insert", "rows": 1, "values": [["Zero"]]});
        room.make(edit_rows, "suggest", new);
        let open = room.session.suggestions();
        assert_eq!(open.len(), 1);
        let crate::suggest::Change::Sheet { after, .. } = &open[0].changes[0].change else {
            panic!()
        };
        let lines: Vec<String> = after.cells.iter().map(|(pos, l)| plain(&l.text(*pos))).collect();
        assert_eq!(lines, ["A1 \"Zero\" @label", "A2 \"One\" @label", "A3 \"Two\" @label"]);
        let rename = json!({"sheet": "Notes", "action": "rename", "name": "Ideas"});
        room.make(edit_sheet, "suggest", rename);
        let open = room.session.suggestions();
        assert_eq!(open[0].changes[0].change.place(&room.session), "the sheet Ideas");
    }

    #[test]
    fn comments_go_along_with_moved_rows() {
        let mut room = room();
        let stamp = Stamp {
            author: Author::person("Mai".into()),
            now: "2026-12-22T10:00:00Z".into(),
            seed: 3,
        };
        let at = Target { sheet: "plan".into(), range: CellRange::cell("B4".parse().unwrap()) };
        room.session
            .start_talk(&mut room.doc.transact_mut(), &[at], "Why?", false, &stamp)
            .unwrap();
        room.make(
            edit_rows,
            "direct",
            json!({"sheet": "Plan", "action": "move", "rows": 4, "to": 2}),
        );
        let talk = &room.session.talks()[0];
        assert_eq!(talk.spots[0].at.as_ref().unwrap().range.start.to_string(), "B2");
    }
}
