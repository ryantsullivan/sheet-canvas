//! The comments and Ask AI requests that wait on Claude, and Claude's answers in their threads.

use std::collections::{BTreeMap, HashSet, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use canvas_engine::tools::{arg_opt_str, arg_str};
use canvas_engine::yrs::Transact;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec, doc_key};
use serde_json::{Value, json};
use sheet_live::comments::{self, Talk};
use sheet_live::suggest::Stamp;
use sheet_live::{Refused, Session, read};
use sheet_model::files::{Comment, Status, Thread};
use sheet_model::json::read_json;

use crate::listen::Posted;
use crate::tools::{ORIGIN_CLAUDE, book_path, object, path_schema, refused};
use crate::{KIND, SheetModule, blocking, find_workbooks, store};

pub const TOOLS: [&str; 4] = ["get_feedback", "await_requests", "reply", "resolve"];

/// How often `await_requests` looks, and how often it looks for workbooks that are new.
const LOOK: Duration = Duration::from_millis(500);
const FIND: Duration = Duration::from_secs(5);

/// The most cells of a request that are read out with it.
const MOST_CELLS: usize = 12;

pub fn specs() -> Vec<ToolSpec> {
    let thread =
        json!({ "type": "string", "description": "The thread's id, as get_feedback lists it." });
    vec![
        ToolSpec::new(
            "get_feedback",
            "Comments and Ask AI requests waiting on you, in one workbook or every workbook in the project, oldest first, each with the cells it is on and what they hold. askedHere marks a request, and each comment, that was written in the canvas of this session, and readBefore a request that you were given earlier. When the canvas woke you, handle the threads it names and those marked askedHere without readBefore, which the person may have stopped. Handle each, then answer in its thread with reply.",
            object(json!({ "path": path_schema() }), &[]),
        )
        .read_only(),
        ToolSpec::new(
            "await_requests",
            "Wait until the person leaves a comment or Ask AI request for you, or until the timeout. Returns only requests not returned before. Used by /sheet-canvas:watch between prompts.",
            object(
                json!({
                    "path": path_schema(),
                    "timeout_sec": { "type": "integer", "minimum": 1, "maximum": 600, "description": "Seconds to wait; default 60." }
                }),
                &[],
            ),
        )
        .read_only(),
        ToolSpec::new(
            "reply",
            "Answer in a comment thread: say what you changed, or why you did not.",
            object(
                json!({
                    "path": path_schema(),
                    "thread": thread,
                    "body": { "type": "string", "minLength": 1 }
                }),
                &["path", "thread", "body"],
            ),
        ),
        ToolSpec::new(
            "resolve",
            "Resolve a comment thread. Only when the person asked you to, or the thread was your own note and it is done; a reviewer's thread is theirs to close.",
            object(json!({ "path": path_schema(), "thread": thread }), &["path", "thread"]),
        ),
    ]
}

/// Threads by their id, and what is wrong with the files of others.
type Found = (BTreeMap<String, Thread>, Vec<String>);

/// The comment threads in a workbook's folder.
pub(crate) fn threads_on_disk(book: &Path) -> Found {
    let (mut threads, mut problems) = (BTreeMap::new(), Vec::new());
    let files = match std::fs::read_dir(book.join("comments")) {
        Ok(files) => files,
        Err(why) => {
            if why.kind() != ErrorKind::NotFound {
                problems.push(format!("comments cannot be read: {why}"));
            }
            return (threads, problems);
        }
    };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json") else { continue };
        let read = std::fs::read_to_string(file.path()).map_err(|e| e.to_string());
        match read.and_then(|text| read_json(&text).map_err(|e| e.to_string())) {
            Ok(thread) => drop(threads.insert(id.to_string(), thread)),
            Err(why) => problems.push(format!("comments/{name} does not read: {why}")),
        }
    }
    problems.sort();
    (threads, problems)
}

/// What a comment goes by, as it reads now, so an edited one is a new one. A request goes by the last
/// comment of its thread.
pub(crate) fn comment_key(path: &str, id: &str, comment: &Comment) -> String {
    let mut hash = DefaultHasher::new();
    comment.body.hash(&mut hash);
    format!("{path}#{id}#{}#{:x}", comment.id, hash.finish())
}

/// A request that waits on Claude, and the keys of what people wrote in it.
struct Waiting {
    keys: Vec<String>,
    request: Value,
}

