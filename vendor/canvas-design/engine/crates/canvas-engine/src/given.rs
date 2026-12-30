//! What a person gives Claude to work from as a new file begins: files dropped in the form for it, and
//! files of the project that they name.
//!
//! A dropped file is copied, since the page never learns where it was. The copies of one new file are in a
//! folder of their own: in `.canvas-engine/context`, which Git leaves out, or in `sources/` when the person
//! keeps them in the project. The request for Claude ([`crate::asks`]) then names their paths.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::files::{Kind, Refused, breaks};
use crate::{Engine, ToolError};

/// The most bytes of one file. The page says the same before it sends one (`given.ts`).
pub const LARGEST: usize = 50 << 20;
/// The most files with one request.
pub const MOST: usize = 20;
/// Where the copies are that Git leaves out, and where those are that stay in the project.
const ASIDE: &str = ".canvas-engine/context";
const KEPT: &str = "sources";
/// How long the ones that Git leaves out are there.
const STAYS: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The most letters of a name.
const NAME: usize = 100;

/// A name that a file can have on every system, near the one that it came with. It stands in what Claude is
/// told, so nothing in it can end a line or a quote there. Claude Code reads some names as instructions
/// wherever they are, and a file that someone was sent must not become one.
fn plain_name(given: &str) -> String {
    let last = given.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean = |c: char| match c {
        '<' | '>' | ':' | '"' | '|' | '?' | '*' | '`' => '-',
        c if breaks(c) => '-',
        c => c,
    };
    let name: String = last.chars().map(clean).collect();
    let name = name.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if ending.chars().count() <= 12 => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    // Counted in bytes, as the systems do, and with room for a number.
    let mut left = NAME;
    let stem: String = stem
        .chars()
        .take_while(|c| {
            let fits = left >= c.len_utf8();
            left = left.saturating_sub(c.len_utf8());
            fits
        })
        .collect();
    let name = format!("{}{ending}", stem.trim_end_matches(['.', ' ']));
    let lower = name.to_lowercase();
    let first = lower.split('.').next().unwrap_or_default().trim_end();
    let read_as_rules = matches!(first, "claude" | "agents") && lower.ends_with(".md");
    match name.as_str() {
        "" => "file".into(),
        _ if read_as_rules || crate::os::windows_name_problem(&name).is_some() => {
            format!("given-{name}")
        }
        _ => name,
    }
}

/// `brief.pdf`, then `brief-2.pdf`.
fn numbered(name: &str) -> impl Iterator<Item = String> {
    let (stem, ending) = match name.rfind('.') {
        Some(at) => name.split_at(at),
        None => (name, ""),
    };
    let rest = (2..).map(move |n| format!("{stem}-{n}{ending}"));
    std::iter::once(name.to_string()).chain(rest)
}

