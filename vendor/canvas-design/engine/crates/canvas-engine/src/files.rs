//! What every canvas answers about its files, so that one page can show all of them: what is in a file,
//! a picture of it, a new one, another title, a copy, and a delete that can be taken back.
//!
//! A canvas gives [`Files`] from [`Module::files`](crate::Module::files). The engine then serves it at
//! the same addresses for every kind, under `/api/<kind>/home/`, which a hub passes on like the rest of
//! a kind's addresses. It keeps deleted files itself, in one folder for the whole project, so they come
//! back also when the canvas they belong to has stopped.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::docs::StillOpen;
use crate::embed::{EmbedRef, EmbedView};
use crate::found::{Asked, Finds, Passage};
use crate::links::Use;
use crate::{Engine, Module, ToolError, doc_key};

/// So that no two new files take one name.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The most letters of a name that comes from a title.
const NAME: usize = 60;

/// The most letters of a title.
const TITLE: usize = 200;

/// How many pictures one canvas draws at once, so that a page full of them leaves room for other work.
const DRAWN_AT_ONCE: usize = 2;

/// A kind of file: what people call it, and how it is told from other files by name alone, also while
/// its canvas is not running.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Kind {
    /// The kind that keys and addresses have, such as `deck`.
    pub kind: String,
    /// The words for one and for several: `deck` and `decks`.
    pub one: String,
    pub many: String,
    /// The plugin that opens it, such as `deck-canvas`.
    pub canvas: String,
    /// What the name of its file or folder ends in, such as `.deck`, in lower case. Upper case counts as
    /// the same.
    pub endings: Vec<String>,
    /// The file that is in its folder, such as `canvas.json`. Without one, a file of this kind is a single
    /// file and not a folder, unless `folder` says otherwise.
    pub holds: Option<String>,
    pub folder: bool,
    /// Whether its folder can have files of other kinds in folders of their own, as that of a board can.
    pub holds_others: bool,
    /// What comes before its path in the query of its canvas's page, such as `deck=deck:`.
    pub link: String,
}

impl Kind {
    /// What the name of the file at `path` ends in, as it is written there.
    pub fn ending<'a>(&self, path: &'a str) -> Option<&'a str> {
        self.endings.iter().find_map(|ending| {
            let end = path.get(path.len().checked_sub(ending.len())?..)?;
            end.eq_ignore_ascii_case(ending).then_some(end)
        })
    }

    /// The address of the file at `path` on the page of its canvas.
    pub fn href(&self, path: &str) -> String {
        format!("/k/{}/?{}{}", self.kind, self.link, crate::encode_query(path))
    }

    /// The address that opens the file at `path` at a place in it. An older page of a canvas leaves out
    /// what it does not know and opens the file at its start.
    pub fn href_at(&self, path: &str, at: &str) -> String {
        match at {
            "" => self.href(path),
            at => format!("{}&at={}", self.href(path), crate::encode_query(at)),
        }
    }
}

/// A place in a file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// What names it to the canvas, in the words of [`EmbedRef::view`](crate::embed::EmbedRef) for its
    /// kind: the id of a slide, an artboard, an item of a board or a scene, `Revenue!A1:D12`, or the slug
    /// of a heading. Empty for the start of the file.
    pub at: String,
    /// What people call it: `slide 4`, or the heading itself.
    pub words: String,
}

