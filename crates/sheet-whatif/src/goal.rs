//! Goal seek: what an input has to be for an output to reach a value.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_live::suggest::Impact;
use sheet_live::{Refused, Session};
use sheet_model::calc::CellRef;
use sheet_model::cells::Content;
use sheet_model::{CellValue, Date};

use crate::overview::outputs;
use crate::probe::{Probe, typed};
use crate::seek::{Sought, seek};
use crate::{Desk, on_scenario, read_args, refuse, trouble};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    output: String,
    target: Value,
    input: String,
    between: Option<[Value; 2]>,
    scenario: Option<String>,
}

/// A number, or a date as the number that cells hold.
fn number(value: &Value, what: &str) -> Result<f64, Refused> {
    let date = |text: &str| text.parse::<Date>().ok().map(Date::serial);
    let read = value.as_f64().or_else(|| date(value.as_str()?)).filter(|n| n.is_finite());
    read.ok_or_else(|| {
        Refused(format!("`{what}` has to be a number such as 0.3, or a date such as 2027-01-31."))
    })
}

/// Finds the value of one input at which one output reaches the target. The workbook stays as it is.
pub fn goal_seek(session: &Session, args: Value) -> Result<Value, Refused> {
    let args: Args = read_args(args)?;
    let goal = number(&args.target, "target")?;
    let range = match &args.between {
        Some([low, high]) => {
            let (low, high) = (number(low, "between")?, number(high, "between")?);
            if low >= high {
                return refuse("`between` is the lowest value to try, then a higher one.");
            }
            Some((low, high))
        }
        None => None,
    };
    let copy = on_scenario(session, args.scenario.as_deref())?;
    let on = copy.as_ref().unwrap_or(session);
    let desk = Desk::new(on);
    let input = desk.number(&args.input)?;
    let output = desk.cell(&args.output)?;
    let mut seeking = Seeking::new(&desk, input, output, goal, range)?;
    let Some(sought) = seeking.run(usize::MAX)? else {
        return refuse("The search did not end.");
    };
    let mut out = seeking.answer(&desk, sought)?;
    out["version"] = session.version().into();
    if let Some(name) = &args.scenario {
        out["scenario"] = name.trim().into();
    }
    Ok(out)
}

/// Why a search stops before it has an answer.
enum Stop {
    /// It has calculated as often as it may for now.
    Pause,
    Refused(Refused),
}

/// A search that can pause. It then starts over, and knows what the values tried before gave.
pub struct Seeking {
    input: CellRef,
    start: f64,
    output: CellRef,
    goal: f64,
    range: Option<(f64, f64)>,
    probe: Probe,
    tried: HashMap<u64, CellValue>,
}

impl Seeking {
    pub fn new(
        desk: &Desk,
        (input, start): (CellRef, f64),
        output: CellRef,
        goal: f64,
        range: Option<(f64, f64)>,
    ) -> Result<Self, Refused> {
        if !desk.is_calculated(output) {
            return refuse(format!(
                "{} is not calculated, so no input moves it.",
                desk.model.graph.cell_address(output)
            ));
        }
        let probe = Probe::new(desk.session, &[(input, start)], &[output])?;
        Ok(Self { input, start, output, goal, range, probe, tried: HashMap::new() })
    }

    /// What the output shows with this value in, calculated at most once.
    fn at(&mut self, x: f64) -> Result<CellValue, Refused> {
        if let Some(value) = self.tried.get(&x.to_bits()) {
            return Ok(value.clone());
        }
        let value = self.probe.at(&vec![(self.input, x)])?.remove(0);
        self.tried.insert(x.to_bits(), value.clone());
        Ok(value)
    }

    /// Goes on for this many calculations. None when it has to go on after that.
    pub fn run(&mut self, most: usize) -> Result<Option<Sought>, Refused> {
        let (start, goal, range) = (self.start, self.goal, self.range);
        let most = self.tried.len().saturating_add(most);
        let sought = seek(start, goal, range, |x| {
            if self.tried.len() >= most && !self.tried.contains_key(&x.to_bits()) {
                return Err(Stop::Pause);
            }
            match self.at(x).map_err(Stop::Refused)? {
                CellValue::Number(n) => Ok(Some(n)),
                _ => Ok(None),
            }
        });
        match sought {
            Ok(sought) => Ok(Some(sought)),
            Err(Stop::Pause) => Ok(None),
            Err(Stop::Refused(refused)) => Err(refused),
        }
    }

