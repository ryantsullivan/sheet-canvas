//! The listening hook. In the background (`asyncRewake`), it waits for a comment that a person sends
//! to Claude in this session's page, then exits with code 2, which wakes the session even when it is
//! idle. Claude Code starts one with the session, with each prompt and when a turn ends, so listening
//! needs no command. The canvas's own tools start one too, so a turn that is interrupted leaves the
//! session listening.
//!
//! One listener runs for each Claude process, and a newer one takes over from an older one. Its file,
//! `listeners/<Claude's process>.json` in the canvas's own folder, also holds what it has woken Claude
//! for, so no request wakes Claude twice. The next prompt still tells of one that was not answered.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use canvas_engine::asks::Listening;
use canvas_engine::docs::write_atomic;
use canvas_engine::process::Process;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::posted::{PostedFile, Request, posted_file};

/// How often it looks. A request counts once two looks in a row find the same ones, so several
/// comments sent together wake Claude once.
const LOOK: Duration = Duration::from_millis(700);
/// How long an engine can take to start.
const STARTING: Duration = Duration::from_secs(30);

#[derive(Default, Serialize, Deserialize)]
struct Listener {
    /// The process that listens, by its name, or nothing when none does.
    process: String,
    /// The keys of the requests that Claude was woken for and that still wait.
    woken: BTreeSet<String>,
}

/// Wait for a request, and return what to tell Claude, or nothing when this listener is not needed.
/// `input` is the hook's, and `wake` words what Claude is told of the requests. The hook then prints that
/// on stderr and ends with code 2. A request from the home page is returned as well, with words of its own.
/// `state_dir` is the canvas's own folder in the project's.
pub fn listen(
    input: &Value,
    state_dir: &Path,
    wake: impl FnOnce(&[Request]) -> String,
) -> Option<String> {
    listen_as(session()?, input, state_dir, wake)
}

/// The Claude session of this hook, if it can be woken.
fn session() -> Option<Process> {
    let claude = Process::of_hook()?;
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let args = claude.args();
    let attended = env("CLAUDE_CODE_SESSION_ATTENDED") == "1";
    let ci = env("CI") == "true" || env("GITHUB_ACTIONS") == "true";
    stays_open(&env("CLAUDE_CODE_ENTRYPOINT"), attended, ci, args.as_deref()).then_some(claude)
}

fn listen_as(
    claude: Process,
    input: &Value,
    state_dir: &Path,
    wake: impl FnOnce(&[Request]) -> String,
) -> Option<String> {
    let posted = posted_file(state_dir, &claude);
    let file = state_dir.join(format!("listeners/{claude}.json"));
    let me = Process::find(std::process::id())?.to_string();
    std::fs::create_dir_all(file.parent()?).ok()?;
    canvas_engine::lock::ensure_gitignore(state_dir).ok()?;
    for folder in ["posted", "listeners"] {
        prune(&state_dir.join(folder));
    }
    {
        let _lock = lock(&file)?;
        let before: Listener = read(&file).unwrap_or_default();
        if input["hook_event_name"] == "PostToolUse" && is_running(&before.process) {
            return None;
        }
        write(&file, &Listener { process: me.clone(), woken: before.woken })?;
    }

    let mut home = Listening::new(state_dir.parent()?, &claude, input);
    let mut last: Vec<Request> = Vec::new();
    while claude.is_running() {
        // What cannot be read now says nothing of what waits, so it is looked at again.
        let Some(waiting) = read_posted(&posted) else {
            std::thread::sleep(LOOK);
            continue;
        };
        {
            let _lock = lock(&file)?;
            let mut listener: Listener = read(&file).filter(|l: &Listener| l.process == me)?;
            let before = listener.woken.len();
            // One that stopped waiting and waits again is new.
            listener.woken.retain(|key| waiting.iter().any(|r| r.key == *key));
            let fresh: Vec<_> =
                waiting.into_iter().filter(|r| !listener.woken.contains(&r.key)).collect();
            if !fresh.is_empty() && fresh == last {
                listener.woken.extend(fresh.iter().map(|r| r.key.clone()));
                // One that cannot be noted would wake Claude again and again.
                write(&file, &Listener { process: String::new(), ..listener })?;
                return Some(wake(&fresh));
            }
            if listener.woken.len() != before {
                write(&file, &listener)?;
            }
            last = fresh;
            if let Some(asked) = home.heard() {
                // It is noted as told already, so Claude hears of it whatever happens to this file.
                let _ = write(&file, &Listener { process: String::new(), ..listener });
                return Some(asked);
            }
        }
        std::thread::sleep(LOOK);
    }
    prune(&state_dir.join("listeners"));
    None
}

