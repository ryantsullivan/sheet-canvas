//! The page a project had last: its port and token, kept when the hub stops, so the next one serves
//! the same page and one left open reconnects.
//!
//! It is kept in the person's own state folder (`$XDG_STATE_HOME/canvas-engine`, usually
//! `~/.local/state/canvas-engine`) and never in the project, since a project can come from someone
//! else, with a token they know. A token is used for a week at most.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How long a token is used, so a link that got out does not open the project for good.
const LIFE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LastPage {
    /// The project, since two could have the same file name here.
    root: PathBuf,
    /// The port the environment asked for then, which may have been taken.
    set: Option<u16>,
    pub port: u16,
    pub token: String,
    /// When the token was made, in seconds since 1970.
    made: u64,
}

impl LastPage {
    /// The page `root` had, if its token is still good. A port `set` for this engine counts more
    /// than the one the page had; 0 is any port.
    pub fn read(root: &Path, set: Option<u16>) -> Option<Self> {
        Self::read_in(&folder()?, root, set, now())
    }

    fn read_in(folder: &Path, root: &Path, set: Option<u16>, now: u64) -> Option<Self> {
        let root = root.canonicalize().ok()?;
        let path = file(folder, &root);
        // Only a file of this person's that nobody else can read.
        if !crate::os::is_private_file(&path) {
            return None;
        }
        let page: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let fresh = page.made <= now && now - page.made < LIFE.as_secs();
        let whole = page.port != 0 && page.token.len() >= 32;
        let fits = set.is_none_or(|port| port == 0 || port == page.port) || set == page.set;
        (page.root == root && fits && fresh && whole).then_some(page)
    }

    /// Keep the page `root` has now for the next hub. Without it, that one has a page of its own.
    pub fn keep(root: &Path, set: Option<u16>, port: u16, token: &str) {
        if let Some(folder) = folder() {
            let _ = Self::keep_in(&folder, root, set, port, token, now());
        }
    }

    fn keep_in(
        folder: &Path,
        root: &Path,
        set: Option<u16>,
        port: u16,
        token: &str,
        made: u64,
    ) -> std::io::Result<()> {
        let root = root.canonicalize()?;
        crate::os::create_private_dir(folder)?;
        forget_old(folder);
        let path = file(folder, &root);
        crate::lock::write_private(&path, &Self { root, set, port, token: token.into(), made })
    }
}

/// Remove the files whose tokens are no longer used.
fn forget_old(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if entry.path().extension().is_some_and(|e| e == "json") && age.is_some_and(|a| a > LIFE) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn folder() -> Option<PathBuf> {
    Some(crate::os::state_dir()?.join("canvas-engine/pages"))
}

/// A file name for a project, from a hash of its path.
fn file(folder: &Path, root: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
    let name: String = hash.iter().take(16).map(|b| format!("{b:02x}")).collect();
    folder.join(format!("{name}.json"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_kept_for_its_project_its_port_setting_and_a_week() {
        let dir = std::env::temp_dir().join(format!("last-page-{}", std::process::id()));
        let (folder, root) = (dir.join("state"), dir.join("project"));
        std::fs::create_dir_all(&root).unwrap();
        let token = "a1".repeat(24);
        LastPage::keep_in(&folder, &root, Some(4419), 4420, &token, 1000).unwrap();
        let read = |set, now| LastPage::read_in(&folder, &root, set, now).map(|p| p.port);
        for set in [None, Some(0), Some(4419), Some(4420)] {
            assert_eq!(read(set, 1000), Some(4420));
        }
        assert_eq!(read(Some(5000), 1000), None, "the person has set another port since");
        assert_eq!(read(None, 1000 + LIFE.as_secs()), None);
        assert_eq!(read(None, 999), None);
        assert!(LastPage::read_in(&folder, &dir, None, 1000).is_none());

        let path = file(&folder, &root.canonicalize().unwrap());
        // Not when someone else could have read it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
            assert_eq!(read(None, 1000), None);
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
        }
        std::fs::write(&path, "{").unwrap();
        assert_eq!(read(None, 1000), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
