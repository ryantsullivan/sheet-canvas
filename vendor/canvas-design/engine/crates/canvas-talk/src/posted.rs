//! The requests that a person left for Claude in this engine's own page, kept in a small file that
//! the listening hook reads to wake Claude.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use canvas_engine::docs::write_atomic;
use canvas_engine::process::Process;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::threads::{Comment, Thread};

/// A thread that waits for Claude, by where it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The file it is on, from the project's folder.
    pub path: String,
    pub thread: String,
    /// The part of the file it is on, such as a scene, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// Its thread and its last words, so that an edited comment is a new request.
    pub key: String,
}

impl Request {
    pub fn new<A>(path: &str, id: &str, thread: &Thread<A>, place: Option<&str>) -> Self {
        let key = json!([path, id, thread.last_here().map(|c| (&c.id, &c.body))]).to_string();
        Self { path: path.into(), thread: id.into(), place: place.map(String::from), key }
    }
}

/// What the engine that serves one Claude process has posted.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PostedFile {
    /// The engine's process, by its name. The file means nothing once that has stopped.
    pub engine: String,
    pub requests: Vec<Request>,
}

/// Where the engine that serves the Claude process `claude` keeps its file.
pub fn posted_file(state_dir: &Path, claude: &Process) -> PathBuf {
    state_dir.join(format!("posted/{claude}.json"))
}

/// How a request to Claude stands, as `QuestionStatus` on the page says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    /// Claude listens, and hears of it in a moment.
    Waiting,
    /// Claude has it.
    Seen,
    /// No Claude listens now. It is kept until one does.
    Away,
}

#[derive(Default)]
pub struct Posted {
    state_dir: Option<PathBuf>,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    /// By file and thread, what waits.
    threads: BTreeMap<(String, String), Request>,
    /// The keys of the requests that a tool has given to Claude.
    given: HashSet<String>,
    /// The files that Claude waits on with a tool now, or None for all of them.
    waits: Vec<Option<String>>,
    /// What the file holds, once there is one.
    written: Option<PostedFile>,
}

impl Posted {
    pub fn new(state_dir: PathBuf) -> Self {
        Self { state_dir: Some(state_dir), now: Default::default() }
    }

    /// The threads of a file went from `before` to `after` on disk, by a save of what the page did.
    /// With nothing new, what no longer waits is dropped. `place` names the part a thread is on.
    ///
    /// A thread is a request from the page when its last words were written or sent to Claude there,
    /// or it was opened again there: deleting a comment can leave someone else's as the last.
    pub fn saved<A>(
        &self,
        path: &str,
        before: &BTreeMap<String, Thread<A>>,
        after: &BTreeMap<String, Thread<A>>,
        place: impl Fn(&A) -> Option<&str>,
    ) {
        let mut now = self.now.lock().unwrap();
        now.threads.retain(|(p, id), _| p != path || after.contains_key(id));
        for (id, thread) in after {
            let at = (path.to_string(), id.clone());
            let request = Request::new(path, id, thread, place(&thread.anchor));
            let earlier = now.threads.get(&at).map(|r| r.key.clone());
            let known = earlier.as_ref() == Some(&request.key);
            if let Some(earlier) = earlier.filter(|_| !known) {
                // Worded as it was before, it is a request again.
                now.given.remove(&earlier);
            }
            let same = before.get(id).is_some_and(|was| {
                let said = |c: &Comment| (c.id.clone(), c.body.clone(), c.to_claude);
                let had = |c: &Comment| was.comments.iter().any(|w| said(w) == said(c));
                // An earlier comment can be sent to Claude too, and the thread waits with it.
                was.status == thread.status
                    && thread.last_here().is_none_or(had)
                    && thread.comments.iter().filter(|c| c.asks_claude()).all(had)
            });
            if !thread.needs_claude() {
                // Opened again, it is a request again.
                now.given.remove(&request.key);
            }
            if thread.needs_claude() && (known || !same) {
                now.threads.insert(at, request);
            } else {
                now.threads.remove(&at);
            }
        }
        self.write(&mut now);
    }

    /// A tool gave the requests with these keys to Claude.
    pub fn given(&self, keys: impl IntoIterator<Item = String>) {
        let mut now = self.now.lock().unwrap();
        now.given.extend(keys);
        self.write(&mut now);
    }

    /// How each thread of a file that waits for Claude stands, by its id.
    pub fn standing(&self, path: &str) -> BTreeMap<String, Standing> {
        let now = self.now.lock().unwrap();
        let waits = now.waits.iter().any(|w| w.as_deref().is_none_or(|w| w == path));
        let claude = self.state_dir.as_deref().zip(Process::claude());
        let (listens, woken) =
            claude.map(|(dir, claude)| crate::listen::listening(dir, &claude)).unwrap_or_default();
        let mine = now.threads.iter().filter(|((at, _), _)| at == path);
        mine.map(|((_, id), request)| {
            let standing = if now.given.contains(&request.key) || woken.contains(&request.key) {
                Standing::Seen
            } else if waits || listens {
                Standing::Waiting
            } else {
                Standing::Away
            };
            (id.clone(), standing)
        })
        .collect()
    }

