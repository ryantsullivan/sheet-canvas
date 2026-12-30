//! What names cells outside the cells themselves, brought to where those cells went: defined names,
//! watched outputs, charts, tables, pivots, scenarios, dashboards, walkthroughs and
//! the rules of a sheet.

use serde_json::{Map as Json, Value};
use sheet_model::formula::shift;
use sheet_model::{CellPos, CellRange};

use crate::target::quoted;
use crate::walk;

/// Writes a formula again for where its cells are now, given the id of the sheet it is on, or none for
/// one that is on no sheet.
pub type To<'a> = &'a dyn Fn(Option<&str>, &str) -> String;

/// What happened to the cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Rows or columns were put in or taken out.
    Lines,
    /// A block was cut and pasted.
    Block,
    /// Sheets have other names, or are gone.
    Sheets,
}

/// A range by itself, which is written without the `=`. Nothing when its cells are gone.
fn range(to: To, own: Option<&str>, text: &str) -> Option<String> {
    let new = to(own, &format!("={text}"))[1..].to_string();
    (!new.contains("#REF!")).then_some(new)
}

/// Follows what a field names, and says whether it is still there.
fn field(to: To, own: Option<&str>, on: &mut Json<String, Value>, key: &str) -> bool {
    let Some(text) = on.get(key).and_then(Value::as_str) else { return true };
    match range(to, own, text) {
        Some(new) if new == text => true,
        Some(new) => {
            on.insert(key.into(), new.into());
            true
        }
        None => false,
    }
}

/// One entry of `names`. A name whose cells are gone stays, as an error.
pub fn name(name: &mut Value, to: To) {
    let Some(refers) = name.get("ref").and_then(Value::as_str) else { return };
    let new = match refers.starts_with('=') {
        true => to(None, refers),
        false => range(to, None, refers).unwrap_or_else(|| "=#REF!".into()),
    };
    if new != refers {
        name["ref"] = new.into();
    }
}

/// One entry of `watched`. False when its cells are gone.
pub fn watched(item: &mut Value, to: To) -> bool {
    let Some(text) = item.as_str().filter(|text| text.contains('!')) else { return true };
    match range(to, None, text) {
        Some(new) => {
            *item = new.into();
            true
        }
        None => false,
    }
}

/// Where a cell is that a file keeps by the ids of its row and column.
pub struct Place {
    /// The name of its sheet.
    pub sheet: String,
    pub cell: CellPos,
    /// Whether its ids go along when rows and columns move. Those past the end of a sheet do not.
    pub lasting: bool,
}

/// Brings a file that also keeps such ids to the addresses its cells have now. The ids are right when
/// the address is an old one, as after a row was put into the sheet's file. `at` gives a cell's place
/// by the id of its sheet and those of its row and column.
pub fn current(path: &str, part: &mut Value, at: &dyn Fn(&str, &str) -> Option<Place>) {
    if !path.starts_with("scenarios/") {
        return;
    }
    let overrides = part.get_mut("overrides").and_then(Value::as_array_mut);
    for on in overrides.into_iter().flatten().filter_map(Value::as_object_mut) {
        let Some(id) = on.get("id").and_then(Value::as_str) else { continue };
        match id.split_once('/').and_then(|(sheet, key)| at(sheet, key)) {
            Some(Place { sheet, cell, lasting }) => {
                let text = on.get("ref").and_then(Value::as_str).unwrap_or_default();
                let same = text.rsplit_once('!').is_some_and(|(name, was)| {
                    let name = name.trim_matches('\'').replace("''", "'");
                    name.to_lowercase() == sheet.to_lowercase() && was.parse() == Ok(cell)
                });
                if !same {
                    on.insert("ref".into(), format!("{}!{cell}", quoted(&sheet)).into());
                }
                if !lasting {
                    on.shift_remove("id");
                }
            }
            None => {
                // The address is that of another cell by now.
                on.insert("ref".into(), "#REF!".into());
                on.shift_remove("id");
            }
        }
    }
}

