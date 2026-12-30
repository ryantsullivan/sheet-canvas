//! Where the files of a project use each other: which show a part of another file or link to it, and
//! placing a part of one in another.
//!
//! Nothing of this is kept. Each time the canvases read it from the files ([`Files::uses`]), so it is
//! never out of date and no file has to know what uses it.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::embed::{EmbedOption, EmbedRef, EmbedView};
use crate::files::{Files, Kind, Offer, Place, Refused};
use crate::home::OWN;
use crate::{Engine, ToolError, doc_key};

/// The most files that a canvas is asked to look through at once.
const ASKED: usize = 2000;
/// How long a canvas looks through them. Those that are left then count as not looked into.
const PATIENCE: Duration = Duration::from_secs(6);
/// The size that a block is drawn at to see whether it can be, in CSS pixels.
const TRIED: (f64, f64) = (960.0, 540.0);

/// What a file does with another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum How {
    /// It draws a part of it, which changes with it and is lost without it.
    Shows,
    /// It has a copy of what was in it, and can ask for a newer one.
    Copied,
    #[default]
    #[serde(other)]
    Links,
}

/// One place in a file that uses another file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Use {
    /// The kind of the other file, when this one says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The other file, relative to the project, or something in its folder.
    pub path: String,
    /// Which part of it, as in [`EmbedRef::view`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    pub how: How,
    /// Where in this file that is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

impl From<&EmbedRef> for Use {
    fn from(block: &EmbedRef) -> Self {
        Self {
            kind: Some(block.kind.clone()),
            path: block.src.clone(),
            view: block.view.clone(),
            how: How::Shows,
            place: None,
        }
    }
}

/// The file that is asked about.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Of {
    kind: String,
    path: String,
    folder: bool,
    holds_others: bool,
}

impl Of {
    fn is_used_by(&self, one: &Use) -> bool {
        if one.kind.as_ref().is_some_and(|kind| *kind != self.kind) {
            return false;
        }
        let same = |a: &str, b: &str| match cfg!(windows) {
            true => a.eq_ignore_ascii_case(b),
            false => a == b,
        };
        let path = one.path.trim_end_matches('/');
        if same(path, &self.path) {
            return true;
        }
        let within = path
            .split_at_checked(self.path.len())
            .filter(|(start, _)| same(start, &self.path))
            .and_then(|(_, rest)| rest.strip_prefix('/'));
        // What is in a folder of its own there can be another file.
        let own = |rest: &str| rest.split_once('/').is_none_or(|(in_it, _)| OWN.contains(&in_it));
        self.folder && within.is_some_and(|rest| !self.holds_others || own(rest))
    }
}

/// What a link in the file at `from` leads to, when that is a file of the project: its path, with its kind
/// and the place in it when the link says them. It can be relative to the file, begin at the project with
/// `/`, or be the address of the file in a canvas.
pub fn link_target(from: &str, href: &str) -> Option<Use> {
    let href = href.trim();
    let (before, query) = href.split_once('?').map_or((href, ""), |(a, b)| (a, b));
    let page = match before.split_once("://") {
        Some((_, rest)) => rest.split_once('/').and_then(|(_, page)| page.strip_prefix("k/")),
        None => before.strip_prefix("/k/"),
    };
    if let Some(link) = page.and_then(|page| in_a_canvas(page, query)) {
        return Some(link);
    }
    // Another scheme, another host, or a place in the same file. A path of Windows is no link either.
    let first = href.split('/').next().unwrap_or_default();
    if href.is_empty()
        || href.starts_with(['#', '?', '\\'])
        || href.starts_with("//")
        || first.contains(':')
        || before.starts_with("/k/home")
    {
        return None;
    }
    let path = decoded(before.split('#').next().unwrap_or_default());
    let folder = from.rsplit_once('/').map_or("", |(folder, _)| folder);
    let path = match path.strip_prefix('/') {
        Some(path) => tidy("", path)?,
        None => tidy(folder, &path)?,
    };
    Some(Use { path, ..Use::default() })
}

