//! What a person gives Claude to work from as a new file begins: files dropped in the form for it, and
//! files of the project that they name.
//!
//! A dropped file is copied, since the page never learns where it was. The copies of one new file are in a
//! folder of their own: in `.canvas-engine/context`, which Git leaves out, or in `sources/` when the person
//! keeps them in the project. The request for Claude ([`crate::asks`]) then names their paths.

use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// Take away the copies that Git leaves out once they are old, but those that somebody may still need: what
/// a request waits with, and what a file of the project names ([`leave_unnamed`]).
fn tidy(root: &Path) {
    let base = root.join(ASIDE);
    // Behind a link there are somebody's own folders, inside the project as well as outside.
    let ours = root.canonicalize().map(|root| root.join(ASIDE));
    if !matches!((ours, base.canonicalize()), (Ok(ours), Ok(at)) if ours == at) {
        return;
    }
    let is_old = |folder: &Path| {
        let about = folder.symlink_metadata().ok().filter(|about| about.is_dir());
        let age = about.and_then(|about| about.modified().ok()?.elapsed().ok());
        age.is_some_and(|age| age > STAYS)
    };
    let mut old: Vec<String> = std::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| is_old(&entry.path()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    // Twice, as a file that names one can be moved meanwhile, past where it is looked for.
    for _ in 0..2 {
        if old.is_empty() || !leave_unnamed(root, &mut old) {
            return;
        }
    }
    let Some(asked) = crate::asks::files_that_wait(root) else { return };
    for name in old {
        let within = format!("{ASIDE}/{name}/");
        // More can have come into it since.
        if !asked.iter().any(|path| path.starts_with(&within)) && is_old(&base.join(&name)) {
            let _ = std::fs::remove_dir_all(base.join(&name));
        }
    }
}

/// How long the project is looked through for names of old copies. Nobody waits for it.
const LOOK: Duration = Duration::from_secs(5 * 60);
/// How much of a text is looked at together, and how much of that again with the next: more than any path
/// of a copy can take.
const PIECE: usize = 16 << 20;
const AGAIN: usize = 16 << 10;
/// Folders with what other programs keep, besides those that say so with one of these files in them.
const THEIRS: [&str; 6] = [".git", "node_modules", ".pnpm-store", ".yarn", ".next", ".cache"];
const SAY_SO: [&str; 2] = ["CACHEDIR.TAG", "pyvenv.cfg"];

/// Leave out of `folders` those that a text in the project names, such as a comment that asks Claude to work
/// from the files in them. Each canvas keeps its comments in its own way, so every text counts, also those of
/// deleted files, which can come back. Answers whether all could be looked at: if not, none may go.
fn leave_unnamed(root: &Path, folders: &mut Vec<String>) -> bool {
    let until = Instant::now() + LOOK;
    let aside = root.join(ASIDE);
    let mut left = vec![root.to_path_buf()];
    // Links can lead in a circle.
    let mut linked = std::collections::HashSet::new();
    // What the person may not read, no canvas shows them either, and what is gone names nothing.
    let is_nothing =
        |e: &std::io::Error| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied);
    while let Some(folder) = left.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if is_nothing(&e) => continue,
            // Such as one that a program on Windows keeps to itself for now. It may name some.
            Err(_) => return false,
        };
        for entry in entries {
            if folders.is_empty() {
                return true;
            }
            if Instant::now() > until {
                return false;
            }
            let Ok(path) = entry.map(|entry| entry.path()) else { return false };
            if path == aside || crate::asks::is_kept_in(root, &path) {
                continue;
            }
            let is_link = path.is_symlink();
            let of = match std::fs::metadata(&path) {
                Ok(of) => of,
                // A link can lead nowhere.
                Err(e) if is_link || is_nothing(&e) => continue,
                Err(_) => return false,
            };
            if of.is_dir() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let is_theirs =
                    THEIRS.contains(&&*name) || SAY_SO.iter().any(|file| path.join(file).exists());
                let is_new = !is_link || path.canonicalize().is_ok_and(|at| linked.insert(at));
                if !is_theirs && is_new {
                    left.push(path.clone());
                }
            } else if of.is_file()
                && let Err(e) = look_in(&path, folders, until)
                && !is_nothing(&e)
            {
                return false;
            }
        }
    }
    true
}