/// The kinds of the canvas plugins.
pub fn known_kinds() -> Vec<Kind> {
    let kind = |kind: &str, one: &str, canvas: &str, link: &str| Kind {
        kind: kind.into(),
        one: one.into(),
        many: format!("{one}s"),
        canvas: canvas.into(),
        link: link.into(),
        folder: true,
        ..Kind::default()
    };
    let ending = |of: Kind, endings: &[&str]| Kind {
        endings: endings.iter().map(|end| end.to_string()).collect(),
        ..of
    };
    let doc = ending(kind("doc", "document", "doc-canvas", "doc=doc:"), &[".md", ".markdown"]);
    let holds = |of: Kind, file: &str| Kind { holds: Some(file.into()), ..of };
    let board = holds(kind("board", "board", "design-canvas", "doc=board:"), "board.jsonl");
    vec![
        Kind { folder: false, ..doc },
        holds(ending(kind("deck", "deck", "deck-canvas", "deck=deck:"), &[".deck"]), "deck.json"),
        ending(kind("sheet", "workbook", "sheet-canvas", "sheet="), &[".sheet"]),
        holds(kind("design", "design", "design-canvas", "doc=design:"), "canvas.json"),
        Kind { holds_others: true, ..board },
        holds(kind("motion", "clip", "motion-canvas", "doc=motion:"), "clip.json"),
    ]
}

/// What can be done with the files of a kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Can {
    pub begin: bool,
    pub rename: bool,
    pub copy: bool,
    pub delete: bool,
    /// Parts of its files can be shown in files of other kinds ([`Module::embed`]).
    pub show: bool,
    /// Its files can hold such parts of others ([`Files::place`]).
    pub hold: bool,
}

impl Can {
    /// Everything that is done to a file alone. What it can `show` and `hold` is said beside it.
    pub const ALL: Self =
        Self { begin: true, rename: true, copy: true, delete: true, show: false, hold: false };
}

/// Files of another program that a canvas makes its own files of, such as Excel's for workbooks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brings {
    /// What people call one, with its article: `an Excel file`.
    pub one: String,
    /// What their names end in, in lower case, such as `.xlsx`.
    pub endings: Vec<String>,
    /// The most bytes of one, up to [`MOST_BROUGHT`].
    pub largest: u64,
}

/// The most bytes that the engine takes of a file that is brought in.
pub const MOST_BROUGHT: usize = 200 << 20;

/// A file that was made of one of another program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Brought {
    /// Where the new file is.
    pub path: String,
    /// What did not come along, in plain sentences. The file's own page shows them once
    /// (`brought` in `@canvas/design`).
    pub notes: Vec<String>,
}

/// What in a file waits for the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    /// Suggestions of Claude's that were neither accepted nor rejected.
    #[serde(skip_serializing_if = "is_zero")]
    pub suggestions: u32,
    /// Open comment threads in which Claude had the last word.
    #[serde(skip_serializing_if = "is_zero")]
    pub answers: u32,
}

impl Waiting {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// Whether `c` ends a line, or changes the order the text around it is read in. What other
/// people wrote is told to Claude without such ones, so that it cannot pass for words of the tool's own.
pub fn breaks(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}')
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// What a canvas says of one of its files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct About {
    pub title: String,
    /// Its size in the kind's own words, such as `7 slides`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// More that people may look for it by, such as the names of its artboards. A few thousand letters at
    /// most, since the list of all files carries them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Whether it has a picture, and whether that is another one in the dark theme.
    pub cover: bool,
    pub dark_cover: bool,
    /// What in it waits for the person.
    #[serde(skip_serializing_if = "Waiting::is_none")]
    pub waiting: Waiting,
    /// Why it cannot be opened, in plain sentences for the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What to say to Claude, who can mend it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
}

/// What a canvas can say about its files and do with them. Paths are relative to the project, written
/// with `/`, and were checked: they stay inside it and the module owns them. An error is shown to the
/// person as it is, so write it as plain sentences that say what did not happen.
#[async_trait::async_trait]
pub trait Files: Send + Sync {
    /// What people call the kind and how to know its files, for a kind that is not one of
    /// [`known_kinds`].
    fn kind(&self) -> Option<Kind> {
        None
    }

    /// What of the actions below this canvas has.
    fn can(&self) -> Can;

    /// What is in the file at `path`, read from disk, or `None` when it is not one of this canvas's after
    /// all. This may block. The engine asks again only when something in the file has changed.
    fn about(&self, engine: &Engine, path: &str) -> Option<About>;