/// What a file of the folder says now, or none for the file when all that it is about is gone.
/// Nothing when it stays as it is.
pub fn part(path: &str, was: &Value, how: How, to: To) -> Option<Option<Value>> {
    let (folder, name) = path.split_once('/')?;
    let mut new = was.clone();
    let part = new.as_object_mut()?;
    match folder {
        "charts" => {
            if !field(to, None, part, "categories") {
                part.shift_remove("categories");
            }
            if let Some(Value::Array(series)) = part.get_mut("series") {
                series.retain_mut(|series| {
                    let Some(series) = series.as_object_mut() else { return true };
                    let named = series.get_mut("name").and_then(Value::as_object_mut);
                    if named.is_some_and(|name| !field(to, None, name, "ref")) {
                        series.shift_remove("name");
                    }
                    if let Some(Value::Array(totals)) = series.get_mut("totals") {
                        totals.retain_mut(|total| {
                            let Some(text) = total.as_str() else { return true };
                            let new = range(to, None, text);
                            let is_there = new.is_some();
                            new.into_iter().for_each(|new| *total = new.into());
                            is_there
                        });
                    }
                    field(to, None, series, "values") && field(to, None, series, "x")
                });
                if series.is_empty() {
                    return Some(None);
                }
            }
        }
        "tables" => {
            let size = |text: &str| {
                let (_, range) = text.rsplit_once('!')?;
                let range: CellRange = range.replace('$', "").parse().ok()?;
                Some((range.rows(), range.cols()))
            };
            let text = part.get("ref").and_then(Value::as_str)?;
            match range(to, None, text) {
                // A table goes along only whole: cutting its last column leaves it where it is.
                Some(new) if how == How::Block && size(&new) != size(text) => {}
                Some(new) => {
                    part.insert("ref".into(), new.into());
                }
                None => return Some(None),
            }
        }
        "scenarios" => {
            if let Some(Value::Array(overrides)) = part.get_mut("overrides") {
                for on in overrides.iter_mut().filter_map(Value::as_object_mut) {
                    let text = on.get("ref").cloned();
                    if !field(to, None, on, "ref") {
                        // Without the value the scenario would quietly be another case.
                        on.insert("ref".into(), "#REF!".into());
                        on.shift_remove("id");
                    } else if how == How::Block && on.get("ref") != text.as_ref() {
                        // The ids are those of the place it was cut from.
                        on.shift_remove("id");
                    }
                }
            }
        }
        "data" => {
            // The source stays without its place on a sheet, since pivots can read it.
            if !field(to, None, part, "at") {
                part.shift_remove("at");
            }
        }
        "pivots" => {
            if !field(to, None, part, "at") {
                return Some(None);
            }
            let filters = part.get_mut("filters").and_then(Value::as_array_mut);
            for filter in filters.into_iter().flatten() {
                for key in ["value", "to"] {
                    let cell = filter.get_mut(key).and_then(Value::as_object_mut);
                    if let Some(cell) = cell.filter(|cell| cell.contains_key("ref"))
                        && !field(to, None, cell, "ref")
                    {
                        // Without the filter the pivot would quietly count more rows.
                        cell.insert("ref".into(), "#REF!".into());
                    }
                }
            }
        }
        "dashboards" => dashboard(part, to),
        "walkthroughs" => {
            let Some(Value::Array(stops)) = part.get_mut("stops") else { return None };
            stops.retain_mut(|stop| walk_stop(stop, to));
            if stops.is_empty() {
                return Some(None);
            }
        }
        "sheets" => settings(part, name.strip_suffix(".json")?, how, to),
        _ => return None,
    }
    (new != *was).then_some(Some(new))
}