/// Make a folder under `base` with a free name.
fn new_folder(base: &Path, name: &str) -> std::io::Result<String> {
    // Another spelling of a taken name is the same folder on some systems, and is refused there too.
    for name in numbered(name) {
        match std::fs::create_dir(base.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("some number is free")
}

/// Whether what is at `path` is in the project and not only reached by a link from there.
fn is_inside(root: &Path, path: &Path) -> bool {
    let (root, path) = (root.canonicalize(), path.canonicalize());
    matches!((root, path), (Ok(root), Ok(path)) if path.starts_with(&root))
}

/// Take away the copies that Git leaves out once they are old, but those that Claude has yet to hear of.
fn tidy(root: &Path) {
    let base = root.join(ASIDE);
    // Behind a link there are somebody's own folders, inside the project as well as outside.
    let ours = root.canonicalize().map(|root| root.join(ASIDE));
    if !matches!((ours, base.canonicalize()), (Ok(ours), Ok(at)) if ours == at) {
        return;
    }
    let asked = crate::asks::files_that_wait(root);
    for entry in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let Ok(about) = entry.metadata() else { continue };
        let age = about.modified().ok().and_then(|at| SystemTime::now().duration_since(at).ok());
        let within = format!("{ASIDE}/{}/", entry.file_name().to_string_lossy());
        let waits = asked.iter().any(|path| path.starts_with(&within));
        if about.is_dir() && !waits && age.is_some_and(|age| age > STAYS) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

struct Copy {
    name: String,
    /// The new file that it is for, whose name the folder gets.
    of: String,
    /// The folder that the first one got.
    folder: Option<String>,
    keep: bool,
}

/// Write a copy and say where it is, with its folder for the next one.
fn store(root: &Path, copy: Copy, bytes: &[u8]) -> std::io::Result<(String, String)> {
    let base = if copy.keep { KEPT } else { ASIDE };
    let gone = || std::io::Error::new(ErrorKind::NotFound, "its folder is not there any more");
    let folder = match copy.folder {
        Some(folder) => {
            let name = folder.strip_prefix(base).and_then(|name| name.strip_prefix('/'));
            let one = |name: &&str| {
                let mut parts = Path::new(name).components();
                matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None))
            };
            let there = |folder: &String| {
                root.join(folder).symlink_metadata().is_ok_and(|about| about.is_dir())
            };
            name.filter(one).map(|_| folder.clone()).filter(there).ok_or_else(gone)?
        }
        None => {
            if !copy.keep {
                let hub = crate::hub::hub_dir(root);
                std::fs::create_dir_all(&hub)?;
                crate::lock::ensure_gitignore(&hub)?;
            }
            std::fs::create_dir_all(root.join(base))?;
            if !is_inside(root, &root.join(base)) {
                return Err(std::io::Error::other(format!("`{base}` leads outside the project")));
            }
            if !copy.keep {
                tidy(root);
            }
            let of = plain_name(&copy.of);
            let stem = of.rsplit_once('.').map_or(of.as_str(), |(stem, _)| stem);
            format!("{base}/{}", new_folder(&root.join(base), stem)?)
        }
    };
    if !is_inside(root, &root.join(&folder)) {
        return Err(gone());
    }
    for name in numbered(&plain_name(&copy.name)) {
        let path = format!("{folder}/{name}");
        let made = std::fs::File::create_new(root.join(&path));
        let mut file = match made {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            made => made?,
        };
        let written = std::io::Write::write_all(&mut file, bytes);
        drop(file);
        // Half a file would pass for a whole one.
        return match written {
            Ok(()) => Ok((path, folder)),
            Err(e) => {
                let _ = std::fs::remove_file(root.join(&path));
                Err(e)
            }
        };
    }
    unreachable!("some number is free")
}

/// Why Claude cannot be told of these files, if it cannot. `Gone` has the paths of all that are not there any
/// more, and the page stores the copies among them again.
#[derive(Debug)]
pub(crate) enum Problem {
    Gone(String, Vec<String>),
    Other(String),
}

pub(crate) fn problem(root: &Path, files: &[String]) -> Option<Problem> {
    let other = |why: &str| Some(Problem::Other(why.into()));
    if files.len() > MOST {
        return other(&format!("it is about more than {MOST} files"));
    }
    let is_gone = |path: &String| root.join(path).symlink_metadata().is_err();
    files.iter().find_map(|path| {
        let ours = path.strip_prefix(ASIDE).is_some_and(|rest| rest.starts_with('/'));
        let plain = Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
            && (ours || !path.split('/').any(|name| name.starts_with('.')))
            && !path.is_empty()
            && !path.contains(['`', '\\'])
            && !path.chars().any(breaks);
        if !plain {
            return other("one of its files has a name that cannot be passed on");
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        if is_gone(path) {
            let gone = files.iter().filter(|path| is_gone(path)).cloned().collect();
            return Some(Problem::Gone(format!("“{name}” is not there any more"), gone));
        }
        let outside = !is_inside(root, &root.join(path));
        let why = || Problem::Other(format!("“{name}” is a link that leads outside the project"));
        outside.then(why)
    })
}

// ---------------------------------------------------------------------------------------------
// Files of the project by name

/// The most files that are offered, and how long is spent on looking for them.
const OFFERED: usize = 8;
const PATIENCE: Duration = Duration::from_millis(500);

#[derive(Debug, PartialEq, Serialize)]
struct Named {
    path: String,
    /// What people call it, where it is of a canvas.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

/// The files whose path has all these words, those with them in the name first, then the shorter paths.
/// The second answer is whether there was no time to look at all.
fn named(root: &Path, kinds: &[Kind], words: &str) -> (Vec<Named>, bool) {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return (Vec::new(), false);
    }
    let start = Instant::now();
    let mut found: Vec<((bool, usize), Named)> = Vec::new();
    // The nearest folders first, so that what there is no time for is far down.
    let mut left = std::collections::VecDeque::from([(root.to_path_buf(), String::new())]);
    let mut cut = false;
    while let Some((folder, at)) = left.pop_front() {
        if start.elapsed() > PATIENCE {
            cut = true;
            break;
        }
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (Ok(name), Ok(of)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            let untold = name.chars().any(|c| breaks(c) || matches!(c, '`' | '\\'));
            if name.starts_with('.') || of.is_symlink() || untold {
                continue;
            }
            let path = if at.is_empty() { name.clone() } else { format!("{at}/{name}") };
            let its = |kind: &&Kind| match kind.folder {
                true => of.is_dir() && crate::home::is_one(kind, &name, &entry.path()),
                false => of.is_file() && kind.ending(&name).is_some(),
            };
            let kind = kinds.iter().find(its);
            if of.is_dir() && kind.is_none_or(|kind| kind.holds_others) {
                if !crate::home::is_skipped(&name) {
                    left.push_back((entry.path(), path.clone()));
                }
                if kind.is_none() {
                    continue;
                }
            }
            let (lower, name) = (path.to_lowercase(), name.to_lowercase());
            if words.iter().all(|word| lower.contains(word)) {
                let far = !words.iter().all(|word| name.contains(word));
                let kind = kind.map(|kind| kind.one.clone());
                found.push(((far, path.len()), Named { path, kind }));
            }
        }
    }
    found.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.path.cmp(&y.path)));
    (found.into_iter().take(OFFERED).map(|(_, named)| named).collect(), cut)
}

