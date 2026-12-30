//! The test for halfway saves, on canvases that save well and on ones that do not.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use canvas_engine::Persist;
use canvas_engine::docs::{ORIGIN_DISK, remove_file, write_atomic};
use canvas_engine::testing::{Saving, Stopped};
use canvas_engine::yrs::{Doc, Map, Out, ReadTxn, Transact};

/// What goes wrong when a canvas saves.
#[derive(Clone, Copy, PartialEq)]
enum Flaw {
    None,
    /// The list goes first, and names a page that is not there yet.
    ListFirst,
    /// A removal that fails is not reported.
    Quiet,
    /// The list is written over in place.
    InPlace,
}

/// A book: a file for each page, and `list`, which names them.
struct Book {
    root: PathBuf,
    flaw: Flaw,
}

impl Book {
    fn pages(doc: &Doc) -> Vec<(String, String)> {
        let map = doc.get_or_insert_map("pages");
        let txn = doc.transact();
        let text = |out| if let Out::Any(any) = out { any.to_string() } else { String::new() };
        let mut pages: Vec<_> =
            map.iter(&txn).map(|(name, out)| (name.to_string(), text(out))).collect();
        pages.sort();
        pages
    }

    fn write_list(&self, folder: &Path, names: &[&str]) -> anyhow::Result<()> {
        let list = folder.join("list");
        if self.flaw == Flaw::InPlace {
            return Ok(std::fs::write(list, names.join("\n"))?);
        }
        Ok(write_atomic(&list, names.join("\n").as_bytes())?)
    }

    fn read(&self, key: &str) -> anyhow::Result<Vec<(String, String)>> {
        let folder = self.root.join(key);
        let list = std::fs::read_to_string(folder.join("list"))?;
        let page = |name: &str| {
            let text = std::fs::read_to_string(folder.join(name));
            Ok((name.to_string(), text.map_err(|e| anyhow::anyhow!("page {name}: {e}"))?))
        };
        list.lines().map(page).collect()
    }
}

impl Persist for Book {
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()> {
        let map = doc.get_or_insert_map("pages");
        let mut txn = doc.transact_mut_with(ORIGIN_DISK);
        for (name, text) in self.read(key)? {
            map.insert(&mut txn, name, text);
        }
        Ok(())
    }

    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>> {
        let folder = self.root.join(key);
        let pages = Self::pages(doc);
        let names: Vec<_> = pages.iter().map(|(name, _)| name.as_str()).collect();
        if self.flaw == Flaw::ListFirst {
            self.write_list(&folder, &names)?;
        }
        let mut written = vec![folder.join("list")];
        for (name, text) in &pages {
            write_atomic(&folder.join(name), text.as_bytes())?;
            written.push(folder.join(name));
        }
        if self.flaw != Flaw::ListFirst {
            self.write_list(&folder, &names)?;
        }
        for entry in std::fs::read_dir(&folder)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("page") && !name.ends_with("tmp") && !names.contains(&&*name) {
                match remove_file(&entry.path()) {
                    Err(_) if self.flaw == Flaw::Quiet => {}
                    done => done?,
                }
            }
        }
        Ok(written)
    }

    fn watch_paths(&self, key: &str) -> Vec<PathBuf> {
        vec![self.root.join(key)]
    }

    /// Nobody else writes the files here.
    fn merge_from_disk(&self, _: &str, _: &Doc, _: &[PathBuf]) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Add one page, change another and take a third away, with every stop in between.
async fn stop(flaw: Flaw, check: &dyn Fn(&Stopped)) -> Vec<PathBuf> {
    // The tests run at once, and two of them have the same book.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("canvas-book-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed));
    let gone = Gone(std::env::temp_dir().join(name));
    let project = &gone.0;
    for (file, text) in [("list", "page-1\npage-2"), ("page-1", "one"), ("page-2", "two")] {
        write_atomic(&project.join("a.book").join(file), text.as_bytes()).unwrap();
    }
    let edit = |doc: &Doc| {
        let map = doc.get_or_insert_map("pages");
        let mut txn = doc.transact_mut();
        map.insert(&mut txn, "page-1", "first");
        map.insert(&mut txn, "page-3", "three");
        map.remove(&mut txn, "page-2");
    };
    let persist =
        |root: &Path| -> Arc<dyn Persist> { Arc::new(Book { root: root.to_path_buf(), flaw }) };
    let saving = Saving { project, key: "book:a.book", persist: &persist, edit: &edit, check };
    saving.stop_everywhere().await
}

/// A folder that goes when its test ends, also when it fails.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn a_book_opens_wherever_its_save_stops() {
    let stops = std::cell::Cell::new(0);
    let files = stop(Flaw::None, &|stopped| {
        stops.set(stops.get() + 1);
        assert_eq!(stopped.of, 7);
        assert!(stopped.doc.transact().get_map("pages").is_some());
        // The page that goes is there until the list no longer names it.
        let pages = Book::pages(stopped.doc);
        assert!(pages.iter().any(|(name, _)| name == "page-2") == (stopped.done < 6), "{pages:?}");
    })
    .await;
    // Three files are written, in two steps each, and one is removed.
    assert_eq!(stops.get(), 7);
    let files: Vec<_> =
        files.iter().map(|file| file.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(files, ["a.book/page-1", "a.book/page-3", "a.book/list", "a.book/page-2"]);
}

#[tokio::test]
#[should_panic = "before a.book/page-1: the document does not open any more: page page-3"]
#[cfg(unix)]
async fn a_list_that_names_what_is_not_there_yet_is_found() {
    stop(Flaw::ListFirst, &|_| {}).await;
}

#[tokio::test]
#[should_panic = "the save says that it worked"]
async fn a_removal_that_fails_quietly_is_found() {
    stop(Flaw::Quiet, &|_| {}).await;
}

#[tokio::test]
#[should_panic = "was changed without `write_atomic` or `remove_file`"]
async fn a_file_written_in_another_way_is_found() {
    stop(Flaw::InPlace, &|_| {}).await;
}

#[tokio::test]
#[should_panic = "page two is lost"]
async fn what_a_canvas_checks_itself_is_found() {
    stop(Flaw::None, &|stopped| {
        let pages = Book::pages(stopped.doc);
        assert!(pages.iter().any(|(_, text)| text == "two"), "page two is lost");
    })
    .await;
}