/// A dashboard. A filter, a control or a tile goes when the cells it is about are gone.
fn dashboard(part: &mut Json<String, Value>, to: To) {
    // Words are text, or name the cell that holds them.
    let words = |on: &mut Json<String, Value>, keys: &[&str]| {
        for key in keys {
            let cell = on.get_mut(*key).and_then(Value::as_object_mut);
            if cell.is_some_and(|cell| !field(to, None, cell, "ref")) {
                on.shift_remove(*key);
            }
        }
    };
    let maybe = |on: &mut Json<String, Value>, key: &str| {
        if !field(to, None, on, key) {
            on.shift_remove(key);
        }
    };
    words(part, &["title", "subtitle", "takeaway"]);
    if let Some(Value::Array(filters)) = part.get_mut("filters") {
        filters.retain_mut(|filter| {
            let Some(on) = filter.as_object_mut() else { return true };
            words(on, &["label"]);
            maybe(on, "options");
            if let Some(Value::Array(columns)) = on.get_mut("columns") {
                for column in columns {
                    let new = column.as_str().and_then(|text| range(to, None, text));
                    if let Some(new) = new {
                        *column = new.into();
                    }
                }
            }
            field(to, None, on, "cell") && field(to, None, on, "to")
        });
        if filters.is_empty() {
            part.shift_remove("filters");
        }
    }
    if let Some(Value::Array(controls)) = part.get_mut("controls") {
        controls.retain_mut(|control| {
            let Some(on) = control.as_object_mut() else { return true };
            words(on, &["label"]);
            maybe(on, "options");
            field(to, None, on, "cell")
        });
        if controls.is_empty() {
            part.shift_remove("controls");
        }
    }
    let Some(Value::Array(tiles)) = part.get_mut("tiles") else { return };
    tiles.retain_mut(|tile| {
        let Some(on) = tile.as_object_mut() else { return true };
        words(on, &["title", "text"]);
        if on.get("type") == Some(&"note".into()) && !on.contains_key("text") {
            return false;
        }
        maybe(on, "trend");
        if let Some(compare) = on.get_mut("compare").and_then(Value::as_object_mut) {
            words(compare, &["label"]);
            if !field(to, None, compare, "to") {
                on.shift_remove("compare");
            }
        }
        field(to, None, on, "value") && field(to, None, on, "source")
    });
}

/// A stop of a walkthrough. False when all that it lights is gone.
fn walk_stop(stop: &mut Value, to: To) -> bool {
    let follow = |text: &str| match walk::is_shown(text) {
        true => Some(text.to_string()),
        false => range(to, None, text),
    };
    if let Some(say) = stop.get("say").and_then(Value::as_str) {
        stop["say"] = walk::with_places(say, follow).into();
    }
    let Some(Value::Array(at)) = stop.get_mut("at") else { return true };
    at.retain_mut(|at| match at.as_str().map(follow) {
        Some(Some(new)) => {
            *at = new.into();
            true
        }
        Some(None) => false,
        None => true,
    });
    !at.is_empty()
}

/// The tiles of a dashboard that show a table, with its columns by their new names.
pub fn table_tiles(
    part: &Value,
    table: &str,
    to: &dyn Fn(&str) -> Option<String>,
) -> Option<Value> {
    let mut new = part.clone();
    for tile in new.get_mut("tiles")?.as_array_mut()? {
        let source = tile.get("source").and_then(Value::as_str);
        if source.is_none_or(|source| !source.eq_ignore_ascii_case(table)) {
            continue;
        }
        let rename = |column: &mut Value| {
            if let Some(name) = column.as_str().and_then(to) {
                *column = name.into();
            }
        };
        if let Some(Value::Array(columns)) = tile.get_mut("columns") {
            columns.iter_mut().for_each(rename);
        }
        if let Some(column) = tile.get_mut("sort").and_then(|sort| sort.get_mut("column")) {
            rename(column);
        }
    }
    (new != *part).then_some(new)
}

/// A pivot over a table, with the table's columns by their new names. Its own headers stay as they were,
/// since formulas, tiles and its order go by them.
pub fn pivot_columns(
    part: &Value,
    table: &str,
    to: &dyn Fn(&str) -> Option<String>,
) -> Option<Value> {
    let source = part.get("source").and_then(Value::as_str)?;
    if source.to_lowercase() != table.to_lowercase() {
        return None;
    }
    let mut new = part.clone();
    for list in ["rows", "columns", "values", "filters"] {
        let fields = new.get_mut(list).and_then(Value::as_array_mut);
        for field in fields.into_iter().flatten() {
            let was = field.get("column").and_then(Value::as_str).map(str::to_string);
            let Some((was, name)) = was.and_then(|was| to(&was).map(|name| (was, name))) else {
                continue;
            };
            let Some(field) = field.as_object_mut() else { continue };
            field.insert("column".into(), name.into());
            if list == "filters" || field.contains_key("label") {
                continue;
            }
            let label = match field.get("as") {
                Some(how) => match serde_json::from_value(how.clone()) {
                    Ok(how) => sheet_data::header(how, Some(&was)),
                    Err(_) => continue,
                },
                None => was,
            };
            field.insert("label".into(), label.into());
        }
    }
    (new != *part).then_some(new)
}

