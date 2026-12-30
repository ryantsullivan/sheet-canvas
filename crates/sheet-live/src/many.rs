//! Many changes in one step: the calls that a script wrote down run one after another on a copy, and what
//! came out goes into the workbook at once. So all of them land or none, one undo takes them back, and
//! where changes wait they are one suggestion.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde_json::{Map as Json, Value, json};
use sheet_model::{CellPos, CellRange};
use yrs::{Doc, Transact, TransactionMut};

use crate::build::{Done, run};
use crate::route::{self, Call, Tool};
use crate::session::{Draft, Refused, Session, different};
use crate::target::Target;
use crate::wire::{self, Wire};

/// How long the steps can take, as the page waits meanwhile.
const LONGEST: Duration = Duration::from_secs(30);
/// How many steps an answer says something of.
const MOST_SAID: usize = 20;

/// Where the steps stand, for what is said of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    /// Lines of a file.
    File,
    /// The call itself.
    Call,
}

/// One call of a tool.
#[derive(Clone)]
pub struct Step {
    pub from: From,
    /// Its line in the file, or its place in the call, from 1.
    pub line: usize,
    pub name: String,
    pub tool: Tool,
    pub args: Value,
}

impl Step {
    fn failed(&self, why: &str) -> Refused {
        let why = ["Nothing was changed: ", "Nothing was written: "]
            .iter()
            .find_map(|start| why.strip_prefix(start))
            .unwrap_or(why);
        let (one, start) = match self.from {
            From::File => ("line", "Line"),
            From::Call => ("change", "Change"),
        };
        Refused(format!(
            "Nothing was changed, by this {one} or any other. {start} {} ({}): {why}",
            self.line, self.name
        ))
    }
}

/// What came of the steps.
struct Tried {
    after: Session,
    /// Whether one of them changed a formula on a sheet that had content before.
    formulas: bool,
    /// What the answers of the steps say beyond what the whole answer does.
    said: Vec<Value>,
}

/// Runs the steps on a copy of `base`. `keeps` are the sheets whose rows, columns and names have to stay,
/// which is where a change waits as a suggestion of cells.
fn try_out(
    base: &Session,
    call: &Call,
    steps: &[Step],
    keeps: &BTreeSet<String>,
) -> Result<Tried, Refused> {
    let start = Instant::now();
    let mut after = base.shadow()?;
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), after.wire()));
    let old = base.order().iter().filter(|id| !route::is_new_sheet(base, id));
    let old: BTreeSet<String> = old.cloned().collect();
    let (mut formulas, mut said) = (false, Vec::new());
    for step in steps {
        if start.elapsed() > LONGEST {
            return Err(step.failed(
                "those before it took too long already. Give whole blocks of cells to one \
                 `write_range`, or make several calls.",
            ));
        }
        let call = call.trial(&after.version(), old.clone());
        let mut txn = doc.transact_mut();
        let out = (step.tool)(&mut after, &mut txn, &call, step.args.clone());
        drop(txn);
        let out = out.map_err(|Refused(why)| step.failed(&why))?;
        formulas |= call.changed_formulas();
        if !keeps.is_empty() && is_reshaped(base, &after, keeps) {
            return Err(step.failed(&format!(
                "it changes rows, columns, a table's name, the workbook's title or a sheet that were there before. That is a \
                 suggestion of its own here, so use `{}` for it and leave it out of these.",
                step.name
            )));
        }
        if let Some(more) = beyond(step, out).filter(|_| said.len() < MOST_SAID) {
            said.push(more);
        }
    }
    Ok(Tried { after, formulas, said })
}

/// What an answer says that the one for all steps does not say again, such as the id of a new chart.
fn beyond(step: &Step, out: Value) -> Option<Value> {
    let known = [
        "version",
        "changed",
        "values",
        "moreValues",
        "errors",
        "moreErrors",
        "watchedMoved",
        "notCalculated",
        "done",
        "now",
    ];
    let Value::Object(out) = out else { return None };
    let more: Json<String, Value> =
        out.into_iter().filter(|(key, _)| !known.contains(&key.as_str())).collect();
    (!more.is_empty()).then(|| {
        let mut said = match step.from {
            From::File => json!({ "line": step.line }),
            From::Call => json!({ "change": step.line }),
        };
        said.as_object_mut().expect("it is an object").extend(more);
        said
    })
}

