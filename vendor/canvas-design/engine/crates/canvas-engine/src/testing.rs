//! For the tests of a canvas (the feature `testing`): stop a save halfway, at every place where it can stop.
//!
//! A file of a canvas is often several files on disk. Each is replaced as a whole, but a canvas that is
//! killed, or a disk that is full, can leave some of them new and others old. [`Saving::stop_everywhere`]
//! makes one edit as often as its save has steps, stops the save one step later each time, and looks at what
//! is left:
//!
//! - every file is as it was before or as it is after a whole save;
//! - the document opens from that, and the canvas's own [`Saving::check`] finds nothing lost;
//! - a save that failed is reported, and the next one brings the files to where a whole save does.
//!
//! It sees the writes and removals that go through [`write_atomic`](crate::docs::write_atomic) and
//! [`remove_file`](crate::docs::remove_file), and fails when a save changes a file in another way.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use yrs::Doc;

use crate::docs::{DocStore, Persist, files_in};

/// One edit of one document, to be saved.
pub struct Saving<'a> {
    /// The project folder with the document in it. It is copied for each try and not written to.
    pub project: &'a Path,
    /// The document's key, such as `deck:decks/q1.deck`.
    pub key: &'a str,
    /// Makes what stores the canvas's documents, for a project folder.
    pub persist: &'a dyn Fn(&Path) -> Arc<dyn Persist>,
    /// The edit. It has to be the same each time: no random ids and no time of day.
    pub edit: &'a dyn Fn(&Doc),
    /// What has to hold of the document as it opens after the canvas stopped.
    pub check: &'a dyn Fn(&Stopped),
}

/// What is there after a save stopped halfway.
pub struct Stopped<'a> {
    /// How many steps were done, of how many. Each write has two: the new file, and putting it in place.
    pub done: usize,
    pub of: usize,
    /// The file that was next, inside the project.
    pub next: &'a Path,
    /// The project folder as it was left.
    pub root: &'a Path,
    /// The document, opened from those files.
    pub doc: &'a Doc,
}

impl Saving<'_> {
    /// Stop the save of the edit at each of its steps, and panic when something does not hold. Returns the
    /// files that a whole save writes or removes, in order, so that a test can say that there are several.
    pub async fn stop_everywhere(&self) -> Vec<PathBuf> {
        let whole = Folder::copy_of(self.project);
        let steps = Steps::watch(&whole.0, usize::MAX);
        let store = self.open(&whole.0).await;
        self.edit(&store);
        store.flush(self.key).await.expect("the save works when nothing stops it");
        let steps = steps.taken();
        assert!(!steps.is_empty(), "the edit has to change a file");
        let (before, after) = (contents(self.project), contents(&whole.0));
        for file in before.keys().chain(after.keys()) {
            assert!(
                before.get(file) == after.get(file) || steps.contains(file),
                "{} was changed without `write_atomic` or `remove_file`, so no test can stop there",
                file.display()
            );
        }
        for done in 0..steps.len() {
            self.stop_after(done, &steps, &before, &after).await;
        }
        let mut files = steps;
        files.dedup();
        files
    }

    async fn stop_after(
        &self,
        done: usize,
        steps: &[PathBuf],
        before: &BTreeMap<PathBuf, Vec<u8>>,
        after: &BTreeMap<PathBuf, Vec<u8>>,
    ) {
        let next = &steps[done];
        let at = format!("after {done} of {} steps, before {}", steps.len(), next.display());
        let folder = Folder::copy_of(self.project);
        let stop = Steps::watch(&folder.0, done);
        let store = self.open(&folder.0).await;
        self.edit(&store);
        assert!(
            store.flush(self.key).await.is_err(),
            "{at}: the save says that it worked, though a file was not written or removed"
        );

        // The canvas starts again on what is there.
        let left = Folder::copy_of(&folder.0);
        let now = contents(&left.0);
        for file in before.keys().chain(after.keys()).chain(now.keys()) {
            let it = now.get(file);
            assert!(
                it == before.get(file) || it == after.get(file),
                "{at}: {} is neither the old file nor the new one",
                file.display()
            );
        }
        let again = DocStore::new(self.kinds(&left.0)).in_project(left.0.clone());
        let again = Arc::new(again);
        match again.open(self.key).await {
            Ok(live) => (self.check)(&Stopped {
                done,
                of: steps.len(),
                next,
                root: &left.0,
                doc: live.doc(),
            }),
            Err(err) => panic!("{at}: the document does not open any more: {err:#}"),
        }

        // Or it goes on, once there is room on the disk.
        drop(stop);
        if let Err(err) = store.flush(self.key).await {
            panic!("{at}: the next save fails as well: {err:#}");
        }
        let now = contents(&folder.0);
        for file in after.keys().chain(now.keys()) {
            assert!(
                now.get(file) == after.get(file),
                "{at}: after the next save {} is not what a whole save leaves",
                file.display()
            );
        }
    }

    fn kinds(&self, root: &Path) -> HashMap<String, Arc<dyn Persist>> {
        let kind = self.key.split(':').next().unwrap_or_default();
        HashMap::from([(kind.to_string(), (self.persist)(root))])
    }

    async fn open(&self, root: &Path) -> Arc<DocStore> {
        let store = Arc::new(DocStore::new(self.kinds(root)).in_project(root.to_path_buf()));
        store.open(self.key).await.expect("the document opens");
        store
    }

    fn edit(&self, store: &DocStore) {
        (self.edit)(store.get(self.key).expect("it is open").doc());
    }
}

