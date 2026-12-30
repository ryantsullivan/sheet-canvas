//! `run_changes`: runs several calls as one change or one suggestion, from the call itself or from a file
//! that a script wrote.

use std::sync::Arc;

use canvas_engine::serde_json::{Value, json};
use canvas_engine::tools::arg_str;
use canvas_engine::yrs::{Transact, TransactionMut};
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec, changes};
use sheet_live::Session;
use sheet_live::many::{self, Step};
use sheet_live::route::{self, Call, Kind};

use crate::tools::{self, ORIGIN_CLAUDE, book_path, object, path_schema, refused, version_schema};
use crate::{SheetModule, blocking, converse, presence};

pub const NAME: &str = "run_changes";

/// What the call gives for all its changes.
const GIVEN: [&str; 5] = ["path", "version", "mode", "reason", "batch"];

pub fn spec() -> ToolSpec {
    ToolSpec::new(
        NAME,
        "Run several changes as one: all of them land or none, as one suggestion or one step to undo, with one answer. Use it whenever you know the next few calls: to build a sheet, give its cells, tables, choices, rules and layout in one go. Each change sees what the ones before it did, so end with a layout of `\"columns\": \"fit\"`. A refusal names the change. For hundreds of rows, or the same change in many places, write a script that writes a `file` instead. For data that stays in its file, link_data is better.",
        object(
            json!({
                "path": path_schema(),
                "version": version_schema(),
                "changes": {
                    "type": "array",
                    "items": object(
                        json!({
                            "tool": { "type": "string", "enum": tools::FROM_FILE },
                            "args": { "type": "object", "description": "What the tool takes, without path, version, mode, reason and batch." }
                        }),
                        &["tool", "args"],
                    ),
                    "description": "The calls, in order: [{\"tool\": \"write_range\", \"args\": {\"blocks\": [{\"at\": \"Prices!A1\", \"values\": [[\"Code\", \"Price\"]]}]}}, {\"tool\": \"set_style\", \"args\": {\"layout\": [{\"sheet\": \"Prices\", \"columns\": \"fit\"}]}}]."
                },
                "file": { "type": "string", "description": "In place of `changes`: a file from the project's folder with one of them on each line, as JSON, such as `.sheet-canvas/changes.jsonl`, which Git leaves out." }
            }),
            &["path", "version"],
        ),
    )
}

/// The steps that the call itself gives. `changes::read` holds the lines of a file to the same.
fn steps_in(all: Vec<Value>, specs: &[ToolSpec]) -> Result<Vec<changes::Step>, ToolError> {
    let (mut steps, mut wrong) = (Vec::new(), Vec::new());
    for (line, change) in (1..).zip(all) {
        match step(line, change, specs) {
            Ok(step) => steps.push(step),
            Err(why) => wrong.push(format!("Change {line}: {why}")),
        }
    }
    if !wrong.is_empty() {
        return Err(ToolError(format!("Nothing was changed.\n{}", wrong.join("\n"))));
    }
    if steps.is_empty() {
        return Err(ToolError("Nothing was changed: `changes` is empty.".into()));
    }
    Ok(steps)
}

fn step(line: usize, change: Value, specs: &[ToolSpec]) -> Result<changes::Step, String> {
    let name = change["tool"].as_str().unwrap_or_default().to_string();
    let Some(spec) = specs.iter().find(|spec| spec.name == name) else {
        let all = tools::FROM_FILE.join(", ");
        return Err(format!("`{name}` cannot be one of several changes. There is {all}."));
    };
    let args = change["args"].clone();
    if let Some(twice) = GIVEN.iter().find(|key| args.get(**key).is_some()) {
        return Err(format!("leave out `{twice}`, which the call gives for all of them."));
    }
    if let Some(why) = spec.problem(&args) {
        let why = why.strip_prefix("Nothing was done. ").unwrap_or(&why);
        return Err(format!("{name}: {why}"));
    }
    let needed = spec.input_schema["required"].as_array().into_iter().flatten();
    let mut needed = needed.filter_map(Value::as_str).filter(|key| !GIVEN.contains(key));
    if let Some(missing) = needed.find(|key| args.get(key).is_none_or(Value::is_null)) {
        return Err(format!("{name}: `{missing}` is missing."));
    }
    Ok(changes::Step { line, tool: name, args })
}

impl SheetModule {
    pub(crate) async fn run_changes(
        &self,
        engine: &Arc<Engine>,
        mut args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(&args, "path")?)?;
        let own = args.as_object_mut().expect("an argument was read from it");
        own.shift_remove("path");
        let file = own.shift_remove("file").filter(|file| !file.is_null());
        let here = own.shift_remove("changes").filter(|all| !all.is_null());
        let call = Call::read(Kind::Content, own, converse::stamp()).map_err(refused)?;
        let specs = tools::specs();
        let runs = |spec: &ToolSpec| tools::FROM_FILE.contains(&spec.name.as_str());
        let specs: Vec<ToolSpec> = specs.into_iter().filter(runs).collect();
        let root = self.root.clone();
        let (from, steps) = match (here, file) {
            (Some(Value::Array(all)), None) => (many::From::Call, steps_in(all, &specs)?),
            (None, Some(Value::String(file))) => {
                let read = blocking(move || changes::read(&root, &file, &specs, &GIVEN)).await??;
                (many::From::File, read)
            }
            _ => {
                return Err(ToolError("Nothing was changed: give `changes`, or a `file`.".into()));
            }
        };
        let steps: Vec<Step> = steps
            .into_iter()
            .map(|step| Step {
                from,
                line: step.line,
                tool: tools::writes(&step.tool).expect("only these are read from a file").0,
                name: step.tool,
                args: step.args,
            })
            .collect();
        let (out, place) = self
            .on(engine, &path, move |session, live| {
                let mut txn = live.doc().transact_mut_with(ORIGIN_CLAUDE);
                let run = |session: &mut Session, txn: &mut TransactionMut<'_>, call: &Call, _| {
                    many::run_changes(session, txn, call, &steps)
                };
                let out =
                    route::land(session, &mut txn, run, &call, Value::Null).map_err(refused)?;
                let place = presence::place(session, NAME, &out);
                Ok((out, place))
            })
            .await?;
        presence::show(engine, &path, place);
        Ok(self.saved(engine, &path, out).await)
    }
}