/// The file that an address in a canvas is of, from what comes after `/k/`. A folder of the project can be
/// called `k` too, and then this is nothing.
fn in_a_canvas(page: &str, query: &str) -> Option<Use> {
    let id = page.split('/').next()?;
    let query = query.split('#').next().unwrap_or_default();
    let kind = crate::files::known_kinds().into_iter().find(|kind| kind.kind == id)?;
    let path = query.split('&').find_map(|part| {
        let part = decoded(part);
        // The key has the kind in front of the path, which some pages leave out.
        let (name, key) = kind.link.split_once('=')?;
        let value = part.strip_prefix(name)?.strip_prefix('=')?.to_string();
        Some(value.strip_prefix(key).map(str::to_string).unwrap_or(value))
    })?;
    let at = query.split('&').find_map(|part| Some(decoded(part.strip_prefix("at=")?)));
    Some(Use { kind: Some(id.into()), path: tidy("", &path)?, view: at, ..Use::default() })
}

/// A path from `folder`, without `.` and `..`. `None` when it leads out of the project or to all of it.
fn tidy(folder: &str, path: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(out.pop()?),
            part => out.push(part),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| (*bytes.get(i)? as char).to_digit(16);
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

// ---------------------------------------------------------------------------------------------
// Asking the canvases

/// A file that uses the one asked about.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct User {
    path: String,
    title: String,
    uses: Vec<Use>,
}

/// What the canvas of a kind answers: the files that use it, and how many it could not look into.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Looked {
    users: Vec<User>,
    unread: usize,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Ask {
    paths: Vec<String>,
    of: Of,
}

/// Look through these files of a canvas of this engine for what uses `of`.
pub(crate) async fn look(engine: &Arc<Engine>, kind: &str, Ask { paths, of }: Ask) -> Value {
    // What was typed a moment ago counts too. Where it cannot be saved, the file on disk is not all of it.
    let mut unsaved = HashSet::new();
    for path in &paths {
        let key = doc_key(kind, path);
        if engine.docs.get(&key).is_some() && engine.docs.flush(&key).await.is_err() {
            unsaved.insert(path.clone());
        }
    }
    let (engine, kind) = (engine.clone(), kind.to_string());
    let all = paths.len();
    let looked =
        tokio::task::spawn_blocking(move || look_through(&engine, &kind, &paths, &unsaved, &of));
    json!(looked.await.unwrap_or(Looked { unread: all, ..Looked::default() }))
}

fn look_through(
    engine: &Engine,
    kind: &str,
    paths: &[String],
    unsaved: &HashSet<String>,
    of: &Of,
) -> Looked {
    let files = engine.module(kind).and_then(|module| module.files());
    let Some(files) = files else {
        return Looked { unread: paths.len(), ..Looked::default() };
    };
    let (start, next) = (Instant::now(), AtomicUsize::new(0));
    let read = || {
        let mut users = Vec::new();
        let mut done = 0;
        while start.elapsed() < PATIENCE {
            let Some(path) = paths.get(next.fetch_add(1, Ordering::SeqCst)) else { break };
            let asked = AssertUnwindSafe(|| uses_of(engine, files, kind, path, of));
            match std::panic::catch_unwind(asked).unwrap_or(None) {
                Some(user) => {
                    done += usize::from(!unsaved.contains(path));
                    users.extend(user.filter(|user| !user.uses.is_empty()));
                }
                // One that is gone by now uses nothing.
                None => done += usize::from(!engine.config.root.join(path).exists()),
            }
        }
        (users, done)
    };
    let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 4);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(read)).collect();
        let mut out = Looked { unread: paths.len(), ..Looked::default() };
        for thread in threads {
            let (users, done) = thread.join().unwrap_or_default();
            out.users.extend(users);
            out.unread -= done;
        }
        out
    })
}

/// How a file uses `of`, `None` when it cannot be read, and `Some(None)` when it is not the canvas's own.
fn uses_of(
    engine: &Engine,
    files: &dyn Files,
    kind: &str,
    path: &str,
    of: &Of,
) -> Option<Option<User>> {
    if crate::files::why_not(engine, kind, path).is_some() {
        return Some(None);
    }
    let mut uses = files.uses(engine, path)?;
    uses.retain(|one| of.is_used_by(one));
    let title = match uses.is_empty() {
        true => String::new(),
        false => files.about(engine, path).map(|about| about.title).unwrap_or_default(),
    };
    Some(Some(User { path: path.into(), title, uses }))
}