/// What a folder holds, without what a stopped write left beside its file.
fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = files_in(&[root.to_path_buf()]).into_iter();
    let read = |file: PathBuf| {
        let text = std::fs::read(&file).expect("a file of the project can be read");
        (inside(root, &file), text)
    };
    files.map(read).collect()
}

fn inside(root: &Path, file: &Path) -> PathBuf {
    file.strip_prefix(root).unwrap_or(file).to_path_buf()
}

/// A folder of its own for one try, which goes when the try ends.
struct Folder(PathBuf);

impl Folder {
    fn copy_of(from: &Path) -> Self {
        let to = std::env::temp_dir().join(format!("canvas-saving-{}", crate::random_token()));
        // Made first, so that it goes when copying fails.
        let folder = Self(to);
        copy(from, &folder.0).expect("the project can be copied");
        folder
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() { copy(&path, &to)? } else { std::fs::copy(path, to).map(drop)? }
    }
    Ok(())
}

/// The folders whose saves are followed. A save runs on another thread than its test, and several tests run
/// at once, so a step is told apart by where its file is.
static FOLLOWED: Mutex<Vec<Followed>> = Mutex::new(Vec::new());

struct Followed {
    root: PathBuf,
    taken: Vec<PathBuf>,
    /// How many steps work. All that come after them fail.
    allowed: usize,
}

/// Follows the saves under a folder until it is dropped.
struct Steps(PathBuf);

impl Steps {
    fn watch(root: &Path, allowed: usize) -> Self {
        let new = Followed { root: root.to_path_buf(), taken: Vec::new(), allowed };
        FOLLOWED.lock().unwrap().push(new);
        Self(root.to_path_buf())
    }

    fn taken(&self) -> Vec<PathBuf> {
        let all = FOLLOWED.lock().unwrap();
        all.iter().find(|one| one.root == self.0).map(|one| one.taken.clone()).unwrap_or_default()
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        FOLLOWED.lock().unwrap().retain(|one| one.root != self.0);
    }
}

/// Called just before each thing that a save does to `file` on disk.
pub(crate) fn step(file: &Path) -> std::io::Result<()> {
    let mut all = FOLLOWED.lock().unwrap();
    let Some(one) = all.iter_mut().find(|one| file.starts_with(&one.root)) else { return Ok(()) };
    if one.taken.len() >= one.allowed {
        return Err(std::io::Error::other("the test stopped the save here"));
    }
    let file = inside(&one.root, file);
    one.taken.push(file);
    Ok(())
}