/// The same for a canvas that does not wake Claude itself, or does so with a hook of another kind: it waits
/// only for requests from the home page of the project in `root`. Canvases that do so share one listener.
pub fn listen_home(input: &Value, root: &Path) -> Option<String> {
    let claude = session()?;
    // The engine starts beside the session and makes the folder. This leaves nothing in a project without.
    let state_dir = root.join(".canvas-engine");
    let until = Instant::now() + STARTING;
    while !state_dir.is_dir() {
        if Instant::now() > until || !claude.is_running() {
            return None;
        }
        std::thread::sleep(LOOK);
    }
    listen_as(claude, input, &state_dir, |_| String::new())
}

/// Whether a hook listens for the Claude process `claude`, and the requests that it was woken for.
pub(crate) fn listening(state_dir: &Path, claude: &Process) -> (bool, BTreeSet<String>) {
    let file = state_dir.join(format!("listeners/{claude}.json"));
    let listener: Listener = read(&file).unwrap_or_default();
    (is_running(&listener.process), listener.woken)
}

/// Held while the file is read and written, so an older listener that wakes Claude and a newer one
/// that takes over do not undo each other. Some file systems know no locks, and there it goes on without.
fn lock(file: &Path) -> Option<File> {
    let held = File::create(file.with_extension("lock")).ok()?;
    let _ = held.lock();
    Some(held)
}

/// Whether Claude Code stays open after a turn, so that it can be woken. Desktop apps, editors and
/// background sessions do. A run that ends with its answer would wait for the listener, and so would
/// a program that sends one message, which cannot be told from one that sends more: there the
/// requests wait for the next prompt.
fn stays_open(entry: &str, attended: bool, ci: bool, args: Option<&[String]>) -> bool {
    let args = args.unwrap_or_default();
    let has = |name: &str| args.iter().any(|arg| arg == name);
    let streams = has("--input-format=stream-json")
        || args.windows(2).any(|pair| pair == ["--input-format", "stream-json"]);
    // First, since a run started from an attended session can inherit what says so.
    if !streams && (has("-p") || has("--print")) {
        return false;
    }
    if has("--sdk-url") || args.iter().any(|arg| arg.starts_with("--sdk-url=")) {
        return true;
    }
    // Claude Code itself changes `cli` to `sdk-cli` in print mode.
    entry.is_empty() || entry == "cli" || attended || !(entry.starts_with("sdk") || ci)
}

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The requests in the running engine's page, of which there are none before it has written its file. None
/// when the file cannot be read, as for a moment on Windows while it is replaced.
fn read_posted(file: &Path) -> Option<Vec<Request>> {
    let bytes = match std::fs::read(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        read => read.ok()?,
    };
    let posted: PostedFile = serde_json::from_slice(&bytes).ok()?;
    Some(if is_running(&posted.engine) { posted.requests } else { Vec::new() })
}

/// Whether the process that wrote itself as `name` still runs.
fn is_running(name: &str) -> bool {
    !name.is_empty() && !Process::has_ended(name)
}

fn write(file: &Path, listener: &Listener) -> Option<()> {
    write_atomic(file, &serde_json::to_vec(listener).ok()?).ok()
}

/// Remove the files of Claude processes that have ended.
fn prune(folder: &Path) {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let ended = |file: &PathBuf| {
        // Up to the first dot, since a file being written has a longer name.
        let name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        Process::has_ended(name.split('.').next().unwrap_or_default())
    };
    for file in files.filter(ended) {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_read_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("posted.json");
        assert_eq!(read_posted(&file), Some(Vec::new()));
        std::fs::write(&file, "{").unwrap();
        assert_eq!(read_posted(&file), None);
        std::fs::write(&file, r#"{"engine":"","requests":[]}"#).unwrap();
        assert_eq!(read_posted(&file), Some(Vec::new()));
        assert!(is_running(&Process::find(std::process::id()).unwrap().to_string()));
        assert!(!is_running(&format!("{}-1", std::process::id())), "another had the same id");
    }

    #[test]
    fn only_a_session_that_stays_open_is_listened_for() {
        let of = |entry, ci, list: &str| {
            let args: Vec<_> = list.split(' ').map(String::from).collect();
            stays_open(entry, false, ci, Some(&args))
        };
        assert!(of("cli", true, "claude"));
        assert!(of("claude-desktop", false, "claude -p --input-format stream-json"));
        assert!(of("sdk-cli", false, "claude --sdk-url=wss://a.example"));
        assert!(!of("sdk-cli", false, "claude -p hello"));
        assert!(!of("other", false, "claude --print hello"));
        assert!(!of("sdk-ts", false, "claude --input-format stream-json"));
        assert!(!of("a-ci-action", true, "claude --input-format stream-json"));
        assert!(!of("other", false, "claude -p hello --output-format stream-json"));
        assert!(stays_open("sdk-cli", true, false, None));
        assert!(!stays_open("sdk-cli", true, false, Some(&["claude".into(), "-p".into()])));
        assert!(!stays_open("sdk-cli", false, false, None));
    }
}