    /// What is written in the file at `path`, read from disk, to be found by its words, or `None` when this
    /// canvas does not say. Leave out what people do not read there, such as notes about the file. This may
    /// block. The engine keeps the answer until something in the file changes.
    fn passages(&self, _engine: &Engine, _path: &str) -> Option<Vec<Passage>> {
        None
    }

    /// Other files that the passages of the one at `path` were read from, such as the data file that a sheet
    /// shows, from the project's folder or whole. The passages are read again when one of them changes too. A folder
    /// is not looked into.
    fn reads(&self, _engine: &Engine, _path: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Make a new file from its title and say where it is. It never takes the place of another.
    async fn begin(&self, _engine: &Arc<Engine>, _title: &str) -> Result<String, ToolError> {
        Err(ToolError::new("Nothing was made: this canvas cannot begin a file here yet."))
    }

    /// The files of another program that [`bring`](Files::bring) takes, if any.
    fn brings(&self) -> Option<Brings> {
        None
    }

    /// Make a new file of one of another program, from its `name` and what is in it. It never takes the
    /// place of another, and the one it is made of is only read.
    async fn bring(
        &self,
        _engine: &Arc<Engine>,
        _name: &str,
        _bytes: Bytes,
    ) -> Result<Brought, ToolError> {
        Err(ToolError::new("It was not opened: this canvas opens no other files here yet."))
    }

    /// Give a file another title. Its name on disk stays, since links and other files lead to it.
    async fn rename(
        &self,
        _engine: &Arc<Engine>,
        _path: &str,
        _title: &str,
    ) -> Result<(), ToolError> {
        Err(ToolError::new("It was not renamed: this canvas cannot do that here yet."))
    }

    /// Make a copy with this title beside a file, and say where it is.
    async fn copy(
        &self,
        _engine: &Arc<Engine>,
        _path: &str,
        _title: &str,
    ) -> Result<String, ToolError> {
        Err(ToolError::new("It was not copied: this canvas cannot do that here yet."))
    }

    /// The files and folders that go when the file is deleted, when these are not the ones that
    /// [`Persist::watch_paths`](crate::Persist::watch_paths) names. Whatever else is in its folder stays.
    fn parts(&self, _engine: &Engine, _path: &str) -> Option<Vec<PathBuf>> {
        None
    }

    /// The file at `path` was deleted or brought back just now.
    fn moved(&self, _engine: &Arc<Engine>, _path: &str) {}

    /// The other files of the project that the file at `path` shows or links to, and where in it, read from
    /// disk. `None` when it cannot be read or this canvas cannot say, which people are then told. This may
    /// block. [`link_target`](crate::links::link_target) reads a link.
    fn uses(&self, _engine: &Engine, _path: &str) -> Option<Vec<Use>> {
        None
    }

    /// Put a live block of another file at the end of the file at `path`, as a change of the person's,
    /// and say where it is as a [`Place::at`]. `drawn` is what the block looks like, for
    /// its shape and title.
    async fn place(
        &self,
        _engine: &Arc<Engine>,
        _path: &str,
        _block: &EmbedRef,
        _drawn: &EmbedView,
    ) -> Result<String, ToolError> {
        Err(ToolError::new("It was not placed: this canvas cannot hold other files yet."))
    }

    /// A small PNG of what is in a file, about 700 pixels wide, or `None` when there is nothing in it to
    /// draw. After an error the page asks again.
    async fn cover(
        &self,
        _engine: &Arc<Engine>,
        _path: &str,
        _dark: bool,
    ) -> Result<Option<Vec<u8>>, ToolError> {
        Ok(None)
    }
}

/// A kind whose canvas answers for its files, as an engine tells its hub.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Offer {
    pub kind: Kind,
    pub can: Can,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brings: Option<Brings>,
}

/// The kinds of this engine whose canvas answers for its files.
pub fn offers(engine: &Engine) -> Vec<Offer> {
    let known = known_kinds();
    let offer = |module: &Arc<dyn Module>| {
        let files = module.files()?;
        let kind =
            files.kind().or_else(|| known.iter().find(|k| k.kind == module.kind()).cloned())?;
        Some(Offer {
            kind: Kind { kind: module.kind().into(), ..kind },
            can: files.can(),
            brings: files.brings(),
        })
    };
    engine.modules.iter().filter_map(offer).collect()
}

