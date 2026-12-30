//! What Claude's reading tools answer. Every answer is capped, and says where to go on.

use serde_json::{Map as Json, Value, json};
use sheet_model::cells::{CellLine, Content};
use sheet_model::{CellPos, CellRange, CellValue};

use crate::blocks;
use crate::session::{Name, Refused, Session};
use crate::target::{self, Target};

/// The cells one answer holds at most.
pub const MOST_CELLS: usize = 500;
/// And its characters, so a sheet of long notes does not flood the conversation.
const MOST_TEXT: usize = 40_000;
/// The entries of a list in an overview.
const MOST_LISTED: usize = 100;

/// A list cut to a length that is worth reading, and how much was left out.
fn listed(out: &mut Json<String, Value>, key: &str, mut list: Vec<Value>) {
    let more = list.len().saturating_sub(MOST_LISTED);
    list.truncate(MOST_LISTED);
    if !list.is_empty() {
        out.insert(key.into(), list.into());
    }
    if more > 0 {
        out.insert(format!("more{}", key[..1].to_uppercase() + &key[1..]), more.into());
    }
}

/// A workbook at a glance: its sheets, names, tables and charts, its watched outputs, what cannot be
/// calculated, and the version to send with a write.
pub fn overview(session: &Session) -> Value {
    let files = session.files();
    let mut out = Json::new();
    out.insert("version".into(), session.version().into());
    for key in ["name", "kit", "mode", "state"] {
        if let Some(value) = files.book.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    let hidden = |id: &str| {
        let sheets = files.book.get("sheets").and_then(Value::as_array).into_iter().flatten();
        let mut own = sheets.filter(|s| s.get("id").and_then(Value::as_str) == Some(id));
        own.any(|s| s.get("hidden") == Some(&Value::Bool(true)))
    };
    let sheets = session.order().iter().map(|id| {
        let cells = session.cells(id);
        let filled = cells.values().filter(|line| line.content != Content::Blank).count();
        let mut sheet = json!({ "id": id, "name": session.sheet_name(id), "cells": filled });
        if let Some(used) = session.used(id) {
            sheet["used"] = session.address(id, used).into();
        }
        if hidden(id) {
            sheet["hidden"] = true.into();
        }
        sheet
    });
    listed(&mut out, "sheets", sheets.collect());
    let names = session.names().into_iter().map(|given| name(session, given));
    listed(&mut out, "names", names.collect());
    let tables = session.tables().into_iter().map(|(id, table)| {
        let at = session.address(&table.at.sheet, table.at.range);
        json!({ "id": id, "name": table.name, "ref": at, "columns": table.columns })
    });
    listed(&mut out, "tables", tables.collect());
    listed(&mut out, "linkedData", blocks::sources(session));
    listed(&mut out, "pivots", blocks::pivots(session));
    let charts = files.parts.iter().filter_map(|(path, chart)| {
        let id = path.strip_prefix("charts/")?.strip_suffix(".json")?;
        Some(json!({ "id": id, "type": chart.get("type"), "title": chart.get("title") }))
    });
    listed(&mut out, "charts", charts.collect());
    listed(&mut out, "dashboards", crate::show::list(session));
    let scenarios = session.scenarios().into_iter().map(|scenario| {
        let mut entry = json!({ "name": scenario.name, "inputs": scenario.inputs.len() });
        if let Some(note) = scenario.note {
            entry["note"] = note.into();
        }
        if !scenario.problems.is_empty() {
            entry["problems"] = json!(scenario.problems);
        }
        entry
    });
    listed(&mut out, "scenarios", scenarios.collect());
    let walks = crate::walk::kept(session).into_iter();
    listed(&mut out, "walkthroughs", walks.map(|(_, walk)| walk.name.into()).collect());
    let watched = session.watched().into_iter().map(|(name, at)| {
        let cells = session.held(&at.sheet, at.range).into_keys();
        let shows: Vec<String> =
            cells.take(13).map(|pos| session.shown(&at.sheet, pos).text).collect();
        let more = if shows.len() > 12 { ", …" } else { "" };
        let shows = shows.into_iter().take(12).collect::<Vec<_>>().join(", ");
        json!({ "output": name, "shows": format!("{shows}{more}") })
    });
    listed(&mut out, "watched", watched.collect());
    match session.calc_problem() {
        Some(problem) => {
            out.insert("notCalculated".into(), problem.into());
        }
        None => {
            let failed = session.failed().iter().filter_map(|(at, why)| {
                let sheet = session.order().get(at.sheet as usize)?;
                let cell = session.address(sheet, CellRange::cell(at.cell));
                Some(json!({ "cell": cell, "why": why }))
            });
            listed(&mut out, "failed", failed.collect());
        }
    }
    Value::Object(out)
}

/// A defined name, what it stands for and how that shows.
pub fn name(session: &Session, name: Name) -> Value {
    let mut entry = json!({ "name": name.name, "ref": name.refers });
    if let Some(shows) = shows_at(session, &name.refers) {
        entry["shows"] = shows.into();
    }
    if let Some(note) = name.note {
        entry["note"] = note.into();
    }
    if let Some(sheet) = name.sheet {
        entry["onlyOn"] = session.sheet_name(&sheet).into();
    }
    entry
}

/// How the one cell a name stands for shows.
fn shows_at(session: &Session, refers: &str) -> Option<String> {
    let at = target::plain(session, refers.strip_prefix('=').unwrap_or(refers)).ok()?;
    (at.range.start == at.range.end).then(|| session.shown(&at.sheet, at.range.start).text)
}

/// One cell as a line: what the file holds, and for a formula the value it gives. The text a cell
/// shows is added when its format makes it look different.
pub fn cell(session: &Session, sheet: &str, pos: CellPos, line: &CellLine) -> String {
    let value = session.value(sheet, pos);
    if line.content == Content::Blank && value != CellValue::Blank {
        let look = line.text(pos);
        let look = look.split_once("blank").map_or("", |(_, look)| look);
        let shown = session.shown(sheet, pos).text;
        let shows = match line.format.is_some() && shown != plain(&value) {
            true => format!(" (shows {shown})"),
            false => String::new(),
        };
        return format!(
            "{pos} {look}  -> {}{shows}  (filled by a formula elsewhere)",
            plain(&value)
        );
    }
    let mut out = line.text(pos);
    if matches!(line.content, Content::Formula(_)) {
        out.push_str("  -> ");
        out.push_str(&plain(&value));
        let shown = session.shown(sheet, pos).text;
        if line.format.is_some() && shown != plain(&value) {
            out.push_str(&format!(" (shows {shown})"));
        }
    }
    out
}

/// A value as a cell line writes it.
pub fn plain(value: &CellValue) -> String {
    match value {
        CellValue::Blank => "blank".into(),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        CellValue::Error { error } => error.as_str().into(),
        // Fifteen digits, as Excel keeps them, without the noise beyond.
        CellValue::Number(n) => {
            let n: f64 = format!("{n:.14e}").parse().unwrap_or(*n);
            if n == 0.0 { "0".into() } else { n.to_string() }
        }
        CellValue::Text(text) => Value::from(text.as_str()).to_string(),
    }
}

/// The cells of a range that hold something, a line each, from `from` on when an earlier answer
/// stopped there.
pub fn range(
    session: &Session,
    at: &Target,
    from: Option<&str>,
    most: usize,
) -> Result<Value, Refused> {
    let start = match from {
        None => at.range.start,
        Some(text) => text
            .rsplit('!')
            .next()
            .and_then(|cell| cell.replace('$', "").to_ascii_uppercase().parse().ok())
            .filter(|pos| at.range.contains(*pos))
            .ok_or_else(|| Refused(format!("`{text}` is not a cell of the range being read.")))?,
    };
    let mut held = session.held(&at.sheet, at.range).split_off(&start).into_iter();
    let (mut lines, mut size, mut next) = (Vec::new(), 0, None);
    for (pos, line) in held.by_ref() {
        let text = cell(session, &at.sheet, pos, &line);
        size += text.len();
        if lines.len() == most || size > MOST_TEXT && !lines.is_empty() {
            next = Some(pos);
            break;
        }
        lines.push(text);
    }
    let mut out = json!({
        "version": session.version(),
        "range": session.address(&at.sheet, at.range),
        "cells": lines,
    });
    let blocks = session.blocks().iter();
    let blocks = blocks.filter(|b| b.at.sheet == at.sheet && b.at.range.overlaps(&at.range));
    let blocks = blocks.map(|block| {
        let place = session.address(&block.at.sheet, block.at.range);
        format!("{place} is the result of {} and cannot be typed over", block.name)
    });
    let blocks: Vec<String> = blocks.collect();
    if !blocks.is_empty() {
        out["results"] = blocks.into();
    }
    if let Some(next) = next {
        out["next"] = next.to_string().into();
        out["left"] = (held.count() + 1).into();
    }
    if let Some(problem) = session.calc_problem() {
        out["notCalculated"] = problem.into();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};

    #[test]
    fn a_range_reads_in_pages() {
        let (_, session) = open(&files(
            &[(
                "plan",
                "# sheet: Plan\nA1 \"Bikes\"  @label\nB1 400  @input fmt:integer\nC1 =B1  fmt:integer fill:C1:C3\n",
            )],
            json!({"sheets": [{"id": "plan"}]}),
        ));
        let at = target::resolve(&session, "Plan").unwrap();
        let first = range(&session, &at, None, 3).unwrap();
        assert_eq!(
            first["cells"],
            json!([
                "A1   \"Bikes\"  @label",
                "B1   400  @input fmt:integer",
                "C1   =B1  fmt:integer  -> #UNSUPPORTED!"
            ])
        );
        assert_eq!((&first["next"], &first["left"]), (&json!("C2"), &json!(2)));
        let rest = range(&session, &at, Some("C2"), 3).unwrap();
        assert_eq!(rest["cells"].as_array().unwrap().len(), 2);
        assert!(rest.get("next").is_none());
        assert!(range(&session, &at, Some("D9"), 3).is_err());
    }

    #[test]
    fn an_overview_names_what_matters() {
        let (_, session) = open(&files(
            &[("plan", "# sheet: Plan\nB2 1200  fmt:currency0\n")],
            json!({"name": "Fleet", "sheets": [{"id": "plan", "hidden": true}], "watched": ["Total"],
                "names": [{"name": "Total", "ref": "Plan!$B$2", "note": "All in"}]}),
        ));
        let out = overview(&session);
        assert_eq!(
            out["sheets"],
            json!([{"id": "plan", "name": "Plan", "cells": 1, "used": "Plan!B2", "hidden": true}])
        );
        assert_eq!(
            out["names"],
            json!([{"name": "Total", "ref": "Plan!$B$2", "shows": "$1,200", "note": "All in"}])
        );
        assert_eq!(out["watched"], json!([{"output": "Total", "shows": "$1,200"}]));
    }
}
