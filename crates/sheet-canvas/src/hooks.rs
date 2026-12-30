//! The plugin's Claude Code hooks, run as `sheet-canvas-engine hook <event>` with the hook's JSON on
//! stdin. They read files only and never ask the running engine, so a hook answers in a moment
//! and works whether or not the canvas is open. What they print is told to Claude; with nothing worth
//! saying they print nothing.
//!
//! - `session-start` says when the canvas page is missing, and which workbooks have requests waiting.
//! - `prompt-submit` announces requests from the canvas, once per session and last comment.
//! - `listen` waits in the background and wakes Claude for a request from the canvas (`listen.rs`).
//! - `post-tool-use` says when a Write or Edit left a workbook's file that does not read.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use canvas_engine::asks::with_prompt;
use canvas_engine::docs::write_atomic;
use canvas_engine::process::Process;
use serde_json::{Value, json};
use sheet_live::comments;

use crate::converse::{comment_key, threads_on_disk};
use crate::{find_workbooks, listen, slashed, store};

/// The most hook input read. A Write carries the whole file it wrote.
const MAX_INPUT: u64 = 32 * 1024 * 1024;
/// The most characters of a path told in a sentence.
const MAX_NAME: usize = 120;
/// The sessions whose announcements are remembered.
const MAX_SESSIONS: usize = 8;
const STATE: &str = ".sheet-canvas";

/// Runs the hook named on the command line and prints its answer. A hook never fails the session:
/// input it cannot read is ignored.
pub fn main(event: &str, root: &Path, web: Option<&Path>) {
    let mut text = String::new();
    let _ = std::io::stdin().take(MAX_INPUT).read_to_string(&mut text);
    let input: Value = serde_json::from_str(&text).unwrap_or_default();
    if event.starts_with(listen::EVENT) {
        if let Some(text) = listen::main(event, &input, root) {
            // Claude Code wakes the session with what a hook says as it ends with this code.
            eprintln!("{text}");
            std::process::exit(2);
        }
        return;
    }
    if let Some(out) = run(event, &input, root, web) {
        println!("{out}");
    }
}

/// The hook's answer, if it has one.
pub fn run(event: &str, input: &Value, root: &Path, web: Option<&Path>) -> Option<Value> {
    match event {
        "session-start" => session_start(input, root, web),
        "prompt-submit" => {
            // With what the person asked on the page of all files, where no listener could tell of it.
            let home = Process::of_hook().and_then(|claude| with_prompt(root, &claude));
            let said = [announce(input, root, false), home].into_iter().flatten();
            let said = said.collect::<Vec<_>>().join("\n\n");
            (!said.is_empty()).then(|| context("UserPromptSubmit", &said))
        }
        "post-tool-use" => Some(context("PostToolUse", &edited(input, root)?)),
        _ => None,
    }
}

fn context(event: &str, text: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": text } })
}

fn session_start(input: &Value, root: &Path, web: Option<&Path>) -> Option<Value> {
    // Told afresh whatever this session heard before: a resumed or compacted one may have lost it.
    let waiting = announce(input, root, true);
    if web.is_some_and(|web| web.join("index.html").is_file()) {
        return Some(context("SessionStart", &waiting?));
    }
    let missing = "This sheet-canvas install is incomplete: the canvas page (`web/`) is missing. \
                   Reinstall or update the plugin.";
    let said: Vec<&str> = [Some(missing), waiting.as_deref()].into_iter().flatten().collect();
    let mut out = context("SessionStart", &said.join("\n"));
    out["systemMessage"] = missing.into();
    Some(out)
}

