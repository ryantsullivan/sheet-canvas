//! What cells accept: the data validation of a sheet, the check that a person's typing goes through,
//! and the lists they can choose from.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map as Json, Value, json};
use sheet_model::address::{MAX_COLS, MAX_ROWS};
use sheet_model::calc::{CellEdit, CellInput, CellRef};
use sheet_model::cells::Content;
use sheet_model::entry::{self, Locale};
use sheet_model::files::{Comparison, Op, Operand, Validation, ValidationRule};
use sheet_model::numfmt::NumberFormat;
use sheet_model::style::Hue;
use sheet_model::{CellPos, CellRange, CellValue, Date, formula};
use sheet_trace::parse::Kind;

use crate::marks::{Mark, alike, holds, shared};
use crate::session::{Draft, Refused, Session};
use crate::wire::plain_value;
use crate::{Files, target};

/// Excel's limit on a formula, a message, and the choices of a list joined with commas.
const LONGEST: usize = 255;
/// More choices than this help nobody. What is typed is checked against all of them.
const MOST_CHOICES: usize = 1000;

/// One entry of a list to choose from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    /// As the list shows it.
    pub text: String,
    /// As a person would type it.
    pub input: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Hue>,
}

/// A validation as the page sets it: its cells apart, and the rest as in the file.
#[derive(Clone, Debug, Deserialize)]
#[serde(transparent)]
pub struct NewLimit(pub(crate) Json<String, Value>);

/// The validation of a sheet that this version can read, each with its place in the list.
pub fn listed(files: &Files, sheet: &str) -> Vec<(usize, Validation)> {
    let settings = files.parts.get(&format!("sheets/{sheet}.json"));
    let list = settings.and_then(|s| s.get("validation")).and_then(Value::as_array);
    let list = list.into_iter().flatten().enumerate();
    list.filter_map(|(at, one)| Some((at, serde_json::from_value(one.clone()).ok()?))).collect()
}

fn on(session: &Session, sheet: &str, pos: CellPos) -> Option<Validation> {
    let mut all = listed(session.files(), sheet).into_iter().map(|(_, one)| one);
    all.find(|one| one.range.contains(pos))
}

/// Whether a cell is a checkbox.
pub(crate) fn has_box(session: &Session, sheet: &str, pos: CellPos) -> bool {
    on(session, sheet, pos).is_some_and(|one| matches!(one.rule, ValidationRule::Checkbox {}))
}

fn format_at<'a>(session: &'a Session, sheet: &str, pos: CellPos) -> Option<&'a NumberFormat> {
    session.format(session.cells(sheet).get(&pos)?.format.as_ref()?)
}

/// How far a cell is from the first of a range, which formulas are written for.
fn steps(from: CellPos, to: CellPos) -> (i64, i64) {
    (i64::from(to.row) - i64::from(from.row), i64::from(to.col) - i64::from(from.col))
}

/// A formula, or a source without its `=`, as it reads for another cell.
fn shifted(text: &str, (down, right): (i64, i64)) -> String {
    match text.strip_prefix('=') {
        Some(_) => formula::shift(text, down, right),
        None => formula::shift(&format!("={text}"), down, right).split_off(1),
    }
}

/// The cells of a list that hold something, and their values.
fn source_cells(
    session: &Session,
    sheet: &str,
    source: &str,
) -> Result<Vec<(String, CellPos, CellValue)>, Refused> {
    let at = target::resolve_on(session, sheet, source)?;
    let cells = session.held(&at.sheet, at.range).into_keys();
    let cells = cells.map(|pos| (at.sheet.clone(), pos, session.value(&at.sheet, pos)));
    Ok(cells.filter(|(.., value)| *value != CellValue::Blank).collect())
}

