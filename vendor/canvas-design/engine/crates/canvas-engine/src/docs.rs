//! Live documents: one Yjs document per open file, shared by the MCP tools and every canvas page,
//! saved half a second after the last change and merged with edits made on disk.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, broadcast, watch};
use yrs::sync::awareness::{self, Awareness, AwarenessUpdate, ClientState};
use yrs::sync::{Message, SyncMessage, Timestamp};
use yrs::updates::encoder::Encode;
use yrs::{ClientID, Doc, Map, Origin, Transact};

/// The origin of a transaction that applies a change read from disk. Such a change does not
/// trigger a save, since the file already holds it.
pub const ORIGIN_DISK: &str = "disk";

/// How long after the last change a document is saved.
pub const SAVE_DELAY: Duration = Duration::from_millis(500);

/// How long changes that keep coming, as while somebody types, put off a save at most.
pub const SAVE_AT_LEAST: Duration = Duration::from_secs(2);

/// How long a save is put off to merge the files on disk first.
const MAX_PUT_OFF: Duration = Duration::from_secs(10);

/// Wait until no change has come for [`SAVE_DELAY`], but no longer than [`SAVE_AT_LEAST`].
async fn quiet(dirty: &Notify) {
    let calm = async { while tokio::time::timeout(SAVE_DELAY, dirty.notified()).await.is_ok() {} };
    let _ = tokio::time::timeout(SAVE_AT_LEAST, calm).await;
}

/// The kind of message, in the y-websocket protocol, that tells a page whether all is in the files: 1 when
/// it is, and 0 while a change waits. Only a page that connects with `saves=1` gets it.
pub const SAVES: u8 = 100;

/// How a module's documents load from and save to disk. Every method runs on a blocking thread.
pub trait Persist: Send + Sync + 'static {
    /// Fill a fresh document from the files on disk. Called once, when the document opens.
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()>;

    /// Write the document to disk and return the files written. Write only files whose content
    /// changed, atomically (write a temporary file, then rename it).
    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>>;

    /// The files and folders whose changes on disk belong to this document.
    fn watch_paths(&self, key: &str) -> Vec<PathBuf>;

    /// Bring changes made on disk into the live document, in a transaction with
    /// [`ORIGIN_DISK`]. `changed` lists the files that changed (some may be gone). The document can
    /// hold edits that are not saved yet, and often does: a save merges first when another process
    /// has written the files. Keep those edits, by applying only what changed on disk since the
    /// last load, save or merge.
    fn merge_from_disk(&self, key: &str, doc: &Doc, changed: &[PathBuf]) -> anyhow::Result<()>;
}

/// A message for the pages viewing a document.
#[derive(Clone, Debug)]
pub struct Broadcast {
    /// The origin of the change, so a page does not get its own change back.
    pub origin: Option<Vec<u8>>,
    /// A y-sync protocol message, already encoded.
    pub message: Arc<Vec<u8>>,
}

/// A page that shows a document. See [`LiveDoc::page`].
pub struct Page {
    pub updates: broadcast::Receiver<Broadcast>,
    live: Arc<LiveDoc>,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.live.pages.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One open document.
pub struct LiveDoc {
    pub key: String,
    /// Names this time that the document is open.
    life: String,
    doc: Doc,
    awareness: Presence,
    /// Which page's socket brought each person's presence, so it goes when that page leaves.
    pub(crate) owners: Mutex<HashMap<ClientID, u64>>,
    tx: broadcast::Sender<Broadcast>,
    /// How many pages show it.
    pages: AtomicUsize,
    dirty: Arc<Notify>,
    pending: Arc<AtomicBool>,
    /// For the pages: whether a change is not in the files yet. While a save runs `pending` is already
    /// false, and this is still true.
    unsaved: watch::Sender<bool>,
    saves: AtomicU64,
    /// Its files were moved away: nothing is written to them any more.
    gone: AtomicBool,
    /// Held across a whole save or merge, so two of them never interleave for one document.
    save_lock: tokio::sync::Mutex<()>,
    /// Each file as it was last loaded, written or merged into this document, so the engine skips
    /// its own writes and changes it has already merged.
    known: Arc<Mutex<HashMap<PathBuf, Known>>>,
    /// Since when saves are put off because the files on disk could not be merged first.
    put_off: Mutex<Option<Instant>>,
}

impl LiveDoc {
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub fn awareness(&self) -> &Presence {
        &self.awareness
    }

    /// A page that shows the document from now until the answer is dropped, with the changes that it has to
    /// hear. Meanwhile the document is not deleted.
    pub fn page(self: &Arc<Self>) -> Page {
        self.pages.fetch_add(1, Ordering::SeqCst);
        Page { live: self.clone(), updates: self.subscribe() }
    }

    fn has_pages(&self) -> bool {
        self.pages.load(Ordering::SeqCst) > 0
    }

    /// Changes to the document and to presence, for a canvas that follows them.
    pub fn subscribe(&self) -> broadcast::Receiver<Broadcast> {
        self.tx.subscribe()
    }

    /// Names this time that the document is open. It is also in the document, for the pages, as `life`
    /// in the map `engine`. A page that connects again gives it (`/ws?doc=…&life=…`) and is let in only
    /// when it is still the same, since the copies of two times cannot be merged.
    pub fn life(&self) -> &str {
        &self.life
    }

    /// How many times the document has been saved since it opened.
    pub fn save_count(&self) -> u64 {
        self.saves.load(Ordering::SeqCst)
    }

    /// Whether a change is not in the files yet, now and each time that it changes. A page that says "Saved"
    /// goes by this: it connects with `saves=1`, and gets a message of the kind [`SAVES`] each time.
    pub fn unsaved(&self) -> watch::Receiver<bool> {
        self.unsaved.subscribe()
    }

    /// Whether the document was deleted since it was opened. A page that subscribed to one leaves it.
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// True while a change waits to be saved.
    pub fn has_unsaved_changes(&self) -> bool {
        self.pending.load(Ordering::SeqCst)
    }
}

/// Who is here and where they are, as Yjs calls awareness. Each call takes a lock for itself alone.
pub struct Presence(Mutex<Awareness>);

impl Presence {
    fn get(&self) -> MutexGuard<'_, Awareness> {
        self.0.lock().unwrap()
    }

    /// The id that the engine's own presence has.
    pub fn client_id(&self) -> ClientID {
        self.get().client_id()
    }

    /// Everyone's id and state, also without a state for those who left.
    pub fn iter(&self) -> impl Iterator<Item = (ClientID, ClientState)> {
        self.get().iter().collect::<Vec<_>>().into_iter()
    }

