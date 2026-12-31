//! What is kept on disk between runs.
//!
//! The rows of a step are one DuckDB file named after a print of everything they follow from: the query, its
//! settings, the content of its files and the prints of the steps it needs. So rows are never wrong, only there or
//! not there, and undoing an edit finds the earlier ones again. A file is written under another name and then
//! renamed, so work can be stopped at any moment, and two programs can share a store.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::save::Wrote;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// A file that rows were made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    /// As the query names it, or relative to the project folder.
    pub path: String,
    pub bytes: u64,
    /// SHA-256 of its content. Empty when there was no such file.
    pub print: String,
}

/// What is known about the rows of a step that ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub print: String,
    pub columns: Vec<Column>,
    pub count: u64,
    /// In seconds since 1970.
    pub at: u64,
    pub inputs: Vec<Input>,
}

/// How a file looked when its content was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    bytes: u64,
    changed: u128,
    /// When its name, content or rights last changed, which a copied date does not hide. 0 where unknown.
    moved: i128,
}

impl Look {
    pub fn at(path: &Path) -> io::Result<Look> {
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::other("not a file"));
        }
        let changed = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        #[cfg(unix)]
        let moved = {
            use std::os::unix::fs::MetadataExt;
            i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let moved = 0;
        Ok(Look { bytes: meta.len(), changed, moved })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Read1 {
    look: Look,
    print: String,
    /// Read so soon after a change that another one could carry the same time.
    fresh: bool,
}

/// How sure a print has to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    /// Read the content of any file that may have changed.
    Read,
    /// Only look at sizes and times. Unknown when a file looks different.
    Glance,
}

pub struct Store {
    pub at: PathBuf,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn print(parts: &[&str]) -> String {
    let mut sum = Sha256::new();
    for part in parts {
        sum.update((part.len() as u64).to_le_bytes());
        sum.update(part);
    }
    hex(&sum.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// A part of a name that nobody else uses at the moment: not another program, and not another thread.
fn once() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}

/// All of the file or none of it.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let beside = path.with_extension(format!("{}.new", once()));
    fs::write(&beside, serde_json::to_vec_pretty(value)?)?;
    replace(&beside, path)
}

/// Rename over what is there. On Windows a reader can hold the old file for a moment.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(err) if cfg!(windows) && tries < 40 && from.exists() => {
                let _ = err;
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

impl Store {
    pub fn open(at: &Path) -> io::Result<Store> {
        for folder in ["rows", "new"] {
            fs::create_dir_all(at.join(folder))?;
        }
        let store = Store { at: at.into() };
        store.sweep();
        Ok(store)
    }

