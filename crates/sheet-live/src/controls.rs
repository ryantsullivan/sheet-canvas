//! The controls of a dashboard: input cells that a person tries other values in, within limits, with a
//! way back to where they started. A preset is a scenario whose inputs all have a control here.

use serde::Serialize;
use serde_json::{Value, json};
use sheet_model::cells::{CellLine, Content};
use sheet_model::entry::{self, Locale};
use sheet_model::files::{Dashboard, InputValue, Item, Knob, KnobKind, Options};
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellRange, CellValue, Date};

use crate::board::{self, Choice, Write};
use crate::scenario;
use crate::session::{Refused, Session};
use crate::target::{self, Target};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ControlView {
    /// The cell it writes, which names the control as well.
    pub cell: String,
    pub label: String,
    pub control: KnobKind,
    /// As the cell shows it, or `TRUE` or `FALSE`.
    pub value: String,
    /// What a slider or a number field stands at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// How far one press of a key goes, for a number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// How many more there are.
    #[serde(skip_serializing_if = "board::is_zero")]
    pub more: usize,
    /// What Reset puts back, as the cell would show it. None while nobody has tried anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_number: Option<f64>,
    /// Whether it stands at something other than its start.
    pub changed: bool,
    /// Its cell cannot be set.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PresetView {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether every control stands where it puts them.
    pub on: bool,
    /// What it sets, by the cells of the controls. Those that it says nothing of go back to their start.
    pub values: Vec<(String, Value)>,
    /// Why it cannot be used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl ControlView {
    /// Whether it can be set.
    pub fn at_work(&self) -> bool {
        self.problem.is_none()
    }

    /// Whether its options stand side by side, as `Controls.tsx` has it.
    pub(crate) fn is_short(&self) -> bool {
        let letters: usize = self.options.iter().map(|one| one.chars().count()).sum();
        (2..=4).contains(&self.options.len()) && letters <= 24
    }

    /// Something else that it can be set to, to try it.
    pub(crate) fn another(&self) -> Option<Value> {
        match self.control {
            KnobKind::Toggle => Some(json!(self.value != "TRUE")),
            KnobKind::Choice => {
                self.options.iter().find(|one| **one != self.value).map(|one| json!(one))
            }
            KnobKind::Slider | KnobKind::Number => {
                let (now, step) = (self.number?, self.step?);
                Some(json!(match (self.min, self.max) {
                    (_, Some(max)) if now != max => max,
                    (Some(min), _) if now != min => min,
                    (_, Some(max)) => tidy(max - step),
                    _ => tidy(now + step),
                }))
            }
        }
    }
}

/// A control with what it stands at.
pub(crate) struct Held {
    pub view: ControlView,
    /// Its place in the file, also counting those that cannot be read.
    place: usize,
    at: Option<Target>,
    /// What the cell holds.
    now: Content,
    start: Option<Content>,
    /// The step that every value has to keep to.
    strict: Option<f64>,
    options: Vec<Choice>,
}

fn value_of(content: &Content) -> CellValue {
    match content {
        Content::Number(n) => CellValue::Number(*n),
        Content::Bool(b) => CellValue::Bool(*b),
        Content::Text(text) => CellValue::Text(text.to_string()),
        Content::Date(date) => CellValue::Number(date.serial()),
        Content::Error(error) => CellValue::Error { error: *error },
        Content::Blank | Content::Formula(_) => CellValue::Blank,
    }
}

fn number(content: &Content) -> Option<f64> {
    match value_of(content) {
        CellValue::Number(n) => Some(n),
        _ => None,
    }
}

fn is_same(a: &Content, b: &Content) -> bool {
    board::same(&value_of(a), &value_of(b))
}

/// A number as a cell holds it, which for a day is its date. So it also reads as one without a format.
fn as_held(n: f64, dated: bool) -> Content {
    let date = Date::from_serial(n).filter(|_| dated);
    date.map_or(Content::Number(n), Content::Date)
}

