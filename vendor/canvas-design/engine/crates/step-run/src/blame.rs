//! Turns what DuckDB says into the step, the column and the row that a person can go and look at.

use serde::{Deserialize, Serialize};

use crate::duck::{Said, Session};
use crate::query::{name, text};
use crate::store::Column;

/// Why a step did not run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepError {
    /// Empty when it is not about one step.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub step: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// The bad value itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The row that holds it, counted from 1, in the rows of the step `within` or, without one, in `file`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Where in the step's query, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
    /// It may go away without a change to the steps, such as a full disk. Not worth remembering.
    #[serde(skip)]
    pub passing: bool,
}

impl StepError {
    pub fn new(step: &str, message: impl Into<String>) -> StepError {
        StepError { step: step.into(), message: message.into(), ..StepError::default() }
    }
}

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if !self.step.is_empty() {
            write!(f, "{}: ", self.step)?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for StepError {}

/// Rows that a bad value can be looked for in.
pub struct Place<'a> {
    pub step: Option<&'a str>,
    pub file: Option<&'a str>,
    /// What to select from.
    pub from: String,
    pub columns: Vec<Column>,
}

/// `before` is how many bytes of the statement stood in front of the query.
pub fn read(step: &str, sql: &str, said: &Said, before: usize) -> StepError {
    let mut lines = said.message.split("\n\n").next().unwrap_or_default().lines();
    let mut message = lines.next().unwrap_or_default().trim().to_string();
    let mut error = StepError {
        step: step.into(),
        at: said.at.and_then(|at| at.checked_sub(before)).filter(|at| *at <= sql.len()),
        passing: !matches!(
            said.kind.as_str(),
            "Binder"
                | "Parser"
                | "Catalog"
                | "Conversion"
                | "Invalid Input"
                | "Out of Range"
                | "Syntax"
        ),
        ..StepError::default()
    };
    if message.starts_with("CSV Error on Line") {
        // `CSV Error on Line: 2`, the line itself, and then what is wrong with it.
        let line = message.rsplit(' ').next().and_then(|n| n.parse::<u64>().ok());
        error.file = after(&said.message, "\n  file = ").map(str::to_string);
        // The first line holds the names of the columns.
        error.row = line.map(|line| line.saturating_sub(1)).filter(|row| *row > 0);
        error.column = between(&said.message, "column \"", "\"").map(str::to_string);
        message = lines.find(|l| !l.starts_with("Original Line")).unwrap_or(&message).to_string();
    }
    if said.kind == "Binder" {
        // `Total::decimal as total` without a Total is told as a name that is used before it is there.
        let early = message.contains("cannot be referenced before it is defined");
        error.column = match early {
            true => between(&message, "Column \"", "\"").map(str::to_string),
            false => said.name.clone().filter(|_| message.contains("not found")),
        };
        if let Some(column) = &error.column {
            message = format!("There is no column called {column} in what this step reads.");
            if let Some(near) = &said.near {
                message.push_str(&format!(" Close to it: {near}."));
            }
        }
    }
    if matches!(said.kind.as_str(), "Conversion" | "Invalid Input" | "Out of Range") {
        error.value = value(&message).map(str::to_string);
        if let Some(column) = after(&message, "source column ") {
            error.column = Some(column.trim_matches('"').to_string());
        }
    }
    if let Some(name) = said.name.as_deref().filter(|_| said.kind == "Catalog")
        && message.starts_with("Table with name")
    {
        message = format!("There is no step or table called {name} above this one.");
    }
    error.message = message;
    error
}

/// The value a message is about: the first thing in quotes.
fn value(message: &str) -> Option<&str> {
    let start = message.find(['\'', '"'])?;
    let quote = &message[start..=start];
    let rest = &message[start + 1..];
    Some(&rest[..rest.find(quote)?])
}

fn between<'a>(whole: &'a str, before: &str, end: &str) -> Option<&'a str> {
    let rest = &whole[whole.find(before)? + before.len()..];
    Some(&rest[..rest.find(end)?])
}

fn after<'a>(whole: &'a str, before: &str) -> Option<&'a str> {
    let rest = &whole[whole.find(before)? + before.len()..];
    rest.lines().next()
}

/// DuckDB names a value it could not convert, but not its row. Look for it in what the step read.
pub fn find(session: &mut Session, sql: &str, error: &mut StepError, places: &[Place]) {
    let Some(value) = error.value.clone().filter(|v| !v.is_empty() && error.row.is_none()) else {
        return;
    };
    // The columns that the failing part of the query names come first, then others it names.
    let near = error.at.and_then(|at| sql.get(at..)).unwrap_or(sql).to_lowercase();
    let near: String = near.chars().take(120).collect();
    let whole = sql.to_lowercase();
    let rank = |column: &str| {
        let lower = column.to_lowercase();
        let is_it = error.column.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(column));
        (!is_it, !near.contains(&lower), !whole.contains(&lower))
    };
    type Rank = (bool, bool, bool);
    let mut best: Option<(Rank, u64, String, &Place)> = None;
    for place in places {
        for column in &place.columns {
            // It names a column, and this is another one of the same step.
            let named = error.column.as_deref();
            let there = |c: &Column| named.is_some_and(|n| c.name.eq_ignore_ascii_case(n));
            if place.columns.iter().any(there) && !there(column) {
                continue;
            }
            let rank = rank(&column.name);
            if best.as_ref().is_some_and(|(known, ..)| *known <= rank) {
                continue;
            }
            let found = session.ask(&format!(
                "select n from (select row_number() over () as n, {} as v from {}) \
                 where trim(v::varchar) = trim({}) order by n limit 1",
                name(&column.name),
                place.from,
                text(&value),
            ));
            let row = found.ok().and_then(|rows| rows.first()?.get("n")?.as_u64());
            if let Some(row) = row {
                best = Some((rank, row, column.name.clone(), place));
            }
        }
    }
    if let Some((_, row, column, place)) = best {
        error.row = Some(row);
        error.column = Some(column);
        error.within = place.step.map(str::to_string);
        error.file = place.file.map(str::to_string);
    }
}
