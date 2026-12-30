//! Where Claude is in a workbook, for the pages that show it. It travels as the server's own presence
//! beside the document, and never reaches the files.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use canvas_engine::Engine;
use canvas_engine::docs::{LiveDoc, Presence, doc_key};
use canvas_engine::serde_json::{Map, Value, json};
use sheet_live::{Session, Target, draw, target};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::KIND;

/// How long Claude's place stays after a call. Calls take milliseconds, and a person reads slower.
const STAYS: Duration = Duration::from_secs(6);

/// What a call does, in a word, and the cells it is about.
pub fn place(session: &Session, tool: &str, args: &Value) -> Option<Value> {
    let texts = |list: &str, key: &str| -> Vec<String> {
        let items = args.get(list).and_then(Value::as_array).into_iter().flatten();
        items.filter_map(|item| Some(item.get(key)?.as_str()?.to_string())).collect()
    };
    let one = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string);
    let find = |text: String| target::resolve(session, &text).ok();
    let (doing, places): (&str, Vec<Target>) = match tool {
        "write_range" => {
            let blocks = args.get("blocks").and_then(Value::as_array).into_iter().flatten();
            ("Writing", blocks.filter_map(|block| written(session, block)).collect())
        }
        "fill" => {
            // `to` may leave the sheet out, since it is always the one of `from`.
            let over = one("from").and_then(find).zip(one("to"));
            let over =
                over.and_then(|(from, to)| target::resolve_on(session, &from.sheet, &to).ok());
            ("Filling", over.into_iter().collect())
        }
        "edit_rows" => {
            let line = args.get("rows").or_else(|| args.get("columns"))?;
            let line = line.as_str().map_or_else(|| line.to_string(), str::to_string);
            let doing = match args.get("action").and_then(Value::as_str) {
                Some("insert") => "Inserting at",
                Some("delete") => "Deleting",
                _ => "Moving",
            };
            let sheet = target::sheet(session, &one("sheet")?).ok()?;
            let both = if line.contains(':') { line } else { format!("{line}:{line}") };
            (doing, target::resolve_on(session, &sheet, &both).into_iter().collect())
        }
        "edit_sheet" => {
            let sheet = target::sheet(session, &one("sheet")?).ok()?;
            let status = format!("Arranging {}", session.sheet_name(&sheet));
            return Some(json!({ "status": status, "sheet": sheet }));
        }
        "sort_range" | "merge_cells" | "set_table" | "set_validation" | "set_rule" => {
            let doing = match tool {
                "sort_range" => "Sorting",
                "merge_cells" => "Merging",
                "set_table" => "Making a table of",
                "set_validation" => "Setting what goes in",
                _ => "Coloring",
            };
            let list = args.get("at").and_then(Value::as_array).into_iter().flatten();
            let list = list.filter_map(|at| Some(at.as_str()?.to_string()));
            let given = one("at").or_else(|| one("table"));
            (doing, given.into_iter().chain(list).filter_map(find).collect())
        }
        "run_changes" => {
            // Here `args` is the answer, as only that says where the lines of the file wrote.
            let list = args.get("changed").and_then(Value::as_array).into_iter().flatten();
            let list = list.filter_map(|at| Some(at.as_str()?.to_string()));
            ("Changing", list.filter_map(find).collect())
        }
        "set_style" => {
            ("Formatting", texts("cells", "range").into_iter().filter_map(find).collect())
        }
        "name_range" => ("Naming", texts("names", "ref").into_iter().filter_map(find).collect()),
        "add_pivot" => ("Summarising", one("at").and_then(find).into_iter().collect()),
        "read_range" => ("Reading", one("range").and_then(find).into_iter().collect()),
        "look" => {
            let text = one("range").unwrap_or_default();
            if let Some(id) = draw::board_meant(session, &text, one("tile").is_some()) {
                let status = format!("Looking at {}", session.sheet_name(&id));
                return Some(json!({ "status": status, "sheet": id }));
            }
            ("Looking at", find(text).into_iter().collect())
        }
        "explain" => ("Explaining", one("cell").and_then(find).into_iter().collect()),
        "trace" => ("Tracing", one("range").and_then(find).into_iter().collect()),
        "audit" => ("Checking", one("range").and_then(find).into_iter().collect()),
        // About a whole sheet, or none yet.
        "add_chart" => return Some(json!({ "status": "Drawing a chart" })),
        "add_dashboard" | "set_filter" => {
            let doing = if tool == "set_filter" { "Filtering" } else { "Laying out" };
            let given = one("sheet").unwrap_or_default();
            let named = |id: &&String| {
                **id == given || session.sheet_name(id).to_lowercase() == given.to_lowercase()
            };
            return Some(match session.order().iter().find(named) {
                Some(id) => json!({
                    "status": format!("{doing} {}", session.sheet_name(id)), "sheet": id,
                }),
                None => json!({ "status": format!("{doing} a dashboard") }),
            });
        }
        _ => return None,
    };
    // One outline holds what is on the first sheet that the call names.
    let first = places.first().map(|at| at.sheet.clone());
    let on_it = places.into_iter().filter(|at| Some(&at.sheet) == first.as_ref());
    let whole = on_it.map(|at| at.range).reduce(|a, b| CellRange {
        start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    });
    let (Some(sheet), Some(range)) = (first, whole) else {
        let what = if tool == "audit" { "the numbers" } else { "the workbook" };
        return Some(json!({ "status": format!("{doing} {what}") }));
    };
    let address = session.address(&sheet, range);
    Some(json!({
        "status": format!("{doing} {address}"),
        "sheet": sheet,
        "range": {
            "top": range.start.row, "left": range.start.col,
            "bottom": range.end.row, "right": range.end.col,
        },
    }))
}