/// The one cell that a control writes.
fn cell(session: &Session, text: &str) -> Result<Target, Refused> {
    let at = target::resolve(session, text)?;
    if at.range.start != at.range.end {
        return Err(Refused(format!("A control writes one cell, and `{text}` is several.")));
    }
    let line = session.cells(&at.sheet).get(&at.range.start);
    if matches!(line, Some(CellLine { content: Content::Formula(_), .. })) {
        let place = session.address(&at.sheet, at.range);
        return Err(Refused(format!("{place} holds a formula, so it cannot be set here.")));
    }
    session.input(text)
}

/// The step of a control that has none of its own: about a hundred of them from end to end, and none
/// that its cell would not show.
fn fair_step(format: Option<&NumberFormat>, min: Option<f64>, max: Option<f64>) -> f64 {
    let percent = format.is_some_and(NumberFormat::is_percent);
    let least = format.filter(|format| !format.is_general()).map(|format| {
        let places = format.places() + if percent { 2 } else { 0 };
        10f64.powi(-(places as i32))
    });
    let step = match (min, max) {
        (Some(min), Some(max)) if max > min => {
            let rough = (max - min) / 100.0;
            // Written and read again, since a power of ten can be a little off.
            let ten = 10f64.powi(rough.log10().floor() as i32);
            let of_ten = [1.0, 2.0, 5.0, 10.0].into_iter().find(|n| n * ten >= rough * 0.999);
            of_ten.unwrap_or(10.0) * ten
        }
        _ if percent => 0.01,
        _ => 1.0,
    };
    tidy(step.max(least.unwrap_or(0.0)))
}

/// A number without what binary fractions leave at its end.
fn tidy(n: f64) -> f64 {
    format!("{n:.12e}").parse().unwrap_or(n)
}

/// The controls of a dashboard that can be read.
pub(crate) fn read(session: &Session, file: &Dashboard) -> Vec<Held> {
    let known = file.controls.iter().enumerate();
    known.filter_map(|(at, knob)| Some(Held::read(session, at, knob.known()?))).collect()
}

