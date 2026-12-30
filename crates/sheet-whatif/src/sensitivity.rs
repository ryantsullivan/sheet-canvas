//! How outputs react to inputs: along one input, over a grid of two, or input by input to see which
//! matters most.

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_live::{Refused, Session, target};
use sheet_model::calc::CellRef;
use sheet_model::{CellValue, Date};
use sheet_trace::explain;

use crate::probe::{Point, table};
use crate::{Desk, is_error, on_scenario, read_args, refuse};

/// The values along one side of a table.
const MOST_VALUES: usize = 15;
/// The inputs tried one by one.
const MOST_DRIVERS: usize = 60;
/// What an input is moved by when a call does not say.
const USUAL: [f64; 5] = [-0.2, -0.1, 0.0, 0.1, 0.2];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    outputs: Option<Vec<String>>,
    across: Option<Axis>,
    down: Option<Axis>,
    drivers: Option<Drivers>,
    scenario: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Axis {
    input: String,
    values: Option<Vec<Value>>,
    by: Option<Vec<f64>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Drivers {
    by: Option<f64>,
    inputs: Option<Vec<String>>,
}

/// An input and the values to give it.
struct Side {
    at: CellRef,
    now: f64,
    values: Vec<f64>,
}

impl Side {
    fn read(desk: &Desk, axis: &Axis) -> Result<Self, Refused> {
        let (at, now) = desk.number(&axis.input)?;
        let values: Vec<f64> = match (&axis.values, &axis.by) {
            (Some(_), Some(_)) => return refuse("Give an input `values` or `by`, not both."),
            (Some(values), None) => {
                let read = |value: &Value| {
                    let date = || value.as_str()?.parse::<Date>().ok().map(Date::serial);
                    value.as_f64().or_else(date).ok_or_else(|| {
                        Refused(format!(
                            "`values` holds {value}. Give numbers, 0.05 and not \"5%\"."
                        ))
                    })
                };
                values.iter().map(read).collect::<Result<_, _>>()?
            }
            (None, by) => {
                if now == 0.0 || desk.model.is_date(at) {
                    return refuse(format!(
                        "A share of what {} holds says nothing. Give its `values`.",
                        axis.input
                    ));
                }
                let by = by.as_deref().unwrap_or(&USUAL);
                // Fifteen digits, so 3.5 less a tenth is 3.15 and not 3.1500000000000004.
                let round = |n: f64| format!("{n:.14e}").parse().unwrap_or(n);
                by.iter().map(|by| round(now * (1.0 + by))).collect()
            }
        };
        if values.is_empty() || values.len() > MOST_VALUES || values.iter().any(|n| !n.is_finite())
        {
            return refuse(format!("Give an input 1 to {MOST_VALUES} values."));
        }
        Ok(Self { at, now, values })
    }

    fn describe(&self, desk: &Desk) -> Value {
        let mut out = desk.cite(self.at);
        out.insert("now".into(), desk.exact(self.at, self.now).into());
        let values = self.values.iter().map(|n| desk.exact(self.at, *n));
        out.insert("values".into(), values.collect());
        out.into()
    }
}

/// Calculates outputs over values of one or two inputs, or ranks inputs by what they move. The
/// workbook stays as it is.
pub fn sensitivity(session: &Session, args: Value) -> Result<Value, Refused> {
    let args: Args = read_args(args)?;
    let copy = on_scenario(session, args.scenario.as_deref())?;
    let on = copy.as_ref().unwrap_or(session);
    let desk = Desk::new(on);
    let outputs = desk.outputs(args.outputs.as_deref())?;
    let mut out = match (&args.across, &args.down, &args.drivers) {
        (Some(across), None, None) => along(&desk, across, &outputs)?,
        (Some(across), Some(down), None) => grid(&desk, across, down, &outputs)?,
        (None, None, Some(drivers)) => rank(&desk, drivers, &outputs)?,
        _ => {
            return refuse(
                "Give `across` to vary one input, `across` and `down` for a grid of two, or `drivers` \
                 alone to rank inputs.",
            );
        }
    };
    out["version"] = session.version().into();
    if let Some(name) = &args.scenario {
        out["scenario"] = name.trim().into();
    }
    Ok(out)
}

fn along(desk: &Desk, axis: &Axis, outputs: &[CellRef]) -> Result<Value, Refused> {
    let side = Side::read(desk, axis)?;
    let points: Vec<Point> = side.values.iter().map(|n| vec![(side.at, *n)]).collect();
    let found = table(desk.session, &[(side.at, side.now)], outputs, &points)?;
    let rows = outputs.iter().enumerate().map(|(n, &at)| {
        let mut row = desk.cite(at);
        row.insert("now".into(), desk.model.shown(at).into());
        row.insert("values".into(), found.iter().map(|v| desk.show(at, &v[n])).collect());
        Value::Object(row)
    });
    let rows: Vec<Value> = rows.collect();
    Ok(json!({ "across": side.describe(desk), "outputs": rows }))
}

fn grid(desk: &Desk, across: &Axis, down: &Axis, outputs: &[CellRef]) -> Result<Value, Refused> {
    let &[output] = outputs else {
        return refuse(format!(
            "A grid of two inputs shows one output, and that is {}. Name one in `outputs`.",
            outputs.len()
        ));
    };
    let (across, down) = (Side::read(desk, across)?, Side::read(desk, down)?);
    if across.at == down.at {
        return refuse("`across` and `down` are the same input. Give two.");
    }
    let row = |y: &f64| -> Vec<Point> {
        across.values.iter().map(|x| vec![(across.at, *x), (down.at, *y)]).collect()
    };
    let points: Vec<Point> = down.values.iter().flat_map(row).collect();
    let inputs = [(across.at, across.now), (down.at, down.now)];
    let found = table(desk.session, &inputs, outputs, &points)?;
    let rows = found.chunks(across.values.len());
    let rows = rows.map(|row| row.iter().map(|v| desk.show(output, &v[0])).collect::<Vec<_>>());
    let mut cited = desk.cite(output);
    cited.insert("now".into(), desk.model.shown(output).into());
    Ok(json!({
        "output": cited,
        "across": across.describe(desk),
        "down": down.describe(desk),
        // A row for each value of `down`.
        "rows": rows.collect::<Vec<_>>(),
    }))
}

fn rank(desk: &Desk, drivers: &Drivers, outputs: &[CellRef]) -> Result<Value, Refused> {
    let &[output] = outputs else {
        return refuse(format!(
            "Inputs are ranked by what they do to one output, and that is {}. Name one in `outputs`.",
            outputs.len()
        ));
    };
    let by = drivers.by.unwrap_or(0.1);
    if !(by > 0.0 && by <= 1.0) {
        return refuse(
            "`by` is the share to move each input by, above 0 and up to 1, such as 0.1.",
        );
    }
    let mut ranking = Ranking::new(desk, output, by)?;
    match &drivers.inputs {
        Some(names) => {
            for name in names {
                ranking.add(desk, desk.number(name)?);
            }
        }
        None => ranking.add_behind(desk)?,
    }
    let Ranking { inputs, notes, .. } = &mut ranking;
    if inputs.is_empty() {
        let mut why = vec![NONE_BEHIND.to_string()];
        if drivers.inputs.is_none() && !notes.is_empty() {
            why.append(notes);
            why.push("Inputs further back can be named in `drivers.inputs`.".into());
        }
        return refuse(why.join(" "));
    }
    if inputs.len() > MOST_DRIVERS {
        return refuse(format!(
            "{} inputs lie behind this output, and {MOST_DRIVERS} are tried at most. Name the ones to \
             rank in `drivers.inputs`.",
            inputs.len()
        ));
    }
    let found = table(desk.session, &ranking.inputs, outputs, &ranking.points())?;
    Ok(ranking.answer(desk, &found))
}

const NONE_BEHIND: &str = "No number that can be moved by a share lies behind this output.";

/// The inputs of one output, each to be moved by the same share.
pub struct Ranking {
    pub output: CellRef,
    by: f64,
    pub inputs: Vec<(CellRef, f64)>,
    skipped: Vec<(CellRef, &'static str)>,
    notes: Vec<String>,
}

impl Ranking {
    fn new(desk: &Desk, output: CellRef, by: f64) -> Result<Self, Refused> {
        let CellValue::Number(_) = desk.model.value(output) else {
            return refuse(format!(
                "{} shows no number, so inputs cannot be ranked by it.",
                desk.model.graph.cell_address(output)
            ));
        };
        Ok(Self { output, by, inputs: Vec::new(), skipped: Vec::new(), notes: Vec::new() })
    }

    /// For the page: all inputs behind the output, or as many as are tried, which it then says. None
    /// can be left to move, and the answer still has those that were skipped.
    pub fn behind(desk: &Desk, output: CellRef, by: f64) -> Result<Self, Refused> {
        let mut ranking = Self::new(desk, output, by)?;
        ranking.add_behind(desk)?;
        let count = ranking.inputs.len();
        if count == 0 {
            ranking.notes.insert(0, NONE_BEHIND.into());
        }
        if count > MOST_DRIVERS {
            ranking.inputs.truncate(MOST_DRIVERS);
            ranking.notes.insert(
                0,
                format!(
                    "{count} inputs lie behind this output, and only the nearest {MOST_DRIVERS} were \
                     tried. One of the others can matter more."
                ),
            );
        }
        Ok(ranking)
    }

    fn add(&mut self, desk: &Desk, (at, now): (CellRef, f64)) {
        if self.inputs.iter().any(|(cell, _)| *cell == at)
            || self.skipped.iter().any(|(cell, _)| *cell == at)
        {
            return;
        }
        match now == 0.0 {
            true => self.skipped.push((at, "It is 0, and a share of 0 is 0.")),
            false if desk.model.is_date(at) => self.skipped.push((at, "It is a date.")),
            false => self.inputs.push((at, now)),
        }
    }

    fn add_behind(&mut self, desk: &Desk) -> Result<(), Refused> {
        let behind = explain(&desk.model, self.output);
        self.notes = behind.notes;
        if behind.more_inputs > 0 {
            self.notes
                .push(format!("{} more ranges of inputs were not tried.", behind.more_inputs));
        }
        for input in &behind.inputs {
            let at = target::resolve(desk.session, &input.cited.address)?;
            for at in desk.place(&at.sheet, at.range)? {
                if let Some(now) = desk.typed(at) {
                    self.add(desk, (at, now));
                }
            }
        }
        Ok(())
    }

    /// Two for each input: a share less, then a share more.
    pub fn points(&self) -> Vec<Point> {
        let by = self.by;
        let ends = |&(at, now): &(CellRef, f64)| {
            [vec![(at, now * (1.0 - by))], vec![(at, now * (1.0 + by))]]
        };
        self.inputs.iter().flat_map(ends).collect()
    }

    /// The inputs by how far they move the output, given what it shows at each point.
    pub fn answer(&self, desk: &Desk, found: &[Vec<CellValue>]) -> Value {
        let (output, by) = (self.output, self.by);
        let own = match desk.session.value_at(output) {
            CellValue::Number(n) => Some(n),
            _ => None,
        };
        let mut rows: Vec<(f64, Value)> = Vec::new();
        let mut unmoved: Vec<Value> = Vec::new();
        for ((at, now), pair) in self.inputs.iter().zip(found.chunks(2)) {
            let (low, high) = (&pair[0][0], &pair[1][0]);
            let mut row = desk.cite(*at);
            // An error is the strongest reaction there is.
            let swing = match (low, high) {
                (CellValue::Number(a), CellValue::Number(b)) => {
                    let base = own.unwrap_or(*a);
                    a.max(*b).max(base) - a.min(*b).min(base)
                }
                _ if is_error(low) || is_error(high) => f64::INFINITY,
                _ => 0.0,
            };
            if swing <= 1e-12 * own.unwrap_or(0.0).abs() {
                unmoved.push(if desk.page { row.into() } else { row["cell"].clone() });
                continue;
            }
            let show = |n: f64| desk.exact(*at, n);
            row.insert("now".into(), show(*now).into());
            for (key, n, value) in [("less", 1.0 - by, low), ("more", 1.0 + by, high)] {
                let mut end = json!({ "input": show(now * n), "output": desk.show(output, value) });
                if desk.page {
                    end["value"] = match value {
                        CellValue::Number(n) => json!(n),
                        _ => Value::Null,
                    };
                }
                row.insert(key.into(), end);
            }
            if swing.is_finite() {
                row.insert("swing".into(), desk.show(output, &CellValue::Number(swing)).into());
            }
            rows.push((swing, row.into()));
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut cited = desk.cite(output);
        cited.insert("now".into(), desk.show(output, &desk.session.value_at(output)).into());
        if desk.page {
            cited.insert("value".into(), json!(own));
        }
        let mut out = json!({
            "output": cited,
            "by": by,
            "drivers": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
        });
        let skipped = self.skipped.iter().map(|&(at, why)| {
            let mut entry = desk.cite(at);
            entry.insert("why".into(), why.into());
            Value::Object(entry)
        });
        for (key, list) in [("unmoved", unmoved), ("skipped", skipped.collect())] {
            if !list.is_empty() {
                out[key] = list.into();
            }
        }
        if !self.notes.is_empty() {
            out["notes"] = json!(self.notes);
        }
        out
    }
}
