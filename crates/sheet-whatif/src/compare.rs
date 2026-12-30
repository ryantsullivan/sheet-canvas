//! Scenarios side by side: the inputs they change and the outputs that follow.

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_live::scenario::{BASE, Scenario};
use sheet_live::{Refused, Session};
use sheet_model::calc::CellRef;

use crate::{Desk, read_args, refuse, trouble};

/// The scenarios one table holds beside the base.
const MOST_COMPARED: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    scenarios: Option<Vec<String>>,
    outputs: Option<Vec<String>>,
}

/// The base and some scenarios as columns, with a row for each input that differs and each output.
pub fn compare(session: &Session, args: Value) -> Result<Value, Refused> {
    let Args { scenarios, outputs } = read_args(args)?;
    if let Some(problem) = session.calc_problem() {
        return refuse(format!("The workbook cannot be calculated: {problem}"));
    }
    let mut chosen: Vec<Scenario> = match &scenarios {
        Some(names) => {
            let names = names.iter().filter(|name| !name.trim().eq_ignore_ascii_case(BASE));
            names.map(|name| session.scenario(name)).collect::<Result<_, _>>()?
        }
        None => session.scenarios(),
    };
    let mut seen = Vec::new();
    chosen.retain(|s| {
        !seen.contains(&s.id) && {
            seen.push(s.id.clone());
            true
        }
    });
    if chosen.is_empty() {
        return refuse(
            "There is no scenario to compare with the base. Make one with set_scenario, then compare.",
        );
    }
    if chosen.len() > MOST_COMPARED {
        return refuse(format!(
            "One table holds {MOST_COMPARED} scenarios beside the base, and that is {}. Name the ones \
             that matter in `scenarios`.",
            chosen.len()
        ));
    }
    let desk = Desk::to_cite(session);
    let outputs = desk.outputs(outputs.as_deref())?;
    // One whose inputs have no place any more has no column: its numbers would be of another case.
    let (sound, broken): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|s| s.problems.is_empty());
    let copies: Vec<(Scenario, Session)> = sound
        .into_iter()
        .map(|scenario| {
            let copy = session.with_scenario(&scenario)?;
            Ok((scenario, copy))
        })
        .collect::<Result<_, Refused>>()?;

    let columns: Vec<&str> =
        std::iter::once(BASE).chain(copies.iter().map(|(s, _)| s.name.as_str())).collect();
    let mut inputs: Vec<CellRef> = Vec::new();
    for input in copies.iter().flat_map(|(scenario, _)| &scenario.inputs) {
        let Some(sheet) = session.index(&input.sheet) else { continue };
        let at = CellRef { sheet, cell: input.cell };
        if !inputs.contains(&at) {
            inputs.push(at);
        }
    }
    let shown = |on: &Session, at: CellRef| on.shown(&on.order()[at.sheet as usize], at.cell).text;
    let rows = inputs.into_iter().map(|at| {
        let mut row = desk.cite(at);
        let values = std::iter::once(session).chain(copies.iter().map(|(_, copy)| copy));
        row.insert("values".into(), values.map(|on| shown(on, at)).collect());
        Value::Object(row)
    });
    let inputs: Vec<Value> = rows.collect();
    let rows = outputs.into_iter().map(|at| {
        let mut row = desk.cite(at);
        let mut values = vec![shown(session, at)];
        let (mut changes, mut relatives) = (vec![Value::Null], vec![Value::Null]);
        let base = session.value_at(at);
        for (_, copy) in &copies {
            values.push(shown(copy, at));
            let (change, relative) = desk.change(at, &base, &copy.value_at(at)).unzip();
            changes.push(json!(change));
            relatives.push(json!(relative.flatten()));
        }
        row.insert("values".into(), json!(values));
        for (key, list) in [("change", changes), ("relative", relatives)] {
            if list.iter().any(|entry| !entry.is_null()) {
                row.insert(key.into(), list.into());
            }
        }
        Value::Object(row)
    });
    let outputs: Vec<Value> = rows.collect();
    let mut out = json!({
        "version": session.version(),
        "columns": columns,
        "inputs": inputs,
        "outputs": outputs,
    });
    let warnings = copies.iter().filter_map(|(scenario, copy)| {
        let mut entry = serde_json::Map::new();
        trouble(&mut entry, &session.impact(copy));
        if let Some(problem) = copy.calc_problem() {
            entry.insert("notCalculated".into(), problem.into());
        }
        (!entry.is_empty()).then(|| {
            entry.insert("scenario".into(), scenario.name.as_str().into());
            Value::Object(entry)
        })
    });
    let warnings: Vec<Value> = warnings.collect();
    if !warnings.is_empty() {
        out["warnings"] = warnings.into();
    }
    if !broken.is_empty() {
        let list = broken.iter().map(|s| json!({ "scenario": s.name, "why": s.problems }));
        out["notCompared"] = list.collect();
    }
    Ok(out)
}
