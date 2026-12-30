//! Keeps what a workbook shows from data files up to date: before a tool answers, when a page changes
//! what is asked, and when a file changes on disk.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use canvas_engine::docs::ORIGIN_DISK;
use canvas_engine::yrs::sync::protocol::MSG_AWARENESS;
use canvas_engine::yrs::{Doc, Transact};
use canvas_engine::{Engine, LiveDoc, Persist, doc_key};
use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use sheet_live::Session;
use sheet_live::blocks::{self, Question};
use sheet_source::Stamp;
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

use crate::listen::Posted;
use crate::store::SheetStore;
use crate::tools::timezone;
use crate::{KIND, presence};

/// How long to wait for more changes before reading, so that typing or a large copy is read once.
const QUIET: Duration = Duration::from_millis(80);

/// How many of those waits a document has to open in.
const TRIES: u32 = 750;
/// How often an answer may lead to another question, as when a filter reads a pivot's cell.
const ROUNDS: usize = 8;

/// A file's state when each block's answer was read from it.
type Stamps = HashMap<String, Option<Stamp>>;

/// The workbooks this process has open, and what they read from data files.
pub struct Sources {
    root: PathBuf,
    sessions: Mutex<HashMap<String, Arc<Mutex<Session>>>>,
    /// By workbook. Held while its files are read, so that they are read once.
    stamps: Mutex<HashMap<String, Arc<Mutex<Stamps>>>>,
    watching: Arc<Mutex<Watching>>,
    watcher: Mutex<Option<Watch>>,
    /// Known from the first call or page on.
    engine: OnceLock<Weak<Engine>>,
}

struct Watch {
    watcher: RecommendedWatcher,
    /// Each folder that is watched, by the one it was then: another in its place is not.
    folders: HashMap<PathBuf, u64>,
}

/// The files each workbook reads, and how to tell it that one has changed.
#[derive(Default)]
struct Watching {
    files: HashMap<String, HashSet<PathBuf>>,
    tell: HashMap<String, Vec<Arc<Notify>>>,
    /// Folders that were moved or deleted, and are no longer watched even when they are back.
    gone: HashSet<PathBuf>,
}

/// Reads the files side by side, on as many threads as there are cores.
fn read<'a>(
    root: &Path,
    todo: impl Iterator<Item = &'a Question>,
) -> Vec<(String, sheet_data::Answer)> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut out = Vec::new();
    for some in todo.collect::<Vec<_>>().chunks(cores) {
        std::thread::scope(|scope| {
            let each = some.iter().map(|asked| {
                let read = move || sheet_source::answer(root, &asked.query);
                (asked.id.clone(), scope.spawn(read))
            });
            let each: Vec<_> = each.collect();
            for ((id, thread), asked) in each.into_iter().zip(some) {
                // A file that breaks its reader is a file that cannot be read.
                let answer = thread.join().unwrap_or_else(|_| {
                    let why = format!("{} cannot be read", asked.query.reads().source.path);
                    sheet_data::Answer::problem(&asked.query, why)
                });
                out.push((id, answer));
            }
        });
    }
    out
}

/// Takes a workbook that nobody has open into a session, with the answers from its data files.
pub fn answer_all(root: &Path, doc: &Doc, session: &mut Session) {
    session.sync(doc);
    for _ in 0..ROUNDS {
        let asked = blocks::questions(session);
        if asked.iter().all(|asked| asked.answered) {
            return;
        }
        let answers = read(root, asked.iter().filter(|asked| !asked.answered));
        let ids: Vec<String> = asked.into_iter().map(|asked| asked.id).collect();
        let mut txn = doc.transact_mut();
        blocks::answer(&mut txn, &answers, &ids);
        session.sync_in(&mut txn);
    }
}