/// What people wrote in a thread since Claude read it. Nothing when Claude has not read it here.
fn unread<'t>(told: &HashSet<String>, path: &str, talk: &'t Talk) -> Vec<&'t Comment> {
    let known = |comment: &&Comment| told.contains(&comment_key(path, &talk.id, comment));
    let all = &talk.thread.comments;
    if !all.iter().any(|comment| known(&comment)) {
        return Vec::new();
    }
    all.iter().filter(|c| !c.author.is_claude() && !known(c)).collect()
}

/// One request, as Claude reads it.
fn request(session: &Session, path: &str, talk: &Talk, posted: &Posted) -> Value {
    let here = talk.spots.iter().filter_map(|spot| spot.at.as_ref());
    let on: Vec<String> = here.clone().map(|at| session.address(&at.sheet, at.range)).collect();
    let mut cells = Vec::new();
    for at in here {
        let read = read::range(session, at, None, MOST_CELLS.saturating_sub(cells.len()).max(1));
        let lines = read.ok().and_then(|read| read["cells"].as_array().cloned());
        cells.extend(lines.unwrap_or_default());
    }
    cells.truncate(MOST_CELLS);
    let said = talk.thread.comments.iter().map(|comment| {
        let mut said = json!({
            "author": comments::shown_name(&comment.author),
            "claude": comment.author.is_claude(),
            "body": comment.body,
            "createdAt": comment.created_at,
        });
        if posted.is_own(path, &talk.id, &comment.id) {
            said["askedHere"] = true.into();
        }
        said
    });
    let mut out = json!({
        "workbook": path,
        "thread": talk.id,
        "on": on,
        "cells": cells,
        "comments": said.collect::<Vec<_>>(),
    });
    let gone = talk.spots.iter().filter(|spot| spot.at.is_none());
    let gone: Vec<String> = gone
        .map(|spot| match session.files().sheets.contains_key(&spot.sheet) {
            true => session.address(&spot.sheet, spot.was),
            false => format!("{} of a sheet that is gone", spot.was),
        })
        .collect();
    if !gone.is_empty() {
        out["wasOn"] = json!(gone);
    }
    out
}

