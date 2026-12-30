//! The home page of a project: every file of every canvas in one list, at `/k/home/` of whichever engine
//! is the hub.
//!
//! The hub looks through the project once for all kinds, by the names of files and folders alone
//! ([`find`]), and asks a canvas what is in a file only when something in it has changed since. Files
//! whose canvas is not running are listed by name. The page itself is built once, in canvas-design, and
//! carried in the engine.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::files::{About, Deleted, Files, Kind, Offer, Refused, Waiting, breaks};
use crate::found::{Asked, Finds};
use crate::{Engine, doc_key};

/// The files of the built page, each with its path in the page's folder.
static PAGE: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/home_page.rs"));

/// Folders with what others made or built, where no file of a person's is looked for. Hidden folders are
/// skipped too, those marked with a `CACHEDIR.TAG`, and the side folders of documents.
const SKIP: [&str; 7] = ["node_modules", "target", "vendor", "dist", "build", "out", "coverage"];
const SIDE_FOLDER: &str = ".canvas";

/// Whether nothing is looked for in a folder of this name.
pub(crate) fn is_skipped(name: &str) -> bool {
    SKIP.contains(&name) || name.starts_with('.') || name.ends_with(SIDE_FOLDER)
}

/// What is said about a file, which does not change the file.
pub(crate) const SAID: [&str; 5] =
    ["comments", "suggestions", "comments.json", "suggestions.json", "review.json"];

/// How long one answer waits for what is in the files. The rest comes with the next one.
const BRIEF: Duration = Duration::from_millis(500);
/// A look through the project is good for this long, and for this many times as long as it took, so
/// that a page left open on a large project does not keep the disk busy.
const FRESH: Duration = Duration::from_secs(1);
const REST: u32 = 20;
/// The most files that a canvas is asked about at once.
const ASKED: usize = 2000;
/// The most letters of a file's words, and of those of all files together.
const WORDS: usize = 2000;
const ALL_WORDS: usize = 2_000_000;

/// Which files a person opened in a page, and when, a line for each time.
const OPENED: &str = "opened.jsonl";
/// The time of one that a person made here and did not open yet.
const NEVER: u64 = 0;
const OPENED_SIZE: u64 = 256 * 1024;

// ---------------------------------------------------------------------------------------------
// The look through the project

/// A file of some kind, found by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub kind: String,
    pub path: String,
    /// When something in it last changed, in milliseconds since 1970.
    pub changed: u64,
    /// Another number after any change in it.
    pub stamp: u64,
    /// Another number after any change in what is said about it: its comments and suggestions.
    pub talk: u64,
    /// Whether it has comments or suggestions in a side folder.
    pub discussed: bool,
}

impl Found {
    /// Another number whenever its canvas has something else to say of it.
    fn said(&self) -> u64 {
        self.stamp.wrapping_add(self.talk.rotate_left(1))
    }
}

/// Every file of these kinds in the project, by the names on disk. Links are not followed, so nothing
/// outside the project is found and no folder twice.
pub fn find(root: &Path, kinds: &[Kind]) -> Vec<Found> {
    let mut found = Vec::new();
    let mut left = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, at)) = left.pop() {
        let entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        let entries: Vec<_> = entries
            .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
            .collect();
        let names: HashSet<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
        if names.contains("CACHEDIR.TAG") {
            continue;
        }
        for (name, entry) in &entries {
            let Ok(of) = entry.file_type() else { continue };
            if name.starts_with('.') || of.is_symlink() {
                continue;
            }
            let path = if at.is_empty() { name.clone() } else { format!("{at}/{name}") };
            if of.is_file() {
                let Some(kind) = kinds.iter().find(|k| !k.folder && k.ending(name).is_some())
                else {
                    continue;
                };
                let mut stamp = Stamp::default();
                stamp.add(&entry.path(), entry.metadata());
                let side = side_folder(name);
                let side = names.contains(side.as_str()).then(|| folder.join(side));
                let discussed = side.as_ref().is_some_and(|side| has_talk(side));
                if let Some(side) = side.filter(|_| discussed) {
                    stamp.hear(&side);
                }
                found.push(stamp.found(kind, path, discussed));
            } else if of.is_dir() && !is_skipped(name) {
                let folder = entry.path();
                // A folder that is a design and a board is a design, and what is in that is its own.
                let mut within = true;
                for kind in kinds.iter().filter(|kind| is_one(kind, name, &folder)) {
                    let mut stamp = Stamp::default();
                    stamp.read(&folder, kind.holds_others);
                    stamp.hear(&folder);
                    found.push(stamp.found(kind, path.clone(), false));
                    within &= kind.holds_others;
                }
                if within {
                    left.push((folder, path));
                }
            }
        }
    }
    found
}

pub(crate) fn is_one(kind: &Kind, name: &str, folder: &Path) -> bool {
    kind.folder
        && (kind.endings.is_empty() || kind.ending(name).is_some())
        && (kind.holds.is_some() || !kind.endings.is_empty())
        && kind.holds.as_ref().is_none_or(|file| folder.join(file).is_file())
}

/// The side folder of a document: `plan.canvas` for `plan.md`, and `plan.markdown.canvas` for another.
fn side_folder(name: &str) -> String {
    format!("{}{SIDE_FOLDER}", name.strip_suffix(".md").unwrap_or(name))
}