// ---------------------------------------------------------------------------------------------
// Deleted files

/// A deleted file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    #[serde(default)]
    pub id: String,
    pub kind: String,
    pub path: String,
    pub title: String,
    /// When, in milliseconds since 1970.
    pub at: u64,
    /// What the name of its file or folder ends in, which stays when it comes back under another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<String>,
    /// Whether the last commit does not have it, so that nothing else does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
}

/// Where the deleted files of every kind wait to be brought back.
pub fn deleted_in(root: &Path) -> PathBuf {
    crate::hub::hub_dir(root).join("deleted")
}

/// The deleted files, the last one first.
pub fn deleted(root: &Path) -> Vec<Deleted> {
    let entries = std::fs::read_dir(deleted_in(root)).into_iter().flatten().flatten();
    let mut all: Vec<Deleted> = entries
        .filter_map(|entry| {
            let about = std::fs::read(entry.path().join(crate::docs::ABOUT)).ok()?;
            let about: Deleted = serde_json::from_slice(&about).ok()?;
            Some(Deleted { id: entry.file_name().into_string().ok()?, ..about })
        })
        .collect();
    all.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.path.cmp(&b.path)));
    all
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// Whether git keeps the project and its last commit has nothing at `path`.
fn uncommitted(root: &Path, path: &str) -> bool {
    let mut git = crate::committed::git(root);
    git.args(["ls-tree", "HEAD"]).arg(path);
    git.output().is_ok_and(|out| match out.status.success() {
        true => out.stdout.is_empty(),
        // Not a repository, or one without a commit.
        false => root.join(".git").exists(),
    })
}

/// Bring a deleted file back to where it was, or beside that when something else is there by now.
pub async fn restore(engine: &Arc<Engine>, id: &str) -> Result<Deleted, ToolError> {
    let failed = |why: &str| ToolError::new(format!("It did not come back: {why}."));
    let root = engine.config.root.clone();
    let folder = deleted_in(&root);
    let was = tokio::task::spawn_blocking(move || deleted(&root))
        .await
        .map_err(|e| failed(&e.to_string()))?
        .into_iter()
        .find(|one| one.id == id)
        .ok_or_else(|| failed("it is not among the deleted files any more"))?;
    let path = engine
        .docs
        .put_back_beside(id, &folder, &was.path, was.ending.as_deref().unwrap_or_default())
        .await
        .map_err(|e| failed(&format!("{e:#}")))?;
    if path != was.path {
        // Nobody opened it under this name, and it is shown all the same.
        engine.home.made(&engine.config.root, &doc_key(&was.kind, &path));
    }
    Ok(Deleted { path, ..was })
}

// ---------------------------------------------------------------------------------------------
// Routes

#[derive(Clone)]
struct Served {
    engine: Arc<Engine>,
    kind: &'static str,
    drawing: Arc<Semaphore>,
}

impl Served {
    fn files(&self) -> Result<&dyn Files, Refused> {
        self.engine
            .module(self.kind)
            .and_then(|module| module.files())
            .ok_or_else(|| Refused(StatusCode::NOT_FOUND, "This canvas lists no files.".into()))
    }

    fn path(&self, path: &str) -> Result<String, Refused> {
        let refused = |why: &str| Refused(StatusCode::NOT_FOUND, why.into());
        why_not(&self.engine, self.kind, path).map_or(Ok(path.to_string()), |why| Err(refused(why)))
    }

