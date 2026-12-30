//! A copy of a sheet, with what stands on it: its settings, charts, tables, pivots, linked data and
//! dashboard. What the sheet says of itself, the copy says of the copy.

use std::collections::BTreeMap;

use serde_json::Value;
use sheet_model::cells::SheetCells;
use sheet_model::formula::{rename_sheets, rename_table};
use sheet_model::reference::SheetRange;

use crate::follow::{self, How};
use crate::page::{gone, now, paths};
use crate::session::{Draft, Refused};
use crate::tables::is_taken;
use crate::target::{check_name, new_id};

/// The copy, for the caller to put into the order of the sheets. Comments and suggestions are about the
/// sheet they were made on, and stay there.
pub(crate) fn of(draft: &mut Draft, from: &str, id: &str, name: &str) -> Result<(), Refused> {
    let mut cells: SheetCells = draft.sheet(from).ok_or_else(gone)?.clone();
    let was = draft.session().sheet_name(from).to_lowercase();
    let on_it = |text: &Value| {
        let at = text.as_str().and_then(|text| text.parse::<SheetRange>().ok());
        at.is_some_and(|at| at.sheet.to_lowercase() == was)
    };

    // What has a name of its own in the workbook gets another one.
    let mut copies: Vec<(String, Value)> = Vec::new();
    let mut named: Vec<(String, String)> = Vec::new();
    for path in paths(draft) {
        let Some((folder @ ("tables" | "pivots" | "data"), _)) = path.split_once('/') else {
            continue;
        };
        let Some(part) = now(draft, &path) else { continue };
        let at = part.get(if folder == "tables" { "ref" } else { "at" });
        let Some(own) = part.get("name").and_then(Value::as_str) else { continue };
        if at.is_some_and(on_it) {
            let new = free_name(draft, own, &named);
            let mut part = part.clone();
            part["name"] = new.as_str().into();
            named.push((own.to_string(), new));
            copies.push((folder.to_string(), part));
        }
    }
    let to = |_: Option<&str>, formula: &str| {
        let sheets = rename_sheets(formula, &[], |sheet| {
            Some(if sheet.to_lowercase() == was { name.into() } else { sheet.into() })
        });
        named.iter().fold(sheets, |formula, (was, new)| rename_table(&formula, was, new))
    };
    let follows = |path: &str, part: Value| match follow::part(path, &part, How::Sheets, &to) {
        Some(new) => new.unwrap_or(part),
        None => part,
    };
    let renamed = |text: &mut Value| {
        let is = |(was, _): &&(String, String)| {
            text.as_str().is_some_and(|text| text.eq_ignore_ascii_case(was))
        };
        if let Some((_, new)) = named.iter().find(is) {
            *text = new.as_str().into();
        }
    };

    let mut taken = paths(draft);
    let mut file = |folder: &str, wanted: &str| {
        let id = new_id(wanted, |id| taken.contains(&format!("{folder}/{id}.json")));
        taken.insert(format!("{folder}/{id}.json"));
        id
    };
    let mut parts: Vec<(String, Value)> = Vec::new();
    for (folder, mut part) in copies {
        if let Some(source) = part.get_mut("source").filter(|_| folder == "pivots") {
            renamed(source);
        }
        let path = format!("{folder}/{}.json", file(&folder, part["name"].as_str().unwrap_or("")));
        parts.push((path.clone(), follows(&path, part)));
    }

    let board = now(draft, &format!("dashboards/{from}.json")).cloned();
    let tiles = board.iter().filter_map(|board| board.get("tiles")?.as_array()).flatten();
    let shown: Vec<&str> = tiles.filter_map(|tile| tile.get("chart")?.as_str()).collect();
    let mut charts = BTreeMap::new();
    for path in paths(draft) {
        let own = path.strip_prefix("charts/").and_then(|path| path.strip_suffix(".json"));
        let (Some(own), Some(chart)) = (own, now(draft, &path)) else { continue };
        let place = chart.get("place").and_then(|place| place.get("sheet"));
        let floats = place.and_then(Value::as_str) == Some(from);
        if floats || shown.contains(&own) {
            let mut chart = chart.clone();
            if floats {
                chart["place"]["sheet"] = id.into();
            } else if let Some(chart) = chart.as_object_mut() {
                // Only the copy's dashboard shows it, and not the sheet where the other floats.
                chart.remove("place");
            }
            let new = file("charts", own);
            parts.push((format!("charts/{new}.json"), follows(&path, chart)));
            charts.insert(own.to_string(), new);
        }
    }
    if let Some(mut board) = board {
        for tile in board.get_mut("tiles").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(source) = tile.get_mut("source") {
                renamed(source);
            }
            let chart = tile.get("chart").and_then(Value::as_str).and_then(|own| charts.get(own));
            if let Some(chart) = chart {
                tile["chart"] = chart.as_str().into();
            }
        }
        let path = format!("dashboards/{id}.json");
        parts.push((path.clone(), follows(&path, board)));
    }
    if let Some(settings) = now(draft, &format!("sheets/{from}.json")).cloned() {
        let path = format!("sheets/{id}.json");
        parts.push((path.clone(), follows(&path, settings)));
    }

    // Names that only this sheet has.
    if let Some(Value::Array(names)) = draft.book.get_mut("names") {
        let own =
            names.iter().filter(|name| name.get("sheet").and_then(Value::as_str) == Some(from));
        let own = own.cloned().map(|mut one| {
            one["sheet"] = id.into();
            follow::name(&mut one, &to);
            one
        });
        let own: Vec<Value> = own.collect();
        names.extend(own);
    }
    cells.name = name.to_string();
    cells.rewrite(true, |formula| to(None, formula));
    draft.sheets.insert(id.to_string(), Some(cells));
    draft.parts.extend(parts.into_iter().map(|(path, part)| (path, Some(part))));
    Ok(())
}

/// `Trips2` for `Trips`. A name with a number, or one that would be a cell, gets the other after a line.
fn free_name(draft: &Draft, name: &str, given: &[(String, String)]) -> String {
    let free = |new: &String| {
        check_name(new).is_ok()
            && is_taken(draft.session(), new).is_none()
            && !given.iter().any(|(_, other)| other.eq_ignore_ascii_case(new))
    };
    let plain = !name.ends_with(|last: char| last.is_ascii_digit());
    let numbered = (2..).flat_map(|n| {
        let close = plain.then(|| format!("{name}{n}"));
        close.into_iter().chain([format!("{name}_{n}")])
    });
    numbered.take(20_000).find(free).unwrap_or_else(|| format!("{name}_copy"))
}