fn has_talk(side: &Path) -> bool {
    let some = |name| {
        let mut entries = std::fs::read_dir(side.join(name)).into_iter().flatten().flatten();
        entries.any(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
    };
    some("comments") || some("suggestions")
}

#[derive(Default)]
struct Stamp {
    changed: u64,
    sum: u64,
    talk: u64,
}

/// What changes with a file. One that is not there has a stamp as well, and so has a folder, which is not
/// looked into however much it holds.
pub(crate) fn file_stamp(path: &Path) -> u64 {
    let mut stamp = Stamp::default();
    if let Some(about) = std::fs::metadata(path).ok().filter(|about| about.is_file()) {
        stamp.add(path, Ok(about));
    }
    stamp.sum
}

/// The folders that belong to a file whose folder can hold other files.
pub(crate) const OWN: [&str; 2] = ["assets", "references"];

impl Stamp {
    fn add(&mut self, path: &Path, about: std::io::Result<std::fs::Metadata>) {
        let Ok(about) = about else { return };
        let at = about.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        let at = at.unwrap_or_default();
        self.changed = self.changed.max(at.as_millis() as u64);
        let mut hash = DefaultHasher::new();
        (path, about.len(), at).hash(&mut hash);
        // A folder gives its files in any order, which a sum does not depend on.
        self.sum = self.sum.wrapping_add(hash.finish());
    }

    /// Everything in a folder but what is only said about it. With `own` only the files themselves and
    /// their pictures, as other folders in it can be files of their own.
    fn read(&mut self, folder: &Path, own: bool) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || SAID.contains(&&*name) {
                continue;
            }
            match entry.file_type() {
                Ok(of) if of.is_dir() => {
                    if !own || OWN.contains(&&*name) {
                        self.read(&entry.path(), false);
                    }
                }
                Ok(of) if of.is_file() => self.add(&entry.path(), entry.metadata()),
                _ => {}
            }
        }
    }

    /// What is said about the files in `folder`, which does not count as a change of them.
    fn hear(&mut self, folder: &Path) {
        let mut said = Self::default();
        for name in SAID {
            let path = folder.join(name);
            match path.symlink_metadata() {
                Ok(of) if of.is_dir() => said.read(&path, false),
                Ok(of) if of.is_file() => said.add(&path, Ok(of)),
                _ => {}
            }
        }
        self.talk = said.sum;
    }

    fn found(self, kind: &Kind, path: String, discussed: bool) -> Found {
        let (changed, stamp, talk) = (self.changed, self.sum, self.talk);
        Found { kind: kind.kind.clone(), path, changed, stamp, talk, discussed }
    }
}

// ---------------------------------------------------------------------------------------------
// What the hub knows

/// What this engine knows of the files of the project while it serves the home page.
#[derive(Default)]
pub(crate) struct Home {
    known: tokio::sync::Mutex<Known>,
    /// Something was done to a file since the last look.
    acted: AtomicBool,
    /// The file that was last noted as opened, and when.
    noted: Mutex<Option<(String, Instant)>>,
}

#[derive(Default)]
struct Known {
    look: Option<Look>,
    /// What a canvas said of a file for which [`Found::said`] was this then. `None` for one that is not its own.
    about: HashMap<String, (u64, Option<About>)>,
    opened: Opened,
    /// When the last commit was of a file that a checkout wrote and that had this stamp then. `None` for one
    /// whose time on disk is its own.
    committed: HashMap<String, (u64, Option<u64>)>,
    /// The files whose last commit is being looked up, with their stamps, and the answer by their paths.
    dating: Option<Dating>,
    /// What each kind's canvas was asked and has not answered yet.
    asked: HashMap<String, Question>,
}

type Dating = (Vec<Found>, tokio::task::JoinHandle<HashMap<String, u64>>);

struct Question {
    /// The files, with the stamp that each had.
    stamps: HashMap<String, u64>,
    /// Whether there were more than one question can hold.
    more: bool,
    /// Whether an answer of ours has waited for it already.
    waited: bool,
    answer: tokio::task::JoinHandle<Option<Answer>>,
    /// The answer once it is there. The request that waits for it can be dropped at any time, and a task
    /// gives its answer only once.
    came: Option<Answer>,
}

/// What a canvas says of each file, and `None` for one that is not its own.
type Answer = HashMap<String, Option<About>>;

struct Look {
    files: Vec<Found>,
    /// Whether those that a checkout wrote have the time of their last commit.
    dated: bool,
    kinds: Vec<Kind>,
    /// The canvases that run in this project on an address of their own.
    elsewhere: HashSet<String>,
    ended: Instant,
    took: Duration,
}

impl Home {
    /// The next answer looks again.
    pub(crate) fn acted(&self) {
        self.acted.store(true, Ordering::SeqCst);
    }

    /// A page shows this file to a person now.
    pub(crate) fn opened(&self, root: &Path, key: &str) {
        self.note(root, key, crate::files::now());
    }

    /// The person made this file here, so it is shown like one that they opened. It is not among the ones
    /// opened last until they do.
    pub(crate) fn made(&self, root: &Path, key: &str) {
        self.note(root, key, NEVER);
    }

    fn note(&self, root: &Path, key: &str, at: u64) {
        let now = Instant::now();
        {
            let mut noted = self.noted.lock().unwrap();
            if at != NEVER {
                // A page that connects again says so again. After another file, it is the last one anew.
                if noted.as_ref().is_some_and(|(last, at)| {
                    last == key && now.duration_since(*at) < Duration::from_secs(60)
                }) {
                    return;
                }
                *noted = Some((key.to_string(), now));
            }
        }
        let dir = crate::hub::hub_dir(root);
        let line = Opening { key: key.to_string(), at };
        let _ = add_line(&dir, &line);
    }
}

#[derive(Serialize, Deserialize)]
struct Opening {
    key: String,
    at: u64,
}

fn add_line(dir: &Path, line: &Opening) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    crate::lock::ensure_gitignore(dir)?;
    let _lock = crate::lock::lock_file(&dir.join("opened.lock"), Duration::from_millis(200))?;
    let mut file = std::fs::File::options().create(true).append(true).open(dir.join(OPENED))?;
    file.write_all(format!("{}\n", serde_json::to_string(line)?).as_bytes())
}

/// When a person last opened each file, as the file of openings had it.
#[derive(Default)]
struct Opened {
    read: Option<(u64, Option<SystemTime>)>,
    at: HashMap<String, u64>,
}

