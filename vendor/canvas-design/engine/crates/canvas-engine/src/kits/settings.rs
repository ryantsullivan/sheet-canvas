//! What a project says about its kits, in `.canvas/config.json`, which every canvas reads:
//!
//! ```json
//! { "kit": "acme-brand", "kitVersions": "^1.2.0", "locked": true, "kitDev": "kits/acme-brand" }
//! ```
//!
//! `kit` is the default, `kitVersions` the versions of it the project accepts, `locked` keeps the
//! project to that kit, and `kitDev` names one or more kit folders in the project that are being
//! made, so that a change to one shows at once in every open canvas.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{is_id, newer, parse_version};
use crate::docs::{is_project_path, write_atomic};
use crate::hub;
use crate::lock::{ensure_gitignore, lock_file};

/// Where a project keeps its settings for all canvases.
pub const PROJECT_CONFIG: &str = ".canvas/config.json";

/// The kit settings of a project.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct KitSettings {
    /// The id of the kit that new work starts with.
    pub kit: Option<String>,
    /// The versions of it that the project accepts, such as `^1.2.0`.
    pub versions: Option<String>,
    /// Whether the project uses no other kit, and nobody changes kits here. Never true without `kit`.
    pub locked: bool,
    /// Kit folders in the project that are being made. A locked project has none.
    pub dev: Vec<PathBuf>,
    /// What is wrong with the file, as plain sentences.
    pub problems: Vec<String>,
}

impl KitSettings {
    /// The settings of the project in `root`. A project without the file has none.
    pub fn read(root: &Path) -> Self {
        let mut out = Self::default();
        let json = match read_config(root) {
            Ok(json) => json,
            Err(problem) => return Self { problems: vec![problem], ..out },
        };
        let mut slip = |text: &str| out.problems.push(format!("{PROJECT_CONFIG}: {text}"));
        match json.get("kit") {
            None | Some(Value::Null) => {}
            Some(Value::String(id)) if is_id(id) => out.kit = Some(id.clone()),
            Some(_) => slip("kit must be the id of a kit, such as \"acme-brand\"."),
        }
        match json.get("kitVersions") {
            None | Some(Value::Null) => {}
            Some(Value::String(range)) if Range::parse(range).is_some() => {
                out.versions = Some(range.trim().into());
            }
            Some(_) => slip(
                "kitVersions must be a version or a range, such as \"1.2.0\", \"^1.2.0\" or \"1.x\".",
            ),
        }
        let locked = match json.get("locked") {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            // Somebody meant to lock it.
            Some(_) => {
                slip("locked must be true or false. It counts as true.");
                true
            }
        };
        if locked && out.kit.is_none() {
            slip("locked needs a kit to lock the project to. Name it in kit.");
        }
        let folders = match json.get("kitDev") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(folders)) => folders.iter().collect(),
            Some(folder) => vec![folder],
        };
        for folder in folders {
            match folder.as_str().filter(|path| !path.trim().is_empty() && is_project_path(path)) {
                Some(path) => out.dev.push(root.join(path)),
                None => slip("kitDev must be a kit folder inside the project, or a list of them."),
            }
        }
        out.locked = locked && out.kit.is_some();
        if out.locked {
            out.dev.clear();
        }
        out
    }

    /// The kit to use where `wanted` is asked for, and why it is not that one. `None` is the
    /// canvas's own look.
    pub fn choose(&self, wanted: Option<&str>) -> (Option<String>, Option<String>) {
        match (&self.kit, wanted) {
            (Some(kit), Some(wanted)) if self.locked && kit != wanted => {
                (Some(kit.clone()), Some(format!("This project is locked to the kit `{kit}`.")))
            }
            (_, Some(wanted)) => (Some(wanted.into()), None),
            (kit, None) => (kit.clone(), None),
        }
    }

    /// Why the version of the project's kit that is installed is not one it accepts.
    pub fn version_problem(&self, id: &str, version: &str) -> Option<String> {
        let range = self.versions.as_ref().filter(|_| self.kit.as_deref() == Some(id))?;
        (!accepts(range, version)).then(|| {
            format!("This project accepts version {range} of the kit `{id}`, and {version} is installed.")
        })
    }
}