    /// The answer in words. `desk` is of the workbook that the search began on.
    pub fn answer(&mut self, desk: &Desk, sought: Sought) -> Result<Value, Refused> {
        let (on, input, output, start) = (desk.session, self.input, self.output, self.start);
        let show_in = |x: f64| desk.show(input, &CellValue::Number(x));
        let show_out = |y: f64| desk.show(output, &CellValue::Number(y));
        let mut cited = desk.cite(input);
        cited.insert("now".into(), show_in(start).into());
        let mut aim = desk.cite(output);
        aim.insert("now".into(), desk.show(output, &on.value_at(output)).into());
        let mut out = json!({
            "reached": sought.reached,
            "input": cited,
            "output": aim,
            "target": show_out(self.goal),
        });
        let Some((x, y)) = sought.best else {
            let shows = match self.at(start)? {
                CellValue::Error { error } => format!(" It shows {}.", error.as_str()),
                _ => String::new(),
            };
            out["why"] = format!("The output gave no number at any value tried.{shows}").into();
            return Ok(out);
        };
        if !sought.reached {
            let tried =
                format!("Tried from {} to {}.", show_in(sought.tried.0), show_in(sought.tried.1));
            out["why"] = match (sought.flat, sought.jumps) {
                (true, _) => format!("This input does not move the output. {tried}"),
                (_, true) => "The output jumps past the target at this value of the input.".into(),
                _ => format!("The output does not reach the target. {tried}"),
            }
            .into();
            if sought.flat {
                return Ok(out);
            }
        }
        let is_date = desk.model.is_date(input);
        let one = |x: f64, y: f64| {
            let value = match Date::from_serial(x).filter(|_| is_date) {
                Some(date) => json!(date),
                None => json!(x),
            };
            let mut one = json!({ "value": value, "shows": show_in(x), "output": show_out(y) });
            if desk.page {
                let exact = desk.exact(input, x);
                if one["shows"] != exact {
                    one["exact"] = exact.into();
                }
                let mut new = typed(on, input, x);
                let is_date = desk
                    .model
                    .line(input)
                    .is_some_and(|line| matches!(line.content, Content::Date(_)));
                // A date cell takes nothing else, so a moment between two seconds is rounded.
                if let Some(date) = Date::from_serial(x).filter(|_| is_date) {
                    new.content = Content::Date(date);
                }
                one["typed"] = on.input_texts(&new).1.into();
            }
            one
        };
        let key = if sought.reached { "answer" } else { "closest" };
        // Rounding leaves less than nothing now and then, which would show as "($0)".
        out[key] = one(x, if sought.reached { self.goal } else { y });
        // Nobody buys 412.4 bikes, so the whole numbers on either side come with what they give.
        let whole =
            is_date || start.fract() == 0.0 && start.abs() >= 1.0 && !desk.is_percent(input);
        if whole && x.fract() != 0.0 {
            let mut near = Vec::new();
            for x in [x.floor(), x.ceil()] {
                let inside = self.range.is_none_or(|(a, b)| (a..=b).contains(&x));
                if let (true, CellValue::Number(y)) = (inside, self.at(x)?) {
                    near.push(one(x, y));
                }
            }
            out["nearestWhole"] = near.into();
        }
        // What else happens in the workbook at that value.
        let after = on.with_inputs(&[typed(on, input, x)])?;
        let impact = on.impact(&after);
        if desk.page {
            let (outputs, _) = outputs(desk);
            let moved = outputs.into_iter().filter(|&at| at != output).filter_map(|at| {
                let to = after.value_at(at);
                desk.change(at, &on.value_at(at), &to)?;
                let mut row = desk.cite(at);
                row.insert("from".into(), desk.show(at, &on.value_at(at)).into());
                row.insert("to".into(), desk.show(at, &to).into());
                Some(Value::Object(row))
            });
            out["alsoMoved"] = moved.collect();
            trouble_in(&mut out, &impact);
            return Ok(out);
        }
        let own = desk.cite(output);
        let moved = impact.watched.iter().filter(|m| Some(m.name.as_str()) != own["cell"].as_str());
        let moved: Vec<Value> = moved
            .map(|m| json!({ "output": m.name, "from": m.shown_before, "to": m.shown_after }))
            .collect();
        if !moved.is_empty() {
            out["watchedMoved"] = moved.into();
        }
        trouble_in(&mut out, &impact);
        Ok(out)
    }
}

fn trouble_in(out: &mut Value, impact: &Impact) {
    if let Value::Object(out) = out {
        trouble(out, impact);
    }
}