impl Opened {
    fn refresh(&mut self, dir: &Path) {
        let path = dir.join(OPENED);
        let now = path.metadata().ok().map(|about| (about.len(), about.modified().ok()));
        if now == self.read {
            return;
        }
        self.read = now;
        self.read_all(&path);
        if now.is_some_and(|(size, _)| size > OPENED_SIZE) {
            self.shorten(dir);
        }
    }

    fn read_all(&mut self, path: &Path) {
        self.at.clear();
        let text = std::fs::read(path).unwrap_or_default();
        for line in String::from_utf8_lossy(&text).lines() {
            if let Ok(Opening { key, at }) = serde_json::from_str(line) {
                let last = self.at.entry(key).or_default();
                *last = at.max(*last);
            }
        }
    }

    /// Keep one line for each file, and only the last of them when these are too many as well.
    fn shorten(&mut self, dir: &Path) {
        let Ok(_lock) = crate::lock::lock_file(&dir.join("opened.lock"), Duration::ZERO) else {
            return;
        };
        // Another engine can have added a line since.
        self.read_all(&dir.join(OPENED));
        let mut all: Vec<_> = self.at.iter().collect();
        all.sort_by_key(|(_, at)| std::cmp::Reverse(**at));
        let mut text = String::new();
        for (key, at) in all {
            let line = json!({ "key": key, "at": at }).to_string();
            if text.len() + line.len() > OPENED_SIZE as usize / 2 {
                break;
            }
            text.push_str(&line);
            text.push('\n');
        }
        let _ = crate::docs::write_atomic(&dir.join(OPENED), text.as_bytes());
    }
}

/// Where a kind is served from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Runs {
    /// Here, and its canvas answers for its files.
    Here,
    /// Here, by a canvas from before the home page: its files open, and that is all.
    Older,
    /// On an address of its own, since the two engines cannot share one.
    Elsewhere,
    Stopped,
}

/// A file as the page gets it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Listed<'a> {
    kind: &'a str,
    path: &'a str,
    title: &'a str,
    /// The title is its name on disk, as it has none or was not read yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    untitled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<&'a str>,
    changed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ask: Option<&'a str>,
    can: Vec<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unopened: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    opened: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<&'a str>,
    #[serde(skip_serializing_if = "Waiting::is_none")]
    waiting: Waiting,
}

/// The kinds that this engine or another behind it serves, with what their canvases offer.
fn served(engine: &Engine) -> (HashSet<String>, Vec<Offer>) {
    let mut kinds: HashSet<String> =
        engine.modules.iter().map(|module| module.kind().to_string()).collect();
    let mut offers = crate::files::offers(engine);
    for kind in engine.spokes.kinds() {
        if let Some(spoke) = engine.spokes.get(&kind) {
            offers.extend(spoke.files.into_iter().filter(|offer| offer.kind.kind == kind));
        }
        kinds.insert(kind);
    }
    (kinds, offers)
}

/// The kinds people can have files of: those that every engine knows, and those that running canvases add.
fn all_kinds(offers: &[Offer]) -> Vec<Kind> {
    let mut kinds = crate::files::known_kinds();
    for offer in offers {
        match kinds.iter_mut().find(|kind| kind.kind == offer.kind.kind) {
            Some(kind) => *kind = offer.kind.clone(),
            None => kinds.push(offer.kind.clone()),
        }
    }
    kinds
}

/// The kinds that there can be files of in this project now.
pub(crate) fn kinds_of(engine: &Engine) -> Vec<Kind> {
    all_kinds(&served(engine).1)
}

/// Whether an engine of this canvas runs in the project, whatever its version. One that does not say so
/// at once does not hold up the list.
async fn runs(root: &Path, canvas: &str) -> bool {
    let locks = crate::lock::LockFile::list(&root.join(format!(".{canvas}")));
    let asks = locks.into_iter().filter(|lock| crate::os::pid_alive(lock.pid));
    futures_util::future::join_all(asks.map(answers)).await.contains(&true)
}

async fn answers(lock: crate::lock::LockInfo) -> bool {
    let health = tokio::time::timeout(BRIEF, crate::hub::health(lock.port)).await;
    health.is_ok_and(|health| health.is_some())
}

/// The last changed first. Those of the same moment are in the order of their paths.
fn last_first(files: &mut [Found]) {
    files.sort_by(|a, b| {
        b.changed.cmp(&a.changed).then_with(|| (&a.path, &a.kind).cmp(&(&b.path, &b.kind)))
    });
}

impl Known {
    /// Look through the project, unless that was done a moment ago.
    async fn look(&mut self, engine: &Arc<Engine>, kinds: Vec<Kind>, served: &HashSet<String>) {
        if engine.home.acted.swap(false, Ordering::SeqCst) {
            self.look = None;
        }
        if let Some(look) = &self.look {
            let rest = FRESH.max(look.took * REST);
            if look.kinds == kinds && look.ended.elapsed() < rest {
                return;
            }
        }
        let root = engine.config.root.clone();
        let others: HashSet<&String> = kinds
            .iter()
            .filter(|kind| !served.contains(&kind.kind))
            .map(|kind| &kind.canvas)
            .collect();
        let others = others.into_iter().map(async |c| runs(&root, c).await.then(|| c.clone()));
        let elsewhere =
            futures_util::future::join_all(others).await.into_iter().flatten().collect();
        // Only how long the disk took says how soon it is worth looking again.
        let start = Instant::now();
        let mut opened = std::mem::take(&mut self.opened);
        let (at, of) = (root.clone(), kinds.clone());
        let found = tokio::task::spawn_blocking(move || {
            opened.refresh(&crate::hub::hub_dir(&at));
            let mut files = find(&at, &of);
            last_first(&mut files);
            (opened, files)
        });
        let Ok((opened, files)) = found.await else { return };
        self.opened = opened;
        let there: HashSet<String> = files.iter().map(|f| doc_key(&f.kind, &f.path)).collect();
        self.about.retain(|key, _| there.contains(key));
        self.committed.retain(|key, _| there.contains(key));
        self.look = Some(Look {
            files,
            dated: false,
            kinds,
            elsewhere,
            ended: Instant::now(),
            took: start.elapsed(),
        });
    }