/// Whether some of these sheets have other rows, columns or names, another place, or are gone, or the
/// workbook has another title.
fn is_reshaped(base: &Session, after: &Session, keeps: &BTreeSet<String>) -> bool {
    let entries = |of: &Session| -> Vec<Value> {
        let list = of.files().book.get("sheets").and_then(Value::as_array);
        let own = |entry: &&Value| {
            entry.get("id").and_then(Value::as_str).is_some_and(|id| keeps.contains(id))
        };
        list.into_iter().flatten().filter(own).cloned().collect()
    };
    let order = |of: &Session| -> Vec<String> {
        of.order().iter().filter(|id| keeps.contains(*id)).cloned().collect()
    };
    let shape = |of: &Session, id: &str| {
        let axes = of.wire().axes(id);
        (axes.rows.ids().clone(), axes.cols.ids().clone())
    };
    let title = |of: &Session| of.files().book.get("name").cloned();
    base.moves() != after.moves()
        || title(base) != title(after)
        || entries(base) != entries(after)
        || order(base) != order(after)
        || keeps.iter().any(|id| {
            base.sheet_name(id) != after.sheet_name(id) || shape(base, id) != shape(after, id)
        })
}

/// Makes `draft` what the steps left.
fn put(draft: &mut Draft, tried: &Tried) {
    let (base, after) = (draft.session(), &tried.after);
    let (was, is) = (base.files(), after.files());
    draft.book = is.book.clone();
    // The number itself is this workbook's to give.
    match was.book.get(wire::MOVES) {
        Some(moves) => draft.book.insert(wire::MOVES.into(), moves.clone()),
        None => draft.book.shift_remove(wire::MOVES),
    };
    draft.moved = base.moves() != after.moves();
    draft.formulas = Some(tried.formulas);
    let ids: BTreeSet<&String> = was.sheets.keys().chain(is.sheets.keys()).collect();
    for id in ids.into_iter().filter(|id| was.sheets.get(*id) != is.sheets.get(*id)) {
        draft.sheets.insert(id.clone(), is.sheets.get(id).cloned());
    }
    let paths: BTreeSet<&String> = was.parts.keys().chain(is.parts.keys()).collect();
    for path in paths.into_iter().filter(|path| was.parts.get(*path) != is.parts.get(*path)) {
        draft.parts.insert(path.clone(), is.parts.get(path).cloned());
    }
}

/// The cells of each sheet that hold something else, as one range each.
fn changed(base: &Session, after: &Session) -> Vec<Target> {
    let of = |id: &String| {
        let cells = different(&base.own_cells(id), &after.own_cells(id));
        let (rows, cols) = (cells.iter().map(|at| at.row), cells.iter().map(|at| at.col));
        let start = CellPos::new(rows.clone().min()?, cols.clone().min()?);
        let range = CellRange::new(start, CellPos::new(rows.max()?, cols.max()?));
        Some(Target { sheet: id.clone(), range })
    };
    after.order().iter().filter_map(of).collect()
}