/// The settings of one sheet.
fn settings(part: &mut Json<String, Value>, id: &str, how: How, to: To) {
    let own = Some(id);
    if let Some(Value::Array(merges)) = part.get_mut("merges") {
        merges.retain_mut(|merge| match merge.as_str().map(|merge| range(to, own, merge)) {
            // One cell that is left is no merged cell.
            Some(Some(new)) => {
                let more = new.split_once(':').is_some_and(|(a, b)| a != b);
                *merge = new.into();
                more
            }
            Some(None) => false,
            None => true,
        });
    }
    if let Some(Value::Object(print)) = part.get_mut("print") {
        if let Some(Value::Array(areas)) = print.get_mut("areas") {
            areas.retain_mut(|area| match area.as_str().map(|area| range(to, own, area)) {
                Some(Some(new)) => {
                    *area = new.into();
                    true
                }
                Some(None) => false,
                None => true,
            });
        }
        // The lines that repeat are rows and columns, which stay when cells are cut from them.
        for lines in ["rows", "columns"].into_iter().filter(|_| how == How::Lines) {
            let Some(text) = print.get(lines).and_then(Value::as_str) else { continue };
            match range(to, own, text) {
                Some(new) => print.insert(lines.into(), new.into()),
                None => print.shift_remove(lines),
            };
        }
        print.retain(|_, own| own.as_array().is_none_or(|areas| !areas.is_empty()));
        if print.is_empty() {
            part.shift_remove("print");
        }
    }
    for list in ["validation", "conditional"] {
        let Some(Value::Array(rules)) = part.get_mut(list) else { continue };
        rules.retain_mut(|rule| {
            rule.as_object_mut().is_none_or(|on| rule_follows(on, own, how, to))
        });
    }
    // Sizes belong to rows and columns, and stay when cells are cut from them.
    for list in ["rows", "columns"].into_iter().filter(|_| how == How::Lines) {
        let Some(Value::Array(bands)) = part.get_mut(list) else { continue };
        bands.retain_mut(|band| {
            let Some(text) = band.get("range").and_then(Value::as_str) else { return true };
            let (a, b) = text.split_once(':').unwrap_or((text, text));
            let Some(new) = range(to, own, &format!("{a}:{b}")) else { return false };
            let Some((a, b)) = new.split_once(':') else { return true };
            band["range"] = if a == b { a.into() } else { new.clone().into() };
            true
        });
        if bands.is_empty() {
            part.shift_remove(list);
        }
    }
}

/// A rule for a range, whose formulas are written for the first cell of it. False when the range is
/// gone.
fn rule_follows(on: &mut Json<String, Value>, own: Option<&str>, how: How, to: To) -> bool {
    let text = on.get("range").and_then(Value::as_str).unwrap_or_default().to_string();
    let Ok(over) = text.parse::<CellRange>() else { return true };
    let new = range(to, own, &text);
    if how != How::Sheets && new.is_none() {
        return false;
    }
    // How far the first cell that is left was from the first.
    let left = |mut lines: std::ops::RangeInclusive<u32>, name: &dyn Fn(u32) -> String| {
        let first = *lines.start();
        let there = |at: &u32| range(to, own, &format!("{0}:{0}", name(*at))).is_some();
        lines.find(there).map_or(0, |at| i64::from(at - first))
    };
    let (mut down, mut right) = (0, 0);
    if how == How::Lines {
        down = left(over.start.row..=over.end.row, &|row| row.to_string());
        right = left(over.start.col..=over.end.col, &sheet_model::address::col_name);
    }
    for key in ["formula", "value", "to"] {
        let formula = on.get(key).and_then(Value::as_str).filter(|text| text.starts_with('='));
        let Some(formula) = formula else { continue };
        let now = to(own, &shift(formula, down, right));
        // After a cut, the rule changes only when all of its cells would change alike.
        let (rows, cols) = (i64::from(over.rows()) - 1, i64::from(over.cols()) - 1);
        let whole = new.as_deref() != Some(&text);
        let alike = || shift(&to(own, &shift(formula, rows, cols)), -rows, -cols) == now;
        if how != How::Block || whole || alike() {
            on.insert(key.into(), now.into());
        }
    }
    if let Some(new) = new {
        on.insert("range".into(), new.into());
    }
    field(to, own, on, "source")
}
