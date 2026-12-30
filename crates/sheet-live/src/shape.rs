//! What Claude does with blocks of cells: sorting, merging, tables, what cells accept, and rules for how
//! they look. The page does the same with [`SheetEdit`](crate::page::SheetEdit).

use std::cell::RefCell;

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_model::address::col_name;
use sheet_model::cells::Content;
use sheet_model::entry::Locale;
use sheet_model::files::{Arrangement, SortBy, TableChange};
use sheet_model::{CellPos, CellRange};
use yrs::TransactionMut;

use crate::arrange::arrange;
use crate::build::{Done, MOST_ANSWERED, check_style, read_args, refuse, run};
use crate::limits::{self, NewLimit};
use crate::page::{self, Axis, NewRule, Rect, rules};
use crate::route::Call;
use crate::session::{Place, Refused, Session};
use crate::target::{self, Target};
use crate::{filter, merges, tables};

/// One text, or a list of them.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Several {
    One(String),
    More(Vec<String>),
}

impl Several {
    /// The ranges, which are all on one sheet.
    fn resolve(self, session: &Session) -> Result<(String, Vec<CellRange>), Refused> {
        let all = match self {
            Self::One(one) => vec![one],
            Self::More(all) => all,
        };
        let all: Vec<Target> =
            all.iter().map(|text| target::resolve(session, text)).collect::<Result<_, _>>()?;
        let sheet = all.first().map(|at| at.sheet.clone());
        let sheet = sheet.ok_or_else(|| Refused("Give the cells in `at`.".into()))?;
        if all.iter().any(|at| at.sheet != sheet) {
            return refuse("Give ranges of one sheet at a time.");
        }
        Ok((sheet, all.into_iter().map(|at| at.range).collect()))
    }
}

/// The workbook with what Claude suggested so far, for a call that is a suggestion.
fn seen<R>(
    session: &Session,
    call: &Call,
    look: impl FnOnce(&Session) -> Result<R, Refused>,
) -> Result<R, Refused> {
    if call.suggests() { look(&session.suggested()?) } else { look(session) }
}

