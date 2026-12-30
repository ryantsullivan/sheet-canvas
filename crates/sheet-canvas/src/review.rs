//! The suggestions on a workbook: listed, taken or left when the person says so in the session, and
//! the switch for how Claude's changes land.

use std::sync::Arc;

use canvas_engine::tools::{arg_opt_str, arg_str};
use canvas_engine::yrs::Transact;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec};
use serde_json::{Value, json};
use sheet_live::build::{self, MOST_ANSWERED};
use sheet_live::suggest::{Impact, Open, Part, Pick};
use sheet_live::{Session, back, comments, route, target};

use crate::SheetModule;
use crate::tools::{ORIGIN_CLAUDE, book_path, object, path_schema, refused};

pub const TOOLS: [&str; 4] = ["list_suggestions", "resolve_suggestion", "undo_change", "set_mode"];

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec::new(
            "list_suggestions",
            "The open suggestions on a workbook, oldest first: each with its reason, its batch, its changes (key and place), and why a change can no longer be taken when the workbook moved on since. Also what they do together to the watched outputs.",
            object(json!({ "path": path_schema() }), &["path"]),
        )
        .read_only(),
        ToolSpec::new(
            "resolve_suggestion",
            "Accept or reject suggestions: one by `id`, or every suggestion of a `batch`; `key` or `range` takes or leaves a part of it. Only when the person asks in this session; they normally do this in the canvas.",
            object(
                json!({
                    "path": path_schema(),
                    "action": { "type": "string", "enum": ["accept", "reject"] },
                    "id": { "type": "string" },
                    "batch": { "type": "string" },
                    "key": { "type": "string", "description": "One change of the suggestion, as list_suggestions names it." },
                    "range": { "type": "string", "description": "Only these cells of it, such as `Plan!B4:B6`." }
                }),
                &["path", "action"],
            ),
        ),
        ToolSpec::new(
            "undo_change",
            "Take back something you did: a change you made directly, by the `version` that came with it, or a suggestion of yours that is still open. Later direct changes go back first, the last one before the others. What someone else changed since stays. Use it when a change was wrong, instead of writing the old values again.",
            object(
                json!({
                    "path": path_schema(),
                    "version": { "type": "string", "description": "The one in the answer to the change." },
                    "suggestion": { "type": "string", "description": "Or the id of your suggestion." }
                }),
                &["path"],
            ),
        ),
        ToolSpec::new(
            "set_mode",
            "Switch how your changes land in this workbook: auto (direct while you build a new sheet, suggestions once a sheet has content or the workbook is in review), suggest (always suggestions) or direct. Only when the person asks you to in this session; they normally set it in the canvas.",
            object(
                json!({
                    "path": path_schema(),
                    "mode": { "type": "string", "enum": ["auto", "suggest", "direct"] }
                }),
                &["path", "mode"],
            ),
        ),
    ]
}

/// A suggestion as Claude reads it.
fn describe(session: &Session, open: &Open) -> Value {
    let changes = open.changes.iter().take(MOST_ANSWERED).map(|fit| {
        let mut out = json!({ "key": fit.key, "place": fit.change.place(session) });
        if let Some(why) = &fit.stale {
            out["stale"] = why.as_str().into();
        }
        out
    });
    let mut out = json!({
        "id": open.id,
        "reason": open.reason,
        "author": comments::shown_name(&open.author),
        "changes": changes.collect::<Vec<_>>(),
    });
    if open.changes.len() > MOST_ANSWERED {
        out["moreChanges"] = (open.changes.len() - MOST_ANSWERED).into();
        // Which are out of date matters more than which are there.
        let stale = open.changes.iter().filter(|fit| fit.stale.is_some()).count();
        out["staleChanges"] = stale.into();
    }
    if let Some(batch) = &open.batch {
        out["batch"] = batch.as_str().into();
    }
    out
}

fn effect(impact: &Impact) -> Value {
    let moved = |list: &[sheet_live::Moved]| -> Vec<Value> {
        let shown = list.iter();
        shown
            .map(|m| json!({ "output": m.name, "from": m.shown_before, "to": m.shown_after }))
            .collect()
    };
    let mut out = json!({ "watchedMoved": moved(&impact.watched) });
    if !impact.outputs.is_empty() {
        out["outputsMoved"] = moved(&impact.outputs).into();
    }
    if !impact.results.is_empty() {
        out["resultsMoved"] =
            json!({ "count": impact.results_count, "first": moved(&impact.results) });
    }
    for (key, cells) in [("failingChecks", &impact.checks), ("newErrors", &impact.errors)] {
        if cells.count > 0 {
            out[key] = json!({ "count": cells.count, "first": cells.first });
        }
    }
    if let Some(problem) = &impact.problem {
        out["notCalculated"] = problem.as_str().into();
    }
    out
}

