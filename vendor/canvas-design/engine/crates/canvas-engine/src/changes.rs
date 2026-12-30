//! Many changes from one file: a script writes what a tool of the canvas should do, a line for each call,
//! and one call runs them all. Claude then writes the script and not every row of it.
//!
//! This reads the file and holds each line to the schema of its tool, before anything is done. The canvas
//! runs them, since only it knows how to make all of them one step to undo, or one suggestion.
//!
//! ```text
//! {"tool": "write_range", "args": {"blocks": [{"at": "Plan!A1", "values": [["Month", "Sales"]]}]}}
//! ```

use std::io::Read as _;
use std::path::{Component, Path};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{ToolError, ToolSpec};

/// The largest file, in bytes, and the most lines with a change.
const LARGEST: u64 = 20 << 20;
const MOST: usize = 10_000;
/// How many lines an answer says something of.
const SAID: usize = 5;

/// One call of a tool, from one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The line it is on, from 1.
    pub line: usize,
    pub tool: String,
    /// An object, without what the call of the whole file says already.
    pub args: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    tool: String,
    #[serde(default)]
    args: Map<String, Value>,
}

/// The steps of `file`, a path in the project at `root`. `tools` are those that a file can run, and
/// `given` the arguments that the call of the whole file gives for all of them, such as `path`. What is
/// wrong is said by line, and then nothing should be done.
pub fn read(
    root: &Path,
    file: &str,
    tools: &[ToolSpec],
    given: &[&str],
) -> Result<Vec<Step>, ToolError> {
    let text = text_of(root, file)?;
    let (mut steps, mut wrong) = (Vec::new(), Vec::new());
    for (at, text) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        match step(at + 1, text, tools, given) {
            Ok(step) => steps.push(step),
            Err(why) => wrong.push(format!("Line {}: {why}", at + 1)),
        }
    }
    if !wrong.is_empty() {
        let more = match wrong.len().saturating_sub(SAID) {
            0 => String::new(),
            1 => "\nAnd 1 more line.".into(),
            n => format!("\nAnd {n} more lines."),
        };
        wrong.truncate(SAID);
        return Err(ToolError(format!("Nothing was changed.\n{}{more}", wrong.join("\n"))));
    }
    match steps.len() {
        0 => Err(ToolError(format!("Nothing was changed: `{file}` has no changes in it."))),
        n if n > MOST => Err(ToolError(format!(
            "Nothing was changed: `{file}` has {n} changes, and one file can have {MOST}. Put more into \
             each, such as a whole block of cells, or make several files."
        ))),
        _ => Ok(steps),
    }
}

fn text_of(root: &Path, file: &str) -> Result<String, ToolError> {
    let no = |why: String| ToolError(format!("Nothing was changed: {why}"));
    let relative = Path::new(file);
    let plain =
        relative.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    let whole = root.join(relative);
    // A link can lead out of the project as well.
    let inside = match (root.canonicalize(), whole.canonicalize()) {
        (Ok(root), Ok(whole)) => whole.starts_with(root),
        _ => true,
    };
    if !plain || !inside {
        return Err(no(format!(
            "`{file}` is not in the project. Write the file there and give its path from the project's folder."
        )));
    }
    let about = std::fs::metadata(&whole).map_err(|_| no(format!("there is no file `{file}`.")))?;
    if !about.is_file() {
        return Err(no(format!("`{file}` is not a file.")));
    }
    let mut bytes = Vec::new();
    let open = std::fs::File::open(&whole);
    let read = open.and_then(|open| open.take(LARGEST + 1).read_to_end(&mut bytes));
    read.map_err(|e| no(format!("`{file}` could not be read ({e}).")))?;
    if bytes.len() as u64 > LARGEST {
        return Err(no(format!("`{file}` is larger than {} MB.", LARGEST >> 20)));
    }
    String::from_utf8(bytes).map_err(|_| no(format!("`{file}` is not text in UTF-8.")))
}