/// What can be chosen in a cell, in the order of the list. Nothing for a cell without one.
pub fn choices(session: &Session, sheet: &str, pos: CellPos) -> Vec<Choice> {
    let Some(limit) = on(session, sheet, pos) else { return Vec::new() };
    let ValidationRule::List { values, source, colors } = &limit.rule else { return Vec::new() };
    let format = format_at(session, sheet, pos);
    let mut out: Vec<Choice> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |choice: Choice| {
        if out.len() < MOST_CHOICES && seen.insert(choice.input.clone()) {
            out.push(choice);
        }
    };
    if let Some(source) = source {
        let source = shifted(source, steps(limit.range.start, pos));
        for (on, cell, value) in source_cells(session, sheet, &source).unwrap_or_default() {
            let text = session.shown(&on, cell).text;
            let line = session.cells(&on).get(&cell);
            let dated = line.and_then(|line| session.format(line.format.as_ref()?));
            let color = color_of(colors, &value, &text);
            let content = match (value, line.map(|line| &line.content)) {
                (CellValue::Error { .. } | CellValue::Blank, _) => continue,
                (_, Some(typed @ Content::Date(_))) => typed.clone(),
                (CellValue::Number(n), _) => {
                    let day = dated.filter(|format| format.is_date());
                    let day =
                        day.and_then(|_| Date::from_serial(n)).filter(|day| day.serial() == n);
                    day.map_or(Content::Number(n), Content::Date)
                }
                (CellValue::Text(text), _) => Content::Text(text.into()),
                (CellValue::Bool(yes), _) => Content::Bool(yes),
            };
            // As it is typed in this cell, whose format may take 10 for 10%.
            let input = entry::show(&content, format);
            add(Choice { color, text, input });
        }
    }
    for value in values.iter().flatten() {
        let text = operand(value);
        // As the file has it, which is what is typed: 10 and "10" are one choice.
        let color = color_of(colors, &CellValue::Text(text.clone()), &text);
        add(Choice { color, input: text.clone(), text });
    }
    out
}

/// The color of a choice. A number or a day is the same however it shows, and capitals do not count.
fn color_of(colors: &BTreeMap<String, Hue>, value: &CellValue, shown: &str) -> Option<Hue> {
    let same = |key: &str| match value {
        CellValue::Text(text) => key.to_lowercase() == text.to_lowercase(),
        CellValue::Number(n) => {
            key.parse::<Date>().map(|day| day.serial()).ok().or_else(|| key.trim().parse().ok())
                == Some(*n)
        }
        _ => false,
    };
    let exact = colors.get(shown).copied();
    exact.or_else(|| {
        let mut all = colors.iter();
        let is_it = |key: &str| same(key) || key.to_lowercase() == shown.to_lowercase();
        all.find(|(key, _)| is_it(key)).map(|(_, hue)| *hue)
    })
}

/// What a checkbox or a colored choice does to the cells of a range that have one.
pub(crate) fn mark(
    session: &Session,
    sheet: &str,
    range: CellRange,
    out: &mut BTreeMap<CellPos, Mark>,
) {
    // The first that covers a cell counts, as when somebody types in it.
    let mut before: Vec<CellRange> = Vec::new();
    for (_, one) in listed(session.files(), sheet) {
        let own = shared(range, one.range);
        let is_plain = matches!(&one.rule, ValidationRule::List { colors, .. } if colors.is_empty())
            || !matches!(one.rule, ValidationRule::List { .. } | ValidationRule::Checkbox {});
        for part in own.filter(|_| !is_plain).into_iter().flat_map(|own| without(own, &before)) {
            match &one.rule {
                // A box shows in an empty cell too.
                ValidationRule::Checkbox {} => {
                    for pos in part.cells() {
                        let on = match session.value(sheet, pos) {
                            CellValue::Bool(on) => on,
                            CellValue::Blank => false,
                            _ => continue,
                        };
                        out.entry(pos).or_default().check = Some(on);
                    }
                }
                ValidationRule::List { colors, .. } => {
                    for pos in session.held(sheet, part).into_keys() {
                        let value = session.value(sheet, pos);
                        if matches!(value, CellValue::Blank | CellValue::Error { .. }) {
                            continue;
                        }
                        let shown = match &value {
                            CellValue::Text(text) => text.clone(),
                            _ => session.shown(sheet, pos).text,
                        };
                        let hue = color_of(colors, &value, &shown);
                        if let Some(hue) = hue {
                            out.entry(pos).or_default().pill = Some(hue);
                        }
                    }
                }
                _ => {}
            }
        }
        before.push(one.range);
    }
}

/// A value of a rule, as a person reads it.
fn operand(value: &Operand) -> String {
    match value {
        Operand::Number(n) => entry::show(&Content::Number(*n), None),
        Operand::Text(text) => text.strip_prefix('=').unwrap_or(text).to_string(),
    }
}