    pub fn state<T: DeserializeOwned>(&self, client: ClientID) -> Option<T> {
        self.get().state(client)
    }

    /// How often a state changed, and when it last did.
    pub fn meta(&self, client: ClientID) -> Option<(u32, Timestamp)> {
        self.get().meta(client)
    }

    pub fn set_local_state<T: Serialize>(&self, state: T) -> Result<(), awareness::Error> {
        self.get().set_local_state(state)
    }

    pub fn clean_local_state(&self) {
        self.get().clean_local_state();
    }

    pub fn remove_state(&self, client: ClientID) {
        self.get().remove_state(client);
    }

    /// Every state, for a page that is new.
    pub fn update(&self) -> Result<AwarenessUpdate, awareness::Error> {
        self.get().update()
    }

    pub fn update_with_clients(
        &self,
        clients: impl IntoIterator<Item = ClientID>,
    ) -> Result<AwarenessUpdate, awareness::Error> {
        self.get().update_with_clients(clients)
    }

    pub fn apply_update_with(
        &self,
        update: AwarenessUpdate,
        origin: impl Into<Origin>,
    ) -> Result<(), awareness::Error> {
        self.get().apply_update_with(update, origin)
    }
}

const DELETED: &str = "the file was deleted, so this change was not kept";

/// Every open document of the engine.
pub struct DocStore {
    /// How each kind of document is stored, by kind (`deck`, `doc`, `sheet`).
    persist: HashMap<String, Arc<dyn Persist>>,
    docs: Mutex<HashMap<String, Arc<LiveDoc>>>,
    /// The deleted ones that a tool may still hold, by key, so that its `flush` can fail.
    gone: Mutex<HashMap<String, Weak<LiveDoc>>>,
    /// Held while a document loads, by key, so that it loads once.
    loading: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    watcher: Mutex<Option<Watcher>>,
    /// Where the locks are that keep two engines from saving one document at the same time.
    lock_dir: Option<PathBuf>,
    /// The project the documents are in, when it is known.
    project: Option<PathBuf>,
}

/// A file's content as the engine last read or wrote it.
#[derive(Clone, Copy)]
struct Known {
    hash: [u8; 32],
    /// Taken before the content was read. An equal stamp means the file is unchanged.
    stamp: Option<crate::os::Stamp>,
}

impl Known {
    /// A file whose removal could not be merged. No file is ever equal to it.
    const MISSED: Self = Self { hash: [0xff; 32], stamp: None };

    fn read(path: &Path) -> std::io::Result<Self> {
        let stamp = crate::os::stamp(path);
        let hash = match std::fs::read(path) {
            Ok(bytes) => hash(&bytes),
            // It is there but cannot be read: known by its stamp alone.
            Err(_) if stamp.is_some() && path.is_file() => [0; 32],
            Err(err) => return Err(err),
        };
        Ok(Self { hash, stamp })
    }
}

thread_local! {
    /// What [`write_atomic`] wrote on this thread, while a save collects it.
    static WRITTEN: RefCell<Option<HashMap<PathBuf, Known>>> = const { RefCell::new(None) };
}