impl Sources {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            sessions: Mutex::default(),
            stamps: Mutex::default(),
            watching: Arc::default(),
            watcher: Mutex::default(),
            engine: OnceLock::new(),
        }
    }

    /// A workbook's values in this process.
    pub fn session(&self, path: &str) -> Arc<Mutex<Session>> {
        let mut all = self.sessions.lock().unwrap();
        let new = || {
            let mark = format!("{:08x}", rand::random::<u32>());
            let kit = sheet_kit::SheetKit::neutral();
            let mut session = Session::new(mark, kit, Box::new(sheet_calc::Engine::new()));
            session.set_timezone(timezone());
            Arc::new(Mutex::new(session))
        };
        all.entry(path.to_string()).or_insert_with(new).clone()
    }

    /// Forgets a workbook that was deleted. One that comes to its place is read anew.
    pub fn forget(&self, path: &str) {
        self.sessions.lock().unwrap().remove(path);
        self.stamps.lock().unwrap().remove(path);
    }

    /// The same, when there is one already.
    pub fn known(&self, path: &str) -> Option<Arc<Mutex<Session>>> {
        self.sessions.lock().unwrap().get(path).cloned()
    }

    /// Answers what a workbook asks of its data files, where it has no answer or the file has changed.
    /// Says whether it links any.
    pub fn refresh(&self, path: &str, doc: &Doc) -> bool {
        if !blocks::any_sources(&doc.transact()) {
            self.watch(path, HashSet::new());
            return false;
        }
        let stamps = self.stamps.lock().unwrap().entry(path.to_string()).or_default().clone();
        let mut stamps = stamps.lock().unwrap();
        let session = self.session(path);
        for _ in 0..ROUNDS {
            let asked = {
                let mut session = session.lock().unwrap();
                session.sync(doc);
                blocks::questions(&session)
            };
            let source = |asked: &Question| PathBuf::from(&asked.query.reads().source.path);
            self.watch(path, asked.iter().map(source).collect());
            let ids: Vec<String> = asked.iter().map(|asked| asked.id.clone()).collect();
            stamps.retain(|id, _| ids.contains(id));
            // Taken before the file is read, so a change in between is found the next time.
            let now = |asked: &Question| Stamp::of(&self.root, &asked.query.reads().source);
            let todo: Vec<(Question, Option<Stamp>)> = asked
                .into_iter()
                .map(|asked| (now(&asked), asked))
                .filter(|(now, asked)| !asked.answered || stamps.get(&asked.id) != Some(now))
                .map(|(now, asked)| (asked, now))
                .collect();
            let answers = read(&self.root, todo.iter().map(|(asked, _)| asked));
            let mut txn = doc.transact_mut_with(ORIGIN_DISK);
            blocks::answer(&mut txn, &answers, &ids);
            drop(txn);
            if todo.is_empty() {
                break;
            }
            stamps.extend(todo.into_iter().map(|(asked, stamp)| (asked.id, stamp)));
        }
        true
    }

    /// Watches the files a workbook reads, in place of those it read before.
    fn watch(&self, path: &str, files: HashSet<PathBuf>) {
        let root = self.root.canonicalize().unwrap_or_else(|_| self.root.clone());
        let ways = || files.iter().flat_map(|file| ways(&root, file)).collect::<HashSet<_>>();
        {
            let mut watching = self.watching.lock().unwrap();
            match files.is_empty() {
                true => watching.files.remove(path),
                false => watching.files.insert(path.to_string(), ways()),
            };
        }
        if files.is_empty() {
            return;
        }
        let mut watcher = self.watcher.lock().unwrap();
        if watcher.is_none() {
            let watching = self.watching.clone();
            let made = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let mut watching = watching.lock().unwrap();
                // Some events were lost, so any file may have changed.
                let Some(event) = event.ok().filter(|event| !event.need_rescan()) else {
                    watching.tell.values().flatten().for_each(|tell| tell.notify_one());
                    return;
                };
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                if matches!(
                    event.kind,
                    EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                ) {
                    let above = |changed: &&PathBuf| {
                        let mut files = watching.files.values().flatten();
                        files.any(|file| file != *changed && file.starts_with(changed))
                    };
                    let gone: Vec<PathBuf> = event.paths.iter().filter(above).cloned().collect();
                    watching.gone.extend(gone);
                }
                // A folder on the way to a file can come and go as well.
                let touches =
                    |file: &PathBuf| event.paths.iter().any(|changed| file.starts_with(changed));
                for (path, _) in
                    watching.files.iter().filter(|(_, files)| files.iter().any(touches))
                {
                    watching
                        .tell
                        .get(path)
                        .into_iter()
                        .flatten()
                        .for_each(|tell| tell.notify_one());
                }
            });
            match made {
                Ok(made) => *watcher = Some(Watch { watcher: made, folders: HashMap::new() }),
                // A tool still looks at the files before it answers.
                Err(e) => return say(format!("could not watch the data files for changes: {e}")),
            }
        }
        let Some(watch) = watcher.as_mut() else { return };
        for gone in std::mem::take(&mut self.watching.lock().unwrap().gone) {
            watch.folders.retain(|folder, _| !folder.starts_with(&gone));
        }
        // Every folder on the way is watched, since any of them can be replaced, and so can a file. While
        // that is set up, a new one can appear, so it is looked at again until nothing is new.
        for _ in 0..ROUNDS {
            let ways = ways();
            let new: Vec<(PathBuf, u64)> = folders(&root, &ways)
                .into_iter()
                .filter(|(folder, id)| watch.folders.get(folder) != Some(id))
                .collect();
            self.watching.lock().unwrap().files.insert(path.to_string(), ways);
            if new.is_empty() {
                break;
            }
            for (folder, id) in new {
                let _ = watch.watcher.unwatch(&folder);
                match watch.watcher.watch(&folder, RecursiveMode::NonRecursive) {
                    Ok(()) => watch.folders.insert(folder, id),
                    Err(_) => watch.folders.remove(&folder),
                };
            }
        }
    }

    /// Says which engine the documents are open in.
    pub fn serve(&self, engine: &Arc<Engine>) {
        let _ = self.engine.set(Arc::downgrade(engine));
    }

    /// The document that the engine has open for a workbook.
    fn live(&self, path: &str) -> Option<Arc<LiveDoc>> {
        self.engine.get()?.upgrade()?.docs.get(&doc_key(KIND, path))
    }

    /// Keeps an open document up to date for as long as this process runs.
    fn follow(self: &Arc<Self>, path: &str, doc: &Doc) {
        // Outside the engine, as in a test of the files alone, nobody waits for answers.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let tell = Arc::new(Notify::new());
        let mut watching = self.watching.lock().unwrap();
        watching.tell.entry(path.to_string()).or_default().push(tell.clone());
        drop(watching);
        let changed = tell.clone();
        if let Err(e) = doc.observe_update_v1("sources", move |_, _| changed.notify_one()) {
            return say(format!("could not follow {path} for its data files: {e}"));
        }
        tell.notify_one();
        let (sources, path, doc) = (Arc::downgrade(self), path.to_string(), doc.clone());
        runtime.spawn(async move {
            let (mut tries, mut placed) = (0, false);
            // Kept from one round to the next, since a day can begin while a file is read.
            let mut quarter = Box::pin(tokio::time::sleep(to_quarter()));
            loop {
                tokio::select! {
                    () = tell.notified() => {}
                    () = &mut quarter => {}
                }
                tokio::time::sleep(QUIET).await;
                let new_day = quarter.is_elapsed();
                if new_day {
                    quarter.set(tokio::time::sleep(to_quarter()));
                }
                let Some(sources) = sources.upgrade() else { return };
                let live = match sources.live(&path) {
                    Some(live) => live,
                    // It is still being opened, unless that failed.
                    None if tries == TRIES => return,
                    None => {
                        tries += 1;
                        tell.notify_one();
                        continue;
                    }
                };
                // Two calls that open a workbook at once load it twice, and one document is dropped.
                if live.doc().guid() != doc.guid() {
                    let mut watching = sources.watching.lock().unwrap();
                    if let Some(all) = watching.tell.get_mut(&path) {
                        all.retain(|other| !Arc::ptr_eq(other, &tell));
                    }
                    let _ = doc.unobserve_update_v1("sources");
                    return;
                }
                if !std::mem::replace(&mut placed, true) {
                    follow_place(&live, tell.clone());
                }
                let path = path.clone();
                let work = tokio::task::spawn_blocking(move || {
                    let doc = live.doc();
                    if blocks::any_sources(&doc.transact()) {
                        let session = sources.session(&path);
                        let mut session = session.lock().unwrap();
                        if let Some(zone) = presence::timezone(live.awareness()) {
                            session.set_timezone(Some(zone));
                        }
                        if new_day {
                            session.refresh(Duration::ZERO);
                        }
                    }
                    sources.refresh(&path, doc)
                });
                if let Err(e) = work.await {
                    say(format!("could not bring the data files up to date: {e}"));
                }
            }
        });
    }
}