    /// What is in a file, once what was typed a moment ago is saved. `failed` says what does not happen
    /// when that cannot be.
    async fn about(&self, path: &str, failed: &str) -> Result<About, Refused> {
        let because = |why: String| Refused(StatusCode::CONFLICT, format!("{failed}: {why}."));
        let key = doc_key(self.kind, path);
        self.engine.docs.flush(&key).await.map_err(|e| because(format!("{e:#}")))?;
        let (served, path) = (self.clone(), path.to_string());
        let about = tokio::task::spawn_blocking(move || {
            Ok::<_, Refused>(served.files()?.about(&served.engine, &path))
        });
        let about = about.await.map_err(|e| because(e.to_string()))??;
        about.ok_or_else(|| Refused(StatusCode::NOT_FOUND, NOT_OURS.into()))
    }

    fn offer(&self) -> Option<Offer> {
        offers(&self.engine).into_iter().find(|offer| offer.kind.kind == self.kind)
    }
}

/// Why a path is not one of the files of this kind in the project, if it is not.
pub(crate) fn why_not(engine: &Engine, kind: &str, path: &str) -> Option<&'static str> {
    let owned = crate::docs::split_key(&doc_key(kind, path)).is_ok()
        && Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
        && engine.modules.iter().any(|module| module.kind() == kind && module.owns(path));
    if !owned {
        return Some(NOT_OURS);
    }
    let root = &engine.config.root;
    let file = root.join(path);
    if file.symlink_metadata().is_err() {
        return Some("It is not there any more.");
    }
    // What a link leads to is not the project's to move.
    let inside = root.canonicalize().and_then(|root| Ok(file.canonicalize()?.starts_with(root)));
    (!inside.unwrap_or(false)).then_some("It is a link that leads outside the project.")
}

const NOT_OURS: &str = "No canvas here opens that file.";

/// What did not happen and why, in plain sentences.
pub(crate) struct Refused(StatusCode, String);

impl Refused {
    pub(crate) fn new(why: &str) -> Self {
        Self(StatusCode::CONFLICT, why.into())
    }

    /// Something that it needs was there and is not any more.
    pub(crate) fn gone(why: String) -> Self {
        Self(StatusCode::GONE, why)
    }
}

impl From<ToolError> for Refused {
    fn from(e: ToolError) -> Self {
        Self(StatusCode::CONFLICT, e.0)
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.0, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], self.1).into_response()
    }
}

type Answer = Result<Json<Value>, Refused>;

/// The addresses of the files of a kind, which the engine puts under `/api/<kind>/home`.
pub(crate) fn routes(engine: Arc<Engine>, kind: &'static str) -> Router {
    Router::new()
        .route("/begin", post(begin))
        .route("/bring", post(bring).layer(DefaultBodyLimit::max(MOST_BROUGHT)))
        .route("/rename", post(rename))
        .route("/copy", post(copy))
        .route("/delete", post(delete))
        .route("/cover", get(cover))
        .route("/moved", post(moved))
        .route("/about", post(about_some))
        .route("/uses", post(uses))
        .route("/place", post(place))
        .route("/find", post(find))
        // The hub names every file of the kind.
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(Served { engine, kind, drawing: Arc::new(Semaphore::new(DRAWN_AT_ONCE)) })
}

/// The addresses that are the same for every kind, under `/api/home`.
pub(crate) fn shared_routes(engine: Arc<Engine>) -> Router {
    Router::new().route("/restore", post(restore_one)).with_state(engine)
}