/// Why a cell does not take what was typed in it, in words for the person. Nothing when it does, and
/// also when that cannot be told because the workbook cannot be calculated.
pub fn refusal(
    session: &Session,
    sheet: &str,
    pos: CellPos,
    typed: &str,
    locale: Locale,
) -> Option<String> {
    let limit = on(session, sheet, pos)?;
    let format = format_at(session, sheet, pos);
    let content = entry::read(typed, format, locale).content;
    let taken = match content {
        Content::Blank => limit.allow_blank != Some(false),
        // What the list offers is always right, however the cell reads it.
        _ if choices(session, sheet, pos).iter().any(|choice| choice.input == typed.trim()) => true,
        content => takes(session, sheet, pos, &limit, &content, locale)?,
    };
    (!taken).then(|| match &limit.message {
        Some(message) => message.clone(),
        None => format!("{pos} takes {}.", words(&limit, pos)),
    })
}

/// Whether a cell takes what it is given. Nothing when that cannot be worked out.
fn takes(
    session: &Session,
    sheet: &str,
    pos: CellPos,
    limit: &Validation,
    content: &Content,
    locale: Locale,
) -> Option<bool> {
    let format = format_at(session, sheet, pos);
    let by = steps(limit.range.start, pos);
    let formulas: Vec<String> = match &limit.rule {
        ValidationRule::List { .. } | ValidationRule::Checkbox {} => Vec::new(),
        ValidationRule::Formula { formula } => vec![shifted(formula, by)],
        ValidationRule::Integer(when)
        | ValidationRule::Decimal(when)
        | ValidationRule::Date(when)
        | ValidationRule::TextLength(when) => {
            let both = [Some(&when.value), when.to.as_ref()].into_iter().flatten();
            let texts = both.filter_map(|one| match one {
                Operand::Text(text) if text.starts_with('=') => Some(shifted(text, by)),
                _ => None,
            });
            texts.collect()
        }
    };
    let (value, mut worked) = work_out(session, sheet, pos, content, &formulas)?;
    if matches!(value, CellValue::Error { .. }) {
        return Some(false);
    }
    let mut compared = |when: &Comparison, value: &CellValue| {
        let mut read = |one: &Operand| match one {
            Operand::Number(n) => CellValue::Number(*n),
            Operand::Text(text) if text.starts_with('=') => worked.remove(0),
            Operand::Text(text) => match (text.parse::<Date>(), text.trim().parse::<f64>()) {
                (Ok(date), _) => CellValue::Number(date.serial()),
                (_, Ok(n)) => CellValue::Number(n),
                _ => CellValue::Text(text.clone()),
            },
        };
        let first = read(&when.value);
        let to = when.to.as_ref().map_or(CellValue::Blank, read);
        holds(when, value, &first, &to)
    };
    let number = match value {
        CellValue::Number(n) => Some(n),
        // What a formula makes of an empty cell.
        CellValue::Blank => Some(0.0),
        _ => None,
    };
    Some(match &limit.rule {
        ValidationRule::Checkbox {} => matches!(value, CellValue::Bool(_) | CellValue::Blank),
        ValidationRule::List { values, source, .. } => {
            // Each as if it was typed in the cell.
            let same = |other: &Operand| {
                let other = plain_value(&entry::read(&operand(other), format, locale).content);
                other.is_some_and(|other| match (&other, &value) {
                    (CellValue::Text(other), CellValue::Text(text)) => other == text,
                    _ => alike(&other, &value),
                })
            };
            values.iter().flatten().any(same)
                || match source {
                    // A list that is not there any more keeps nobody from typing.
                    Some(source) => source_cells(session, sheet, &shifted(source, by))
                        .ok()?
                        .iter()
                        .any(|(.., other)| alike(other, &value)),
                    None => false,
                }
        }
        ValidationRule::Integer(when) => {
            number.is_some_and(|n| n.fract() == 0.0 && compared(when, &CellValue::Number(n)))
        }
        ValidationRule::Decimal(when) | ValidationRule::Date(when) => {
            number.is_some_and(|n| compared(when, &CellValue::Number(n)))
        }
        ValidationRule::TextLength(when) => {
            let text = match &value {
                CellValue::Text(text) => text.clone(),
                CellValue::Number(n) => entry::show(&Content::Number(*n), None),
                CellValue::Bool(yes) => entry::show(&Content::Bool(*yes), None),
                CellValue::Blank | CellValue::Error { .. } => String::new(),
            };
            compared(when, &CellValue::Number(text.encode_utf16().count() as f64))
        }
        ValidationRule::Formula { .. } => match worked.remove(0) {
            CellValue::Bool(yes) => yes,
            CellValue::Number(n) => n != 0.0,
            _ => false,
        },
    })
}