/// What the hub answers for `GET /api/home/used`: every place in the project that uses this file, and how
/// many files of each kind could not be looked into, as their canvas does not run or cannot say.
pub(crate) async fn used(
    engine: &Arc<Engine>,
    kinds: Vec<Kind>,
    offers: &[Offer],
    kind: &str,
    path: &str,
) -> Result<Value, Refused> {
    let unknown = || Refused::new("There is no such file in this project.");
    let own = kinds.iter().find(|one| one.kind == kind).ok_or_else(unknown)?;
    if !crate::docs::is_project_path(path) {
        return Err(unknown());
    }
    let of = Of {
        kind: kind.into(),
        path: path.into(),
        folder: own.folder,
        holds_others: own.holds_others,
    };
    let (root, all) = (engine.config.root.clone(), kinds.clone());
    let found = tokio::task::spawn_blocking(move || crate::home::find(&root, &all))
        .await
        .map_err(|e| Refused::new(&format!("The files could not be looked through: {e}.")))?;
    let mut by_kind: HashMap<&str, Vec<String>> = HashMap::new();
    for file in &found {
        if (file.kind.as_str(), file.path.as_str()) != (kind, path) {
            by_kind.entry(&file.kind).or_default().push(file.path.clone());
        }
    }
    let looks = by_kind.into_iter().map(async |(kind, paths)| {
        if !offers.iter().any(|offer| offer.kind.kind == kind) {
            return (kind, Looked { unread: paths.len(), ..Looked::default() });
        }
        let parts = paths.chunks(ASKED).map(|paths| look_at(engine, kind, paths, &of));
        let mut out = Looked::default();
        for part in futures_util::future::join_all(parts).await {
            out.users.extend(part.users);
            out.unread += part.unread;
        }
        (kind, out)
    });
    let mut looked = futures_util::future::join_all(looks).await;
    looked.sort_by_key(|(kind, _)| kinds.iter().position(|one| one.kind == *kind));
    let mut names = HashMap::new();
    let named = looked.iter().flat_map(|(_, looked)| &looked.users).flat_map(|user| &user.uses);
    if named.into_iter().any(|one| one.view.is_some()) {
        let views = views(engine, kind, path).await;
        names.extend(views.into_iter().map(|one| (one.view, one.title)));
    }
    let mut out = Vec::new();
    let mut unread = Vec::new();
    for (id, mut looked) in looked {
        let Some(its) = kinds.iter().find(|one| one.kind == id) else { continue };
        if looked.unread > 0 {
            unread.push(json!({ "kind": id, "count": looked.unread }));
        }
        looked.users.sort_by(|a, b| a.path.cmp(&b.path));
        for user in looked.users {
            let mut places: Vec<Value> = Vec::new();
            for one in user.uses {
                let mut place = json!({ "how": one.how, "href": its.href(&user.path) });
                if let Some(Place { at, words }) = one.place {
                    place["href"] = json!(its.href_at(&user.path, &at));
                    place["where"] = json!(words);
                }
                // The range of a workbook says itself what it is. Another part only has an id.
                let name = one.view.and_then(|view| {
                    names.get(&view).cloned().or_else(|| (kind == "sheet").then_some(view))
                });
                if let Some(name) = name {
                    place["part"] = json!(name);
                }
                if !places.contains(&place) {
                    places.push(place);
                }
            }
            let title = if user.title.is_empty() { &user.path } else { &user.title };
            out.push(json!({ "kind": id, "path": user.path, "title": title, "places": places }));
        }
    }
    Ok(json!({ "used": out, "unread": unread }))
}

async fn look_at(engine: &Arc<Engine>, kind: &str, paths: &[String], of: &Of) -> Looked {
    let ask = Ask { paths: paths.to_vec(), of: of.clone() };
    let answer = if engine.module(kind).is_some() {
        Some(look(engine, kind, ask).await)
    } else if let Some(spoke) = engine.spokes.get(kind) {
        crate::hub::post(&spoke, &format!("/api/{kind}/home/uses"), &json!(ask)).await
    } else {
        None
    };
    let looked = answer.and_then(|answer| serde_json::from_value(answer).ok());
    looked.unwrap_or(Looked { unread: paths.len(), ..Looked::default() })
}