/// Run a save, and give what it wrote with [`write_atomic`] as well. To read those files afterwards
/// would take a change that someone else made in between for the engine's own.
fn collecting_writes<T>(save: impl FnOnce() -> T) -> (T, HashMap<PathBuf, Known>) {
    WRITTEN.set(Some(HashMap::new()));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(save));
    let written = WRITTEN.take().unwrap_or_default();
    match result {
        Ok(result) => (result, written),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

struct Watcher {
    watcher: notify::RecommendedWatcher,
    /// The folders watched, and whether what is in their folders is too.
    watched: HashMap<PathBuf, bool>,
}

impl Watcher {
    /// Watch a document's file or folder. Until a folder is there, the nearest one above it is
    /// watched, which tells when to call this again.
    fn watch(&mut self, root: &Path) {
        use notify::{RecursiveMode, Watcher as _};
        loop {
            let is_whole = root.is_dir();
            // For a file, its folder: saves replace files by renaming, which would leave a watch on
            // the file itself pointing at the old one.
            let folder =
                if is_whole { Some(root) } else { root.ancestors().skip(1).find(|p| p.is_dir()) };
            let Some(folder) = folder else { return };
            if self.watched.get(folder).is_some_and(|is_deep| *is_deep || !is_whole) {
                return;
            }
            let mode =
                if is_whole { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
            if self.watcher.watch(folder, mode).is_err() {
                return;
            }
            self.watched.insert(folder.to_path_buf(), is_whole);
            // Again, since the next folder may have been made just before this one was watched.
        }
    }

    /// Forget a folder that was made, moved or removed, and those in it, which may not be reported.
    /// Others can be in their place.
    fn forget(&mut self, folder: &Path) {
        use notify::Watcher as _;
        let gone: Vec<_> =
            self.watched.keys().filter(|path| path.starts_with(folder)).cloned().collect();
        for path in gone {
            self.watched.remove(&path);
            let _ = self.watcher.unwatch(&path);
        }
    }
}

impl DocStore {
    pub fn new(persist: HashMap<String, Arc<dyn Persist>>) -> Self {
        Self {
            persist,
            gone: Mutex::default(),
            docs: Mutex::new(HashMap::new()),
            loading: Mutex::default(),
            watcher: Mutex::new(None),
            lock_dir: None,
            project: None,
        }
    }

    /// Lock each document in `dir` while it is saved, so engines that share the project's files
    /// save one after the other, each merging what the one before it wrote.
    pub fn locking_in(mut self, dir: PathBuf) -> Self {
        self.lock_dir = Some(dir);
        self
    }

    /// The documents are files of the project at `root`. On Windows, where a file opens by its name in
    /// any mix of upper and lower case, only the name it has makes it a document.
    pub fn in_project(mut self, root: PathBuf) -> Self {
        self.project = Some(root);
        self
    }

    /// How documents of `kind` are stored.
    pub fn persist(&self, kind: &str) -> Option<&Arc<dyn Persist>> {
        self.persist.get(kind)
    }

    fn persist_for(&self, key: &str) -> anyhow::Result<(Arc<dyn Persist>, String)> {
        let (kind, path) = split_key(key)?;
        let persist = self
            .persist
            .get(kind)
            .ok_or_else(|| anyhow::anyhow!("this engine has no `{kind}` canvas"))?;
        Ok((persist.clone(), path.to_string()))
    }

    /// An open document, if it is open.
    pub fn get(&self, key: &str) -> Option<Arc<LiveDoc>> {
        self.docs.lock().unwrap().get(key).cloned()
    }

    /// The keys of the open documents, sorted.
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.docs.lock().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Open a document (or return it if it is already open): load it from disk, start its
    /// autosave and watch its files. `key` is `kind:path`, such as `deck:decks/q1.deck`.
    pub async fn open(self: &Arc<Self>, key: &str) -> anyhow::Result<Arc<LiveDoc>> {
        if let Some(doc) = self.get(key) {
            return Ok(doc);
        }
        let (store, key) = (self.clone(), key.to_string());
        // In a task of its own, as in `flush`.
        tokio::spawn(async move { store.load(&key).await }).await?
    }

    /// Refuse a name that differs from the file's own only in upper and lower case, where the system
    /// takes both for one file.
    fn one_name(&self, key: &str, path: &str) -> anyhow::Result<()> {
        if let Some(root) = &self.project
            && let Some(name) = crate::os::spelled_otherwise(root, path)
        {
            anyhow::bail!("there is no `{path}`, but there is `{name}`. Use that name");
        }
        // One that is not saved yet is not on disk to be found.
        let one = crate::os::one_spelling(key);
        let same = |open: &&String| *open != key && crate::os::one_spelling(open) == one;
        if let Some(open) = self.keys().iter().find(same) {
            anyhow::bail!("`{open}` is open, and `{key}` is the same file. Use that name");
        }
        Ok(())
    }

    async fn load(self: &Arc<Self>, key: &str) -> anyhow::Result<Arc<LiveDoc>> {
        let one = crate::os::one_spelling(key);
        let turn = self.loading.lock().unwrap().entry(one.to_string()).or_default().clone();
        let _loading = turn.lock().await;
        // Another call may have opened it in the meantime.
        if let Some(doc) = self.get(key) {
            return Ok(doc);
        }
        let (persist, path) = self.persist_for(key)?;
        self.one_name(key, &path)?;
        let doc = Doc::new();
        let known = Arc::new(Mutex::new(HashMap::new()));
        {
            let (k, d, known) = (path, doc.clone(), known.clone());
            tokio::task::spawn_blocking(move || {
                // Read before the load, so a change in between is merged rather than missed.
                for file in files_in(&persist.watch_paths(&k)) {
                    if let Ok(now) = Known::read(&file) {
                        known.lock().unwrap().insert(file, now);
                    }
                }
                persist.load(&k, &d)
            })
            .await??;
        }
        let life = crate::random_token();
        doc.get_or_insert_map("engine").insert(&mut doc.transact_mut(), "life", life.as_str());
        let mut awareness = Awareness::new(doc.clone());
        let (tx, _) = broadcast::channel(1024);
        let dirty = Arc::new(Notify::new());
        let pending = Arc::new(AtomicBool::new(false));
        let unsaved = watch::Sender::new(false);

        {
            let (tx, dirty, pending) = (tx.clone(), dirty.clone(), pending.clone());
            let unsaved = unsaved.clone();
            doc.observe_update_v1("engine", move |txn, event| {
                let origin = txn.origin().map(|o| o.as_ref().to_vec());
                let from_disk = origin.as_deref() == Some(ORIGIN_DISK.as_bytes());
                let message = Message::Sync(SyncMessage::Update(event.update.clone())).encode_v1();
                let _ = tx.send(Broadcast { origin, message: Arc::new(message) });
                if !from_disk {
                    // Together, so that a save that ends now does not call this change saved.
                    unsaved.send_modify(|unsaved| {
                        pending.store(true, Ordering::SeqCst);
                        *unsaved = true;
                    });
                    dirty.notify_one();
                }
            })
            .map_err(|e| anyhow::anyhow!("could not watch the document: {e}"))?;
        }
        {
            let tx = tx.clone();
            awareness.on_update("engine", move |awareness, event, origin| {
                let changed = event.all_changes();
                if let Ok(update) = awareness.update_with_clients(changed) {
                    let message = Message::Awareness(update).encode_v1();
                    let origin = origin.map(|o| o.as_ref().to_vec());
                    let _ = tx.send(Broadcast { origin, message: Arc::new(message) });
                }
            });
        }

        let live = Arc::new(LiveDoc {
            key: key.to_string(),
            life,
            doc,
            awareness: Presence(Mutex::new(awareness)),
            owners: Mutex::new(HashMap::new()),
            tx,
            pages: AtomicUsize::new(0),
            dirty,
            pending,
            unsaved,
            saves: AtomicU64::new(0),
            gone: AtomicBool::new(false),
            save_lock: tokio::sync::Mutex::new(()),
            known,
            put_off: Mutex::new(None),
        });

        self.docs.lock().unwrap().insert(key.to_string(), live.clone());
        self.spawn_autosave(live.clone());
        self.watch(key);
        Ok(live)
    }

    fn spawn_autosave(self: &Arc<Self>, live: Arc<LiveDoc>) {
        let store = Arc::downgrade(self);
        let weak = Arc::downgrade(&live);
        let dirty = live.dirty.clone();
        drop(live);
        tokio::spawn(async move {
            loop {
                dirty.notified().await;
                quiet(&dirty).await;
                // Save, and on a failure retry with a growing wait until it works or a newer
                // change comes (which starts the loop again).
                let mut wait = Duration::from_millis(500);
                loop {
                    let (Some(store), Some(live)) = (store.upgrade(), weak.upgrade()) else {
                        return;
                    };
                    match store.save(&live, false).await {
                        Ok(()) => break,
                        Err(err) => crate::log!("could not save {}: {err:#}", live.key),
                    }
                    // For a deleted one there is nothing to try again.
                    if !live.has_unsaved_changes() || live.is_gone() {
                        break;
                    }
                    drop(live);
                    if tokio::time::timeout(wait, dirty.notified()).await.is_ok() {
                        // A new change: wait for the quiet period again before saving.
                        quiet(&dirty).await;
                    }
                    wait = (wait * 2).min(Duration::from_secs(10));
                }
            }
        });
    }

    /// Save a document if it has unsaved changes, after any save of it that is already running.
    /// With nothing unsaved it leaves the files alone, since they may have changed on disk since.
    ///
    /// Another engine, or an editor, may have written the files a moment ago, so the save merges
    /// them first. When it cannot, it fails and the change stays pending, unless `last_chance` is
    /// set or it has been put off for too long: then the live document wins.
    async fn save(&self, live: &Arc<LiveDoc>, last_chance: bool) -> anyhow::Result<()> {
        let _saving = live.save_lock.lock().await;
        if !live.has_unsaved_changes() {
            return Ok(());
        }
        if live.is_gone() {
            anyhow::bail!(DELETED);
        }
        let (persist, key) = self.persist_for(&live.key)?;
        let roots = persist.watch_paths(&key);
        // The last chance comes right after a try that waited in full, and the time may be short.
        let wait = Duration::from_secs(if last_chance { 1 } else { 2 });
        let lock = self.lock_document(&live.key, wait).await;
        let ready = match &lock {
            Ok(_) => self.merge_newer_files(live, &roots).await,
            Err(_) => Err(anyhow::anyhow!("another session is still saving it")),
        };
        if let Err(err) = ready {
            let since = *live.put_off.lock().unwrap().get_or_insert_with(Instant::now);
            if !last_chance && since.elapsed() < MAX_PUT_OFF {
                return Err(err);
            }
            crate::log!("saving {} over the files on disk: {err:#}", live.key);
        }
        *live.put_off.lock().unwrap() = None;
        let doc = live.doc().clone();
        // Cleared before the snapshot, so a change made during the save marks it pending again.
        live.pending.store(false, Ordering::SeqCst);
        let save = move || collecting_writes(|| persist.save(&key, &doc));
        let saved = tokio::task::spawn_blocking(save)
            .await
            .map_err(|e| anyhow::anyhow!("the save stopped: {e}"))
            .and_then(|(files, written)| Ok((files?, written)));
        let (files, written) = match saved {
            Ok(saved) => saved,
            Err(err) => {
                live.pending.store(true, Ordering::SeqCst);
                return Err(err);
            }
        };
        let mut known = live.known.lock().unwrap();
        for file in files {
            // One that was written in another way is read again.
            if let Some(now) = written.get(&file).copied().or_else(|| Known::read(&file).ok()) {
                known.insert(file, now);
            }
        }
        // Files the save removed.
        known.retain(|p, _| p.exists());
        live.saves.fetch_add(1, Ordering::SeqCst);
        live.unsaved.send_modify(|unsaved| *unsaved = live.has_unsaved_changes());
        Ok(())
    }

    /// Merge what changed on disk since this document last read or wrote its files. The caller
    /// holds the document's `save_lock`.
    async fn merge_newer_files(
        &self,
        live: &Arc<LiveDoc>,
        roots: &[PathBuf],
    ) -> anyhow::Result<()> {
        // Again when a file is written while it is being merged.
        for _ in 0..3 {
            let (roots, known) = (roots.to_vec(), live.known.clone());
            let changed =
                tokio::task::spawn_blocking(move || changed_files(&roots, &known)).await?;
            if changed.is_empty() {
                return Ok(());
            }
            self.merge_files(live, changed).await?;
        }
        anyhow::bail!("its files keep changing on disk")
    }

    /// Lock a document against the other engines in the project. `Ok(None)` when there is nothing
    /// to lock with, and an error while another engine holds the lock.
    async fn lock_document(
        &self,
        key: &str,
        wait: Duration,
    ) -> std::io::Result<Option<std::fs::File>> {
        let Some(dir) = self.lock_dir.clone() else { return Ok(None) };
        let name = lock_name(key);
        tokio::task::spawn_blocking(move || {
            // A project folder that cannot hold a lock can still hold documents.
            if std::fs::create_dir_all(&dir).is_err()
                || crate::lock::ensure_gitignore(&dir).is_err()
            {
                return Ok(None);
            }
            crate::lock::lock_file(&dir.join(format!("{name}.lock")), wait)
        })
        .await?
    }

    /// Save a document now if it has unsaved changes. Waits for a save that is already running,
    /// so every change made before the call is on disk when it returns.
    /// It fails, once, for a change made to a document that was deleted meanwhile.
    pub async fn flush(self: &Arc<Self>, key: &str) -> anyhow::Result<()> {
        let left = self.gone.lock().unwrap().get(key).and_then(Weak::upgrade);
        if let Some(left) = left
            && left.has_unsaved_changes()
        {
            self.gone.lock().unwrap().remove(key);
            anyhow::bail!(DELETED);
        }
        if let Some(live) = self.get(key) {
            let store = self.clone();
            // In a task of its own: a cancelled tool call must not let go of `save_lock` halfway.
            tokio::spawn(async move { store.save(&live, false).await }).await??;
        }
        Ok(())
    }

    /// Save every document with unsaved changes (when the engine stops).
    /// They save side by side, so a slow one does not hold up the others.
    pub async fn flush_all(&self) {
        let docs: Vec<Arc<LiveDoc>> = self.docs.lock().unwrap().values().cloned().collect();
        let saves = docs.into_iter().map(|live| async move {
            // One more try for files caught half written, then save what we have.
            if self.save(&live, false).await.is_ok() {
                return;
            }
            tokio::time::sleep(SAVE_DELAY).await;
            if let Err(err) = self.save(&live, true).await {
                crate::log!("could not save {}: {err:#}", live.key);
            }
        });
        futures_util::future::join_all(saves).await;
    }

    /// Delete a document so that it can come back: its files move to a new folder in `deleted`, a folder
    /// of the state folder. The answer names that folder, for [`DocStore::put_back`]. While a page shows
    /// the document it stays, as the page would write its files again. The same goes for a page of another
    /// engine in the project, unless that engine is from before 0.5.5.
    pub async fn take_away(self: &Arc<Self>, key: &str, deleted: &Path) -> anyhow::Result<String> {
        self.take_away_as(key, deleted, None, None).await
    }

    /// [`DocStore::take_away`] for the home page: `parts` are the files and folders that go when these are
    /// not the ones that are watched, and `about` is kept beside them.
    pub(crate) async fn take_away_as(
        self: &Arc<Self>,
        key: &str,
        deleted: &Path,
        parts: Option<Vec<PathBuf>>,
        about: Option<Vec<u8>>,
    ) -> anyhow::Result<String> {
        let (store, key, deleted) = (self.clone(), key.to_string(), deleted.to_path_buf());
        // In a task of its own, as in `flush`.
        tokio::spawn(async move { store.move_away(&key, &deleted, parts, about).await }).await?
    }

    async fn move_away(
        self: &Arc<Self>,
        key: &str,
        deleted: &Path,
        parts: Option<Vec<PathBuf>>,
        about: Option<Vec<u8>>,
    ) -> anyhow::Result<String> {
        let (persist, path) = self.persist_for(key)?;
        let project = self.project.clone().ok_or_else(|| anyhow::anyhow!("there is no project"))?;
        // Nothing opens it meanwhile.
        let turn = self
            .loading
            .lock()
            .unwrap()
            .entry(crate::os::one_spelling(key).to_string())
            .or_default()
            .clone();
        let _loading = turn.lock().await;
        self.one_name(key, &path)?;
        let live = self.get(key);
        let _saving = match &live {
            Some(live) => Some(self.let_go(live).await?),
            None => None,
        };
        let watched = persist.watch_paths(&path);
        let roots = parts.unwrap_or_else(|| watched.clone());
        // Documents inside this one go with it, unless a page shows one of them.
        let inside = self.open_inside(&roots, key);
        let mut _saving_inside = Vec::new();
        for (i, one) in inside.iter().enumerate() {
            match self.let_go(one).await {
                Ok(saving) => _saving_inside.push(saving),
                Err(why) => {
                    inside[..i].iter().chain(&live).for_each(|one| self.keep(Some(one)));
                    return Err(why);
                }
            }
        }
        let keep_all = || inside.iter().chain(&live).for_each(|one| self.keep(Some(one)));
        if self.shown_elsewhere(&project, &roots, key).await {
            keep_all();
            return Err(StillOpen.into());
        }
        // Another engine may be in the middle of a save.
        let _lock = match self.lock_document(key, Duration::from_secs(2)).await {
            Ok(lock) => lock,
            Err(_) => {
                keep_all();
                anyhow::bail!("another session is still saving it")
            }
        };
        let files: Vec<PathBuf> = roots
            .iter()
            .filter(|root| root.exists())
            .filter_map(|root| Some(root.strip_prefix(&project).ok()?.to_path_buf()))
            .collect();
        if files.is_empty() {
            keep_all();
            anyhow::bail!("there is no `{path}`");
        }
        // Windows does not move a folder that is being watched. The document's own folder is watched in
        // place of its files, and one that comes back later has to be watched again.
        let mut unwatched = vec![project.join(&path)];
        unwatched.extend(watched.into_iter().chain(roots));
        if let Some(watcher) = self.watcher.lock().unwrap().as_mut() {
            unwatched.iter().for_each(|root| watcher.forget(root));
        }
        let name = crate::random_token();
        let (to, own) = (deleted.join(&name), path.to_string());
        let moved = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&to)?;
            let list: Vec<String> =
                files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
            std::fs::write(to.join(MOVED), serde_json::to_vec(&list)?)?;
            if let Some(about) = about {
                std::fs::write(to.join(ABOUT), about)?;
            }
            let places = files.iter().map(|file| (file.clone(), file.clone())).collect::<Vec<_>>();
            let moved = move_all(&project, &to.join("files"), &places);
            if moved.is_ok() {
                // The document's own folder goes too, when nothing else is in it.
                let _ = std::fs::remove_dir(project.join(&own));
            }
            // All of them are moved or none, unless one could not go back either.
            if moved.is_err() && files_in(&[to.join("files")]).is_empty() {
                let _ = std::fs::remove_dir_all(&to);
            }
            moved
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|moved| moved);
        if moved.is_err() {
            keep_all();
        }
        // Another document can be in the same folder, which nothing watches now.
        for open in self.keys() {
            let paths = self.watched(&open);
            if paths.iter().any(|at| unwatched.iter().any(|root| at.starts_with(root))) {
                self.watch(&open);
            }
        }
        moved.map(|()| name)
    }

    /// Say to the other engines in the project that a page shows this document, until the answer is dropped
    /// or the engine ends. `None` where there are no file locks to say it with.
    pub(crate) fn show(&self, key: &str) -> Option<std::fs::File> {
        let dir = self.lock_dir.as_ref()?.join(SHOWN);
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{}.lock", lock_name(key)));
        // Before the lock, as Windows lets nobody write to a locked file.
        if std::fs::read(&path).ok().as_deref() != Some(key.as_bytes()) {
            std::fs::write(&path, key).ok()?;
        }
        let file = crate::os::open_lock(&path).ok()?;
        file.try_lock_shared().ok()?;
        Some(file)
    }

    /// Whether a page of another engine shows this document, or one that is in these files and folders.
    /// The pages of this engine have closed by now.
    async fn shown_elsewhere(&self, project: &Path, roots: &[PathBuf], key: &str) -> bool {
        let Some(dir) = self.lock_dir.as_ref().map(|dir| dir.join(SHOWN)) else { return false };
        let (project, roots, key) = (project.to_path_buf(), roots.to_vec(), key.to_string());
        let look = move || {
            std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
                let Ok(open) = std::fs::read_to_string(entry.path()) else { return false };
                let Ok((_, path)) = split_key(&open) else { return false };
                let at = project.join(path);
                if open != key && !roots.iter().any(|root| at.starts_with(root)) {
                    return false;
                }
                // The lock of a page that was just left goes a moment after it.
                crate::lock::lock_file(&entry.path(), Duration::from_millis(500)).is_err()
            })
        };
        tokio::task::spawn_blocking(look).await.unwrap_or(false)
    }

    /// The files and folders that a document is in.
    fn watched(&self, key: &str) -> Vec<PathBuf> {
        let Ok((persist, path)) = self.persist_for(key) else { return Vec::new() };
        persist.watch_paths(&path)
    }

    /// The open documents in these files and folders, but the one with this `key`.
    fn open_inside(&self, roots: &[PathBuf], key: &str) -> Vec<Arc<LiveDoc>> {
        let inside = |open: &String| {
            let paths = self.watched(open);
            open != key && paths.iter().any(|at| roots.iter().any(|root| at.starts_with(root)))
        };
        self.keys().iter().filter(|open| inside(open)).filter_map(|open| self.get(open)).collect()
    }

    /// Close a document that no page shows, with all of it saved. Saves wait until the answer is dropped,
    /// and then have nothing to do, unless [`DocStore::keep`] takes it back.
    async fn let_go<'a>(
        &self,
        live: &'a Arc<LiveDoc>,
    ) -> anyhow::Result<tokio::sync::MutexGuard<'a, ()>> {
        // The socket of a page that was just left can take a moment to close.
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            if !live.has_pages() {
                self.save(live, false).await?;
                let saving = live.save_lock.lock().await;
                // A page counts itself first and then looks whether it is gone, so one of the two sees the
                // other.
                live.gone.store(true, Ordering::SeqCst);
                if !live.has_pages() && !live.has_unsaved_changes() {
                    self.docs.lock().unwrap().remove(&live.key);
                    self.gone.lock().unwrap().insert(live.key.clone(), Arc::downgrade(live));
                    return Ok(saving);
                }
                live.gone.store(false, Ordering::SeqCst);
            }
            if Instant::now() > until {
                return Err(StillOpen.into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Take back a document that was let go, as its files stay where they are.
    fn keep(&self, live: Option<&Arc<LiveDoc>>) {
        let Some(live) = live else { return };
        live.gone.store(false, Ordering::SeqCst);
        self.gone.lock().unwrap().remove(&live.key);
        self.docs.lock().unwrap().insert(live.key.clone(), live.clone());
    }

    /// Bring back what [`DocStore::take_away`] moved, unless something else has taken its place.
    pub async fn put_back(&self, name: &str, deleted: &Path) -> anyhow::Result<()> {
        self.bring_back(name, deleted, None).await.map(|_| ())
    }

    /// [`DocStore::put_back`] that goes beside `path`, where the document was, when something else is there
    /// by now. `ending` is what its name has to end in. The answer is where it is.
    pub(crate) async fn put_back_beside(
        &self,
        name: &str,
        deleted: &Path,
        path: &str,
        ending: &str,
    ) -> anyhow::Result<String> {
        let stem = path.strip_suffix(ending).unwrap_or(path).to_string();
        self.bring_back(name, deleted, Some((stem, path.to_string()))).await
    }

    async fn bring_back(
        &self,
        name: &str,
        deleted: &Path,
        beside: Option<(String, String)>,
    ) -> anyhow::Result<String> {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            anyhow::bail!("nothing was deleted under that name");
        }
        let project = self.project.clone().ok_or_else(|| anyhow::anyhow!("there is no project"))?;
        let from = deleted.join(name);
        tokio::task::spawn_blocking(move || {
            let list = std::fs::read(from.join(MOVED))
                .map_err(|_| anyhow::anyhow!("nothing was deleted under that name"))?;
            let files: Vec<PathBuf> = serde_json::from_slice(&list)?;
            // The list is in the project folder, which can come from someone else.
            let stays = |file: &Path| {
                file.components().all(|c| matches!(c, std::path::Component::Normal(_)))
                    && is_project_path(&file.to_string_lossy().replace('\\', "/"))
                    && stays_inside(&project, file)
            };
            let path = beside.iter().map(|(_, path)| Path::new(path));
            if !files.iter().map(PathBuf::as_path).chain(path).all(stays) {
                anyhow::bail!("its place is outside the project");
            }
            let places = |n| -> Option<Vec<(PathBuf, PathBuf)>> {
                let place = |file: &PathBuf| match (&beside, n) {
                    (Some((stem, _)), 2..) => numbered(file, stem, n),
                    _ => Some(file.clone()),
                };
                files.iter().map(|file| Some((file.clone(), place(file)?))).collect()
            };
            let free = |places: &Vec<(PathBuf, PathBuf)>| {
                places.iter().all(|(_, to)| project.join(to).symlink_metadata().is_err())
            };
            let last = if beside.is_some() { 1000 } else { 1 };
            let found = (1..=last).find_map(|n| places(n).filter(free).map(|places| (n, places)));
            // When none is free, the first one says what is in its place.
            let (n, places) = found.or_else(|| Some((1, places(1)?))).unwrap_or_default();
            move_all(&from.join("files"), &project, &places)?;
            // What is left is the list and empty folders.
            let _ = std::fs::remove_dir_all(&from);
            let (stem, path) = beside.unwrap_or_default();
            Ok(match numbered(Path::new(&path), &stem, n) {
                Some(new) if n > 1 => new.to_string_lossy().replace('\\', "/"),
                _ => path,
            })
        })
        .await?
    }

    /// Record that the engine wrote `path` itself, so the watcher skips the change.
    pub fn note_written(&self, path: &Path, bytes: &[u8]) {
        let now = Known { hash: hash(bytes), stamp: None };
        for live in self.docs.lock().unwrap().values() {
            live.known.lock().unwrap().insert(path.to_path_buf(), now);
        }
    }

    fn watch(self: &Arc<Self>, key: &str) {
        let Ok((persist, path)) = self.persist_for(key) else { return };
        let paths = persist.watch_paths(&path);
        let mut guard = self.watcher.lock().unwrap();
        if guard.is_none() {
            match self.new_watcher() {
                Ok(w) => *guard = Some(w),
                Err(err) => {
                    crate::log!("could not watch files for changes: {err}");
                    return;
                }
            }
        }
        let watcher = guard.as_mut().unwrap();
        paths.iter().for_each(|path| watcher.watch(path));
    }

    /// Watch the folders that came, or came back, with `changed`. `roots` are those of each document,
    /// and the answer says for each whether there can be any: what is in them was not reported.
    fn watch_new_folders(&self, roots: &[Vec<PathBuf>], changed: &HashSet<PathBuf>) -> Vec<bool> {
        let mut guard = self.watcher.lock().unwrap();
        let Some(watcher) = guard.as_mut() else { return vec![false; roots.len()] };
        // Windows does not say that a watched folder itself went, only what was in it.
        let gone: Vec<PathBuf> = watcher.watched.keys().filter(|p| !p.is_dir()).cloned().collect();
        let changed: HashSet<&PathBuf> = changed.iter().chain(&gone).collect();
        let mut new: HashSet<&PathBuf> = HashSet::new();
        let has_new: Vec<bool> = roots
            .iter()
            .map(|roots| {
                let is_new = |path: &&PathBuf| {
                    let path = *path;
                    roots.iter().any(|root| root.starts_with(path) && root != path)
                        || roots.contains(path)
                            && (path.is_dir() || watcher.watched.contains_key(path))
                };
                let mine: Vec<_> = changed.iter().copied().filter(is_new).collect();
                new.extend(mine.iter().copied());
                !mine.is_empty()
            })
            .collect();
        // All are forgotten before any is watched, since documents can share the folders above them.
        new.iter().for_each(|path| watcher.forget(path));
        for (roots, _) in roots.iter().zip(&has_new).filter(|(_, has_new)| **has_new) {
            roots.iter().for_each(|root| watcher.watch(root));
        }
        has_new
    }

    fn new_watcher(self: &Arc<Self>) -> notify::Result<Watcher> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                if matches!(event.kind, notify::EventKind::Access(_)) {
                    return;
                }
                for path in event.paths {
                    let _ = tx.send(path);
                }
            }
        })?;
        let store = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                let mut changed: HashSet<PathBuf> = HashSet::from([first]);
                // Gather the rest of a burst (an editor's save, a git checkout).
                while let Ok(Some(path)) =
                    tokio::time::timeout(Duration::from_millis(150), rx.recv()).await
                {
                    changed.insert(path);
                }
                let Some(store) = store.upgrade() else { return };
                store.handle_disk_changes(changed).await;
            }
        });
        Ok(Watcher { watcher, watched: HashMap::new() })
    }

    /// Merge files changed on disk into the documents they belong to, skipping our own writes.
    pub async fn handle_disk_changes(self: &Arc<Self>, changed: HashSet<PathBuf>) {
        let store = self.clone();
        // In a task of its own, as in `flush`.
        let merge = tokio::spawn(async move { store.merge_changes(changed).await });
        if let Err(err) = merge.await {
            crate::log!("merging files stopped: {err}");
        }
    }

    async fn merge_changes(&self, changed: HashSet<PathBuf>) {
        let docs: Vec<Arc<LiveDoc>> = self.docs.lock().unwrap().values().cloned().collect();
        let roots: Vec<Vec<PathBuf>> = docs
            .iter()
            .map(|live| {
                self.persist_for(&live.key)
                    .map_or_else(|_| Vec::new(), |(persist, key)| persist.watch_paths(&key))
            })
            .collect();
        let has_new_folders = self.watch_new_folders(&roots, &changed);
        for ((live, roots), has_new_folders) in docs.iter().zip(&roots).zip(has_new_folders) {
            let mine: HashSet<PathBuf> = changed
                .iter()
                .filter(|p| !is_temp(p) && roots.iter().any(|r| p.starts_with(r)))
                .cloned()
                .collect();
            if mine.is_empty() && !has_new_folders {
                continue;
            }
            // A save in between would find the files known but not merged yet.
            let _saving = live.save_lock.lock().await;
            let mut merged = self.merge_files(live, mine).await;
            if has_new_folders {
                merged = merged.and(self.merge_newer_files(live, roots).await);
            }
            if let Err(err) = merged {
                crate::log!("{err:#}");
            }
        }
    }

    /// Merge `changed` files into one document, but for those it already knows. The caller holds
    /// the document's `save_lock`.
    async fn merge_files(
        &self,
        live: &Arc<LiveDoc>,
        changed: HashSet<PathBuf>,
    ) -> anyhow::Result<()> {
        let (persist, key) = self.persist_for(&live.key)?;
        let (doc, known) = (live.doc().clone(), live.known.clone());
        let merge = move || -> anyhow::Result<()> {
            let mut seen: HashMap<PathBuf, Known> = HashMap::new();
            let mut gone: Vec<PathBuf> = Vec::new();
            // Remember what is on disk now in place of what was there before, so a file put back
            // to the last saved version later counts as a change again.
            let foreign: Vec<PathBuf> = changed
                .into_iter()
                .filter(|p| match Known::read(p) {
                    Ok(now) => {
                        seen.insert(p.clone(), now);
                        let was = known.lock().unwrap().insert(p.clone(), now);
                        was.is_none_or(|was| was.hash != now.hash)
                    }
                    Err(_) => {
                        if known.lock().unwrap().remove(p).is_some() {
                            gone.push(p.clone());
                        }
                        true
                    }
                })
                .collect();
            if foreign.is_empty() {
                return Ok(());
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                persist.merge_from_disk(&key, &doc, &foreign)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the merge stopped")));
            // Forget a file that was not merged, or that was written again while it was (the merge
            // may have read it half written), so it is merged again.
            let mut known = known.lock().unwrap();
            for path in foreign {
                let rewritten =
                    seen.get(&path).is_some_and(|was| crate::os::stamp(&path) != was.stamp);
                if result.is_err() || rewritten {
                    known.remove(&path);
                }
            }
            // A removed file is found again by its entry. Should it come back, even as it was, it is
            // merged, so that the module hears that nothing is wrong any more.
            if result.is_err() {
                known.extend(gone.into_iter().map(|path| (path, Known::MISSED)));
            }
            result
        };
        tokio::task::spawn_blocking(merge)
            .await
            .map_err(anyhow::Error::from)
            .and_then(|r| r)
            .map_err(|e| e.context(format!("could not merge disk changes into {}", live.key)))
    }
}