/// A formula with the row and column that it is worked out for in the place of `ROW()` and `COLUMN()`.
fn placed(formula: &str, pos: CellPos) -> String {
    let mut calls = Vec::new();
    if let Ok(expr) = sheet_trace::parse(formula) {
        expr.each(&mut |part| {
            let Kind::Call { name, .. } = &part.kind else { return };
            match name.as_str() {
                "ROW" if part.children().is_empty() => calls.push((part.span.clone(), pos.row)),
                "COLUMN" if part.children().is_empty() => calls.push((part.span.clone(), pos.col)),
                _ => {}
            }
        });
    }
    calls.sort_by_key(|(span, _)| std::cmp::Reverse(span.start));
    let mut formula = formula.to_string();
    for (span, at) in calls {
        formula.replace_range(span.start..span.end, &at.to_string());
    }
    formula
}

/// What a cell would show with other content, and what formulas would come to then. The workbook stays
/// as it is.
fn work_out(
    session: &Session,
    sheet: &str,
    pos: CellPos,
    content: &Content,
    formulas: &[String],
) -> Option<(CellValue, Vec<CellValue>)> {
    if let Some(value) = plain_value(content).filter(|_| formulas.is_empty()) {
        return Some((value, Vec::new()));
    }
    let mut calc = session.calculation().ok()?;
    let sheet = session.index(sheet)?;
    let at = CellRef { sheet, cell: pos };
    // The sheet's last cells, which nobody uses, hold the formulas for this moment.
    let aside = |i: usize| CellRef { sheet, cell: CellPos::new(MAX_ROWS, MAX_COLS - i as u32) };
    let mut edits = vec![CellEdit { at, input: content.input() }];
    edits.extend(formulas.iter().enumerate().map(|(i, formula)| CellEdit {
        at: aside(i),
        input: CellInput::formula(placed(formula, pos)),
    }));
    calc.set_cells(&edits).ok()?;
    calc.recalculate().ok()?;
    let worked = (0..formulas.len()).map(|i| calc.value(aside(i)).ok()).collect::<Option<_>>()?;
    Some((calc.value(at).ok()?, worked))
}

/// What a validation lets in, in words that go on from "takes". Its formulas read as they do for a cell.
pub fn words(limit: &Validation, pos: CellPos) -> String {
    let by = steps(limit.range.start, pos);
    let shown = |one: &Operand| match one {
        Operand::Text(text) if text.starts_with('=') => shifted(text, by).split_off(1),
        one => operand(one),
    };
    let compared = |when: &Comparison, words: [&str; 8]| {
        let first = shown(&when.value);
        let to = when.to.as_ref().map(shown).unwrap_or_default();
        let place = match when.op {
            Op::Between => return format!("{} {first} and {to}", words[0]),
            Op::NotBetween => return format!("{} {first} and {to}", words[1]),
            Op::Equal => 2,
            Op::NotEqual => 3,
            Op::Greater => 4,
            Op::Less => 5,
            Op::GreaterOrEqual => 6,
            Op::LessOrEqual => 7,
        };
        format!("{} {first}", words[place]).trim_start().to_string()
    };
    const NUMBERS: [&str; 8] = [
        "between",
        "not between",
        "equal to",
        "other than",
        "greater than",
        "less than",
        "of at least",
        "of at most",
    ];
    const DATES: [&str; 8] =
        ["between", "not between", "that is", "other than", "after", "before", "from", "up to"];
    const LENGTHS: [&str; 8] = [
        "between",
        "not between",
        "",
        "other than",
        "more than",
        "fewer than",
        "at least",
        "at most",
    ];
    match &limit.rule {
        ValidationRule::List { source: Some(source), .. } => {
            let source = shifted(source, by);
            let (sheet, cells) = source.split_at(source.rfind('!').map_or(0, |at| at + 1));
            format!("a value from {sheet}{}", cells.replace('$', ""))
        }
        ValidationRule::List { values, .. } => {
            const SHOWN: usize = 8;
            let values = values.as_deref().unwrap_or_default();
            let mut names: Vec<String> = values.iter().take(SHOWN).map(operand).collect();
            if values.len() > SHOWN {
                names.push(format!("{} more", values.len() - SHOWN));
            }
            match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => {
                    let joint = if values.len() > SHOWN { "and" } else { "or" };
                    format!("{} {joint} {last}", rest.join(", "))
                }
                _ => names.concat(),
            }
        }
        ValidationRule::Checkbox {} => "TRUE or FALSE, as a checkbox".to_string(),
        ValidationRule::Integer(when) => format!("a whole number {}", compared(when, NUMBERS)),
        ValidationRule::Decimal(when) => format!("a number {}", compared(when, NUMBERS)),
        ValidationRule::Date(when) => format!("a date {}", compared(when, DATES)),
        ValidationRule::TextLength(when) => {
            format!("text with {} characters", compared(when, LENGTHS))
        }
        ValidationRule::Formula { formula } => {
            format!("only what makes {} true", shifted(formula, by).trim_start_matches('='))
        }
    }
}