/// One sentence for each workbook with requests that this session has not heard of, or nothing. It says
/// where they are and not what they ask: `get_feedback` returns the words, marked with who wrote them.
fn announce(input: &Value, root: &Path, afresh: bool) -> Option<String> {
    let session = input["session_id"].as_str().unwrap_or_default();
    let file = root.join(STATE).join("announced.json");
    let mut sessions: Vec<(String, BTreeSet<String>)> = std::fs::read(&file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    let before = match sessions.iter().position(|(id, _)| id == session) {
        Some(at) => sessions.remove(at).1,
        None => BTreeSet::new(),
    };
    let (mut now, mut lines) = (BTreeSet::new(), Vec::new());
    let (read, failed) = listen::read_and_failed(root);
    let mut is_new = |key: String| {
        // One whose turn failed is told of once more.
        let again = failed.get(&key).map(|at| format!("{key} {at:?}"));
        let new = match &again {
            Some(again) => afresh || !before.contains(again),
            None => afresh || !before.contains(&key) && !read.contains(&key),
        };
        now.extend(again);
        now.insert(key);
        new
    };
    for path in find_workbooks(root).ok()?.0 {
        let (threads, problems) = threads_on_disk(&root.join(&path));
        let name = plain(&path);
        let mut unread = false;
        for why in problems {
            if is_new(format!("{path}#problem#{why}")) {
                // The reason can quote the file, which is anyone's words. get_feedback gives it.
                unread = true;
            }
        }
        if unread {
            lines.push(format!("Comments in `{name}` cannot all be read."));
        }
        let waiting = threads.iter().filter(|(_, thread)| comments::needs_claude(thread));
        let keys = waiting.filter_map(|(id, thread)| {
            comments::last(thread).map(|comment| comment_key(&path, id, comment))
        });
        match keys.filter(|key| is_new(key.clone())).count() {
            0 => {}
            1 => lines.push(format!("1 request from the canvas waits for you in `{name}`.")),
            n => lines.push(format!("{n} requests from the canvas wait for you in `{name}`.")),
        }
    }
    if now != before {
        // Keys of requests since answered go, so the file stays small.
        sessions.push((session.to_string(), now));
        let extra = sessions.len().saturating_sub(MAX_SESSIONS);
        sessions.drain(..extra);
        remember(root, &file, &sessions);
    }
    if lines.is_empty() {
        return None;
    }
    lines.push(
        "The sheet-canvas tool get_feedback returns them; each is answered with reply.".into(),
    );
    Some(lines.join("\n"))
}

/// Keeps what was announced. Failing to only means that it is announced again.
fn remember(root: &Path, file: &Path, sessions: &[(String, BTreeSet<String>)]) {
    let state = root.join(STATE);
    if std::fs::create_dir_all(&state).is_ok() {
        let _ = canvas_engine::lock::ensure_gitignore(&state);
        let _ = write_atomic(file, &serde_json::to_vec(sessions).unwrap_or_default());
    }
}

/// What is wrong with the workbook's file that Write or Edit just changed.
fn edited(input: &Value, root: &Path) -> Option<String> {
    let given = Path::new(input["tool_input"]["file_path"].as_str()?);
    let file = root.join(given).canonicalize().ok()?;
    let file = file.strip_prefix(root.canonicalize().ok()?).ok()?.to_path_buf();
    // The outermost folder ending in `.sheet` is the workbook, as `find_workbooks` sees it.
    let is_book = |part: &Path| part.extension().is_some_and(|end| end == "sheet");
    let folders: Vec<PathBuf> = file.parent()?.ancestors().map(Path::to_path_buf).collect();
    let book = folders.into_iter().rev().find(|folder| is_book(folder))?;
    let inside = slashed(file.strip_prefix(&book).ok()?);
    let name = plain(&slashed(&book));
    // What is wrong can quote the file, which may hold anyone's words.
    match store::problems_in(&root.join(&book)) {
        Ok(all) if !all.contains_key(&inside) => None,
        Ok(_) => Some(format!(
            "`{}` in `{name}` has lines or fields that do not read after this edit. The sheet-canvas \
             tool open_workbook lists them under `problems`.",
            plain(&inside)
        )),
        Err(_) => Some(format!(
            "`{name}` cannot be opened after this edit. The sheet-canvas tool open_workbook says why."
        )),
    }
}

/// A path as it may stand inside a sentence to Claude. Names can come from other people and hold line
/// breaks or backticks, which would let one pass for a message of the plugin's own.
pub(crate) fn plain(name: &str) -> String {
    // Marks that break a line, take no room or turn the direction of the text are no control
    // characters.
    let is_mark = |c: char| {
        matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    let is_plain = |c: &char| !c.is_control() && *c != '`' && !is_mark(*c);
    let mut out: String = name.chars().filter(is_plain).take(MAX_NAME).collect();
    if name.chars().count() > MAX_NAME {
        out.push('…');
    }
    out
}