/// The cells that a block of `write_range` covers: the range it names, or as many as it has values.
fn written(session: &Session, block: &Value) -> Option<Target> {
    let at = target::resolve(session, block.get("at")?.as_str()?).ok()?;
    let len = |list: &Vec<Value>| u32::try_from(list.len()).unwrap_or(u32::MAX).max(1);
    let (rows, cols) = match block.get("values").and_then(Value::as_array) {
        Some(rows) if rows.iter().any(Value::is_array) => {
            let wide = rows.iter().filter_map(Value::as_array).map(len).max();
            (len(rows), wide.unwrap_or(1))
        }
        Some(row) => (1, len(row)),
        None => (1, 1),
    };
    let CellRange { start, end } = at.range;
    let end = CellPos::new(
        end.row.max(start.row.saturating_add(rows - 1)).min(MAX_ROWS),
        end.col.max(start.col.saturating_add(cols - 1)).min(MAX_COLS),
    );
    Some(Target { range: CellRange { start, end }, ..at })
}

/// Shows a place on every page of a workbook, for a few seconds.
pub fn show(engine: &Arc<Engine>, path: &str, place: Option<Value>) {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let Some(place) = place.filter(|_| engine.has_page()) else { return };
    let Some(live) = engine.docs.get(&doc_key(KIND, path)) else { return };
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    change(&live, false, |state| {
        state.insert("claude".into(), place);
        state.insert("call".into(), call.into());
    });
    tokio::spawn(async move {
        tokio::time::sleep(STAYS).await;
        leave(&live, call);
    });
}

/// Takes the place of a call away, unless another call has shown one since.
fn leave(live: &LiveDoc, call: u64) {
    change(live, false, |state| {
        if state.get("call").is_some_and(|last| *last == call) {
            state.remove("claude");
            state.remove("call");
        }
    });
}

/// Says whether Claude listens for questions on the page, and the threads whose question it has read.
/// A page forgets a presence after 30 seconds, so it is sent `again` before that.
pub fn hears(live: &LiveDoc, hears: bool, seen: &[String], again: bool) {
    change(live, again, |state| {
        state.insert("hears".into(), hears.into());
        state.insert("seen".into(), seen.into());
    });
}

/// Changes the engine's own presence, which holds what several parts of it say. It is sent only when it
/// is another one, or `again`.
fn change(live: &LiveDoc, again: bool, change: impl FnOnce(&mut Map<String, Value>)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let presence = live.awareness();
    let was: Option<Map<String, Value>> = presence.state(presence.client_id());
    let mut now = was.clone().unwrap_or_default();
    change(&mut now);
    if now.is_empty() && was.is_some() {
        presence.clean_local_state();
    } else if !now.is_empty() && (again || was.as_ref() != Some(&now)) {
        // It can only fail for what is no JSON.
        let _ = presence.set_local_state(now);
    }
}

/// Whether a page has the workbook open. Each says its time zone.
pub fn is_open(presence: &Presence) -> bool {
    presence.iter().any(|(_, state)| {
        let value =
            state.data.as_deref().and_then(|data| canvas_engine::serde_json::from_str(data).ok());
        value.is_some_and(|value: Value| value.get("timezone").is_some())
    })
}

/// The time zone of the person who looked at the workbook last, by its IANA name.
pub fn timezone(presence: &Presence) -> Option<String> {
    let states = presence.iter();
    let zones = states.filter_map(|(_, state)| {
        let value: Value = canvas_engine::serde_json::from_str(state.data.as_deref()?).ok()?;
        let zone = value.get("timezone")?.as_str()?.to_string();
        let at = value.get("selection").and_then(|s| s.get("at")?.as_u64()).unwrap_or(0);
        sheet_calc::Engine::knows_timezone(&zone).then_some((at, zone))
    });
    zones.max().map(|(_, zone)| zone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_engine::yrs::{Doc, Transact};
    use sheet_kit::SheetKit;
    use sheet_live::nocalc::NoCalc;
    use sheet_live::wire::{self, Files, Wire};
    use sheet_model::cells::SheetCells;

    #[test]
    fn a_call_says_where_it_works() {
        let Value::Object(book) = json!({"version": 1, "sheets": [{"id": "plan"}]}) else {
            unreachable!()
        };
        let mut files = Files { book, ..Files::default() };
        files.sheets.insert("plan".into(), SheetCells::read("# sheet: Plan\nA1 1\n").0);
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session = Session::new("t", SheetKit::neutral(), Box::new(NoCalc::default()));
        session.sync(&doc);

        let blocks = json!({"blocks": [{"at": "B2", "values": [[1, 2], [3]]}, {"at": "Plan!A5", "values": 1}]});
        let shown = place(&session, "write_range", &blocks).unwrap();
        assert_eq!(shown["status"], "Writing Plan!A2:C5");
        assert_eq!(shown["range"], json!({"top": 2, "left": 1, "bottom": 5, "right": 3}));
        let fill = place(&session, "fill", &json!({"from": "Plan!B2", "to": "B2:D2"})).unwrap();
        assert_eq!(fill["status"], "Filling Plan!B2:D2");
        let audit = place(&session, "audit", &json!({})).unwrap();
        assert_eq!(audit, json!({ "status": "Checking the numbers" }));
        let filter = place(&session, "set_filter", &json!({"sheet": "plan"})).unwrap();
        assert_eq!(filter, json!({ "status": "Filtering Plan", "sheet": "plan" }));
        let filter = place(&session, "set_filter", &json!({})).unwrap();
        assert_eq!(filter, json!({ "status": "Filtering a dashboard" }));
        assert_eq!(place(&session, "list_kits", &json!({})), None);
    }
}