    /// A checkout gives all files its own time, so those have the time of their last commit instead. True
    /// while git is still asked for that.
    async fn date(&mut self, engine: &Engine) -> bool {
        let Some(look) = &mut self.look else { return false };
        let of = |file: &Found| doc_key(&file.kind, &file.path);
        if self.dating.is_none() && !look.dated {
            let times: Vec<u64> = look.files.iter().map(|file| file.changed).collect();
            let tied = look.files.iter().zip(crate::committed::tied(&times));
            let new = tied.filter(|(file, tied)| {
                *tied && self.committed.get(&of(file)).is_none_or(|(stamp, _)| *stamp != file.stamp)
            });
            let new: Vec<Found> = new.map(|(file, _)| file.clone()).collect();
            if !new.is_empty() {
                let root = engine.config.root.clone();
                let paths: Vec<String> = new.iter().map(|file| file.path.clone()).collect();
                let all: Vec<String> = look.files.iter().map(|file| file.path.clone()).collect();
                let work = move || crate::committed::last_commits(&root, &paths, &all);
                self.dating = Some((new, tokio::task::spawn_blocking(work)));
            }
        }
        if let Some((_, answer)) = &mut self.dating {
            let Ok(answer) = tokio::time::timeout(BRIEF, answer).await else { return true };
            let answer = answer.unwrap_or_default();
            for file in self.dating.take().map(|(files, _)| files).unwrap_or_default() {
                // One that was written before its commit was not written by a checkout.
                let at = answer.get(&file.path).copied().filter(|at| *at < file.changed);
                self.committed.insert(of(&file), (file.stamp, at));
            }
        }
        if !look.dated {
            look.dated = true;
            for file in &mut look.files {
                if let Some((stamp, Some(at))) = self.committed.get(&of(file))
                    && *stamp == file.stamp
                {
                    file.changed = *at;
                }
            }
            last_first(&mut look.files);
        }
        false
    }

    /// Ask the canvases what is in the files that changed. True when there is more to ask, and it is worth
    /// asking again soon. A canvas that takes long goes on, and what it says is in a later answer.
    async fn ask(&mut self, engine: &Arc<Engine>, offers: &[Offer]) -> bool {
        let Some(look) = &self.look else { return false };
        for offer in offers {
            let kind = &offer.kind.kind;
            if self.asked.contains_key(kind) {
                continue;
            }
            let known = |file: &Found| {
                let about = self.about.get(&doc_key(kind, &file.path));
                about.is_some_and(|(said, _)| *said == file.said())
            };
            let new = look.files.iter().filter(|file| file.kind == *kind && !known(file));
            let stamps: Vec<_> = new.map(|file| (file.path.clone(), file.said())).collect();
            if stamps.is_empty() {
                continue;
            }
            let more = stamps.len() > ASKED;
            let stamps: HashMap<_, _> = stamps.into_iter().take(ASKED).collect();
            let paths = look.files.iter().filter(|file| file.kind == *kind).map(|file| &file.path);
            let paths = paths.filter(|path| stamps.contains_key(*path)).cloned().collect();
            let answer = tokio::spawn(about_of(engine.clone(), kind.clone(), paths));
            self.asked
                .insert(kind.clone(), Question { stamps, more, waited: false, answer, came: None });
        }
        let waits =
            self.asked.values_mut().filter(|asked| asked.came.is_none()).map(async |asked| {
                // A canvas reads for as long as `BRIEF`, and then finishes what it began.
                let wait = if asked.waited { Duration::ZERO } else { BRIEF * 2 };
                asked.waited = true;
                if let Ok(answer) = tokio::time::timeout(wait, &mut asked.answer).await {
                    asked.came = Some(answer.ok().flatten().unwrap_or_default());
                }
            });
        futures_util::future::join_all(waits).await;
        let now: HashMap<_, _> =
            look.files.iter().map(|file| (doc_key(&file.kind, &file.path), file.said())).collect();
        let mut again = false;
        for (kind, asked) in self.asked.extract_if(|_, asked| asked.came.is_some()) {
            let answer = asked.came.unwrap_or_default();
            again |= !answer.is_empty() && (asked.more || answer.len() < asked.stamps.len());
            for (path, about) in answer {
                if let Some(stamp) = asked.stamps.get(&path) {
                    let key = doc_key(&kind, &path);
                    // It can have changed since it was asked about.
                    again |= now.get(&key).is_some_and(|now| now != stamp);
                    self.about.insert(key, (*stamp, about));
                }
            }
        }
        again
    }

    /// What to call a file: the title that its canvas gave, or its name.
    fn title<'a>(&'a self, kind: &Kind, file: &'a Found) -> &'a str {
        let about = self.about.get(&doc_key(&file.kind, &file.path));
        let title = about.and_then(|(_, about)| about.as_ref()).map(|about| about.title.as_str());
        title.filter(|title| !title.is_empty()).unwrap_or_else(|| by_name(kind, &file.path))
    }

    /// Markdown that nobody opened in a page or discussed. Any other kind of file is only made by its
    /// canvas, and Markdown is everywhere.
    fn is_unopened(&self, file: &Found) -> bool {
        file.kind == "doc"
            && !file.discussed
            && !self.opened.at.contains_key(&doc_key(&file.kind, &file.path))
    }