/// Runs the steps as one change.
pub fn run_changes(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    steps: &[Step],
) -> Done {
    session.sync_in(txn);
    let keeps: BTreeSet<String> = match call.suggests() {
        true => session.files().sheets.keys().cloned().collect(),
        false => BTreeSet::new(),
    };
    let tried: RefCell<Option<Tried>> = RefCell::new(None);
    let said = Cell::new(Vec::new());
    let (mut out, _) = run(
        session,
        txn,
        call,
        |base| {
            let mut now = try_out(base, call, steps, &keeps)?;
            said.set(std::mem::take(&mut now.said));
            let places = now.after.places_since(base);
            tried.replace(Some(now));
            Ok(places)
        },
        |draft| {
            let tried = tried.borrow();
            let tried = tried.as_ref().expect("the steps ran before the change is made");
            put(draft, tried);
            Ok(changed(draft.session(), &tried.after))
        },
    )?;
    out["ran"] = steps.len().into();
    let said = said.into_inner();
    if !said.is_empty() {
        let key =
            if steps.iter().all(|step| step.from == From::Call) { "changes" } else { "lines" };
        out[key] = said.into();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use sheet_model::CellValue;
    use sheet_model::files::Author;

    use super::*;
    use crate::arrange::tests::{Room, room};
    use crate::arrange::{edit_rows, edit_sheet};
    use crate::back::undo_change;
    use crate::build::{fill, write_range};
    use crate::route::{Kind, land};
    use crate::shape::{set_table, set_validation, sort_range};
    use crate::suggest::Stamp;

    fn steps(all: Vec<(&str, Tool, Value)>) -> Vec<Step> {
        let step = |(n, (name, tool, args)): (usize, (&str, Tool, Value))| Step {
            from: From::File,
            line: n + 1,
            name: name.into(),
            tool,
            args,
        };
        all.into_iter().enumerate().map(step).collect()
    }

    fn go(room: &mut Room, mode: Option<&str>, version: &str, steps: &[Step]) -> Done {
        let args = json!({ "version": version, "mode": mode, "reason": "From the brief" });
        let Value::Object(mut args) = args else { unreachable!() };
        let stamp =
            Stamp { author: Author::claude(), now: "2026-12-28T10:00:00Z".into(), seed: 77 };
        let call = Call::read(Kind::Content, &mut args, stamp)?;
        let tool = |session: &mut Session, txn: &mut TransactionMut, call: &Call, _: Value| {
            run_changes(session, txn, call, steps)
        };
        land(&mut room.session, &mut room.doc.transact_mut(), tool, &call, Value::Null)
    }

    fn write(at: &str, values: Value) -> (&'static str, Tool, Value) {
        ("write_range", write_range, json!({ "blocks": [{ "at": at, "values": values }] }))
    }

    #[test]
    fn all_steps_are_one_change_that_goes_back_at_once() {
        let mut room = room();
        let (version, was) = (room.session.version(), room.session.wire().clone());
        let steps = steps(vec![
            ("write_range", write_range, json!({ "new_sheets": ["Trips"] })),
            write("Trips!A1", json!([["City", "Rides"], ["North", 40], ["South", 90]])),
            ("set_table", set_table, json!({ "at": "Trips!A1:B3", "name": "Trips" })),
            (
                "edit_rows",
                edit_rows,
                json!({ "sheet": "Trips", "action": "insert", "rows": 3, "values": [["East", 70]] }),
            ),
            (
                "sort_range",
                sort_range,
                json!({ "at": "Trips", "by": [{ "column": "Rides", "descending": true }] }),
            ),
            write("Trips!D1", json!("=SUM(Trips[Rides])")),
            // One that was there before gets new rows as well, which its formulas follow.
            (
                "edit_rows",
                edit_rows,
                json!({ "sheet": "Plan", "action": "insert", "rows": 4, "values": [["Water", 30]] }),
            ),
            ("edit_sheet", edit_sheet, json!({ "sheet": "Trips", "action": "move", "to": 1 })),
        ]);
        let out = go(&mut room, Some("direct"), &version, &steps).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
        assert_eq!(out["ran"], 8);
        assert_eq!(room.session.sheet_name(&room.session.order()[0]), "Trips");
        assert_eq!(room.value("trips", "D1"), CellValue::Number(200.0));
        assert!(room.lines("trips").iter().any(|line| line.starts_with("A2 \"South\"")));
        assert_eq!(room.value("plan", "B6"), CellValue::Number(200.0));
        assert_eq!(out["watchedMoved"][0]["to"], "400");

        let back = json!({ "version": out["version"] });
        undo_change(&mut room.session, &mut room.doc.transact_mut(), back).unwrap();
        let left = Wire::changes(room.session.wire(), &was);
        assert!(
            left.iter().all(|change| change.map == wire::MOVES || change.map == wire::CLAUDE),
            "{left:?}"
        );
    }

    #[test]
    fn one_line_that_fails_stops_all_of_them() {
        let mut room = room();
        let (version, was) = (room.session.version(), room.session.wire().clone());
        let steps = steps(vec![
            write("Plan!D1", json!("Note")),
            ("fill", fill, json!({ "from": "Plan!D1", "to": "Gone!D1:D5" })),
        ]);
        let Refused(why) = go(&mut room, Some("direct"), &version, &steps).unwrap_err();
        assert!(why.starts_with("Nothing was changed, by this line or any other. Line 2 (fill): "));
        assert!(why.contains("Gone"), "{why}");
        assert_eq!(room.session.wire(), &was);
        assert_eq!(room.session.version(), version);
    }

    #[test]
    fn on_a_sheet_with_content_all_steps_are_one_suggestion() {
        let mut room = room();
        let version = room.session.version();
        let all = steps(vec![
            write("Plan!B2", json!(110)),
            write("Plan!C2:C4", json!("=B2*2")),
            ("write_range", write_range, json!({ "new_sheets": ["Notes"] })),
            write("Notes!A1", json!("From the landlord")),
        ]);
        let out = go(&mut room, None, &version, &all).unwrap();
        assert_eq!(room.session.suggestions().len(), 1);
        assert_eq!(out["watchedMoved"][0]["to"], "360");
        assert_eq!(room.value("plan", "B2"), CellValue::Number(100.0));
        // A formula that was there is never changed at once.
        let steps = steps(vec![write("Plan!B5", json!("=B2+B3"))]);
        let version = room.session.version();
        let more = go(&mut room, Some("direct"), &version, &steps).unwrap();
        assert!(more["suggestion"].is_string(), "{more}");

        let ids = [&out["suggestion"], &more["suggestion"]];
        let ids: Vec<&Value> = ids
            .into_iter()
            .filter(|id| room.session.suggestions().iter().any(|o| **id == o.id))
            .collect();
        assert_eq!(room.take(&ids), [""; 0]);
        assert_eq!(room.value("plan", "C4"), CellValue::Number(100.0));
        assert_eq!(room.value("notes", "A1"), CellValue::Text("From the landlord".into()));
    }

    #[test]
    fn a_date_without_a_year_is_in_this_one() {
        let mut room = room();
        let rule = json!({"at": "Plan!C2", "type": "date", "op": "greater", "value": "3/1"});
        let version = room.session.version();
        go(
            &mut room,
            Some("direct"),
            &version,
            &steps(vec![("set_validation", set_validation, rule)]),
        )
        .unwrap();
        let kept = format!("{:?}", crate::limits::listed(room.session.files(), "plan"));
        assert!(kept.contains("2026-03-01"), "{kept}");
    }

    #[test]
    fn rows_that_would_have_to_wait_are_not_run_from_a_file() {
        let mut room = room();
        let version = room.session.version();
        let steps = steps(vec![
            write("Plan!B2", json!(110)),
            ("edit_rows", edit_rows, json!({ "sheet": "Plan", "action": "delete", "rows": 3 })),
        ]);
        let Refused(why) = go(&mut room, None, &version, &steps).unwrap_err();
        assert!(
            why.contains("Line 2 (edit_rows)") && why.contains("suggestion of its own"),
            "{why}"
        );
        assert!(room.session.suggestions().is_empty());
    }

    #[test]
    fn a_cell_that_someone_changed_meanwhile_stops_them() {
        let mut room = room();
        let version = room.session.version();
        room.make(write_range, "direct", json!({ "blocks": [{ "at": "Plan!B3", "values": 25 }] }));
        let same = steps(vec![write("Plan!D1", json!("Note")), write("Plan!B3", json!(30))]);
        let Refused(why) = go(&mut room, Some("direct"), &version, &same).unwrap_err();
        assert!(why.contains("Plan!B3"), "{why}");
        let other = steps(vec![write("Plan!D1", json!("Note")), write("Plan!B4", json!(30))]);
        go(&mut room, Some("direct"), &version, &other).unwrap();
    }
}