/// The suggestions a call names, and which part of them.
fn picks(session: &Session, open: &[Open], args: &Value) -> Result<Vec<Pick>, ToolError> {
    let part = match (arg_opt_str(args, "key"), arg_opt_str(args, "range")) {
        (None, None) => Part::All,
        (Some(key), None) => Part::Key(key.to_string()),
        (None, Some(range)) => Part::Range(target::resolve(session, range).map_err(refused)?),
        _ => return Err(ToolError::new("Give `key` or `range`, not both.")),
    };
    let named: Vec<&Open> = match (arg_opt_str(args, "id"), arg_opt_str(args, "batch")) {
        (Some(id), None) => open.iter().filter(|open| open.id == id).collect(),
        (None, Some(batch)) => {
            open.iter().filter(|open| open.batch.as_deref() == Some(batch)).collect()
        }
        _ => return Err(ToolError::new("Give `id` or `batch`, one of the two.")),
    };
    if named.is_empty() {
        return Err(ToolError::new(
            "There is no such open suggestion; list_suggestions lists them.",
        ));
    }
    if let Part::Key(key) = &part
        && !matches!(&named[..], [only] if only.changes.iter().any(|fit| fit.key == *key))
    {
        return Err(ToolError::new(
            "`key` names one change of one suggestion; list_suggestions lists them. Give its `id`.",
        ));
    }
    Ok(named.into_iter().map(|open| Pick { id: open.id.clone(), part: part.clone() }).collect())
}

impl SheetModule {
    pub(crate) async fn review(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        if name == "list_suggestions" {
            let list = self.on(engine, &path, |session, _| {
                let open = session.suggestions();
                let picks: Vec<Pick> = open.iter().map(|open| Pick::all(&open.id)).collect();
                let mode = session.files().book.get("mode").and_then(Value::as_str);
                let mut out = json!({
                    "version": session.version(),
                    "mode": mode.unwrap_or("auto"),
                    "suggestions": open.iter().map(|open| describe(session, open)).collect::<Vec<_>>(),
                });
                if !picks.is_empty() {
                    out["together"] = effect(&session.preview(&picks).map_err(refused)?);
                }
                Ok(out)
            });
            return Ok(ToolOutput::json(list.await?));
        }
        let undo = name == "undo_change";
        let (mut args, mode) = (args.clone(), name == "set_mode");
        let done = self.on(engine, &path, move |session, live| {
            route::not_approved(session).map_err(refused)?;
            let mut txn = live.doc().transact_mut_with(ORIGIN_CLAUDE);
            if undo {
                if let Some(args) = args.as_object_mut() {
                    args.shift_remove("path");
                }
                return back::undo_change(session, &mut txn, args).map_err(refused);
            }
            if mode {
                let mode = arg_str(&args, "mode")?;
                if !["auto", "suggest", "direct"].contains(&mode) {
                    return Err(ToolError::new("`mode` is auto, suggest or direct."));
                }
                let set = session.change(&mut txn, |draft| {
                    draft.book.insert("mode".into(), mode.into());
                    Ok(())
                });
                set.map_err(refused)?;
                return Ok(json!({ "version": session.version(), "mode": mode }));
            }
            let take = match arg_str(&args, "action")? {
                "accept" => true,
                "reject" => false,
                other => {
                    let why = format!("`action` is accept or reject, not `{other}`.");
                    return Err(ToolError::new(why));
                }
            };
            let picks = picks(session, &session.suggestions(), &args)?;
            let done = session.settle(&mut txn, &picks, take).map_err(refused)?;
            if take && !done.done.is_empty() {
                session.sign(&mut txn);
            }
            let settled = done.done.iter().map(|(id, key)| json!({ "id": id, "key": key }));
            let skipped = done.skipped.iter();
            let skipped =
                skipped.map(|(id, key, why)| json!({ "id": id, "key": key, "why": why }));
            let moved = done.moved.iter();
            let moved = moved
                .map(|m| json!({ "output": m.name, "from": m.shown_before, "to": m.shown_after }));
            let mut out = json!({
                "version": session.version(),
                "done": settled.collect::<Vec<_>>(),
                "open": session.suggestions().iter().map(|open| describe(session, open)).collect::<Vec<_>>(),
            });
            for (key, list) in
                [("skipped", skipped.collect::<Vec<_>>()), ("watchedMoved", moved.collect())]
            {
                if !list.is_empty() {
                    out[key] = list.into();
                }
            }
            build::add_errors(session, &mut out);
            Ok(out)
        });
        let out = done.await?;
        Ok(self.saved(engine, &path, out).await)
    }
}