/// The folder, beside the locks for saving, of those that say that a page shows a document. Each holds the
/// key of its document.
const SHOWN: &str = "shown";

/// What the lock files of a document are called.
fn lock_name(key: &str) -> String {
    let key = crate::os::one_spelling(key);
    hash(key.as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// The list of what [`DocStore::take_away`] moved, beside the files.
const MOVED: &str = "moved.json";
/// What the home page says of it, beside that.
pub(crate) const ABOUT: &str = "about.json";

/// Why [`DocStore::take_away`] left a document where it is.
#[derive(Debug)]
pub struct StillOpen;

impl std::fmt::Display for StillOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a page still shows it")
    }
}

impl std::error::Error for StillOpen {}

/// Whether no link on the way to `file` leads out of the project. What is not there yet leads nowhere.
fn stays_inside(project: &Path, file: &Path) -> bool {
    let Ok(root) = project.canonicalize() else { return false };
    let folders = file.ancestors().skip(1).map(|folder| project.join(folder));
    let there = folders.into_iter().find(|folder| folder.symlink_metadata().is_ok());
    there.and_then(|folder| folder.canonicalize().ok()).is_some_and(|at| at.starts_with(&root))
}

/// Where a part of a document goes when the document gets a number: `a-2.md` and `a-2.canvas` for `a.md`,
/// whose `stem` is `a`. `None` for a part that does not have the document's name.
fn numbered(part: &Path, stem: &str, n: usize) -> Option<PathBuf> {
    let part = part.to_string_lossy().replace('\\', "/");
    let rest = part.strip_prefix(stem)?;
    (rest.is_empty() || rest.starts_with(['.', '/']))
        .then(|| PathBuf::from(format!("{stem}-{n}{rest}")))
}