impl Held {
    fn read(session: &Session, place: usize, knob: &Knob) -> Self {
        let (at, mut problem) = match cell(session, &knob.cell) {
            Ok(at) => (Some(at), None),
            Err(why) => (None, Some(why.0)),
        };
        let line = at.as_ref().and_then(|at| session.cells(&at.sheet).get(&at.range.start));
        let now = line.map_or(Content::Blank, |line| line.content.clone());
        let show = |content: &Content| session.show(line, &value_of(content)).text;
        let is_number = matches!(knob.control, KnobKind::Slider | KnobKind::Number);
        let mut wrong = |why: String| _ = problem.get_or_insert(why);

        let mut options = Vec::new();
        if knob.control == KnobKind::Choice {
            options = match &knob.options {
                Some(Options::Cells(cells)) => board::listed(session, cells, |_| true)
                    .unwrap_or_else(|why| {
                        wrong(why.0);
                        Vec::new()
                    }),
                Some(Options::Values(values)) => {
                    let choice = |value: &InputValue| {
                        let content = scenario::content(value);
                        Choice {
                            text: show(&content),
                            value: value_of(&content),
                            dated: matches!(content, Content::Date(_)),
                        }
                    };
                    let mut all: Vec<Choice> = values.iter().map(choice).collect();
                    board::apart(&mut all);
                    all
                }
                None => Vec::new(),
            };
            if options.is_empty() {
                wrong("There is nothing to choose from.".into());
            }
        }
        let is_now = |one: &&Choice| board::same(&one.value, &value_of(&now));
        // The cells of the options can have another format than its own.
        let chosen = options.iter().find(is_now).map(|one| one.text.clone());
        match (&now, knob.control) {
            (Content::Blank, _) => wrong("Its cell is empty.".into()),
            (now, KnobKind::Slider | KnobKind::Number) if number(now).is_none() => {
                wrong("Its cell does not hold a number.".into());
            }
            (now, KnobKind::Choice) if chosen.is_none() => {
                wrong(format!("`{}` is not one of the options.", show(now)));
            }
            (now, KnobKind::Toggle) if !matches!(now, Content::Bool(_)) => {
                wrong("Its cell holds neither TRUE nor FALSE.".into());
            }
            _ => {}
        }

        let label = knob.label.as_ref().map(|words| board::said(session, words).text);
        let address = at.as_ref().map(|at| session.address(&at.sheet, at.range));
        let address = address.unwrap_or_else(|| knob.cell.clone());
        let start = knob.start.as_ref().map(scenario::content);
        let strict = knob.step.filter(|step| *step > 0.0 && step.is_finite());
        let format = session.shown_in(line);
        let step = || strict.unwrap_or_else(|| fair_step(format, knob.min, knob.max));
        let value = match knob.control {
            KnobKind::Toggle => if now == Content::Bool(true) { "TRUE" } else { "FALSE" }.into(),
            _ => chosen.unwrap_or_else(|| show(&now)),
        };
        let mut listed = options.iter().map(|one| one.text.clone()).collect();
        let more = board::cut(&mut listed, &value);
        // A cell that cannot be set has nowhere to go back from.
        let is_changed = |start: &Content| at.is_some() && !is_same(start, &now);
        let mut held = Self {
            view: ControlView {
                label: label.filter(|text| !text.is_empty()).unwrap_or_else(|| address.clone()),
                cell: address,
                control: knob.control,
                value,
                number: number(&now).filter(|_| is_number),
                min: knob.min.filter(|_| is_number),
                max: knob.max.filter(|_| is_number),
                step: is_number.then(step),
                options: listed,
                more,
                changed: start.as_ref().is_some_and(is_changed),
                start: start.as_ref().map(show),
                start_number: start.as_ref().and_then(number).filter(|_| is_number),
                fixed: at.is_none(),
                problem: None,
            },
            place,
            at,
            now,
            start,
            strict,
            options,
        };
        if problem.is_none()
            && let Some(n) = held.view.number
        {
            // Someone typed it into the cell, which takes anything.
            problem = held.fits(session, n, false).err().map(|why| why.0);
        }
        held.view.problem = problem;
        held
    }

    pub fn is_named(&self, lower: &str) -> bool {
        self.view.label.to_lowercase() == lower || self.view.cell.to_lowercase() == lower
    }

    /// A number as the cell would show it.
    fn show(&self, session: &Session, n: f64) -> String {
        let line = self.at.as_ref().and_then(|at| session.cells(&at.sheet).get(&at.range.start));
        session.show(line, &CellValue::Number(n)).text
    }

    /// Whether a number is within the limits and, for one that is new, a whole number of steps along.
    fn fits(&self, session: &Session, n: f64, steps: bool) -> Result<(), Refused> {
        let ControlView { label, min, max, .. } = &self.view;
        let show = |n: f64| self.show(session, n);
        if !n.is_finite() {
            return Err(Refused(format!("{label} takes a number.")));
        }
        let (low, high) = (min.is_some_and(|min| n < min), max.is_some_and(|max| n > max));
        if low || high {
            return Err(Refused(match (min, max) {
                (Some(min), Some(max)) => {
                    format!("{label} goes from {} to {}.", show(*min), show(*max))
                }
                (Some(min), None) => format!("{label} is {} or more.", show(*min)),
                (_, max) => format!("{label} is {} or less.", show(max.unwrap_or_default())),
            }));
        }
        let Some(step) = self.strict.filter(|_| steps && Some(n) != *max) else { return Ok(()) };
        let from = min.unwrap_or(0.0);
        let along = (n - from) / step;
        if (along - along.round()).abs() <= 1e-6 * along.abs().max(1.0) {
            return Ok(());
        }
        let near = |along: f64| show(tidy(from + along * step));
        Err(Refused(format!(
            "{label} goes in steps of {}: {} or {}.",
            show(step),
            near(along.floor()),
            max.map_or_else(
                || near(along.ceil()),
                |max| { show(tidy(from + along.ceil() * step).min(max)) }
            ),
        )))
    }