/// The parts of a range that others do not cover.
pub(crate) fn without(range: CellRange, others: &[CellRange]) -> Vec<CellRange> {
    let mut left = vec![range];
    for other in others {
        left = left.into_iter().flat_map(|one| cut(one, other)).collect();
    }
    left
}

/// What is left of a range around another: above and below at its full width, and beside.
fn cut(one: CellRange, other: &CellRange) -> Vec<CellRange> {
    if !one.overlaps(other) {
        return vec![one];
    }
    let (a, b) = (one.start, one.end);
    let (top, bottom) = (a.row.max(other.start.row), b.row.min(other.end.row));
    let piece = |from: (u32, u32), to: (u32, u32)| {
        CellRange::new(CellPos::new(from.0, from.1), CellPos::new(to.0, to.1))
    };
    let mut out = Vec::new();
    if a.row < top {
        out.push(piece((a.row, a.col), (top - 1, b.col)));
    }
    if a.col < other.start.col {
        out.push(piece((top, a.col), (bottom, other.start.col - 1)));
    }
    if other.end.col < b.col {
        out.push(piece((top, other.end.col + 1), (bottom, b.col)));
    }
    if bottom < b.row {
        out.push(piece((bottom + 1, a.col), (b.row, b.col)));
    }
    out
}

/// A validation or a conditional format as it reads for part of its cells, or for others.
pub(crate) fn moved(limit: &Json<String, Value>, first: CellPos, to: CellRange) -> Value {
    let mut limit = limit.clone();
    let by = steps(first, to.start);
    for key in ["formula", "value", "to", "source"] {
        let Some(text) = limit.get(key).and_then(Value::as_str) else { continue };
        if key == "source" || text.starts_with('=') {
            let text = shifted(text, by);
            limit.insert(key.into(), text.into());
        }
    }
    limit.insert("range".into(), to.to_string().into());
    limit.into()
}

/// Gives cells a validation, in place of whatever they had, or takes theirs away. `at` is the one in the
/// list that this one was, whose other cells are free then. Formulas are written for the first cell.
pub fn set(
    draft: &mut Draft,
    sheet: &str,
    at: Option<usize>,
    ranges: &[CellRange],
    limit: Option<NewLimit>,
    locale: Locale,
) -> Result<(), Refused> {
    let whole = |list: Option<&Value>| match list {
        None => Ok(Vec::new()),
        Some(Value::Array(list)) => Ok(list.clone()),
        Some(_) => Err(Refused("`validation` in the sheet's settings is not a list.".to_string())),
    };
    let path = format!("sheets/{sheet}.json");
    let old = whole(draft.part(&path).get("validation"))?;
    let new = match limit {
        Some(limit) => {
            let first = ranges.first().ok_or_else(|| Refused("Choose the cells first.".into()))?;
            let was = at.and_then(|at| old.get(at)).and_then(Value::as_object);
            Some(read(draft.session(), sheet, limit.0, first, was, locale)?)
        }
        None => None,
    };
    let mut added: Vec<Value> = Vec::new();
    if let (Some(new), Some(first)) = (&new, ranges.first()) {
        for (i, range) in ranges.iter().enumerate() {
            let pieces = without(*range, &ranges[..i]);
            added.extend(pieces.into_iter().map(|piece| moved(new, first.start, piece)));
        }
    }
    let mut list: Vec<Value> = Vec::new();
    for (i, one) in old.into_iter().enumerate() {
        if at == Some(i) {
            list.append(&mut added);
            continue;
        }
        let range = one.get("range").and_then(Value::as_str).and_then(|text| text.parse().ok());
        match (range, &one) {
            (Some(range), Value::Object(limit))
                if ranges.iter().any(|other| other.overlaps(&range)) =>
            {
                let left = without(range, ranges);
                list.extend(left.into_iter().map(|piece| moved(limit, range.start, piece)));
            }
            _ => list.push(one),
        }
    }
    list.append(&mut added);
    let settings = draft.part(&path);
    if list.is_empty() {
        settings.shift_remove("validation");
    } else {
        settings.insert("validation".into(), list.into());
    }
    Ok(())
}