/// A free place in `folder` for a new file of `kind`, named after its title: `notes/q3-review.md` for "Q3
/// review" in `notes`, with the `ending` `.md`, and `q3-review-2.md` when that is taken. `plain` is the
/// name when a title has no letters. Nothing that belongs to the file is there yet either, and no page
/// has another one open there. `begin` and `copy` are asked for one at a time, so it is still free when
/// the canvas writes there.
pub fn place_for(
    engine: &Engine,
    kind: &str,
    folder: &str,
    title: &str,
    plain: &str,
    ending: &str,
) -> String {
    let lower = title.chars().flat_map(char::to_lowercase);
    let words: String =
        lower.map(|c| if c.is_alphanumeric() { c } else { ' ' }).take(NAME).collect();
    let name = words.split_whitespace().collect::<Vec<_>>().join("-");
    let name = match name.as_str() {
        "" => plain.to_string(),
        kept if crate::os::name_problem(kept).is_some()
            || (ending.is_empty() && crate::home::is_skipped(kept)) =>
        {
            format!("{plain}-{kept}")
        }
        _ => name,
    };
    let root = &engine.config.root;
    let there = |part: &Path| root.join(part).symlink_metadata().is_ok();
    let module = engine.modules.iter().find(|m| m.kind() == kind);
    let taken = |path: &str| {
        let parts = module.and_then(|m| match m.files().and_then(|f| f.parts(engine, path)) {
            None => Some(m.persist().watch_paths(path)),
            parts => parts,
        });
        there(Path::new(path))
            || parts.into_iter().flatten().any(|part| there(&part))
            || engine.docs.get(&doc_key(kind, path)).is_some()
    };
    let within = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    let numbered = (2..).map(|n| format!("{within}{name}-{n}{ending}"));
    std::iter::once(format!("{within}{name}{ending}"))
        .chain(numbered)
        .find(|path| !taken(path))
        .expect("some number is free")
}

/// A title as it is kept: on one line, and not without end.
fn plain_title(title: &str) -> Result<String, Refused> {
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = title.chars().take(TITLE).collect();
    match title.trim_end() {
        "" => Err(Refused(StatusCode::CONFLICT, "Give it a title first.".into())),
        title => Ok(title.to_string()),
    }
}

#[derive(Deserialize)]
struct Titled {
    title: String,
}

async fn begin(State(served): State<Served>, Json(body): Json<Titled>) -> Answer {
    let title = plain_title(&body.title)?;
    let _turn = ONE_AT_A_TIME.lock().await;
    let path = served.files()?.begin(&served.engine, &title).await?;
    Ok(Json(json!({ "path": path, "href": served.offer().map(|offer| offer.kind.href(&path)) })))
}

#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    name: String,
}

async fn bring(
    State(served): State<Served>,
    Query(asked): Query<Named>,
    body: Result<Bytes, BytesRejection>,
) -> Answer {
    let files = served.files()?;
    let Some(brings) = files.brings() else {
        return Err(Refused::new("It was not opened: this canvas opens no other files here yet."));
    };
    // Only the name of it, whatever a page sends.
    let name = asked.name.rsplit(['/', '\\']).next().unwrap_or_default();
    let lower = name.to_lowercase();
    if !brings.endings.iter().any(|ending| lower.ends_with(ending.as_str())) {
        let endings = brings.endings.join(" or ");
        let why = format!("It was not opened: it is not {} ({endings}).", brings.one);
        return Err(Refused::new(&why));
    }
    let bytes =
        body.ok().filter(|bytes| bytes.len() as u64 <= brings.largest).ok_or_else(|| {
            let most = brings.largest >> 20;
            Refused::new(&format!("It was not opened: it is larger than {most} MB."))
        })?;
    let _turn = ONE_AT_A_TIME.lock().await;
    let Brought { path, notes } = files.bring(&served.engine, name, bytes).await?;
    let href = served.offer().map(|offer| offer.kind.href(&path));
    Ok(Json(json!({ "path": path, "href": href, "notes": notes })))
}

#[derive(Deserialize)]
struct Renamed {
    path: String,
    title: String,
}