/// Move files and folders from one folder to places in another: all of them or none, and never onto
/// something that is there. `files` has where each is in the one and goes in the other.
fn move_all(from: &Path, to: &Path, files: &[(PathBuf, PathBuf)]) -> anyhow::Result<()> {
    if let Some((_, taken)) = files.iter().find(|(_, at)| to.join(at).symlink_metadata().is_ok()) {
        anyhow::bail!("something else is at `{}` now", taken.display());
    }
    for (i, (file, at)) in files.iter().enumerate() {
        let place = to.join(at);
        let moved = place
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::rename(from.join(file), &place));
        if let Err(why) = moved {
            for (file, at) in &files[..i] {
                let _ = std::fs::rename(to.join(at), from.join(file));
            }
            return Err(
                anyhow::Error::from(why).context(format!("could not move `{}`", file.display()))
            );
        }
    }
    Ok(())
}

/// The files under `roots`, which are files or folders.
pub(crate) fn files_in(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut left = roots.to_vec();
    while let Some(path) = left.pop() {
        if path.is_file() {
            if !is_temp(&path) {
                files.push(path);
            }
        } else if let Ok(entries) = std::fs::read_dir(&path) {
            // A link to a folder is not followed, since it can lead back here.
            left.extend(
                entries.flatten().map(|e| e.path()).filter(|p| p.is_file() || !p.is_symlink()),
            );
        }
    }
    files
}