/// Leave out of `folders` those that this file names. It fails where that takes too long.
fn look_in(path: &Path, folders: &mut Vec<String>, until: Instant) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.by_ref().take(8000).read_to_end(&mut bytes)?;
    let wide = match bytes.get(..2) {
        Some([0xff, 0xfe]) => Some(u16::from_le_bytes as fn([u8; 2]) -> u16),
        Some([0xfe, 0xff]) => Some(u16::from_be_bytes as fn([u8; 2]) -> u16),
        _ => None,
    };
    if wide.is_none() && bytes.contains(&0) {
        // It is no text.
        return Ok(());
    }
    let text = |bytes: &[u8]| match wide {
        Some(of) => {
            let letters = bytes.as_chunks::<2>().0.iter().map(|two| of(*two));
            char::decode_utf16(letters).map(|c| c.unwrap_or('\u{fffd}')).collect()
        }
        None => String::from_utf8_lossy(bytes).into_owned(),
    };
    let mut is_whole = true;
    loop {
        let more = file.by_ref().take(PIECE as u64).read_to_end(&mut bytes)?;
        let is_last = more < PIECE;
        let mut said = text(&bytes);
        // Threads are never as long as that.
        if is_whole && is_last && said.contains("resolved") {
            said = without_resolved(said);
        }
        said.make_ascii_lowercase();
        folders.retain(|folder| !is_named_in(&said, folder));
        if is_last || folders.is_empty() {
            return Ok(());
        }
        if Instant::now() > until {
            return Err(ErrorKind::TimedOut.into());
        }
        is_whole = false;
        // An even number, as a letter can be two bytes.
        bytes.drain(..(bytes.len() - AGAIN) / 2 * 2);
    }
}

/// A text without the comment threads in it that are resolved. Those need their files no more.
fn without_resolved(text: String) -> String {
    fn leave_out(value: &mut Value) {
        match value {
            Value::Array(all) => all.iter_mut().for_each(leave_out),
            Value::Object(all) => {
                if all.get("status").is_some_and(|status| status == "resolved")
                    && all.get("comments").is_some_and(Value::is_array)
                {
                    all.clear();
                }
                all.values_mut().for_each(leave_out);
            }
            _ => {}
        }
    }
    let Ok(mut value) = serde_json::from_str(&text) else { return text };
    leave_out(&mut value);
    value.to_string()
}

/// The most that one letter takes where it is written in another form: `%F0%9F%9A%80`, `\ud83d\ude80`.
const FORM: usize = 14;