async fn rename(State(served): State<Served>, Json(body): Json<Renamed>) -> Answer {
    let (path, title) = (served.path(&body.path)?, plain_title(&body.title)?);
    served.files()?.rename(&served.engine, &path, &title).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct At {
    path: String,
}

async fn copy(State(served): State<Served>, Json(body): Json<At>) -> Answer {
    let path = served.path(&body.path)?;
    let about = served.about(&path, "It was not copied").await?;
    if let Some(problem) = about.problem {
        return Err(Refused(StatusCode::CONFLICT, format!("It was not copied. {problem}")));
    }
    let title: String = about.title.chars().take(TITLE - " copy".len()).collect();
    let title = plain_title(&format!("{title} copy"))?;
    let _turn = ONE_AT_A_TIME.lock().await;
    let path = served.files()?.copy(&served.engine, &path, &title).await?;
    // The person made it, so it is shown like one that they opened.
    served.engine.home.made(&served.engine.config.root, &doc_key(served.kind, &path));
    Ok(Json(json!({ "path": path })))
}

async fn delete(State(served): State<Served>, Json(body): Json<At>) -> Answer {
    let path = served.path(&body.path)?;
    let files = served.files()?;
    if !files.can().delete {
        let why = "It was not deleted: this canvas cannot do that here yet.";
        return Err(Refused(StatusCode::CONFLICT, why.into()));
    }
    let title = served.about(&path, "It was not deleted").await?.title;
    let engine = &served.engine;
    // Something else in its folder can be in the last commit.
    let holds = served.offer().and_then(|offer| offer.kind.holds);
    let at = holds.map_or(path.clone(), |file| format!("{path}/{file}"));
    let root = engine.config.root.clone();
    let uncommitted = tokio::task::spawn_blocking(move || uncommitted(&root, &at));
    let about = Deleted {
        uncommitted: uncommitted.await.unwrap_or(false),
        id: String::new(),
        kind: served.kind.into(),
        title: if title.is_empty() { path.clone() } else { title },
        path: path.clone(),
        at: now(),
        ending: served.offer().and_then(|o| o.kind.ending(&path).map(String::from)),
    };
    let parts = files.parts(engine, &path);
    let key = doc_key(served.kind, &path);
    let to = deleted_in(&engine.config.root);
    // Without the folder nothing can go there, and the move says so.
    let hub = crate::hub::hub_dir(&engine.config.root);
    let _ = std::fs::create_dir_all(&hub).and_then(|()| crate::lock::ensure_gitignore(&hub));
    let taken = engine.docs.take_away_as(&key, &to, parts, serde_json::to_vec(&about).ok()).await;
    let id = taken.map_err(|e| {
        let why = if e.is::<StillOpen>() {
            "It was not deleted: it is open in another tab. Close it there first.".to_string()
        } else {
            format!("It was not deleted: {e:#}.")
        };
        Refused(StatusCode::CONFLICT, why)
    })?;
    files.moved(engine, &path);
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
struct Paths {
    paths: Vec<String>,
}

/// The hub asks what is in these files, and gets as many as can be read in a moment.
async fn about_some(State(served): State<Served>, Json(body): Json<Paths>) -> Answer {
    let about = crate::home::about_all(&served.engine, served.kind, body.paths).await;
    Ok(Json(json!({ "about": about })))
}

#[derive(Deserialize)]
struct Sought {
    q: String,
    files: Vec<Asked>,
}

/// The hub looks for words in these files.
async fn find(State(served): State<Served>, Json(body): Json<Sought>) -> Json<Finds> {
    Json(crate::found::find(&served.engine, served.kind, &body.q, body.files).await)
}

/// The hub asks which of these files use another one.
async fn uses(State(served): State<Served>, Json(ask): Json<crate::links::Ask>) -> Json<Value> {
    Json(crate::links::look(&served.engine, served.kind, ask).await)
}

#[derive(Deserialize)]
struct Placed {
    path: String,
    block: EmbedRef,
}

async fn place(State(served): State<Served>, Json(body): Json<Placed>) -> Answer {
    let path = served.path(&body.path)?;
    let files = served.files()?;
    if !files.can().hold {
        return Err(Refused::new("It was not placed: this canvas cannot hold other files yet."));
    }
    let engine = &served.engine;
    let problem = served.about(&path, "It was not placed").await?.problem;
    if let Some(problem) = problem {
        return Err(Refused::new(&format!("It was not placed. {problem}")));
    }
    let (block, drawn) = crate::links::placeable(engine, served.kind, &path, body.block).await?;
    let at = files.place(engine, &path, &block, &drawn).await?;
    // It is in the file, whatever comes of this. A refusal would have the person place it a second time, and
    // the file's own page says when it cannot be saved.
    if let Err(e) = engine.docs.flush(&doc_key(served.kind, &path)).await {
        crate::log!("a block was placed in {path}, which is not saved yet: {e:#}");
    }
    Ok(Json(json!({ "href": served.offer().map(|offer| offer.kind.href_at(&path, &at)) })))
}

/// The hub brought a file of this canvas back.
async fn moved(State(served): State<Served>, Json(body): Json<At>) -> Answer {
    let path = served.path(&body.path)?;
    served.files()?.moved(&served.engine, &path);
    Ok(Json(json!({})))
}

async fn cover(
    State(served): State<Served>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, Refused> {
    let path = served.path(q.get("path").map_or("", String::as_str))?;
    let dark = q.get("dark").is_some_and(|dark| dark == "1");
    let busy = |why: String| Refused(StatusCode::SERVICE_UNAVAILABLE, why);
    let _turn = served.drawing.acquire().await.map_err(|e| busy(e.to_string()))?;
    let drawn = served.files()?.cover(&served.engine, &path, dark).await;
    let Some(png) = drawn.map_err(|e| busy(e.0))? else {
        // Nothing went wrong, so the browser has no error to write down.
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        // A file that changed has another address, and what it shows of other files can change too.
        (header::CACHE_CONTROL, "private, max-age=600"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, png).into_response())
}

#[derive(Deserialize)]
struct Restored {
    id: String,
}

async fn restore_one(State(engine): State<Arc<Engine>>, Json(body): Json<Restored>) -> Answer {
    let back = restore(&engine, &body.id).await?;
    if let Some(files) = engine.module(&back.kind).and_then(|module| module.files()) {
        files.moved(&engine, &back.path);
    } else if let Some(spoke) = engine.spokes.get(&back.kind) {
        // One that does not hear it still finds the file when it looks.
        let path = format!("/api/{}/home/moved", back.kind);
        let _ = crate::hub::post(&spoke, &path, &json!({ "path": back.path })).await;
    }
    Ok(Json(json!({ "kind": back.kind, "path": back.path })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_an_address_on_the_page_of_its_canvas() {
        let known = known_kinds();
        let href = |kind: &str, path| known.iter().find(|k| k.kind == kind).unwrap().href(path);
        assert_eq!(href("deck", "team/q 1.deck"), "/k/deck/?deck=deck:team/q%201.deck");
        assert_eq!(href("sheet", "a&b.sheet"), "/k/sheet/?sheet=a%26b.sheet");
        assert_eq!(href("board", "boards/plan"), "/k/board/?doc=board:boards/plan");
        let sheet = known.iter().find(|k| k.kind == "sheet").unwrap();
        assert_eq!(
            sheet.href_at("a.sheet", "Q&A!B4:D4"),
            "/k/sheet/?sheet=a.sheet&at=Q%26A%21B4%3AD4"
        );
        assert_eq!(sheet.href_at("a.sheet", ""), sheet.href("a.sheet"));
    }

    #[test]
    fn a_name_can_end_in_any_of_the_endings_of_its_kind() {
        let doc = &known_kinds()[0];
        assert_eq!(doc.ending("notes/Plan.MD"), Some(".MD"));
        assert_eq!(doc.ending("plan.markdown"), Some(".markdown"));
        assert_eq!(doc.ending("é"), None);
    }

    #[test]
    fn what_a_newer_engine_adds_to_a_kind_is_left_out() {
        let offer = json!({"kind": {"kind":"song","one":"song","tune":1}, "can": {"sing":true}});
        let offer: Offer = serde_json::from_value(offer).unwrap();
        assert_eq!((offer.kind.one.as_str(), offer.can), ("song", Can::default()));
    }

    #[test]
    fn a_title_is_one_line() {
        assert_eq!(plain_title("  Q3 \n review ").ok().unwrap(), "Q3 review");
        assert_eq!(plain_title(&"é".repeat(300)).ok().unwrap().chars().count(), TITLE);
        assert!(plain_title(" \n").is_err());
    }
}