/// The table with this name, with its sheet and its id.
fn table_named(session: &Session, name: &str) -> Result<(String, crate::session::Table), Refused> {
    let lower = name.trim().to_lowercase();
    let all = session.tables();
    let names: Vec<String> = all.iter().map(|(_, table)| table.name.clone()).collect();
    let found = all.into_iter().find(|(_, table)| table.name.to_lowercase() == lower);
    found.ok_or_else(|| {
        Refused(match names.is_empty() {
            true => format!("There is no table `{name}`; the workbook has none."),
            false => format!("There is no table `{name}`. The tables are {}.", names.join(", ")),
        })
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SortRange {
    at: String,
    by: Vec<SortBy>,
    #[serde(default)]
    header: bool,
}

/// Puts the rows of a table or a range in the order of one or more columns.
pub fn sort_range(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let SortRange { at, mut by, header } = read_args(args)?;
    session.sync_in(txn);
    if by.is_empty() {
        return refuse("Say in `by` which column to sort by.");
    }
    let (sheet, range, table) = seen(session, call, |session| {
        let Target { sheet, mut range } = target::resolve(session, &at)?;
        let own = tables::on(session, &sheet).into_iter().find(|(_, table, _)| {
            let CellRange { start, end } = table.at.range;
            let data = CellRange::new(CellPos::new(start.row + 1, start.col), end);
            table.name.eq_ignore_ascii_case(at.trim()) || [table.at.range, data].contains(&range)
        });
        let Some((id, table, _)) = own else {
            if header {
                if range.rows() < 2 {
                    return refuse("There are no rows under the header.");
                }
                range.start.row += 1;
            }
            return Ok((sheet, range, None));
        };
        let data = filter::data(table.at.range, table.totals);
        for by in &mut by {
            // A letter of the sheet does as well as the column's name.
            let known = |name: &String| name.to_lowercase() == by.column.to_lowercase();
            let letters = (data.start.col..=data.end.col).zip(&table.columns);
            let at = table.columns.iter().find(|name| known(name)).or_else(|| {
                let mut found = letters.filter(|(col, _)| known(&col_name(*col)));
                found.next().map(|(_, name)| name)
            });
            let at = at.ok_or_else(|| {
                let all = table.columns.join(", ");
                Refused(format!(
                    "The table {} has no column {}. It has {all}.",
                    table.name, by.column
                ))
            })?;
            by.column.clone_from(at);
        }
        Ok((sheet, data, Some(id)))
    })?;
    if table.is_none() {
        for by in &mut by {
            by.column = by.column.trim().to_uppercase();
        }
    }
    arrange(session, txn, call, &sheet, Arrangement::Sort { range, table, by })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeCells {
    at: Several,
    #[serde(default)]
    split: bool,
}

/// Makes one cell of each range, or splits the merged cells in it again.
pub fn merge_cells(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let MergeCells { at, split } = read_args(args)?;
    let at = RefCell::new(Some(at));
    let on = RefCell::new((String::new(), Vec::new()));
    let emptied = RefCell::new(Vec::new());
    let (mut out, _) = run(
        session,
        txn,
        call,
        |session| {
            let (sheet, ranges) = at.take().expect("it is read once").resolve(session)?;
            if !split && ranges.iter().any(|range| range.start == range.end) {
                return refuse("A merged cell takes two cells or more.");
            }
            let places = ranges.iter().map(|range| Place::Range(sheet.clone(), *range)).collect();
            on.replace((sheet, ranges));
            Ok(places)
        },
        |draft| {
            let (id, ranges) = on.take();
            if split {
                merges::split(draft, &id, &ranges);
                return Ok(Vec::new());
            }
            let session = draft.session();
            for range in &ranges {
                let held = session.held(&id, *range);
                let lost = held
                    .iter()
                    .filter(|(pos, line)| **pos != range.start && line.content != Content::Blank);
                emptied
                    .borrow_mut()
                    .extend(lost.map(|(pos, _)| session.address(&id, CellRange::cell(*pos))));
            }
            page::merge(draft, &id, &ranges)?;
            Ok(Vec::new())
        },
    )?;
    let mut emptied = emptied.into_inner();
    if !emptied.is_empty() {
        emptied.truncate(MOST_ANSWERED);
        out["emptied"] = emptied.into();
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetTable {
    table: Option<String>,
    at: Option<String>,
    name: Option<String>,
    totals: Option<bool>,
    banded: Option<bool>,
    #[serde(default)]
    remove: bool,
}

/// Makes a table of cells, or changes one or takes it away.
pub fn set_table(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let SetTable { table, at, name, totals, banded, remove } = read_args(args)?;
    let name = name.map(|name| name.trim().to_string());
    if let Some(table) = table {
        if remove && (at.is_some() || name.is_some() || totals.is_some() || banded.is_some()) {
            return refuse("Give `remove` with nothing else than the table.");
        }
        session.sync_in(txn);
        let (id, was) = seen(session, call, |session| table_named(session, &table))?;
        let range = match at {
            Some(at) => {
                let at = seen(session, call, |session| target::resolve(session, &at))?;
                if at.sheet != was.at.sheet {
                    return refuse(format!("{} stays on its sheet.", was.name));
                }
                Some(at.range)
            }
            None => None,
        };
        let to = TableChange { name, range, totals, banded, remove };
        if to == TableChange::default() {
            return refuse("Say what to change about the table.");
        }
        let edit = Arrangement::Table { table: id, name: was.name, range: was.at.range, to };
        return arrange(session, txn, call, &was.at.sheet, edit);
    }
    if remove {
        return refuse("Name the table to take away in `table`.");
    }
    let Some(at) = at else {
        return refuse(
            "Give the cells of a new table in `at`, or name an existing one in `table`.",
        );
    };
    let on = RefCell::new(None);
    let made = RefCell::new(String::new());
    let (mut out, _) = run(
        session,
        txn,
        call,
        |session| {
            let at = target::resolve(session, &at)?;
            let place = Place::Range(at.sheet.clone(), at.range);
            on.replace(Some(at));
            Ok(vec![place])
        },
        |draft| {
            let Target { sheet, range } = on.take().expect("it was found");
            let ids = draft.new_lines(&sheet, Axis::Row);
            let known = page::paths(draft);
            tables::make(draft, &sheet, range, true, name.as_deref(), ids)?;
            let new = page::paths(draft).into_iter().find(|path| !known.contains(path));
            let id = new.and_then(|path| {
                Some(path.strip_prefix("tables/")?.strip_suffix(".json")?.to_string())
            });
            let id = id.ok_or_else(|| Refused("The table could not be made.".into()))?;
            made.replace(tables::find(draft, &sheet, &id)?.name);
            if totals == Some(true) || banded == Some(false) {
                let ids = draft.new_lines(&sheet, Axis::Row);
                let to = tables::Changed { totals, banded, ..Default::default() };
                tables::change(draft, &sheet, &id, to, ids)?;
            }
            Ok(Vec::new())
        },
    )?;
    let name = made.into_inner();
    if let Ok((_, table)) = seen(session, call, |session| table_named(session, &name)) {
        out["table"] = json!({
            "name": name,
            "range": session.address(&table.at.sheet, table.at.range),
            "columns": table.columns,
        });
    }
    Ok(out)
}

/// How a call writes numbers and dates: as in the files.
pub(crate) fn as_written(call: &Call) -> Locale {
    let year = call.stamp.now.get(..4).and_then(|year| year.parse().ok()).unwrap_or(2000);
    Locale { year, day_first: false, decimal_comma: false }
}

/// The fields of a call that say what a rule is, without the empty ones.
fn fields(args: &mut Value, own: &[&str]) -> Result<Json<String, Value>, Refused> {
    let Value::Object(args) = args else { return refuse("The arguments are an object.") };
    let mut out = Json::new();
    for key in own {
        if let Some(value) = args.shift_remove(*key).filter(|value| !value.is_null()) {
            out.insert((*key).to_string(), value);
        }
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct On {
    at: Several,
}

/// Says what cells accept, such as a list to choose from, or takes that away.
pub fn set_validation(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    mut args: Value,
) -> Done {
    const OWN: [&str; 10] = [
        "type",
        "values",
        "source",
        "colors",
        "op",
        "value",
        "to",
        "formula",
        "message",
        "allowBlank",
    ];
    let mut limit = fields(&mut args, &OWN)?;
    let On { at } = read_args(args)?;
    let kind = limit.get("type").and_then(Value::as_str).map(str::to_string);
    let limit = match kind.as_deref() {
        Some("any") if limit.len() > 1 => {
            return refuse("Cells that accept `any` have no other settings.");
        }
        Some("any") => None,
        Some("list") if limit.contains_key("values") == limit.contains_key("source") => {
            return refuse(
                "Give a list its `values`, or the cells that hold them as its `source`.",
            );
        }
        Some(_) => {
            // Each value of a list is one of its own.
            if let Some(Value::Array(values)) = limit.get_mut("values") {
                values.dedup();
            }
            Some(limit)
        }
        None => return refuse("Say in `type` what the cells accept."),
    };
    let locale = as_written(call);
    settings(session, txn, call, at, "validation", move |draft, id, ranges| {
        limits::set(draft, id, None, ranges, limit.map(NewLimit), locale)
    })
}

/// Adds a rule for how cells look by what they hold, or takes the rules of cells away.
pub fn set_rule(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    mut args: Value,
) -> Done {
    const OWN: [&str; 10] =
        ["rule", "op", "value", "to", "formula", "style", "stops", "color", "set", "reverse"];
    let rule = fields(&mut args, &OWN)?;
    let On { at } = read_args(args)?;
    let kind = rule.get("rule").and_then(Value::as_str).map(str::to_string);
    let Some(kind) = kind else { return refuse("Say in `rule` which kind of rule it is.") };
    if kind == "none" && rule.len() > 1 {
        return refuse("The rule `none` takes the rules of the cells away and has no settings.");
    }
    let locale = as_written(call);
    settings(session, txn, call, at, "conditional", move |draft, id, ranges| {
        if kind == "none" {
            return clear_rules(draft, id, ranges);
        }
        match rule.get("style") {
            Some(Value::String(name)) if !draft.session().styles().contains_key(name) => {
                let all: Vec<String> = draft.session().styles().into_keys().collect();
                let has = match all.is_empty() {
                    true => "The workbook has none yet".into(),
                    false => format!("It has {}", all.join(", ")),
                };
                return refuse(format!(
                    "There is no style `{name}`. {has}. You can also give the look itself, such as \
                     {{\"fill\": \"#fde8e8\"}}."
                ));
            }
            Some(style @ Value::Object(_)) => check_style(draft.session(), "of the rule", style)?,
            _ => {}
        }
        let first = ranges.first().map(|range| range.start);
        for (n, range) in ranges.iter().enumerate() {
            let own = match (n, first) {
                (0, _) | (_, None) => rule.clone(),
                // Its formulas are written for the first cell of the first range.
                (_, Some(first)) => {
                    let moved = limits::moved(&rule, first, *range);
                    let mut moved = moved.as_object().cloned().unwrap_or_default();
                    moved.shift_remove("range");
                    moved
                }
            };
            let new = NewRule { range: Rect::of(*range), rule: own };
            page::set_rule(draft, id, (n, true), Some(new), locale)?;
        }
        Ok(())
    })
}

/// Takes the rules of some cells away. Those of the cells beside them stay.
fn clear_rules(draft: &mut crate::Draft, id: &str, ranges: &[CellRange]) -> Result<(), Refused> {
    rules(draft, id, |list| {
        let old = std::mem::take(list);
        for one in old {
            let range = one.get("range").and_then(Value::as_str).and_then(|text| text.parse().ok());
            match (range, &one) {
                (Some(range), Value::Object(rule))
                    if ranges.iter().any(|other| other.overlaps(&range)) =>
                {
                    let left = limits::without(range, ranges);
                    list.extend(left.into_iter().map(|p| limits::moved(rule, range.start, p)));
                }
                _ => list.push(one),
            }
        }
    })
}

/// Changes a list in a sheet's settings, and answers with what it says about those cells then.
fn settings(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    at: Several,
    list: &str,
    change: impl FnOnce(&mut crate::Draft, &str, &[CellRange]) -> Result<(), Refused>,
) -> Done {
    let at = RefCell::new(Some(at));
    let on = RefCell::new((String::new(), Vec::new()));
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            let (sheet, ranges) = at.take().expect("it is read once").resolve(session)?;
            let places = ranges.iter().map(|range| Place::Range(sheet.clone(), *range)).collect();
            on.replace((sheet, ranges));
            Ok(places)
        },
        |draft| {
            let on = on.borrow();
            change(draft, &on.0, &on.1)?;
            Ok(Vec::new())
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    let (id, ranges) = on.into_inner();
    let settings = session.files().parts.get(&format!("sheets/{id}.json"));
    let all = settings.and_then(|part| part.get(list)?.as_array()).into_iter().flatten();
    let here = all.filter(|one| {
        let range = one.get("range").and_then(Value::as_str);
        let range = range.and_then(|text| text.parse::<CellRange>().ok());
        range.is_some_and(|range| ranges.iter().any(|own| own.overlaps(&range)))
    });
    out["now"] = here.take(MOST_ANSWERED).cloned().collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use sheet_model::CellValue;

    use super::*;
    use crate::arrange::edit_rows;
    use crate::arrange::tests::{both_ways, both_ways_with, room, with};
    use crate::build::{fill, write_range};

    const TRIPS: &str = "# sheet: Plan\nA1 \"City\"\nB1 \"Team\"\nC1 \"Cost\"\nD1 \"Twice\"\n\
        A2 \"Oslo\"\nB2 \"Red\"\nC2 30\nD2 =C2*2\nA3 \"Rome\"\nB3 \"Blue\"\nC3 10\nD3 =C3*2\n\
        A4 \"Bern\"\nB4 \"Red\"\nC4 20\nD4 =C4*2\n";

    fn first_column(room: &crate::arrange::tests::Room) -> Vec<String> {
        let texts = (2..=4).map(|row| match room.session.value("plan", CellPos::new(row, 1)) {
            CellValue::Text(text) => text,
            other => panic!("{other:?}"),
        });
        texts.collect()
    }

    #[test]
    fn rows_are_sorted_by_several_columns() {
        let by = json!([{"column": "b"}, {"column": "C", "descending": true}]);
        let sort = json!({"at": "Plan!A1:D4", "by": by, "header": true});
        let room = both_ways_with(TRIPS, sort_range, sort);
        assert_eq!(first_column(&room), ["Rome", "Oslo", "Bern"]);
        // Each formula reads its own row.
        assert_eq!(room.value("plan", "D3"), CellValue::Number(60.0));
        let mut room = with(TRIPS);
        let out = room.call(sort_range, json!({"at": "Plan!A2:D4", "by": [{"column": "F"}]}));
        assert!(out.unwrap_err().0.contains("not one of these cells"));
    }

    #[test]
    fn a_table_is_made_changed_and_sorted_by_its_columns() {
        let make = json!({"at": "Plan!A1:D4", "name": "Trips", "totals": true});
        let mut room = both_ways_with(TRIPS, set_table, make);
        assert_eq!(room.value("plan", "D5"), CellValue::Number(120.0));
        assert_eq!(room.session.tables()[0].1.name, "Trips");

        let sort = json!({"at": "trips", "by": [{"column": "cost"}]});
        let out = room.make(sort_range, "suggest", sort);
        assert_eq!(out["suggested"], json!(["sorting A2:D4 of Plan by Cost"]));
        assert_eq!(room.take(&[&out["suggestion"]]), [""; 0]);
        assert_eq!(first_column(&room), ["Rome", "Bern", "Oslo"]);

        room.make(set_table, "direct", json!({"table": "Trips", "name": "Travel"}));
        assert!(room.lines("plan").contains(&"D5 =SUBTOTAL(109,Travel[Twice])".to_string()));
        let less = json!({"table": "Travel", "totals": false, "banded": false});
        let less = room.make(set_table, "direct", less);
        assert_eq!(
            less["suggested"],
            json!([
                "removing the total row of the table Travel and removing the shading of the table \
                    Travel"
            ])
        );
        assert_eq!(room.take(&[&less["suggestion"]]), [""; 0]);
        assert_eq!(room.value("plan", "D5"), CellValue::Blank);
        let gone = room.make(set_table, "suggest", json!({"table": "Travel", "remove": true}));
        assert_eq!(gone["suggested"], json!(["making the table Travel plain cells"]));
        assert_eq!(room.take(&[&gone["suggestion"]]), [""; 0]);
        assert!(room.session.tables().is_empty());
        let none = room.call(set_table, json!({"table": "Travel", "remove": true}));
        assert!(none.unwrap_err().0.contains("There is no table `Travel`"));
    }

    #[test]
    fn a_table_that_is_only_suggested_is_sorted_and_changed() {
        let mut room = with(TRIPS);
        let made = room.make(set_table, "suggest", json!({"at": "Plan!A1:D4", "name": "Trips"}));
        let by = json!([{"column": "Cost"}]);
        room.make(sort_range, "suggest", json!({"at": "Trips", "by": by}));
        room.make(set_table, "suggest", json!({"table": "Trips", "banded": false}));
        assert!(made["suggestion"].is_string());
        let ids: Vec<Value> =
            room.session.suggestions().iter().map(|open| open.id.clone().into()).collect();
        assert_eq!(room.take(&ids.iter().collect::<Vec<_>>()), [""; 0]);
        assert_eq!(first_column(&room), ["Rome", "Bern", "Oslo"]);
        assert_eq!(room.session.files().parts["tables/trips.json"]["banded"], false);
    }

    #[test]
    fn a_fill_over_headers_names_the_columns() {
        let mut room = with(TRIPS);
        room.make(set_table, "direct", json!({"at": "Plan!A1:D4", "name": "Trips"}));
        room.make(fill, "direct", json!({"from": "Plan!A1", "to": "A1:B1"}));
        let columns = &room.session.files().parts["tables/trips.json"]["columns"];
        assert_eq!(*columns, json!(["City", "City2", "Cost", "Twice"]));
        assert_eq!(room.value("plan", "B1"), CellValue::Text("City2".into()));
    }

    #[test]
    fn a_suggested_sort_is_made_over_the_rows_there_are_then() {
        let mut room = with(TRIPS);
        let sort = json!({"at": "Plan!A2:D4", "by": [{"column": "C", "descending": true}]});
        let sort = room.make(sort_range, "suggest", sort);
        assert_eq!(sort["suggested"], json!(["sorting A2:D4 of Plan by C, largest first"]));
        let write = json!({"blocks": [{"at": "Plan!C3", "values": [[99]]}]});
        room.make(write_range, "direct", write);
        room.make(
            edit_rows,
            "direct",
            json!({"sheet": "Plan", "action": "insert", "columns": "A"}),
        );
        assert_eq!(room.take(&[&sort["suggestion"]]), [""; 0]);
        let first = room.session.value("plan", CellPos::new(2, 2));
        assert_eq!(first, CellValue::Text("Rome".into()));
    }

    #[test]
    fn a_new_header_names_its_column() {
        let mut both = [with(TRIPS), with(TRIPS)];
        for (room, mode) in both.iter_mut().zip(["direct", "suggest"]) {
            room.make(set_table, "direct", json!({"at": "Plan!A1:D4", "name": "Trips"}));
            let sum = json!({"blocks": [{"at": "Summary!C1", "values": [["=SUM(Trips[Cost])"]]}]});
            room.make(write_range, "direct", sum);
            let write = json!({"blocks": [{"at": "Plan!C1", "values": [["Price"]]}]});
            let out = room.make(write_range, mode, write);
            assert_eq!(out.get("suggestion").is_some(), mode == "suggest");
            let moves = room.session.moves();
            if let Some(id) = out.get("suggestion") {
                assert_eq!(room.take(&[id]), [""; 0]);
                assert_ne!(room.session.moves(), moves);
            }
            assert_eq!(room.session.tables()[0].1.columns, ["City", "Team", "Price", "Twice"]);
            assert_eq!(room.value("summary", "C1"), CellValue::Number(60.0));
        }
    }

    #[test]
    fn merged_cells_say_what_they_emptied() {
        let room = both_ways(merge_cells, json!({"at": ["Plan!D1:E1", "Plan!D3:D4"]}));
        let settings = &room.session.files().parts["sheets/plan.json"];
        assert_eq!(settings["merges"], json!(["D1:E1", "D3:D4"]));
        let mut room = room;
        let out = room.make(merge_cells, "direct", json!({"at": "Plan!A1:B1"}));
        assert_eq!(out["emptied"], json!(["Plan!B1"]));
        room.make(merge_cells, "direct", json!({"at": "Plan!A1:E4", "split": true}));
        let settings = &room.session.files().parts["sheets/plan.json"];
        assert_eq!(settings.get("merges"), None);
        let one = room.call(merge_cells, json!({"at": "Plan!A1"}));
        assert!(one.unwrap_err().0.contains("two cells"));
    }

    #[test]
    fn cells_get_a_list_to_choose_from() {
        let list = json!({"at": "Plan!C2:C4", "type": "list", "values": ["Paid", "Open"]});
        let mut room = both_ways(set_validation, list);
        let pos = CellPos::new(3, 3);
        assert_eq!(limits::choices(&room.session, "plan", pos).len(), 2);
        let some = json!({"at": "Plan!C3", "type": "decimal", "op": "between", "value": 1, "to": 5,
            "message": "Between 1 and 5", "allowBlank": false});
        let out = room.make(set_validation, "direct", some);
        assert_eq!(out["now"][0]["range"], "C3");
        assert_eq!(limits::listed(room.session.files(), "plan").len(), 3);
        room.make(set_validation, "direct", json!({"at": "Plan!C2:C4", "type": "any"}));
        assert!(limits::listed(room.session.files(), "plan").is_empty());
        let date = json!({"at": "Plan!C2", "type": "date", "op": "greater", "value": "2026-12-01"});
        let out = room.make(set_validation, "direct", date);
        assert_eq!(out["now"][0]["value"], "2026-12-01");
        let bad = json!({"at": "Plan!C2", "type": "list"});
        assert!(room.call(set_validation, bad).unwrap_err().0.contains("`values`"));
    }

    #[test]
    fn rules_are_added_and_taken_away() {
        let rule = json!({"at": "Plan!B2:B4", "rule": "cell", "op": "greater", "value": 60,
            "style": {"bold": true, "color": "danger"}});
        let mut room = both_ways(set_rule, rule);
        let settings = |room: &crate::arrange::tests::Room| {
            room.session.files().parts["sheets/plan.json"]["conditional"].clone()
        };
        assert_eq!(settings(&room)[0]["style"], "bold-danger");
        let scale = json!({"at": "Plan!B2:B4", "rule": "colorScale",
            "stops": [{"at": "min", "color": "#ffffff"}, {"at": "max", "color": "#ff0000"}]});
        let out = room.make(set_rule, "direct", scale);
        assert_eq!(out["now"].as_array().unwrap().len(), 2);
        let formula = json!({"at": ["Plan!A2:B2", "Plan!A4:B4"], "rule": "formula",
            "formula": "=$B2>60", "style": "bold-danger"});
        let out = room.make(set_rule, "direct", formula);
        assert_eq!(out["now"][1]["formula"], "=$B4>60");
        room.make(set_rule, "direct", json!({"at": "Plan!A2:B2", "rule": "none"}));
        let left = settings(&room);
        assert!(left.as_array().unwrap().iter().all(|rule| {
            let range: CellRange = rule["range"].as_str().unwrap().parse().unwrap();
            range.start.row > 2
        }));
        for bad in [
            json!({"at": "Plan!B2", "rule": "cell", "op": "greater", "value": 1, "style": "nope"}),
            json!({"at": "Plan!B2", "rule": "cell", "op": "greater", "value": 1,
                "style": {"glow": true}}),
            json!({"at": "Plan!B2", "rule": "stripes"}),
        ] {
            assert!(room.call(set_rule, bad).is_err());
        }
    }

    #[test]
    fn a_table_over_plain_text_cannot_be_named_twice() {
        let mut room = room();
        room.make(set_table, "direct", json!({"at": "Plan!A1:B4", "name": "Costs"}));
        let again = room.call(set_table, json!({"at": "Summary!A1:A2", "name": "costs"}));
        assert!(again.unwrap_err().0.contains("already the name"));
    }
}