// ---------------------------------------------------------------------------------------------
// Addresses

type Answer = Result<Json<Value>, Refused>;

pub(crate) fn routes(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/context", post(context).layer(DefaultBodyLimit::max(LARGEST)))
        .route("/named", get(offer))
        .with_state(engine)
}

#[derive(Deserialize)]
struct Given {
    #[serde(default)]
    name: String,
    /// The path of the new file.
    #[serde(default)]
    of: String,
    folder: Option<String>,
    #[serde(default)]
    keep: bool,
}

/// `POST /api/home/context?name=…&of=…`: keep a copy of a file for Claude to work from.
async fn context(
    State(engine): State<Arc<Engine>>,
    Query(asked): Query<Given>,
    body: Result<Bytes, BytesRejection>,
) -> Answer {
    let shown: String = asked.name.chars().filter(|c| !breaks(*c)).take(NAME).collect();
    let failed = move |why: String| ToolError::new(format!("“{shown}” was not stored: {why}."));
    let bytes = body.map_err(|why| match why {
        BytesRejection::FailedToBufferBody(e) if e.status() == 413 => {
            failed(format!("it is larger than {} MB", LARGEST >> 20))
        }
        _ => failed("it did not come whole".into()),
    })?;
    let root: PathBuf = engine.config.root.clone();
    let Given { name, of, folder, keep } = asked;
    // Only the name of the new file, whatever folder it is in.
    let of = of.rsplit('/').next().unwrap_or_default().to_string();
    let copy = Copy { name, of, folder, keep };
    let done = tokio::task::spawn_blocking(move || store(&root, copy, &bytes)).await;
    let (path, folder) = done.map_err(|e| failed(e.to_string()))?.map_err(|e| {
        let ToolError(why) = failed(e.to_string());
        if e.kind() == ErrorKind::NotFound { Refused::gone(why) } else { Refused::new(&why) }
    })?;
    Ok(Json(json!({ "path": path, "folder": folder })))
}

#[derive(Deserialize)]
struct Sought {
    #[serde(default)]
    q: String,
}