    /// Claude waits with a tool that gives it the requests itself, until this is dropped.
    pub fn wait(&self, path: Option<&str>) -> Wait<'_> {
        let path = path.map(String::from);
        let mut now = self.now.lock().unwrap();
        now.waits.push(path.clone());
        self.write(&mut now);
        Wait { posted: self, path }
    }

    /// Write the file when what it says changed. Failing to only means that Claude is not woken.
    fn write(&self, now: &mut Now) {
        let Some(state_dir) = &self.state_dir else { return };
        let awaited = |path: &str| now.waits.iter().any(|w| w.as_deref().is_none_or(|w| w == path));
        let waiting =
            now.threads.values().filter(|r| !now.given.contains(&r.key) && !awaited(&r.path));
        let requests: Vec<_> = waiting.cloned().collect();
        let written = now.written.as_ref().map_or(&[][..], |file| &file.requests);
        if *written == requests {
            return;
        }
        let Some(me) = Process::find(std::process::id()) else { return };
        let file = PostedFile { engine: me.to_string(), requests };
        let Some(claude) = Process::claude() else { return };
        let path = posted_file(state_dir, &claude);
        let made = std::fs::create_dir_all(path.parent().unwrap_or(state_dir))
            .and_then(|()| canvas_engine::lock::ensure_gitignore(state_dir));
        let bytes = serde_json::to_vec(&file).unwrap_or_default();
        if made.is_ok() && write_atomic(&path, &bytes).is_ok() {
            now.written = Some(file);
        }
    }
}

/// See [`Posted::wait`].
pub struct Wait<'a> {
    posted: &'a Posted,
    path: Option<String>,
}

impl Drop for Wait<'_> {
    fn drop(&mut self) {
        let mut now = self.posted.now.lock().unwrap();
        if let Some(at) = now.waits.iter().position(|w| *w == self.path) {
            now.waits.swap_remove(at);
        }
        self.posted.write(&mut now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Status, now_after};

    fn place(anchor: &Option<String>) -> Option<&str> {
        anchor.as_deref()
    }

    type Threads = BTreeMap<String, Thread<Option<String>>>;

    fn asked(body: &str) -> Thread<Option<String>> {
        let comment = json!({ "id": "a", "author": { "kind": "person", "name": "Dana" },
            "body": body, "toClaude": true, "createdAt": now_after(None) });
        let thread = json!({ "version": 1, "anchor": "intro", "comments": [comment] });
        Thread::read(thread.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn only_what_the_page_asked_is_posted_and_only_until_claude_has_it() {
        let dir = tempfile::tempdir().unwrap();
        let posted = Posted::new(dir.path().into());
        let claude = Process::claude().unwrap();
        let file = || -> Vec<Request> {
            let bytes = std::fs::read(posted_file(dir.path(), &claude)).unwrap_or_default();
            serde_json::from_slice(&bytes).map(|file: PostedFile| file.requests).unwrap_or_default()
        };
        let threads = |thread: &Thread<_>| Threads::from([("t".into(), thread.clone())]);
        let mut thread = asked("Slower");

        // It came with the files.
        posted.saved("c", &threads(&thread), &threads(&thread), place);
        assert_eq!(file(), []);
        posted.saved("c", &Threads::new(), &threads(&thread), place);
        let [request] = &file()[..] else { panic!("{:?}", file()) };
        assert_eq!(request.place.as_deref(), Some("intro"));
        let stands = || posted.standing("c").get("t").copied();
        assert_eq!(stands(), Some(Standing::Away), "nobody listens");
        assert!(posted.standing("d").is_empty());
        {
            let _wait = posted.wait(Some("c"));
            assert_eq!(stands(), Some(Standing::Waiting));
            assert_eq!(file(), [], "Claude waits for it with a tool");
        }
        assert_eq!(file().len(), 1);
        posted.given([request.key.clone()]);
        assert_eq!(file(), []);
        assert_eq!(stands(), Some(Standing::Seen));

        // Closed and opened again, it is asked again.
        let open = threads(&thread);
        thread.status = Status::Resolved;
        posted.saved("c", &open, &threads(&thread), place);
        posted.saved("c", &threads(&thread), &open, place);
        assert_eq!(file().len(), 1);
        posted.saved("c", &open, &Threads::new(), place);
        assert_eq!(file(), []);

        // Worded in another way and back again, each is a request.
        let [slower, faster] = ["Slower", "Faster"].map(|body| {
            let mut thread = asked(body);
            thread.comments[0].created_at = "2026-01-02T09:00:00Z".into();
            threads(&thread)
        });
        for (from, to) in [(&Threads::new(), &slower), (&slower, &faster), (&faster, &slower)] {
            posted.saved("c", from, to, place);
            let [request] = &file()[..] else { panic!("{:?}", file()) };
            posted.given([request.key.clone()]);
        }
        posted.saved("c", &slower, &Threads::new(), place);

        // The first comment is sent to Claude after others were made.
        let mut talk = asked("Slower");
        talk.comments[0].to_claude = false;
        let mut agreed = talk.comments[0].clone();
        (agreed.id, agreed.body) = ("b".into(), "Agreed".into());
        talk.comments.push(agreed);
        let before = threads(&talk);
        posted.saved("c", &Threads::new(), &before, place);
        assert_eq!(file(), []);
        talk.comments[0].to_claude = true;
        posted.saved("c", &before, &threads(&talk), place);
        assert_eq!(file().len(), 1);
    }
}