/// Tells when the person at the page is in another time zone than before, where today can be another
/// day.
fn follow_place(live: &Arc<LiveDoc>, tell: Arc<Notify>) {
    let mut changes = live.subscribe();
    let mut last = presence::timezone(live.awareness());
    let live = Arc::downgrade(live);
    tokio::spawn(async move {
        loop {
            match changes.recv().await {
                // The first byte says what a message is about.
                Ok(change) if change.message.first() != Some(&MSG_AWARENESS) => continue,
                Err(RecvError::Closed) => return,
                // Some were missed, which can have been about this.
                Ok(_) | Err(RecvError::Lagged(_)) => {}
            }
            let Some(live) = live.upgrade() else { return };
            let zone = presence::timezone(live.awareness());
            if zone.is_some() && last != zone {
                last = zone;
                tell.notify_one();
            }
        }
    });
}

/// The time to the next quarter of an hour, and a second. In every time zone a day begins at one, and
/// a pivot that is filtered by today's date then asks something else.
fn to_quarter() -> Duration {
    const QUARTER: u64 = 15 * 60;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    Duration::from_secs(QUARTER - now % QUARTER + 1)
}

/// Writes to the log, which may have nobody left to read it.
fn say(what: String) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "{what}");
}

/// The paths a file goes by: as it is written, and with each link on the way followed, to the end.
fn ways(root: &Path, file: &Path) -> Vec<PathBuf> {
    // As many links as Linux follows.
    const LINKS: usize = 40;
    let mut out = vec![tidy(&root.join(file))];
    while out.len() <= LINKS {
        let last = &out[out.len() - 1];
        let mut parts: Vec<&Path> = last.ancestors().filter(|p| p.starts_with(root)).collect();
        parts.reverse();
        let link = parts.into_iter().find_map(|part| Some((part, std::fs::read_link(part).ok()?)));
        let Some((link, to)) = link else { break };
        let rest = last.strip_prefix(link).unwrap_or(Path::new(""));
        let folder = link.parent().unwrap_or(root);
        // Joined with nothing, a path would end in a slash.
        let next = match rest.as_os_str().is_empty() {
            true => folder.join(to),
            false => folder.join(to).join(rest),
        };
        let next = tidy(&next);
        // What leads out of the project is not read, and not watched.
        if !next.starts_with(root) || out.contains(&next) {
            break;
        }
        out.push(next);
    }
    out
}