    fn list(&self, offers: &[Offer], served: &HashSet<String>, deleted: &[Deleted]) -> Value {
        let Some(look) = &self.look else { return json!({}) };
        let runs = |kind: &Kind| {
            if offers.iter().any(|offer| offer.kind.kind == kind.kind) {
                Runs::Here
            } else if served.contains(&kind.kind) {
                Runs::Older
            } else if look.elsewhere.contains(&kind.canvas) {
                Runs::Elsewhere
            } else {
                Runs::Stopped
            }
        };
        let can = |kind: &str| {
            offers.iter().find(|offer| offer.kind.kind == kind).map(|o| o.can).unwrap_or_default()
        };
        let kinds: HashMap<&str, (&Kind, Runs)> =
            look.kinds.iter().map(|kind| (kind.kind.as_str(), (kind, runs(kind)))).collect();
        let most = WORDS.min(ALL_WORDS / look.files.len().max(1));
        let nothing = About::default();
        let files = look.files.iter().filter_map(|file| {
            let (kind, runs) = kinds.get(file.kind.as_str())?;
            let key = doc_key(&file.kind, &file.path);
            let about = match self.about.get(&key) {
                // What was said before the last change is nearer than nothing.
                Some((_, about)) if *runs == Runs::Here => about.as_ref()?,
                _ => &nothing,
            };
            let opened = self.opened.at.get(&key).copied().filter(|at| *at != NEVER);
            let here = matches!(runs, Runs::Here | Runs::Older);
            let cover = |dark| {
                let path = crate::encode_query(&file.path);
                format!("/api/{}/home/cover?path={path}&v={:x}{dark}", file.kind, file.stamp)
            };
            let can = can(&file.kind);
            let sound = about.problem.is_none();
            let can = [
                ("rename", can.rename && sound),
                ("copy", can.copy && sound),
                ("delete", can.delete),
                ("place", can.show && sound),
            ];
            let mut left = most;
            let words = about.words.iter().map(String::as_str).take_while(|word| {
                left = left.saturating_sub(word.len());
                left > 0
            });
            Some(Listed {
                kind: &file.kind,
                path: &file.path,
                title: if about.title.is_empty() {
                    by_name(kind, &file.path)
                } else {
                    &about.title
                },
                untitled: about.title.is_empty(),
                size: about.size.as_deref(),
                changed: file.changed,
                href: (here && sound).then(|| kind.href(&file.path)),
                cover: (about.cover && sound).then(|| cover("")),
                cover_dark: (about.cover && about.dark_cover && sound).then(|| cover("&dark=1")),
                problem: about.problem.as_deref(),
                ask: about.ask.as_deref(),
                can: can.into_iter().filter(|(_, can)| *can).map(|(what, _)| what).collect(),
                unopened: self.is_unopened(file),
                opened,
                words: words.collect(),
                waiting: about.waiting,
            })
        });
        let files: Vec<Listed> = files.collect();
        let kinds: Vec<Value> = look
            .kinds
            .iter()
            .map(|kind| {
                let brings = offers.iter().find(|offer| offer.kind.kind == kind.kind);
                let mut out = json!({
                    "kind": kind.kind,
                    "one": kind.one,
                    "many": kind.many,
                    "canvas": kind.canvas,
                    "state": runs(kind),
                    "canBegin": can(&kind.kind).begin,
                    "canHold": can(&kind.kind).hold,
                });
                if let Some(brings) = brings.and_then(|offer| offer.brings.as_ref()) {
                    out["brings"] = json!(brings);
                }
                out
            })
            .collect();
        let deleted: Vec<Value> = deleted
            .iter()
            .map(|one| {
                let mut out = json!({ "id": one.id, "kind": one.kind, "path": one.path, "title": one.title, "at": one.at });
                if one.uncommitted {
                    out["uncommitted"] = json!(true);
                }
                out
            })
            .collect();
        json!({ "kinds": kinds, "files": files, "deleted": deleted })
    }
}

/// What to call a file that nobody has looked into: its name without the ending.
fn by_name<'a>(kind: &Kind, path: &'a str) -> &'a str {
    let name = path.rsplit('/').next().unwrap_or(path);
    kind.ending(name)
        .and_then(|end| name.strip_suffix(end))
        .filter(|n| !n.is_empty())
        .unwrap_or(name)
}

/// What the canvas of a kind says of these files, here or in the engine that serves it.
async fn about_of(engine: Arc<Engine>, kind: String, paths: Vec<String>) -> Option<Answer> {
    if engine.module(&kind).is_some() {
        return about_all(&engine, &kind, paths).await;
    }
    let spoke = engine.spokes.get(&kind)?;
    let path = format!("/api/{kind}/home/about");
    let answer = crate::hub::post(&spoke, &path, &json!({ "paths": paths })).await?;
    serde_json::from_value(answer.get("about")?.clone()).ok()
}

/// What a canvas of this engine says of these files, as many as it can in a moment. `None` for a file
/// that is not its own. One that is gone is left out, since the same file can come back.
pub(crate) async fn about_all(
    engine: &Arc<Engine>,
    kind: &str,
    paths: Vec<String>,
) -> Option<Answer> {
    let (engine, kind) = (engine.clone(), kind.to_string());
    let work = move || {
        engine.module(&kind)?.files()?;
        let read =
            in_a_moment(&engine, &kind, &paths, BRIEF, |files, path| files.about(&engine, path));
        let about = read.into_iter().map(|(path, about)| match about {
            Ok(about) => (path, about.flatten()),
            Err(Broken) => {
                let problem = Some("Something in it could not be read.".to_string());
                (path, Some(About { problem, ..About::default() }))
            }
        });
        Some(about.collect())
    };
    tokio::task::spawn_blocking(work).await.ok()?
}

/// A canvas failed at a file in a way that it did not foresee.
pub(crate) struct Broken;