/// The parts of a file that can be shown in others, asked of its canvas.
async fn views(engine: &Arc<Engine>, kind: &str, path: &str) -> Vec<EmbedOption> {
    if let Some(module) = engine.module(kind) {
        return module.embed_views(engine, path).await.unwrap_or_default();
    }
    let Some(spoke) = engine.spokes.get(kind) else { return Vec::new() };
    let enc = crate::encode_query;
    let address = format!("/api/embed/views?kind={}&src={}", enc(kind), enc(path));
    let answer = crate::hub::get(&(spoke.port, spoke.token), &address).await;
    let views = answer.and_then(|mut answer| serde_json::from_value(answer["views"].take()).ok());
    views.unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// Placing

/// Draw a block that is about to be placed in the file at `path`, to know that it can be shown there. The
/// reference comes back as the host should keep it: that of a clip names its version.
pub(crate) async fn placeable(
    engine: &Arc<Engine>,
    kind: &str,
    path: &str,
    mut block: EmbedRef,
) -> Result<(EmbedRef, EmbedView), ToolError> {
    if !crate::docs::is_project_path(&block.src) {
        return Err(ToolError::new("It was not placed: there is no such file in this project."));
    }
    if block.kind == kind && Path::new(&block.src) == Path::new(path) {
        return Err(ToolError::new("It was not placed: a file cannot show itself."));
    }
    let view = engine.embed(&block, TRIED.0, TRIED.1).await;
    if let Some(problem) = &view.problem {
        let end = if problem.ends_with('.') { "" } else { "." };
        return Err(ToolError::new(format!("It was not placed. {problem}{end}")));
    }
    if let Some(video) = &view.video {
        block.view = Some(video.view.clone());
    }
    Ok((block, view))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(from: &str, href: &str) -> Option<String> {
        link_target(from, href).map(|one| one.path)
    }

    #[test]
    fn a_link_leads_to_a_file_of_the_project() {
        let to = |href| target("team/notes/plan.md", href);
        assert_eq!(to("../q1.deck").as_deref(), Some("team/q1.deck"));
        assert_eq!(to("./a%20b.md#costs").as_deref(), Some("team/notes/a b.md"));
        assert_eq!(to("/models/costs.sheet/").as_deref(), Some("models/costs.sheet"));
        assert_eq!(to("../../..//x.md"), None);
        for other in
            ["", "#costs", "https://a.example/q1.deck", "mailto:a@b.example", "//a/b", "../.."]
        {
            assert_eq!(to(other), None, "{other}");
        }
    }

    #[test]
    fn the_address_of_a_file_in_a_canvas_is_a_link_to_it() {
        let link =
            link_target("a.md", "http://127.0.0.1:4418/k/deck/?deck=deck%3Ateam/q%201.deck&at=s2");
        let link = link.unwrap();
        assert_eq!((link.kind.as_deref(), link.path.as_str()), (Some("deck"), "team/q 1.deck"));
        assert_eq!(link.view.as_deref(), Some("s2"));
        assert_eq!(target("a.md", "/k/sheet/?sheet=a.sheet#x").as_deref(), Some("a.sheet"));
        assert_eq!(target("a.md", "/k/home/"), None);
        // A folder of the project can have that name too.
        assert_eq!(target("notes/a.md", "../k/costs.md").as_deref(), Some("k/costs.md"));
        assert_eq!(target("a.md", "/docs/k/costs.md").as_deref(), Some("docs/k/costs.md"));
        assert_eq!(target("a.md", "/k/costs.md").as_deref(), Some("k/costs.md"));
        assert_eq!(target("a.md", "http://a.example/docs/k/deck/?deck=a.deck"), None);
    }

    #[test]
    fn a_folder_is_used_by_what_shows_something_in_it() {
        let of = |path: &str, holds_others| Of {
            kind: "board".into(),
            path: path.into(),
            folder: true,
            holds_others,
        };
        let uses = |path: &str| Use { path: path.into(), ..Use::default() };
        assert!(of("plan", false).is_used_by(&uses("plan/data/a.json")));
        assert!(!of("plan", true).is_used_by(&uses("plan/other/canvas.json")));
        assert!(of("plan", true).is_used_by(&uses("plan/board.jsonl")));
        assert!(of("plan", true).is_used_by(&uses("plan/assets/photo.png")));
        assert!(!of("plan", false).is_used_by(&uses("plans/a")));
        assert!(
            !of("plan", false).is_used_by(&Use { kind: Some("design".into()), ..uses("plan") })
        );
    }
}