/// A validation as the file has it, from what a person chose.
fn read(
    session: &Session,
    sheet: &str,
    mut new: Json<String, Value>,
    range: &CellRange,
    was: Option<&Json<String, Value>>,
    locale: Locale,
) -> Result<Json<String, Value>, Refused> {
    let refuse = |why: &str| Err(Refused(why.to_string()));
    let long = |text: &str| text.encode_utf16().count() > LONGEST;
    let kind = new.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    for key in ["formula", "value", "to"] {
        let Some(typed) = new.get(key).and_then(Value::as_str) else { continue };
        if let Some(formula) = typed.strip_prefix('=') {
            if let Err(why) = sheet_trace::parse(formula) {
                return Err(Refused(format!("The formula does not read: {why}")));
            }
            if long(typed) {
                return refuse("Excel allows 255 characters in the formula of a validation.");
            }
            if has_list(typed) {
                return refuse(
                    "Excel does not allow a list in braces in the formula of a validation. Put it in \
                     cells instead.",
                );
            }
            if names_table(session, typed) {
                return refuse(
                    "Excel does not allow a table in the formula of a validation. Name its cells \
                     instead, such as B2:B20.",
                );
            }
            continue;
        }
        if key == "formula" {
            return refuse("Start the formula with =.");
        }
        // Typed the way it is in a cell.
        let value = match (entry::read(typed, None, locale).content, kind.as_str()) {
            (Content::Date(date), "date") => date.to_string().into(),
            (_, "date") => return Err(Refused(format!("{typed} is not a date."))),
            (Content::Number(n), _) => json!(n),
            _ => return Err(Refused(format!("{typed} is not a number."))),
        };
        new.insert(key.into(), value);
    }
    if let Some(source) = new.get("source").and_then(Value::as_str) {
        let plain = source.trim().trim_start_matches('=').to_string();
        let first =
            |was: &Json<String, Value>| was.get("range")?.as_str()?.parse::<CellRange>().ok();
        let kept = was.and_then(|was| {
            let by = steps(first(was)?.start, range.start);
            Some(shifted(was.get("source")?.as_str()?, by) == plain)
        });
        // One that nobody touched stays, also where it goes along from cell to cell.
        let source = if kept == Some(true) { plain } else { pinned(session, sheet, &plain)? };
        new.insert("source".into(), source.into());
    }
    if let Some(values) = new.get("values").and_then(Value::as_array) {
        let texts: Vec<String> = values
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
            .collect();
        if texts.is_empty() {
            return refuse("Type the choices.");
        }
        if texts.iter().any(|text| text.contains(',')) || long(&texts.join(",")) {
            return refuse(
                "Excel allows no commas in a choice, and 255 characters for all of them. Put the \
                 choices in cells for more, and name those cells instead.",
            );
        }
    }
    if let Some(colors) = new.get("colors").and_then(Value::as_object).cloned() {
        let known = |name: &Value| serde_json::from_value::<Hue>(name.clone()).is_ok();
        if let Some((_, name)) = colors.iter().find(|(_, name)| !known(name)) {
            let all: Vec<String> =
                Hue::ALL.iter().filter_map(|hue| Some(json!(hue).as_str()?.to_string())).collect();
            return Err(Refused(format!("{name} is not a color here. Take {}.", all.join(", "))));
        }
        if let Some(values) = new.get("values").and_then(Value::as_array) {
            let texts: Vec<String> = values
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .map(|value| operand(&value))
                .collect();
            // Each under its choice, as that is written.
            let mut own = Json::new();
            for (key, hue) in &colors {
                let known = texts.iter().find(|text| text.to_lowercase() == key.to_lowercase());
                let Some(text) = known else {
                    return Err(Refused(format!(
                        "`{key}` has a color and is not one of the choices."
                    )));
                };
                own.insert(text.clone(), hue.clone());
            }
            new.insert("colors".into(), Value::Object(own));
        }
        if colors.is_empty() {
            new.shift_remove("colors");
        }
    }
    if new.get("message").and_then(Value::as_str).is_some_and(long) {
        return refuse("Excel allows 255 characters in the message.");
    }
    // What a newer version wrote beside it stays.
    const OWN: [&str; 11] = [
        "range",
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
    let mut whole = Json::new();
    whole.insert("range".into(), range.to_string().into());
    whole.extend(new);
    let others = was.into_iter().flatten().filter(|(key, _)| !OWN.contains(&key.as_str()));
    whole.extend(others.map(|(key, value)| (key.clone(), value.clone())));
    let known: Validation = serde_json::from_value(Value::Object(whole.clone()))
        .map_err(|why| Refused(format!("This validation does not read: {why}.")))?;
    match &known.rule {
        ValidationRule::List { values, source, .. } if values.is_some() == source.is_some() => {
            return refuse("Type the choices, or the cells that hold them.");
        }
        ValidationRule::Integer(when)
        | ValidationRule::Decimal(when)
        | ValidationRule::Date(when)
        | ValidationRule::TextLength(when) => {
            let two = matches!(when.op, Op::Between | Op::NotBetween);
            if two != when.to.is_some() {
                return refuse("Type a lowest and a highest value.");
            }
            let serial = |one: &Operand| match one {
                Operand::Number(n) => Some(*n),
                Operand::Text(text) => text.parse::<Date>().ok().map(|date| date.serial()),
            };
            if let (Some(low), Some(high)) =
                (serial(&when.value), when.to.as_ref().and_then(serial))
                && low > high
            {
                return refuse("The lowest value is above the highest.");
            }
        }
        _ => {}
    }
    Ok(whole)
}

/// Whether a formula has a list in braces.
fn has_list(formula: &str) -> bool {
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        if c == '{' {
            return true;
        }
        rest = &rest[formula::enclosed_len(rest).unwrap_or(c.len_utf8()).max(c.len_utf8())..];
    }
    false
}

