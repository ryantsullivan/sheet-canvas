//! The scenarios for the page's panel. The table comes first, without a calculation, and then one
//! scenario at a time, since each calculates a copy of the workbook while the page waits.

use serde_json::{Value, json};
use sheet_live::scenario::Scenario;
use sheet_live::{Refused, Session, Target};
use sheet_model::calc::CellRef;
use sheet_model::cells::Content;
use sheet_model::{CellPos, CellRange, CellValue, Role};

use crate::{Desk, MOST_OUTPUTS, refuse, trouble};

/// The cells of a selection that become inputs at once.
const MOST_ADDED: usize = 20;

/// The scenarios with their values, a row for each input that one of them changes and for each output.
/// `also` has the keys of cells that the person is about to give a value: they have a row as well.
pub fn overview(session: &Session, also: &[String]) -> Value {
    let scenarios = session.scenarios();
    let mut cells: Vec<(String, CellPos)> = Vec::new();
    let changed = scenarios.iter().flat_map(|s| &s.inputs).map(|i| (i.sheet.clone(), i.cell));
    for at in changed.chain(also.iter().filter_map(|key| session.cell_at(key))) {
        if !cells.contains(&at) && session.index(&at.0).is_some() {
            cells.push(at);
        }
    }
    // As in the sheets, so that a row stays in its place when another scenario changes it as well.
    cells.sort_by_key(|(sheet, cell)| (session.index(sheet), cell.row, cell.col));
    let desk = Desk::to_cite(session).for_page();
    let row = |at: CellRef| row(&desk, at);
    let columns = scenarios.iter().map(|scenario| {
        let values = cells.iter().map(|(sheet, cell)| {
            let input = scenario.inputs.iter().find(|i| i.sheet == *sheet && i.cell == *cell);
            input.map(|input| {
                let (text, typed) = session.input_texts(input);
                json!({ "text": text, "typed": typed })
            })
        });
        json!({
            "id": scenario.id,
            "name": scenario.name,
            "note": scenario.note,
            "problems": scenario.problems,
            "values": values.collect::<Vec<_>>(),
        })
    });
    let columns: Vec<Value> = columns.collect();
    let inputs = cells.iter().filter_map(|(sheet, cell)| {
        Some(row(CellRef { sheet: session.index(sheet)?, cell: *cell }))
    });
    let inputs: Vec<Value> = inputs.collect();
    let (cells, more, chosen) = followed(&desk);
    let watched = |at: CellRef| {
        let here = |to: &Target| {
            session.index(&to.sheet) == Some(at.sheet) && to.range == CellRange::cell(at.cell)
        };
        session.watched().iter().any(|(_, to)| here(to))
    };
    let outputs = cells.into_iter().map(|at| {
        let mut row = row(at);
        // Those of a range, or with the role of an output, are not taken off one by one.
        if watched(at) {
            row["watched"] = true.into();
        }
        row
    });
    let outputs: Vec<Value> = outputs.collect();
    json!({
        "scenarios": columns,
        "inputs": inputs,
        "outputs": outputs,
        // Whether somebody chose them, or they are only the results at the end of the calculation.
        "chosen": chosen,
        // Whether more is watched than the table holds.
        "more": more,
        "problem": session.calc_problem(),
    })
}

fn row(desk: &Desk, at: CellRef) -> Value {
    let mut row = desk.cite(at);
    row.insert("base".into(), desk.show(at, &desk.session.value_at(at)).into());
    row.into()
}

/// A cell that the person selects as the result to look at, as a row of [`overview`].
pub fn figure(session: &Session, sheet: &str, cell: CellPos) -> Result<Value, Refused> {
    let Some(sheet) = session.index(sheet) else {
        return refuse("Its sheet is not in this workbook any more.");
    };
    let desk = Desk::to_cite(session).for_page();
    let at = CellRef { sheet, cell };
    if !desk.is_calculated(at) || !matches!(session.value_at(at), CellValue::Number(_)) {
        return refuse("A result is a number that a formula gives. Select a cell with one.");
    }
    Ok(row(&desk, at))
}

/// The outputs the panel follows, and whether there are more.
pub(crate) fn outputs(desk: &Desk) -> (Vec<CellRef>, bool) {
    let (cells, more, _) = followed(desk);
    (cells, more)
}

/// The same, and whether somebody chose them.
fn followed(desk: &Desk) -> (Vec<CellRef>, bool, bool) {
    let watched: Vec<_> = desk.session.watched().into_iter().map(|(_, at)| at).collect();
    let mut cells = desk.cells_of(&watched);
    if cells.is_empty() {
        cells = desk.by_role();
    }
    if cells.is_empty() {
        return (desk.ends(), false, false);
    }
    let more = cells.len() > MOST_OUTPUTS;
    cells.truncate(MOST_OUTPUTS);
    (cells, more, true)
}

/// What one scenario comes to: a value for each output of [`overview`].
pub fn outcome(session: &Session, id: &str) -> Result<Value, Refused> {
    let found: Option<Scenario> = session.scenarios().into_iter().find(|s| s.id == id);
    let Some(scenario) = found else { return refuse("This scenario is not there any more.") };
    let copy = session.with_scenario(&scenario)?;
    let desk = Desk::to_cite(session);
    let values = outputs(&desk).0.into_iter().map(|at| {
        let sheet = &session.order()[at.sheet as usize];
        let (change, relative) = desk.change(at, &session.value_at(at), &copy.value_at(at)).unzip();
        json!({
            "key": session.cell_key(sheet, at.cell),
            "text": copy.shown(sheet, at.cell).text,
            "change": change,
            "relative": relative.flatten(),
        })
    });
    let mut out = serde_json::Map::new();
    out.insert("values".into(), values.collect());
    trouble(&mut out, &session.impact(&copy));
    if let Some(problem) = copy.calc_problem() {
        out.insert("problem".into(), problem.into());
    }
    Ok(out.into())
}

/// The cells of a selection that a scenario can change: those that hold a number, a date or true or
/// false, and others with the input role.
pub fn inputs_in(
    session: &Session,
    sheet: &str,
    ranges: &[CellRange],
) -> Result<Vec<CellPos>, Refused> {
    let mut cells: Vec<CellPos> = Vec::new();
    let mut why = None;
    for range in ranges {
        for (pos, line) in session.held(sheet, *range) {
            let value = matches!(
                line.content,
                Content::Number(_) | Content::Date(_) | Content::Bool(_) | Content::Formula(_)
            );
            if cells.contains(&pos) || !value && line.role != Some(Role::Input) {
                continue;
            }
            match session.input(&session.address(sheet, CellRange::cell(pos))) {
                Ok(_) => cells.push(pos),
                Err(refused) => why = why.or(Some(refused)),
            }
            if cells.len() > MOST_ADDED {
                return refuse(format!(
                    "The selected cells hold more than {MOST_ADDED} inputs. Select fewer cells."
                ));
            }
        }
    }
    match (cells.is_empty(), why) {
        (false, _) => Ok(cells),
        (true, Some(why)) => Err(why),
        (true, None) => {
            refuse("An input holds a number, a date or true or false. Select one, or more of them.")
        }
    }
}