/// Whether a text, in small letters, names a folder of copies or a file in it.
///
/// A path is written in many ways: in an address, in HTML, in Markdown, in JSON, on Windows. In all of them
/// plain letters and digits are as they are, so only those are compared, and between them there may be as
/// much as the others can take. So a path that is only alike can count too, and a copy too many does no harm.
fn is_named_in(text: &str, folder: &str) -> bool {
    let mut words: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut most = 0;
    for c in format!("{ASIDE}/{folder}").chars() {
        if !c.is_ascii_alphanumeric() {
            most += FORM;
        } else {
            match words.last_mut() {
                Some((_, word)) if most == 0 => word.push(c.to_ascii_lowercase() as u8),
                _ => words.push((most, vec![c.to_ascii_lowercase() as u8])),
            }
            most = 0;
        }
    }
    let first = std::str::from_utf8(&words[0].1).expect("plain letters");
    let goes_on = |at: usize| {
        // Every place where the words so far can end.
        let mut ends = std::collections::BTreeSet::from([at + first.len()]);
        for (most, word) in &words[1..] {
            let starts = ends.iter().flat_map(|end| *end..=end + most);
            let has = |at: &usize| text.as_bytes().get(*at..).is_some_and(|t| t.starts_with(word));
            ends = starts.filter(has).map(|at| at + word.len()).collect();
        }
        !ends.is_empty()
    };
    text.match_indices(first).any(|(at, _)| goes_on(at))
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
    let begins = folder.is_none() && !keep;
    let copy = Copy { name, of, folder, keep };
    let project = root.clone();
    let done = tokio::task::spawn_blocking(move || store(&root, copy, &bytes)).await;
    if begins {
        // It can take a while in a large project, and nobody waits for it, also not the engine as it ends.
        // One look is enough at a time.
        static LOOKS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        std::thread::spawn(move || {
            if let Ok(_one) = LOOKS.try_lock() {
                tidy(&project);
            }
        });
    }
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
    use std::time::SystemTime;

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
        age(&root, &[&old, &waits]);
        tidy(&root);
        assert!(root.join(&waits).exists());
        assert!(!root.join(&old).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Has each of these folders be from long ago.
    fn age(root: &Path, paths: &[&String]) {
        let then = SystemTime::now() - STAYS - Duration::from_secs(60);
        for path in paths {
            let mut how = std::fs::OpenOptions::new();
            how.read(true);
            // Windows opens a folder only when asked to, and here to write what is known of it.
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::custom_flags(
                std::os::windows::fs::OpenOptionsExt::access_mode(&mut how, 0x0100),
                0x0200_0000,
            );
            how.open(root.join(path).parent().unwrap()).unwrap().set_modified(then).unwrap();
        }
    }

    #[test]
    fn old_copies_stay_while_something_names_them() {
        let root = project("named-in");
        let give = |of: &str| {
            let copy = Copy { name: "a.txt".into(), of: of.into(), folder: None, keep: false };
            store(&root, copy, b"a").unwrap().0
        };
        let thread = |status: &str, path: &str| {
            json!({
                "version": 1, "status": status,
                "comments": [{ "id": "c", "body": format!("Read these first:\n- `{path}`") }],
            })
        };
        let write = |at: &str, text: &str| {
            std::fs::create_dir_all(root.join(at).parent().unwrap()).unwrap();
            std::fs::write(root.join(at), text).unwrap();
        };
        // The brief of an empty clip, a comment beside a document, all threads of a deck in one file, a
        // request that has no comment, a deleted file that can come back, and a picture in a page.
        let brief = give("launch.clip");
        write("work/launch.clip/comments/c-1.json", &thread("open", &brief).to_string());
        let note = give("Straße.md");
        write("notes.canvas/comments/c.json", &thread("open", &note).to_string());
        let slides = give("q3.deck");
        let (open, resolved) = (thread("open", &slides), thread("resolved", &give("over.deck")));
        write("q3.deck/comments.json", &json!({ "threads": [resolved, open] }).to_string());
        let line = give("talk");
        write(".canvas-engine/chat.jsonl", &format!("{{}}\n{}\n", json!({ "said": line })));
        let deleted = give("gone.clip");
        write(".canvas-engine/deleted/1/comments/c.json", &thread("open", &deleted).to_string());
        let shown = give("my page.md");
        write("page.md", &format!("![]({})", shown.replace(' ', "%20")));
        // Notes from an old tool in two bytes for each letter, in a hidden folder.
        let wide = give("wide");
        let letters = format!("\u{feff}See {wide}");
        let bytes: Vec<u8> = letters.encode_utf16().flat_map(u16::to_le_bytes).collect();
        write(".notes/wide.txt", "");
        std::fs::write(root.join(".notes/wide.txt"), bytes).unwrap();
        #[cfg(unix)]
        let _linked = {
            let (path, theirs) = (give("linked"), project("named-in-theirs"));
            std::fs::write(theirs.join("note.md"), &path).unwrap();
            std::os::unix::fs::symlink(&theirs, root.join("shared")).unwrap();
            std::os::unix::fs::symlink(&root, theirs.join("back")).unwrap();
            age(&root, &[&path]);
            (path, theirs)
        };
        let needed = [&wide, &brief, &note, &slides, &line, &deleted, &shown];
        // A thread that is resolved needs its files no more, and what nothing names was for nothing.
        let over = format!("{ASIDE}/over/a.txt");
        let done = give("done.clip");
        write("done.clip/comments/c.json", &thread("resolved", &done).to_string());
        let unused = give("unused.clip");
        let fresh = give("fresh.clip");
        age(&root, &needed);
        age(&root, &[&over, &done, &unused]);
        tidy(&root);
        for path in needed.into_iter().chain([&fresh]) {
            assert!(root.join(path).exists(), "{path} is gone");
        }
        #[cfg(unix)]
        {
            assert!(root.join(&_linked.0).exists());
            std::fs::remove_dir_all(&_linked.1).unwrap();
        }
        for path in [&over, &done, &unused] {
            assert!(!root.join(path).exists(), "{path} is still there");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_long_text_names_copies_too() {
        let root = project("long");
        let copy =
            |of: &str| Copy { name: "a.txt".into(), of: of.into(), folder: None, keep: false };
        let (named, _) = store(&root, copy("a.clip"), b"a").unwrap();
        let (other, _) = store(&root, copy("b.clip"), b"a").unwrap();
        age(&root, &[&named, &other]);
        // The path is where one piece ends.
        let mut long = " ".repeat(PIECE + 7990) + &named;
        long.push_str(&" ".repeat(20_000));
        std::fs::write(root.join("long.log"), long).unwrap();
        tidy(&root);
        assert!(root.join(&named).exists());
        assert!(!root.join(&other).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_is_named_in_any_form_of_its_path() {
        let folder = "C++ R&D's_Straße 🚀";
        for text in [
            ".canvas-engine/context/C++ R&D's_Straße 🚀",
            "![](.canvas-engine/context/C++%20R&D's_Stra%C3%9Fe%20%F0%9F%9A%80/a.png)",
            "?path=.canvas-engine%2Fcontext%2FC%2B%2B+R%26D%27s_Stra%c3%9fe+%F0%9F%9A%80%2Fa.txt",
            "<img src='.canvas-engine/context/C++ R&amp;D&#39;s_Stra&szlig;e &#x1F680;/a.png'>",
            r#"{"said": ".canvas-engine\/context\/C++ R\u0026D's_Stra\u00dfe \ud83d\ude80"}"#,
            r".canvas-engine\context\c++ r&d's_straße 🚀\a.txt",
            r#"{ "said": ".canvas-engine\\context\\C++ R&D's_Straße 🚀\\a.txt" }"#,
            r"See .canvas-engine/context/C\+\+ R\&D's\_Straße 🚀/a.txt",
        ] {
            let text = text.to_ascii_lowercase();
            assert!(is_named_in(&text, folder), "{text}");
            assert!(!is_named_in(&text, "other") && !is_named_in(&text, "c++ notes"), "{text}");
        }
        assert!(is_named_in(".canvas-engine/context/q3%2520plan/a", "Q3%20plan"));
        assert!(!is_named_in("the context of a canvas-engine", "of"));
        // Without a plain letter in its name, it stays with any text that names such a folder.
        assert!(is_named_in(".canvas-engine/context/%e6%8f%90", "提案"));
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
            tidy(&root);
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