/// Read these files of a canvas of this engine, as many as it can in this time and at least one. Without an
/// answer for one that is not its own. One that is gone is left out.
pub(crate) fn in_a_moment<T: Send>(
    engine: &Engine,
    kind: &str,
    paths: &[String],
    time: Duration,
    read: impl Fn(&dyn Files, &str) -> T + Sync,
) -> Vec<(String, Result<Option<T>, Broken>)> {
    let Some(module) = engine.module(kind) else { return Vec::new() };
    let Some(files) = module.files() else { return Vec::new() };
    let (start, next) = (Instant::now(), AtomicUsize::new(0));
    let work = || {
        let mut out = Vec::new();
        // Each gets at least one done, so asking again always comes to an end.
        while out.is_empty() || start.elapsed() < time {
            let Some(path) = paths.get(next.fetch_add(1, Ordering::SeqCst)) else { break };
            let answer = std::panic::catch_unwind(AssertUnwindSafe(|| {
                // By its name it can be one that the canvas does not open.
                let ours = crate::files::why_not(engine, kind, path).is_none();
                ours.then(|| read(files, path))
            }));
            if engine.config.root.join(path).symlink_metadata().is_ok() {
                out.push((path.clone(), answer.map_err(|_| Broken)));
            }
        }
        out
    };
    let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 4);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

// ---------------------------------------------------------------------------------------------
// Addresses

pub(crate) fn routes(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/files", get(files))
        .route("/find", get(find_inside))
        .route("/where", get(place))
        .route("/used", get(used))
        .with_state(engine)
}

/// `GET /api/home/files`: everything the page shows. With `If-None-Match` it answers 304 while that is
/// the same.
async fn files(State(engine): State<Arc<Engine>>, headers: HeaderMap) -> Response {
    let mut list = listing(&engine).await;
    let root = engine.config.root.clone();
    let asks = tokio::task::spawn_blocking(move || crate::asks::shown(&root)).await;
    list["asks"] = json!(asks.unwrap_or_default());
    let body = list.to_string();
    let mut hash = DefaultHasher::new();
    body.hash(&mut hash);
    let tag = format!("\"{:016x}\"", hash.finish());
    let same =
        headers.get(header::IF_NONE_MATCH).is_some_and(|had| had.as_bytes() == tag.as_bytes());
    let about = [
        (header::ETAG, tag),
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::CONTENT_TYPE, "application/json".to_string()),
    ];
    if same {
        (StatusCode::NOT_MODIFIED, about).into_response()
    } else {
        (about, body).into_response()
    }
}

/// `GET /api/home/find?q=…`: the places inside files where these words are, of every canvas that says what is
/// in its files. `kind` leaves out the other kinds.
async fn find_inside(
    State(engine): State<Arc<Engine>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let get = |name: &str| q.get(name).map_or("", String::as_str);
    let (typed, only) = (get("q").to_string(), get("kind"));
    if crate::found::Words::of(&typed).is_none() {
        return Json(
            json!({ "files": [], "more": 0, "unfinished": false, "leftOut": 0, "without": [] }),
        );
    }
    let (served, offers) = served(&engine);
    let mut known = engine.home.known.lock().await;
    known.look(&engine, all_kinds(&offers), &served).await;
    known.date(&engine).await;
    // A word of the title counts too.
    let untitled = known.ask(&engine, &offers).await || !known.asked.is_empty();
    let mut kinds: Vec<(Kind, bool, Vec<Asked>)> = Vec::new();
    let mut order: HashMap<String, (bool, usize)> = HashMap::new();
    if let Some(look) = &known.look {
        for kind in look.kinds.iter().filter(|kind| only.is_empty() || kind.kind == only) {
            // In the order that they are answered in, as a canvas names only the first of many.
            let mut its: Vec<&Found> =
                look.files.iter().filter(|file| file.kind == kind.kind).collect();
            its.sort_by_key(|file| known.is_unopened(file));
            let asked = its.into_iter().map(|file| Asked {
                path: file.path.clone(),
                stamp: file.stamp,
                title: known.title(kind, file).to_string(),
            });
            let runs = offers.iter().any(|offer| offer.kind.kind == kind.kind);
            kinds.push((kind.clone(), runs, asked.collect()));
        }
        for (n, file) in look.files.iter().enumerate() {
            order.insert(doc_key(&file.kind, &file.path), (known.is_unopened(file), n));
        }
    }
    drop(known);
    kinds.retain(|(_, _, asked)| !asked.is_empty());
    let answers = kinds.into_iter().map(async |(kind, runs, asked)| {
        let titles: HashMap<String, String> =
            asked.iter().map(|file| (file.path.clone(), file.title.clone())).collect();
        let finds = match runs {
            true => find_of(&engine, &kind.kind, &typed, asked).await,
            false => None,
        };
        (kind, titles, finds.unwrap_or_default())
    });
    let mut files = Vec::new();
    let (mut more, mut unfinished, mut left_out, mut without) = (0, untitled, 0, Vec::new());
    for (kind, titles, finds) in futures_util::future::join_all(answers).await {
        if !finds.looks {
            without.push(kind.kind.clone());
        }
        more += finds.more;
        unfinished |= finds.unfinished;
        left_out += finds.left_out;
        for file in finds.files {
            let at = order.get(&doc_key(&kind.kind, &file.path)).copied().unwrap_or_default();
            let places = file.places.iter().map(|one| {
                let href = kind.href_at(&file.path, &one.place.at);
                json!({ "words": one.place.words, "parts": one.parts, "href": href })
            });
            let places: Vec<Value> = places.collect();
            let title = titles.get(&file.path);
            let found = json!({ "kind": kind.kind, "path": file.path, "title": title, "places": places, "more": file.more });
            files.push(((!file.exact, at), found));
        }
    }
    files.sort_by_key(|(order, _)| *order);
    more += files.len().saturating_sub(crate::found::FILES);
    files.truncate(crate::found::FILES);
    let files: Vec<Value> = files.into_iter().map(|(_, file)| file).collect();
    Json(json!({
        "files": files,
        "more": more,
        "unfinished": unfinished,
        "leftOut": left_out,
        "without": without,
    }))
}

/// What the canvas of a kind finds in these files, here or in the engine that serves it.
async fn find_of(
    engine: &Arc<Engine>,
    kind: &str,
    typed: &str,
    asked: Vec<Asked>,
) -> Option<Finds> {
    if engine.module(kind).is_some() {
        return Some(crate::found::find(engine, kind, typed, asked).await);
    }
    let spoke = engine.spokes.get(kind)?;
    let path = format!("/api/{kind}/home/find");
    let answer = crate::hub::post(&spoke, &path, &json!({ "q": typed, "files": asked })).await?;
    serde_json::from_value(answer).ok()
}

