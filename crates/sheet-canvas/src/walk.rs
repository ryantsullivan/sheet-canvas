//! The tool that walks a person through a workbook. What it does is in `sheet_live::walk`.

use std::sync::Arc;

use canvas_engine::tools::arg_str;
use canvas_engine::yrs::Transact;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec, encode_query};
use serde_json::{Value, json};
use sheet_live::walk;

use crate::tools::{ORIGIN_CLAUDE, book_path, object, path_schema, refused};
use crate::{SheetModule, converse, presence};

pub const NAME: &str = "walk_through";

pub fn spec() -> ToolSpec {
    ToolSpec::new(
        NAME,
        "Walk the person through the workbook on their screen: each stop lights up cells, a chart or a tile and shows your words on a card, and they step through. Use it when they ask where something is, how a figure comes about or to be shown round, also for one stop, and not to report your own edits. A new one replaces the last. When `shown` is true, say in a line that it is on the canvas and do not repeat the stops. When it is false, give them the `canvas` link, which opens it, or the stops in words.",
        object(
            json!({
                "path": path_schema(),
                "stops": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 30,
                    "description": "In order, ending on what matters most.",
                    "items": object(
                        json!({
                            "at": { "type": ["string", "array"], "items": { "type": "string" }, "description": "What lights up: a range, name or table, `chart:<id>` or `tile:<sheet id>/<tile id>`, or a list of them on one sheet." },
                            "say": { "type": "string", "maxLength": 600, "description": "One idea in at most 25 words, the point first, with things by their labels. `[growth rate](Inputs!B2)` shows that cell's value beside the words, so leave out values and addresses." }
                        }),
                        &["at", "say"],
                    )
                },
                "name": { "type": "string", "description": "Only when the person wants to keep it: saves it in the workbook under this name, for anyone to take again. Without `stops`, shows the one that is kept." },
                "remove": { "type": "boolean", "description": "Deletes the kept one of this name." }
            }),
            &["path"],
        ),
    )
}

impl SheetModule {
    pub(crate) async fn walk_through(
        &self,
        engine: &Arc<Engine>,
        mut args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(&args, "path")?)?;
        if let Some(args) = args.as_object_mut() {
            args.shift_remove("path");
            args.shift_remove("version");
        }
        let is_kept = args.get("name").is_some();
        let made = self.on(engine, &path, move |session, live| {
            let mut txn = live.doc().transact_mut_with(ORIGIN_CLAUDE);
            let out = walk::walk_through(session, &mut txn, &converse::stamp(), args);
            let mut out = out.map_err(refused)?;
            if out.get("removed").is_none() {
                out["shown"] = presence::is_open(live.awareness()).into();
            }
            Ok(out)
        });
        let mut out = made.await?;
        if out["shown"] == false && engine.has_page() {
            out["canvas"] = engine.link(&format!("sheet={}", encode_query(&path))).into();
        }
        Ok(match is_kept {
            true => self.saved(engine, &path, out).await,
            false => ToolOutput::json(out),
        })
    }
}