    /// What the cell is to hold for a value that someone gives.
    fn content(
        &self,
        session: &Session,
        value: &Value,
        locale: Locale,
    ) -> Result<Content, Refused> {
        let label = &self.view.label;
        // A date comes from a scenario, which has it as its file does.
        let date = value.get("date").and_then(Value::as_str).and_then(|text| text.parse().ok());
        match self.view.control {
            KnobKind::Toggle => match value {
                Value::Bool(on) => Ok(Content::Bool(*on)),
                _ => {
                    Err(Refused(format!("`{label}` is on or off, so its value is true or false.")))
                }
            },
            KnobKind::Slider | KnobKind::Number => {
                let n = match value {
                    Value::Number(n) => n.as_f64(),
                    // As it is typed into the cell: 8% is 0.08.
                    Value::String(text) => {
                        let line = self.at.as_ref();
                        let line =
                            line.and_then(|at| session.cells(&at.sheet).get(&at.range.start));
                        number(&entry::read(text.trim(), session.shown_in(line), locale).content)
                    }
                    _ => date.map(Date::serial),
                };
                let n = n.ok_or_else(|| Refused(format!("{label} takes a number.")))?;
                self.fits(session, n, true)?;
                Ok(as_held(n, date.is_some() || matches!(self.now, Content::Date(_))))
            }
            KnobKind::Choice => {
                let given = match value {
                    Value::String(text) => CellValue::Text(text.clone()),
                    Value::Number(n) => CellValue::Number(n.as_f64().unwrap_or_default()),
                    Value::Bool(b) => CellValue::Bool(*b),
                    _ => match date {
                        Some(date) => CellValue::Number(Date::serial(date)),
                        None => {
                            return Err(Refused(format!("`{label}` takes one of its options.")));
                        }
                    },
                };
                let shown = value.as_str().map(|text| text.trim().to_lowercase());
                let is_it = |one: &&Choice| board::same(&one.value, &given);
                let reads = |one: &&Choice| Some(one.text.trim().to_lowercase()) == shown;
                let mut all = self.options.iter();
                let exact = all.clone().find(|one| Some(one.text.as_str()) == value.as_str());
                let one = exact.or_else(|| all.clone().find(is_it)).or_else(|| all.find(reads));
                let Some(one) = one else {
                    let list: Vec<&str> =
                        self.options.iter().take(20).map(|one| one.text.as_str()).collect();
                    let more = if self.options.len() > 20 { ", and more" } else { "" };
                    return Err(Refused(format!(
                        "`{}` is not one of the options of `{label}`: {}{more}.",
                        value.as_str().map_or_else(|| value.to_string(), str::to_string),
                        list.join(", "),
                    )));
                };
                Ok(match one.value {
                    CellValue::Number(n) => as_held(n, one.dated),
                    _ => board::typed(&one.value, &one.text),
                })
            }
        }
    }
}