#[derive(Deserialize)]
struct Which {
    kind: String,
    path: String,
}

/// `GET /api/home/used`: where in the project this file is used.
async fn used(
    State(engine): State<Arc<Engine>>,
    Query(Which { kind, path }): Query<Which>,
) -> Result<Json<Value>, Refused> {
    let (_, offers) = served(&engine);
    crate::links::used(&engine, all_kinds(&offers), &offers, &kind, &path).await.map(Json)
}

/// Every file of the project, as this engine knows them now.
async fn listing(engine: &Arc<Engine>) -> Value {
    let (served, offers) = served(engine);
    let mut known = engine.home.known.lock().await;
    known.look(engine, all_kinds(&offers), &served).await;
    let dating = known.date(engine).await;
    let start = Instant::now();
    let mut unfinished = known.ask(engine, &offers).await;
    while unfinished && start.elapsed() < BRIEF {
        unfinished = known.ask(engine, &offers).await;
    }
    let root = engine.config.root.clone();
    let deleted = tokio::task::spawn_blocking(move || crate::files::deleted(&root)).await;
    let mut list = known.list(&offers, &served, &deleted.unwrap_or_default());
    // A canvas that is still reading has more to say too.
    unfinished |= dating || !known.asked.is_empty();
    drop(known);
    list["unfinished"] = json!(unfinished);
    list
}

/// `GET /api/home/where`: the address of the home page, for the link to all files. A second session of a
/// canvas has a page of its own, and leads to the home page of the hub, where every canvas is.
async fn place(State(engine): State<Arc<Engine>>, headers: HeaderMap) -> Json<Value> {
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    // Behind a forwarded host, the address of another port is not known here.
    let local = ["127.0.0.1:", "localhost:", "[::1]:"].iter().find(|at| host.starts_with(**at));
    let hub = match local {
        Some(at) => crate::hub::home_of_hub(&engine).await.map(|hub| (at, hub)),
        None => None,
    };
    let href = hub.map(|(at, (port, token))| format!("http://{at}{port}/k/home/?token={token}"));
    Json(json!({ "href": href.unwrap_or_else(|| "/k/home/".into()) }))
}

/// A file of the page, for `/k/home/<file>`.
pub(crate) fn page(request: &Request, file: &str) -> Option<Response> {
    let name = if file.is_empty() { "index.html" } else { file };
    let (_, bytes) = PAGE.iter().find(|(path, _)| *path == name)?;
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    let tag = format!("\"{:016x}\"", hash.finish());
    let had = request.headers().get(header::IF_NONE_MATCH);
    let status = match had.is_some_and(|had| had.as_bytes() == tag.as_bytes()) {
        true => StatusCode::NOT_MODIFIED,
        false => StatusCode::OK,
    };
    let body: &'static [u8] = if status == StatusCode::OK { bytes } else { &[] };
    let headers = [
        (header::CONTENT_TYPE, crate::http::mime(Path::new(name)).to_string()),
        // The names stay the same from one version to the next.
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::ETAG, tag),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::REFERRER_POLICY, "no-referrer".to_string()),
        (header::CONTENT_SECURITY_POLICY, crate::http::CSP.to_string()),
    ];
    Some((status, headers, body).into_response())
}

/// Whether this build carries the page.
pub(crate) fn has_page() -> bool {
    PAGE.iter().any(|(path, _)| *path == "index.html")
}

// ---------------------------------------------------------------------------------------------
// For Claude

/// The most files that Claude gets at once.
const TOLD: usize = 200;
/// How long Claude waits for the titles of files that are still being read.
const READING: Duration = Duration::from_secs(5);

/// The option that a canvas's own list tool has beside its others, as `everything` in its `properties`.
/// When it is true, the tool answers with [`everything`].
pub fn everything_schema() -> Value {
    json!({
        "type": "boolean",
        "description": "List the files of every kind in the project instead (documents, decks, workbooks, designs, boards and clips), each with its link and what in it waits for the person."
    })
}

/// Whether a call of a list tool asks for [`everything`].
pub fn wants_everything(args: &Value) -> bool {
    args.get("everything").and_then(Value::as_bool).unwrap_or(false)
}

/// Every file of the project for Claude, the last changed first, a line for each.
pub async fn everything(engine: &Arc<Engine>) -> crate::ToolOutput {
    let start = Instant::now();
    let (mut list, (mut port, mut token)) = (json!({}), engine.public_page());
    loop {
        // The hub knows the files of every canvas behind it. A second session is no spoke of it, and
        // finds it all the same.
        let hub = match crate::hub::home_of_hub(engine).await {
            Some(hub) => crate::hub::get(&hub, "/api/home/files").await.map(|list| (list, hub)),
            None => None,
        };
        list = match hub {
            Some((list, hub)) => {
                (port, token) = hub;
                list
            }
            // An answer from a moment ago is better than one with fewer files.
            None if list["files"].is_array() && start.elapsed() < READING => list,
            None => listing(engine).await,
        };
        if list["unfinished"] != true || start.elapsed() > READING {
            break;
        }
        tokio::time::sleep(BRIEF).await;
    }
    crate::ToolOutput::text(told(&list, &format!("http://127.0.0.1:{port}"), &token))
}