fn step(line: usize, text: &str, tools: &[ToolSpec], given: &[&str]) -> Result<Step, String> {
    let form = r#"A line is one change, such as {"tool": "…", "args": {…}}."#;
    let Line { tool, args } =
        serde_json::from_str(text).map_err(|e| format!("it does not read ({e}). {form}"))?;
    let Some(spec) = tools.iter().find(|spec| spec.name == tool) else {
        let all: Vec<_> = tools.iter().map(|spec| format!("`{}`", spec.name)).collect();
        return Err(format!("`{tool}` cannot be run from a file. There is {}.", all.join(", ")));
    };
    if let Some(twice) = given.iter().find(|key| args.contains_key(**key)) {
        return Err(format!("leave out `{twice}`, which the call gives for the whole file."));
    }
    let args = Value::Object(args);
    if let Some(why) = spec.problem(&args) {
        let why = why.strip_prefix("Nothing was done. ").unwrap_or(&why);
        return Err(format!("{tool}: {why}"));
    }
    // `path` and the others are not missing, as the call has them.
    let needed = spec.input_schema["required"].as_array().into_iter().flatten();
    let mut needed = needed.filter_map(Value::as_str).filter(|key| !given.contains(key));
    if let Some(missing) = needed.find(|key| args.get(key).is_none_or(Value::is_null)) {
        return Err(format!("{tool}: `{missing}` is missing."));
    }
    Ok(Step { line, tool, args })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn tools() -> Vec<ToolSpec> {
        let schema = json!({ "type": "object", "required": ["path", "at"], "properties": {
            "path": { "type": "string" }, "at": { "type": "string" }, "size": { "type": "number" } } });
        vec![ToolSpec::new("write", "", schema.clone()), ToolSpec::new("fill", "", schema)]
    }

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("canvas-changes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read_text(name: &str, text: &str) -> Result<Vec<Step>, String> {
        let dir = folder(name);
        std::fs::write(dir.join("steps.jsonl"), text).unwrap();
        let out = read(&dir, "steps.jsonl", &tools(), &["path"]).map_err(|ToolError(why)| why);
        std::fs::remove_dir_all(dir).unwrap();
        out
    }

    #[test]
    fn each_line_is_a_step_and_empty_ones_count() {
        let text = "\u{feff}{\"tool\": \"write\", \"args\": {\"at\": \"A1\", \"size\": 2}}\r\n\n\
                    {\"tool\": \"fill\", \"args\": {\"at\": \"A2\"}}\n";
        let steps = read_text("steps", text).unwrap();
        let lines: Vec<_> = steps.iter().map(|step| (step.line, step.tool.as_str())).collect();
        assert_eq!(lines, [(1, "write"), (3, "fill")]);
        assert_eq!(steps[0].args, json!({ "at": "A1", "size": 2 }));
    }

    #[test]
    fn all_that_is_wrong_is_said_with_its_line() {
        let why = read_text(
            "wrong",
            concat!(
                "{\"tool\": \"write\", \"args\": {\"at\": 5}}\n",
                "{\"tool\": \"write\", \"args\": {\"size\": 5}}\n",
                "{\"tool\": \"undo\"}\n",
                "{\"tool\": \"write\", \"args\": {\"at\": \"A1\", \"path\": \"b\"}}\n",
                "nothing\n",
                "{\"tool\": \"write\", \"at\": \"A1\"}\n",
            ),
        )
        .unwrap_err();
        let lines: Vec<_> = why.lines().collect();
        assert_eq!(lines[0], "Nothing was changed.");
        assert_eq!(lines[1], "Line 1: write: `at` must be text.");
        assert_eq!(lines[2], "Line 2: write: `at` is missing.");
        assert_eq!(lines[3], "Line 3: `undo` cannot be run from a file. There is `write`, `fill`.");
        assert_eq!(lines[4], "Line 4: leave out `path`, which the call gives for the whole file.");
        assert!(lines[5].starts_with("Line 5: it does not read ("), "{why}");
        assert_eq!(lines[6], "And 1 more line.");
        assert!(read_text("empty", "\n \n").unwrap_err().contains("has no changes in it"));
    }

    #[test]
    fn only_a_file_of_the_project_is_read() {
        let (dir, out) = (folder("inside"), folder("outside"));
        let outside = out.join("steps.jsonl");
        std::fs::write(&outside, "{\"tool\": \"write\", \"args\": {\"at\": \"A1\"}}").unwrap();
        let says = |file: &str| read(&dir, file, &tools(), &["path"]).unwrap_err().0;
        assert!(says(outside.to_str().unwrap()).contains("is not in the project"));
        assert!(says("../steps.jsonl").contains("is not in the project"));
        assert!(says("steps.jsonl").contains("there is no file `steps.jsonl`"));
        assert!(says(".").contains("is not a file"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("link.jsonl")).unwrap();
            assert!(says("link.jsonl").contains("is not in the project"));
        }
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}