/// Whether a formula names a table.
fn names_table(session: &Session, formula: &str) -> bool {
    let tables = session.named_tables();
    let table = |word: &str| tables.iter().any(|t| t.name.eq_ignore_ascii_case(word));
    formula::mentions(formula).iter().any(|one| match one {
        formula::Mention::Word(word) => table(word.split('[').next().unwrap_or(word)),
        _ => false,
    })
}

/// The cells of a list with their sheet and held by `$`, or a name as it is.
fn pinned(session: &Session, sheet: &str, source: &str) -> Result<String, Refused> {
    let is_range = target::split(source).is_some_and(|(_, rest)| target::range(rest).is_some());
    if !is_range {
        // One that belongs to a sheet can be written with it, such as Plan!States.
        let bare = target::split(source).map_or(source, |(_, name)| name);
        let lower = bare.to_lowercase();
        if !session.names().iter().any(|name| name.name.to_lowercase() == lower) {
            return Err(Refused(format!(
                "`{source}` is not a range or a name. Type the cells that hold the choices, such as \
                 F2:F9."
            )));
        }
    }
    let at = target::resolve_on(session, sheet, source)?;
    if at.range.rows() > 1 && at.range.cols() > 1 {
        return Err(Refused("The choices have to be in one row or one column.".into()));
    }
    if !is_range {
        return Ok(source.to_string());
    }
    // With a `$` of their own, they say what goes along from cell to cell.
    let cells = &source[source.rfind('!').map_or(0, |at| at + 1)..];
    let whole = formula::on_sheet(&format!("={source}"), session.sheet_name(sheet));
    let held = if cells.contains('$') { None } else { formula::pinned(&whole) };
    let held = held.unwrap_or(whole);
    Ok(held.trim_start_matches('=').to_string())
}

/// The validation of a sheet, as `SheetLimit` in `grid/src/model.ts` has it.
pub fn shown(session: &Session, sheet: &str) -> Vec<Value> {
    let all = listed(session.files(), sheet).into_iter();
    let all = all.map(|(at, one)| {
        let words = words(&one, one.range.start);
        let mut limit = json!(one);
        if let Some(limit) = limit.as_object_mut() {
            limit.remove("range");
        }
        json!({ "at": at, "range": crate::page::Rect::of(one.range), "limit": limit, "words": words })
    });
    all.collect()
}
