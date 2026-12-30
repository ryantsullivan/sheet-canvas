//! The lock file in the state folder: which engine serves this project, on which port, which build.
//! It is removed when the engine stops. A second engine for the same project picks the next free
//! port and writes its own lock, so both pages work and the file watcher merges their saves.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Engine;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct LockInfo {
    pub name: String,
    pub version: String,
    pub build: String,
    pub pid: u32,
    pub port: u16,
}

pub struct LockFile {
    path: PathBuf,
}

impl LockFile {
    pub fn write(engine: &Engine) -> std::io::Result<Self> {
        std::fs::create_dir_all(&engine.config.state_dir)?;
        ensure_gitignore(&engine.config.state_dir)?;
        let pid = std::process::id();
        let path = engine.config.state_dir.join(format!("engine-{pid}.lock"));
        let info = LockInfo {
            name: engine.config.name.clone(),
            version: engine.config.version.clone(),
            build: engine.config.build.clone(),
            pid,
            port: engine.addr().map(|a| a.port()).unwrap_or(0),
        };
        std::fs::write(&path, serde_json::to_vec_pretty(&info)?)?;
        Ok(Self { path })
    }

    /// The engines that left a lock in this state folder.
    pub fn list(state_dir: &std::path::Path) -> Vec<LockInfo> {
        let Ok(entries) = std::fs::read_dir(state_dir) else { return Vec::new() };
        entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".lock"))
            .filter_map(|e| std::fs::read(e.path()).ok())
            .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
            .collect()
    }
}

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The state folder keeps its own `.gitignore`, so it never shows in `git status` even when the
/// project's own ignore file does not list it.
pub fn ensure_gitignore(state_dir: &std::path::Path) -> std::io::Result<()> {
    let path = state_dir.join(".gitignore");
    if !path.exists() {
        std::fs::write(path, "*\n")?;
    }
    Ok(())
}

/// Take an exclusive lock on the file at `path`, creating it if needed, waiting for `wait` at
/// most. `Ok(None)` when the filesystem has no file locks, and an error when the lock is held for
/// longer. The lock ends when the file is dropped, or with the process.
pub(crate) fn lock_file(
    path: &std::path::Path,
    wait: std::time::Duration,
) -> std::io::Result<Option<std::fs::File>> {
    let Ok(file) = crate::os::open_lock(path) else {
        return Ok(None);
    };
    let deadline = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            Err(std::fs::TryLockError::Error(_)) => return Ok(None),
        }
    }
}

/// Write a JSON file at once, readable by its owner only from the start.
pub(crate) fn write_private(
    path: &std::path::Path,
    content: &impl Serialize,
) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut file = crate::os::create_private(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(content)?)?;
    file.sync_all()?;
    // Windows moves no file that is open.
    drop(file);
    crate::os::replace(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