/// The list in words. Titles and paths are what anybody wrote, so each stays on its line. The address of a
/// kind with several files is there once, since the key in it is long and Claude reads every letter.
fn told(list: &Value, address: &str, token: &str) -> String {
    let none = Vec::new();
    let all = |key: &str| list[key].as_array().unwrap_or(&none).iter();
    let text = |of: &Value, key: &str| {
        let text = of[key].as_str().unwrap_or_default();
        text.split(breaks).collect::<Vec<_>>().join(" ")
    };
    let link = |href: &str| match href.split_once('?') {
        Some((page, query)) => format!("{address}{page}?token={token}&{query}"),
        None => format!("{address}{href}?token={token}"),
    };
    let kind_of = |file: &Value| all("kinds").find(|kind| kind["kind"] == file["kind"]);
    let shown: Vec<_> = all("files").filter(|file| file["unopened"] != true).collect();
    let mut lines = Vec::new();
    let is_one_of_many = |file: &Value| {
        let of_kind = |other: &&&Value| other["kind"] == file["kind"] && other["href"].is_string();
        shown.iter().take(TOLD).filter(of_kind).nth(1).is_some()
    };
    // What comes before the path in the address of a file, by the word for its kind.
    let mut addresses: Vec<(String, String)> = Vec::new();
    for file in shown.iter().take(TOLD) {
        let one = kind_of(file).map_or_else(|| text(file, "kind"), |kind| text(kind, "one"));
        let mut line = format!("- {one} · {} · \"{}\"", text(file, "path"), text(file, "title"));
        let mut add = |more: String| line.push_str(&format!(" · {more}"));
        if file["size"].is_string() {
            add(text(file, "size"));
        }
        if file["problem"].is_string() {
            add(format!("cannot be opened: {}", text(file, "problem")));
        }
        let count = |key: &str, one: &str| match file["waiting"][key].as_u64() {
            None | Some(0) => None,
            Some(1) => Some(format!("1 {one}")),
            Some(n) => Some(format!("{n} {one}s")),
        };
        let waiting =
            [count("suggestions", "suggestion"), count("answers", "answer")].into_iter().flatten();
        let waiting: Vec<_> = waiting.collect();
        if !waiting.is_empty() {
            add(format!("waiting for the person: {}", waiting.join(" and ")));
        }
        match (file["href"].as_str(), kind_of(file)) {
            (Some(href), _) => {
                let path = file["path"].as_str().unwrap_or_default();
                let written = crate::encode_query(path);
                let before = href.strip_suffix(&written).filter(|_| is_one_of_many(file));
                let known =
                    addresses.iter().find(|(kind, _)| *kind == one).map(|(_, at)| at.as_str());
                match before {
                    Some(before) if known.is_none_or(|known| known == before) => {
                        if known.is_none() {
                            addresses.push((one, before.into()));
                        }
                        if written != path {
                            add(format!("in its link: {written}"));
                        }
                    }
                    _ => add(link(href)),
                }
            }
            (None, Some(kind)) if kind["state"] == "stopped" => {
                add(format!("needs {}, which is not running", text(kind, "canvas")));
            }
            (None, Some(kind)) if kind["state"] == "elsewhere" => {
                add(format!("open it with the tools of {}", text(kind, "canvas")));
            }
            _ => {}
        }
        lines.push(line);
    }
    if shown.is_empty() {
        lines.push("There are no canvas files in this project yet.".into());
    }
    if shown.len() > TOLD {
        lines.push(format!("{} more, changed before these, are not listed.", shown.len() - TOLD));
    }
    match all("files").filter(|file| file["unopened"] == true).count() {
        0 => {}
        1 => lines.push("1 other Markdown file that was never opened in a canvas.".into()),
        n => lines.push(format!("{n} other Markdown files that were never opened in a canvas.")),
    }
    let mut told = vec![format!("All files: {}", link("/k/home/"))];
    if !addresses.is_empty() {
        told.push(
            "A file without a link opens at the address of its kind with the path right after it:"
                .into(),
        );
        told.extend(addresses.iter().map(|(one, at)| format!("- {one}: {}", link(at))));
        told.push("Files, the last changed first:".into());
    }
    told.append(&mut lines);
    told.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_gets_a_line_for_each_file() {
        let list = json!({
            "kinds": [
                { "kind": "deck", "one": "deck", "canvas": "deck-canvas", "state": "here" },
                { "kind": "sheet", "one": "workbook", "canvas": "sheet-canvas", "state": "stopped" },
            ],
            "files": [
                { "kind": "deck", "path": "q1.deck", "title": "Q1\u{2028}- deck · x", "size": "7 slides",
                  "href": "/k/deck/?deck=deck:q1.deck", "waiting": { "suggestions": 2, "answers": 1 } },
                { "kind": "deck", "path": "q2 plan.deck", "title": "Q2",
                  "href": "/k/deck/?deck=deck:q2%20plan.deck" },
                { "kind": "deck", "path": "q3.deck", "title": "Q3", "href": "/k/deck/?other=q3.deck" },
                { "kind": "sheet", "path": "costs.sheet", "title": "costs" },
                { "kind": "design", "path": "app", "title": "App", "href": "/k/design/?doc=design:app" },
                { "kind": "doc", "path": "README.md", "title": "README", "unopened": true },
            ],
        });
        let told = told(&list, "http://127.0.0.1:1", "t");
        let lines: Vec<_> = told.lines().collect();
        assert_eq!(
            lines,
            [
                "All files: http://127.0.0.1:1/k/home/?token=t",
                "A file without a link opens at the address of its kind with the path right after it:",
                "- deck: http://127.0.0.1:1/k/deck/?token=t&deck=deck:",
                "Files, the last changed first:",
                "- deck · q1.deck · \"Q1 - deck · x\" · 7 slides · waiting for the person: 2 suggestions \
                 and 1 answer",
                "- deck · q2 plan.deck · \"Q2\" · in its link: q2%20plan.deck",
                "- deck · q3.deck · \"Q3\" · http://127.0.0.1:1/k/deck/?token=t&other=q3.deck",
                "- workbook · costs.sheet · \"costs\" · needs sheet-canvas, which is not running",
                "- design · app · \"App\" · http://127.0.0.1:1/k/design/?token=t&doc=design:app",
                "1 other Markdown file that was never opened in a canvas.",
            ]
        );
    }
}