/// The files under `roots` that are new, written again or gone since the engine last read or
/// wrote them.
fn changed_files(roots: &[PathBuf], known: &Mutex<HashMap<PathBuf, Known>>) -> HashSet<PathBuf> {
    let files = files_in(roots);
    let known = known.lock().unwrap();
    let gone = known
        .keys()
        .filter(|p| roots.iter().any(|r| p.starts_with(r)) && !p.exists())
        .cloned()
        .collect::<Vec<_>>();
    files
        .into_iter()
        .filter(|p| {
            let now = crate::os::stamp(p);
            now.is_none() || known.get(p).is_none_or(|was| was.stamp != now)
        })
        .chain(gone)
        .collect()
}

fn is_temp(path: &Path) -> bool {
    path.file_name()
        .map(|n| {
            let n = n.to_string_lossy();
            n.ends_with(".tmp") || n.starts_with(".#") || n.ends_with('~')
        })
        .unwrap_or(false)
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Write a file atomically: a temporary file next to it, then a rename. Creates parent folders.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_extension(format!(
        "{}.{}.{}.tmp",
        path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    about_to_change(path)?;
    std::fs::write(&tmp, bytes)?;
    // Not cleaned up after, as when the engine is killed here.
    about_to_change(path)?;
    // The rename keeps all that a stamp is made of.
    let stamp = crate::os::stamp(&tmp);
    crate::os::replace(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    WRITTEN.with_borrow_mut(|written| {
        if let Some(written) = written {
            written.insert(path.to_path_buf(), Known { hash: hash(bytes), stamp });
        }
    });
    Ok(())
}

/// Remove a file of a document, if it is there. A save uses this, so that its tests can stop it here too.
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    about_to_change(path)?;
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Where a test can stop a save ([`crate::testing`]).
fn about_to_change(_path: &Path) -> std::io::Result<()> {
    #[cfg(feature = "testing")]
    crate::testing::step(_path)?;
    Ok(())
}

/// Write a file only if its content differs. Returns true when it wrote.
pub fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).map(|old| old == bytes).unwrap_or(false) {
        return Ok(false);
    }
    write_atomic(path, bytes)?;
    Ok(true)
}

/// Split a document key `kind:path` into its kind and its path inside the project.
pub fn split_key(key: &str) -> anyhow::Result<(&str, &str)> {
    let (kind, path) = key.split_once(':').ok_or_else(|| {
        anyhow::anyhow!("a document key is `kind:path`, such as `deck:decks/q1.deck`")
    })?;
    if kind.is_empty() || path.is_empty() {
        anyhow::bail!("a document key is `kind:path`, such as `deck:decks/q1.deck`");
    }
    if let Some(problem) = crate::os::name_problem(path) {
        anyhow::bail!("{problem}: `{path}`");
    }
    if !is_project_path(path) {
        anyhow::bail!("a document path is relative to the project and stays inside it: `{path}`");
    }
    Ok((kind, path))
}

/// Whether `path` is a plain relative path that stays inside the project: no root, no drive, no
/// `..`, no backslashes and no NUL. On Windows no colon either, which leads to a hidden part of a file.
pub fn is_project_path(path: &str) -> bool {
    use std::path::Component;
    !path.contains('\\')
        && !path.contains('\0')
        && !(cfg!(windows) && path.contains(':'))
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The key of the document at `path` of `kind`.
pub fn doc_key(kind: &str, path: &str) -> String {
    format!("{kind}:{path}")
}

/// A transaction origin for one connected page.
pub fn peer_origin(peer: u64) -> Origin {
    Origin::from(format!("peer:{peer}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_a_document_gets_the_same_number() {
        let to = |part: &str, stem| numbered(Path::new(part), stem, 2);
        assert_eq!(to("a/b.md", "a/b"), Some("a/b-2.md".into()));
        assert_eq!(to("a/b.canvas/x", "a/b"), Some("a/b-2.canvas/x".into()));
        assert_eq!(
            to("designs/v1.2/canvas.json", "designs/v1.2"),
            Some("designs/v1.2-2/canvas.json".into())
        );
        assert_eq!(to("a/bc.canvas", "a/b"), None);
    }

    #[test]
    fn a_folder_in_the_place_of_another_is_watched_with_the_ones_inside() {
        let root = std::env::temp_dir().join(format!("canvas-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let inner = root.join("a/b");
        let file = inner.join("c.note");
        std::fs::create_dir_all(&inner).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = Watcher {
            watcher: notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let _ = tx.send(event.is_ok_and(|e| e.paths.iter().any(|p| p.ends_with("c.note"))));
            })
            .unwrap(),
            watched: HashMap::new(),
        };
        watcher.watch(&file);
        std::fs::remove_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(&inner).unwrap();
        // Windows can leave out the inner folder when both go at once.
        watcher.forget(&root.join("a"));
        watcher.watch(&file);
        while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
        std::fs::write(&file, "new").unwrap();
        let is_reported =
            std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(3)).ok()).any(|is_it| is_it);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(is_reported);
    }

    #[tokio::test]
    async fn a_watched_folder_that_went_without_a_word_is_watched_again() {
        let root = std::env::temp_dir().join(format!("canvas-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("a");
        std::fs::create_dir_all(&folder).unwrap();
        let store = Arc::new(DocStore::new(HashMap::new()));
        let mut watcher = store.new_watcher().unwrap();
        watcher.watch(&folder.join("c.note"));
        *store.watcher.lock().unwrap() = Some(watcher);
        std::fs::remove_dir_all(&folder).unwrap();
        // All that Windows says is that the file went.
        let changed = HashSet::from([folder.join("c.note")]);
        let has_new = store.watch_new_folders(&[vec![folder.join("c.note")]], &changed);
        let watched: Vec<PathBuf> =
            store.watcher.lock().unwrap().as_ref().unwrap().watched.keys().cloned().collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((has_new, watched), (vec![true], vec![root]));
    }
}