/// What a control writes for a value: a number, also as text the way it is typed, one of the options, or
/// true or false. Null puts it back to its start, and `{"keep": true}` makes what it stands at its start.
pub(crate) fn set(
    session: &Session,
    id: &str,
    knob: &Held,
    value: &Value,
    locale: Locale,
) -> Result<Vec<Write>, Refused> {
    let Some(at) = &knob.at else {
        return Err(Refused(knob.view.problem.clone().unwrap_or_default()));
    };
    let start = |from: &Content| {
        let value = scenario::file_value(from)?;
        Some(Write::Start { path: format!("dashboards/{id}.json"), control: knob.place, value })
    };
    if value.get("keep") == Some(&json!(true)) {
        // Reset would put back what the control does not take.
        if let Some(problem) = &knob.view.problem {
            return Err(Refused(problem.clone()));
        }
        return Ok(start(&knob.now).into_iter().collect());
    }
    let new = match value {
        // Without a start nobody has tried anything, so it is there.
        Value::Null => match &knob.start {
            Some(start) => start.clone(),
            None => return Ok(Vec::new()),
        },
        value => knob.content(session, value, locale)?,
    };
    let mut out = Vec::new();
    if knob.start.is_none() && knob.view.at_work() && !is_same(&new, &knob.now) {
        out.extend(start(&knob.now));
    }
    out.push(Write::Cell(at.clone(), new));
    Ok(out)
}

/// The scenarios that these controls can show: every input of theirs has one.
pub(crate) fn presets(session: &Session, knobs: &[Held]) -> Vec<PresetView> {
    if knobs.is_empty() {
        return Vec::new();
    }
    let all = session.scenarios().into_iter();
    let all = all.filter(|one| one.problems.is_empty() && !one.inputs.is_empty());
    all.filter_map(|one| {
        let place = |knob: &Held, input: &scenario::Input| {
            knob.at.as_ref().is_some_and(|at| {
                at.sheet == input.sheet && at.range == CellRange::cell(input.cell)
            })
        };
        if !one.inputs.iter().all(|input| knobs.iter().any(|knob| place(knob, input))) {
            return None;
        }
        let (mut on, mut values, mut problem) = (true, Vec::new(), None);
        for knob in knobs.iter().filter(|knob| knob.at.is_some()) {
            let given = one.inputs.iter().find(|input| place(knob, input));
            let Some(content) = given.map(|input| &input.content).or(knob.start.as_ref()) else {
                continue;
            };
            on &= is_same(content, &knob.now);
            let value = match given {
                Some(_) => scenario::file_value(content).unwrap_or_default(),
                None => Value::Null,
            };
            if given.is_some()
                && let Err(why) = knob.content(session, &value, board::IN_FULL)
            {
                problem.get_or_insert(why.0);
            }
            values.push((knob.view.cell.clone(), value));
        }
        Some(PresetView { id: one.id, name: one.name, note: one.note, on, values, problem })
    })
    .collect()
}

/// The controls in a file that write a cell of their own, with what that cell is to hold while it is
/// empty.
pub(crate) fn starts(file: &Dashboard) -> impl Iterator<Item = (&str, Content)> {
    let known = file.controls.iter().filter_map(Item::known);
    known.filter_map(|knob| {
        let start = knob.start.as_ref().map(scenario::content);
        let start = start.or((knob.control == KnobKind::Toggle).then_some(Content::Bool(false)));
        Some((knob.cell.as_str(), start?))
    })
}

/// The files of the scenarios that a dashboard shows as presets, with only what it shows of them.
pub(crate) fn preset_files(session: &Session, id: &str) -> Vec<(String, Value)> {
    let Ok(file) = board::file(session, id) else { return Vec::new() };
    let shown = presets(session, &read(session, &file));
    let all = session.scenarios().into_iter().enumerate();
    let all = all.filter(|(_, one)| shown.iter().any(|preset| preset.id == one.id));
    all.map(|(order, one)| {
        let inputs = one.inputs.iter().filter_map(|input| {
            let at = session.address(&input.sheet, CellRange::cell(input.cell));
            Some(json!({ "ref": at, "value": scenario::file_value(&input.content)? }))
        });
        let inputs: Vec<Value> = inputs.collect();
        let mut file =
            json!({ "version": 1, "name": one.name, "order": order, "overrides": inputs });
        // It is on the dashboard as well, under the pointer.
        if let Some(note) = one.note {
            file["note"] = note.into();
        }
        (format!("scenarios/{}.json", one.id), file)
    })
    .collect()
}