/// Change fields of the project's settings; a null takes one away. Everything else in the file
/// stays, and a file that cannot be read is left alone. Engines take turns, so that two canvases
/// that change it at once keep both changes.
pub fn change_project_config(root: &Path, changes: Map<String, Value>) -> Result<(), String> {
    let busy = |e| format!("Could not write {PROJECT_CONFIG}: {e}");
    let locks = hub::hub_dir(root).join("locks");
    std::fs::create_dir_all(&locks).and_then(|()| ensure_gitignore(&locks)).map_err(busy)?;
    let _turn =
        lock_file(&locks.join("config.lock"), std::time::Duration::from_secs(2)).map_err(busy)?;
    let mut json = read_config(root)?;
    for (key, value) in changes {
        match value {
            // Not `remove`, which moves the last field up in a canvas that keeps fields in order.
            Value::Null => json.retain(|name, _| *name != key),
            value => drop(json.insert(key, value)),
        }
    }
    let text = serde_json::to_string_pretty(&json!(json)).unwrap_or_default() + "\n";
    write_atomic(&root.join(PROJECT_CONFIG), text.as_bytes())
        .map_err(|e| format!("Could not write {PROJECT_CONFIG}: {e}"))
}

fn read_config(root: &Path) -> Result<Map<String, Value>, String> {
    let bytes = match std::fs::read(root.join(PROJECT_CONFIG)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Could not read {PROJECT_CONFIG}: {e}")),
    };
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(json)) => Ok(json),
        Ok(_) => Err(format!("{PROJECT_CONFIG} must be a JSON object.")),
        Err(e) => Err(format!("{PROJECT_CONFIG} is not valid JSON: {e}")),
    }
}

/// Whether a version is in a range: `1.2.0` is that version, `1`, `1.x` and `1.2` any that start so,
/// `^1.2.0` any from there on that breaks nothing, `~1.2.0` any from there on in 1.2.
pub fn accepts(range: &str, version: &str) -> bool {
    let Some((range, (numbers, pre))) = Range::parse(range).zip(parse_version(version)) else {
        return false;
    };
    if let Range::Exactly(wanted) = &range {
        return !newer(wanted, version) && !newer(version, wanted);
    }
    // An unfinished version is only used when it is named.
    pre.is_none()
        && match range {
            Range::Any | Range::Exactly(_) => true,
            Range::Starts(parts) => numbers.starts_with(&parts),
            Range::From(from, same) => numbers >= from && numbers[..same] == from[..same],
        }
}

enum Range {
    Any,
    Exactly(String),
    Starts(Vec<u64>),
    /// From this version on, as long as the first so many numbers are the same.
    From([u64; 3], usize),
}

impl Range {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if matches!(text, "*" | "x") {
            return Some(Self::Any);
        }
        if parse_version(text).is_some() {
            return Some(Self::Exactly(text.into()));
        }
        let (sign, rest) = match text.strip_prefix(['^', '~']) {
            Some(rest) => (text.chars().next(), rest),
            None => (None, text),
        };
        let mut parts: Vec<&str> = rest.split('.').collect();
        while parts.last().is_some_and(|part| matches!(*part, "x" | "*")) {
            parts.pop();
        }
        let digits = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if parts.is_empty() || parts.len() > 3 || !parts.iter().all(digits) {
            return None;
        }
        let parts: Vec<u64> = parts.iter().map(|part| part.parse().ok()).collect::<Option<_>>()?;
        let Some(sign) = sign else { return Some(Self::Starts(parts)) };
        let mut from = [0; 3];
        from[..parts.len()].copy_from_slice(&parts);
        let same = match sign {
            '~' => parts.len().min(2),
            // The first number that is not 0 is the one whose change breaks things.
            _ => from.iter().position(|n| *n != 0).map_or(parts.len(), |at| at + 1),
        };
        Some(Self::From(from, same))
    }
}