/// `GET /api/home/named?q=…`: files of the project by their names, to give Claude without a copy.
async fn offer(
    State(engine): State<Arc<Engine>>,
    Query(Sought { q }): Query<Sought>,
) -> Json<Value> {
    let kinds = crate::home::kinds_of(&engine);
    let root = engine.config.root.clone();
    let looked = tokio::task::spawn_blocking(move || named(&root, &kinds, &q)).await;
    let (files, cut) = looked.unwrap_or_default();
    Json(json!({ "files": files, "cut": cut }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("canvas-given-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_name_is_one_that_every_system_takes() {
        for (given, name) in [
            ("Q3 brief.pdf", "Q3 brief.pdf"),
            (r"C:\mine\Notes.TXT", "Notes.TXT"),
            ("../../a.txt", "a.txt"),
            ("what?: \"it\".md", "what-- -it-.md"),
            ("nul.txt", "given-nul.txt"),
            ("Com1", "given-Com1"),
            ("ends. .", "ends"),
            (".env", "env"),
            ("a`\n\u{202e}b.txt", "a---b.txt"),
            ("CLAUDE.md", "given-CLAUDE.md"),
            ("claude.local.md", "given-claude.local.md"),
            ("Agents.MD", "given-Agents.MD"),
            ("claude.pdf", "claude.pdf"),
            ("..", "file"),
            ("", "file"),
        ] {
            assert_eq!(plain_name(given), name, "{given:?}");
            assert_eq!(crate::os::windows_name_problem(name), None, "{name}");
        }
        let long = plain_name(&format!("{}.docx", "é".repeat(300)));
        assert!(long.len() <= NAME + 5 && long.ends_with("é.docx"), "{long}");
    }

    #[test]
    fn old_copies_go_but_not_those_that_claude_has_yet_to_hear_of() {
        let root = project("old");
        let copy =
            |of: &str| Copy { name: "a.txt".into(), of: of.into(), folder: None, keep: false };
        let (old, _) = store(&root, copy("old.deck"), b"a").unwrap();
        let (waits, _) = store(&root, copy("waits.deck"), b"a").unwrap();
        crate::asks::tests::wait_with(&root, &waits);
        let then = SystemTime::now() - STAYS - Duration::from_secs(60);
        let mut could = true;
        for path in [&old, &waits] {
            // Windows opens no folder for this.
            let folder = std::fs::File::open(root.join(path).parent().unwrap());
            could &= folder.and_then(|folder| folder.set_modified(then)).is_ok();
        }
        store(&root, copy("new.deck"), b"a").unwrap();
        assert!(root.join(&waits).exists());
        assert_eq!(root.join(&old).exists(), !could);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn nothing_behind_a_link_is_taken_away() {
        for within in [true, false] {
            let root = project(if within { "link-in" } else { "link-out" });
            let theirs = if within { root.join("docs") } else { project("link-theirs") };
            std::fs::create_dir_all(theirs.join("old")).unwrap();
            let then = SystemTime::now() - STAYS - Duration::from_secs(60);
            std::fs::File::open(theirs.join("old")).unwrap().set_modified(then).unwrap();
            std::fs::create_dir_all(root.join(".canvas-engine")).unwrap();
            std::os::unix::fs::symlink(&theirs, root.join(ASIDE)).unwrap();
            let copy =
                Copy { name: "a.txt".into(), of: "new.deck".into(), folder: None, keep: false };
            assert_eq!(store(&root, copy, b"a").is_ok(), within);
            assert!(theirs.join("old").exists());
            let _ = std::fs::remove_dir_all(&theirs);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn files_are_offered_by_their_names() {
        let root = project("named");
        for path in [
            "notes/brief.md",
            "brief/costs.csv",
            "node_modules/brief.js",
            ".git/brief",
            "Old brief.pdf",
        ] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), "").unwrap();
        }
        std::fs::create_dir(root.join("brief.deck")).unwrap();
        std::fs::write(root.join("brief.deck/deck.json"), "{}").unwrap();
        std::fs::write(root.join("brief.deck/brief.json"), "{}").unwrap();
        let kinds = crate::files::known_kinds();
        let find = |words: &str| {
            let (files, cut) = named(&root, &kinds, words);
            assert!(!cut);
            files.into_iter().map(|f| (f.path, f.kind)).collect::<Vec<_>>()
        };
        let kind = |one: &str| Some(one.to_string());
        assert_eq!(
            find("BRIEF"),
            [
                ("brief.deck".into(), kind("deck")),
                ("Old brief.pdf".into(), None),
                ("notes/brief.md".into(), kind("document")),
                ("brief/costs.csv".into(), None),
            ]
        );
        assert_eq!(find("brief costs"), [("brief/costs.csv".into(), None)]);
        assert_eq!(find(" "), []);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