    /// Take away what a program that ended in the middle left behind.
    fn sweep(&self) {
        for entry in fs::read_dir(self.at.join("new")).into_iter().flatten().flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > Duration::from_secs(86_400)));
            if old {
                let _ = fs::remove_file(entry.path());
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    pub fn rows(&self, print: &str) -> PathBuf {
        self.at.join("rows").join(format!("{print}.duckdb"))
    }

    /// These rows cannot be read. They are made again when someone needs them.
    pub fn forget(&self, print: &str) {
        let _ = fs::remove_file(self.about(print));
    }

    fn about(&self, print: &str) -> PathBuf {
        self.at.join("rows").join(format!("{print}.json"))
    }

    /// A place to write something new.
    pub fn spare(&self, name: &str) -> PathBuf {
        self.at.join("new").join(format!("{}-{name}", once()))
    }

    pub fn made(&self, print: &str) -> Option<Made> {
        let made = read_json::<Made>(&self.about(print))?;
        self.rows(print).is_file().then_some(made)
    }

    /// Rows that were written to `from` are now those of `made`.
    pub fn put(&self, from: &Path, made: &Made) -> io::Result<()> {
        replace(from, &self.rows(&made.print))?;
        write_json(&self.about(&made.print), made)
    }

    pub fn locked<T>(&self, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let lock = fs::File::create(self.at.join("lock"))?;
        lock.lock()?;
        work()
    }

    /// The print of the last good rows of each step, by its name in lower case.
    pub fn last(&self) -> BTreeMap<String, String> {
        read_json(&self.at.join("last.json")).unwrap_or_default()
    }

    pub fn set_last(&self, step: &str, print: &str) -> io::Result<()> {
        let step = step.to_lowercase();
        if self.last().get(&step).is_some_and(|known| known == print) {
            return Ok(());
        }
        self.locked(|| {
            let mut last = self.last();
            last.insert(step, print.into());
            write_json(&self.at.join("last.json"), &last)
        })
    }

    /// What runs saved for people, by path.
    pub fn saved(&self) -> BTreeMap<String, Wrote> {
        read_json(&self.at.join("saved.json")).unwrap_or_default()
    }

    pub fn set_saved(&self, saved: &BTreeMap<String, Wrote>) -> io::Result<()> {
        write_json(&self.at.join("saved.json"), saved)
    }

    /// Which files a query with an unclear path read the last time.
    pub fn learned(&self, print: &str) -> Option<Vec<String>> {
        read_json(&self.at.join("rows").join(format!("{print}.reads")))
    }

    pub fn learn(&self, print: &str, reads: &[String]) -> io::Result<()> {
        write_json(&self.at.join("rows").join(format!("{print}.reads")), &reads)
    }

    /// The content of the file at `path`, as a print. `None` when that would take reading it.
    pub fn input(&self, root: &Path, path: &str, sure: Sure) -> io::Result<Option<Input>> {
        let whole = root.join(path);
        let Ok(look) = Look::at(&whole) else {
            return Ok(Some(Input { path: path.into(), bytes: 0, print: String::new() }));
        };
        // DuckDB refuses a file outside the project. It is not read here either.
        let inside = fs::canonicalize(root)
            .and_then(|root| Ok(fs::canonicalize(&whole)?.starts_with(root)))
            .unwrap_or(false);
        if !inside {
            return Ok(Some(Input { path: path.into(), bytes: 0, print: "outside".into() }));
        }
        let note = self.at.join("files").join(format!("{}.json", print(&[path])));
        if let Some(known) = read_json::<Read1>(&note)
            && known.look == look
            && (sure == Sure::Glance || !known.fresh)
        {
            return Ok(Some(Input { path: path.into(), bytes: look.bytes, print: known.print }));
        }
        if sure == Sure::Glance {
            return Ok(None);
        }
        let (mut look, mut tries) = (look, 0);
        loop {
            let print = read_print(&whole)?;
            let after = Look::at(&whole)?;
            if after == look {
                let age = now_nanos().saturating_sub(look.changed);
                let read = Read1 { look, print: print.clone(), fresh: age < 2_000_000_000 };
                fs::create_dir_all(self.at.join("files"))?;
                write_json(&note, &read)?;
                return Ok(Some(Input { path: path.into(), bytes: look.bytes, print }));
            }
            tries += 1;
            if tries == 5 {
                return Err(io::Error::other(format!("{path} keeps changing while it is read.")));
            }
            look = after;
        }
    }

    /// Delete rows nobody is likely to ask for again, the longest unused first. `needed` always stay.
    pub fn tidy(&self, needed: &[String], keep: u64) {
        let last: Vec<String> = self.last().into_values().collect();
        let mut extra = Vec::new();
        for entry in fs::read_dir(self.at.join("rows")).into_iter().flatten().flatten() {
            let path = entry.path();
            let print = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let rows = path.extension().is_some_and(|e| e == "duckdb");
            if !rows || needed.contains(&print) || last.contains(&print) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                extra.push((meta.modified().unwrap_or(UNIX_EPOCH), meta.len(), print));
            }
        }
        extra.sort();
        let mut total: u64 = extra.iter().map(|(_, bytes, _)| bytes).sum();
        for (_, bytes, print) in extra {
            if total <= keep {
                break;
            }
            if fs::remove_file(self.rows(&print)).is_ok() {
                let _ = fs::remove_file(self.about(&print));
                total -= bytes;
            }
        }
    }
}

fn now_nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

pub(crate) fn read_print(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut sum = Sha256::new();
    let mut some = vec![0; 1 << 20];
    loop {
        match file.read(&mut some)? {
            0 => return Ok(hex(&sum.finalize())),
            read => sum.update(&some[..read]),
        }
    }
}