/// The folders on the way to some files that are there, without those behind a link, each with what
/// tells it from another that takes its place.
fn folders(root: &Path, ways: &HashSet<PathBuf>) -> HashMap<PathBuf, u64> {
    #[cfg(unix)]
    let which = |meta: &Metadata| std::os::unix::fs::MetadataExt::ino(meta);
    #[cfg(windows)]
    let which = |meta: &Metadata| std::os::windows::fs::MetadataExt::creation_time(meta);
    let mut out = HashMap::new();
    for way in ways {
        let mut above: Vec<&Path> =
            way.ancestors().skip(1).filter(|folder| folder.starts_with(root)).collect();
        above.reverse();
        for folder in above {
            let meta = std::fs::symlink_metadata(folder).ok().filter(|meta| meta.is_dir());
            let Some(meta) = meta else { break };
            out.insert(folder.to_path_buf(), which(&meta));
        }
    }
    out
}

/// A path without `.` and `..`, which is how the watcher names it.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// The store, for documents whose data files are followed from the moment they open.
pub struct Kept {
    pub store: Arc<SheetStore>,
    pub sources: Arc<Sources>,
    pub posted: Arc<Posted>,
}

impl Persist for Kept {
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()> {
        self.store.load(key, doc)?;
        self.sources.follow(key, doc);
        self.posted.follow(key, doc);
        Ok(())
    }

    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>> {
        self.store.save(key, doc)
    }

    fn watch_paths(&self, key: &str) -> Vec<PathBuf> {
        self.store.watch_paths(key)
    }

    fn merge_from_disk(&self, key: &str, doc: &Doc, changed: &[PathBuf]) -> anyhow::Result<()> {
        self.store.merge_from_disk(key, doc, changed)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn every_way_to_a_file_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("data/v1/deep")).unwrap();
        symlink("v1", root.join("data/current")).unwrap();
        symlink("../data/current", root.join("data/latest")).unwrap();
        symlink("loop", root.join("loop")).unwrap();
        symlink("/tmp", root.join("out")).unwrap();
        let found = |file: &str| ways(&root, Path::new(file));
        let paths = |all: &[&str]| all.iter().map(|p| root.join(p)).collect::<Vec<_>>();
        let all = ["data/latest/deep/a.csv", "data/current/deep/a.csv", "data/v1/deep/a.csv"];
        assert_eq!(found("./data/latest/deep/a.csv"), paths(&all));
        assert_eq!(found("loop/a.csv"), paths(&["loop/a.csv"]));
        assert_eq!(found("out/a.csv"), paths(&["out/a.csv"]));

        let ways = found("data/latest/deep/a.csv").into_iter().collect();
        let mut folders: Vec<PathBuf> = super::folders(&root, &ways).into_keys().collect();
        folders.sort();
        assert_eq!(folders, paths(&["", "data", "data/v1", "data/v1/deep"]));
    }
}