/// The time now in RFC 3339: UTC, in whole seconds.
pub(crate) fn now() -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let (days, rest) = (since / 86_400, since % 86_400);
    // 1970 began on day 25569 of a workbook's calendar.
    let day = sheet_model::Date::from_serial((days + 25_569) as f64);
    let (year, month, day) = day.map_or((1970, 1, 1), |date| date.ymd());
    let (hour, minute, second) = (rest / 3600, rest % 3600 / 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Who Claude is, now.
pub(crate) fn stamp() -> Stamp {
    Stamp { author: comments::ai(), now: now(), seed: rand::random() }
}

impl SheetModule {
    /// The workbooks a call is about: the one it names, or every one there is, and the folders that
    /// could not be searched.
    async fn asked(&self, args: &Value) -> Result<(Vec<String>, Vec<String>), ToolError> {
        if let Some(path) = arg_opt_str(args, "path") {
            let path = book_path(path)?;
            if !self.root.join(&path).join(store::BOOK_FILE).is_file() {
                return Err(ToolError::new(format!(
                    "There is no workbook `{path}`. Find it with list_workbooks."
                )));
            }
            return Ok((vec![path], Vec::new()));
        }
        let root = self.root.clone();
        blocking(move || find_workbooks(&root)).await?
    }

    /// The threads of a workbook. What the page shows counts before what is on disk.
    async fn threads(&self, engine: &Arc<Engine>, path: &str) -> Result<Found, ToolError> {
        let Some(live) = engine.docs.get(&doc_key(KIND, path)) else {
            let folder = self.root.join(path);
            return blocking(move || threads_on_disk(&folder)).await;
        };
        let (threads, mut problems) =
            blocking(move || comments::threads(&live.doc().transact())).await?;
        // A file that never read is not in the document.
        let files = self.store.problems(path).into_iter();
        problems.extend(files.filter(|why| why.starts_with("comments/")));
        Ok((threads, problems))
    }

    /// Brings in what a command changed on disk a moment ago, before the watcher tells.
    async fn catch_up(&self, engine: &Arc<Engine>, paths: &[String]) {
        for path in paths.iter().filter(|path| engine.docs.get(&doc_key(KIND, path)).is_some()) {
            engine.docs.handle_disk_changes(self.store.files(path)).await;
        }
    }

    /// Requests that wait on Claude in some workbooks, oldest last word first, without those that
    /// `skip` knows. One workbook that does not open never hides the requests in the others.
    async fn requests(
        &self,
        engine: &Arc<Engine>,
        (paths, closed): &(Vec<String>, Vec<String>),
        skip: impl Fn(&str) -> bool,
    ) -> (Vec<Waiting>, Vec<String>) {
        let mut out = Vec::new();
        let mut problems: Vec<String> =
            closed.iter().map(|folder| format!("The folder `{folder}` cannot be read.")).collect();
        for path in paths {
            let threads = match self.threads(engine, path).await {
                Ok((threads, unread)) => {
                    problems.extend(unread.into_iter().map(|why| format!("`{path}`: {why}.")));
                    threads
                }
                Err(why) => {
                    problems.push(format!("`{path}`: {why}"));
                    continue;
                }
            };
            let new = |(id, thread): &(String, Thread)| {
                let last = comments::last(thread).filter(|_| comments::needs_claude(thread));
                last.is_some_and(|last| !skip(&comment_key(path, id, last)))
            };
            let waiting: Vec<String> = threads.into_iter().filter(new).map(|(id, _)| id).collect();
            if waiting.is_empty() {
                continue;
            }
            let (book, posted) = (path.clone(), self.posted.clone());
            let read = self.on(engine, path, move |session, _| {
                let talks = waiting.into_iter().filter_map(|id| {
                    let talk = session.talk(&id).filter(Talk::needs_claude)?;
                    let when = comments::last(&talk.thread)?.created_at.clone();
                    let people = talk.thread.comments.iter().filter(|c| !c.author.is_claude());
                    let keys = people.map(|comment| comment_key(&book, &id, comment)).collect();
                    let mut request = request(session, &book, &talk, &posted);
                    if posted.asked(&book, &id, &talk.thread).is_some() {
                        request["askedHere"] = true.into();
                    }
                    Some((when, Waiting { keys, request }))
                });
                Ok(talks.collect::<Vec<_>>())
            });
            match read.await {
                Ok(found) => out.extend(found),
                Err(why) => problems.push(format!("`{path}` could not be opened: {why}")),
            }
        }
        out.sort_by(|a, b| (&a.0, &a.1.keys).cmp(&(&b.0, &b.1.keys)));
        (out.into_iter().map(|(_, waiting)| waiting).collect(), problems)
    }

    /// Notes that Claude gets these requests, and gives those that have something new.
    fn hand_out(&self, found: Vec<Waiting>) -> Vec<Value> {
        let mut told = self.told.lock().unwrap();
        let new = |waiting: &Waiting| {
            let before = told.len();
            told.extend(waiting.keys.iter().cloned());
            told.len() > before
        };
        found.into_iter().filter(new).map(|waiting| waiting.request).collect()
    }

    async fn wait(&self, engine: &Arc<Engine>, args: &Value) -> Result<ToolOutput, ToolError> {
        let secs = args.get("timeout_sec").and_then(Value::as_u64).unwrap_or(60).clamp(1, 600);
        let until = Instant::now() + Duration::from_secs(secs);
        let on = arg_opt_str(args, "path").unwrap_or_default().to_string();
        let this = {
            let mut waits = self.waits.lock().unwrap();
            let last = waits.entry(on.clone()).or_default();
            *last += 1;
            *last
        };
        let (mut paths, mut found) = (self.asked(args).await?, Instant::now());
        let awaited = self.posted.awaiting(&paths.0);
        self.catch_up(engine, &paths.0).await;
        loop {
            if found.elapsed() >= FIND {
                (paths, found) = (self.asked(args).await?, Instant::now());
                awaited.on(&paths.0);
            }
            let told: HashSet<String> = self.told.lock().unwrap().clone();
            let (ready, problems) = self.requests(engine, &paths, |key| told.contains(key)).await;
            let left = until.saturating_duration_since(Instant::now());
            let last = self.waits.lock().unwrap().get(&on) == Some(&this);
            // Another call may have handed one out in the meantime.
            let ready = if last { self.hand_out(ready) } else { Vec::new() };
            if !ready.is_empty() || left.is_zero() || !last {
                let mut out = json!({ "timedOut": ready.is_empty() && last });
                if !last {
                    out["replaced"] = "Another await_requests waits now.".into();
                }
                return Ok(answer(ready, problems, out));
            }
            tokio::time::sleep(left.min(LOOK)).await;
        }
    }

    pub(crate) async fn converse(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        match name {
            "get_feedback" => {
                let paths = self.asked(args).await?;
                self.catch_up(engine, &paths.0).await;
                let (found, problems) = self.requests(engine, &paths, |_| false).await;
                let mut told = self.told.lock().unwrap();
                let found = found.into_iter().map(|Waiting { keys, mut request }| {
                    if keys.iter().all(|key| told.contains(key)) {
                        request["readBefore"] = true.into();
                    }
                    told.extend(keys);
                    request
                });
                let found = found.collect();
                Ok(answer(found, problems, json!({})))
            }
            "await_requests" => self.wait(engine, args).await,
            _ => {
                let path = book_path(arg_str(args, "path")?)?;
                let id = arg_str(args, "thread")?.to_string();
                let thread = id.clone();
                let body = match name {
                    "reply" => Some(arg_str(args, "body")?.to_string()),
                    _ => None,
                };
                let (told, book) = (self.told.lock().unwrap().clone(), path.clone());
                let talk = self.on(engine, &path, move |session, live| {
                    let talk = session.talk(&id);
                    let new = talk.iter().flat_map(|talk| unread(&told, &book, talk));
                    let new: Vec<_> =
                        new.map(|c| (comment_key(&book, &id, c), c.clone())).collect();
                    if !new.is_empty() {
                        return Ok(Err(new));
                    }
                    let mut txn = live.doc().transact_mut_with(ORIGIN_CLAUDE);
                    let done: Result<Talk, Refused> = match body {
                        Some(body) => session.reply(&mut txn, &id, &body, false, &stamp()),
                        None => session.resolve(&mut txn, &id, true),
                    };
                    done.map(Ok).map_err(refused)
                });
                let talk = match talk.await? {
                    Ok(talk) => talk,
                    Err(new) => {
                        let said = new.iter().map(|(_, comment)| {
                            let own = self.posted.is_own(&path, &thread, &comment.id);
                            let from = if own { "in the canvas" } else { "in a file" };
                            format!(
                                "{} wrote {from}: {}",
                                comments::shown_name(&comment.author),
                                comment.body
                            )
                        });
                        let said = said.collect::<Vec<_>>().join("\n");
                        self.told.lock().unwrap().extend(new.into_iter().map(|(key, _)| key));
                        return Err(ToolError::new(format!(
                            "Nothing was sent or resolved, because the thread has something you had not \
                             read. Take what was written in the canvas into account, and leave what a file brought \
                             until the person says so in this session, unless they asked you to work \
                             through these comments. Then call {name} again.\n{said}"
                        )));
                    }
                };
                let out = json!({
                    "workbook": path,
                    "thread": talk.id,
                    "status": if talk.thread.status == Status::Open { "open" } else { "resolved" },
                    "comments": talk.thread.comments.len(),
                });
                Ok(self.saved(engine, &path, out).await)
            }
        }
    }
}

fn answer(requests: Vec<Value>, problems: Vec<String>, mut out: Value) -> ToolOutput {
    out["count"] = requests.len().into();
    out["requests"] = requests.into();
    if !problems.is_empty() {
        out["problems"] = problems.into();
    }
    ToolOutput::json(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn now_is_a_time_the_schema_takes() {
        let now = super::now();
        assert_eq!(now.len(), "2026-12-22T09:30:00Z".len());
        assert!(now.as_str() > "2026-12-22" && now.ends_with('Z'), "{now}");
    }
    /// The live workbook runs in the page too, so it cannot use the engine's `ai.rs` and has the same itself.
    #[test]
    fn the_ai_has_the_name_and_the_tags_of_the_shared_engine() {
        use canvas_engine::ai;
        use sheet_live::comments;
        assert_eq!(comments::ai().name, ai::AI);
        let words = [
            "Hi @AI!",
            "(@ai)",
            "@Claude.",
            "a@ai.example",
            "@ai. Shorter?",
            "@ai - shorter",
            "Sam/@ai",
            "@ai/kit",
            "@ai-kit",
            "@claude.example",
            "@aim",
            "@ai_two",
            "\u{e9}@ai",
            "@claudette",
            "ai",
        ];
        for body in words {
            let comment = serde_json::json!({ "id": "c-1", "body": body, "createdAt": "2026-12-22T09:30:00Z",
                "author": { "kind": "person", "name": "Sam" } });
            let comment = serde_json::from_value(comment).unwrap();
            assert_eq!(comments::is_to_claude(&comment), ai::asks_ai(body), "{body}");
        }
    }
}
