//! The sheet module: the shared engine's view of workbook folders, and Claude's tools for them.

mod converse;
mod data;
mod download;
mod edits;
mod embed;
mod export;
mod files;
mod home;
pub mod hooks;
mod import;
pub mod kits;
mod listen;
mod many;
pub mod numbers;
mod offline;
mod presence;
mod processes;
mod publish;
mod review;
mod sources;
pub mod store;
mod tools;
mod view;
mod walk;
pub mod whatif;

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use canvas_engine::axum::body::Bytes;
use canvas_engine::axum::extract::{DefaultBodyLimit, Query};
use canvas_engine::axum::http::StatusCode;
use canvas_engine::axum::routing::{get, post};
use canvas_engine::axum::{Json, Router};
use canvas_engine::embed::{EmbedOption, EmbedRequest, EmbedView};
use canvas_engine::files::Files;
use canvas_engine::home::{everything, everything_schema, wants_everything};
use canvas_engine::kits::KitSearch;
use canvas_engine::serde_json::{Value, json};
use canvas_engine::{
    Engine, EngineConfig, Module, Persist, ToolError, ToolOutput, ToolSpec, ViewSpec,
};

use crate::sources::{Kept, Sources};
use crate::store::SheetStore;

pub const KIND: &str = "sheet";

/// The largest question that the page asks for an export, in bytes.
const LARGEST_ASK: usize = 64 << 20;

/// What the MCP client is told about these tools.
pub const INSTRUCTIONS: &str = "sheet-canvas keeps each spreadsheet as a folder of text files whose \
name ends in `.sheet`, live in a canvas that the person sees. Find workbooks with list_workbooks, make \
one with new_workbook, bring in an Excel file with import_xlsx, and open one with open_workbook before you change it. Read what you need with \
read_range. Build with write_range, fill, set_style and name_range, and send the `version` from your \
last reading or change with each. Use formulas for everything that can be calculated, never typed \
results. Say what each cell is for with a role, not with colours. Draw charts with add_chart, and show \
a sheet as a dashboard with add_dashboard, the layout first. Link a data file with link_data, have the \
person agree to its column types, and sum it up with add_pivot; never copy its rows into cells. Look at \
what you built before you say it is done. New sheets change at once; once a sheet has content, your \
change waits as a suggestion for the person to accept, so give it a `reason`. Say where a number comes \
from with explain and trace, show the person round on their screen with walk_through, look things up with find, and \
check a model with audit. Make an Excel file with export, never with a script, and bring back what \
somebody changed in it with import_edits. \
A deck or another canvas can show a part of a workbook live: embed it there with the kind `sheet`, the \
workbook's path as `src`, and a `view`: a range, a name or a table, `chart:<id>`, a dashboard by its \
sheet's name with its filters as they are set, or `tile:<sheet id>/<tile id>`. Prefer names, tables \
and charts, which still mean the same when rows are added. For a reader that cannot do that, write a \
range's values to a file with publish_range, and publish it again when they changed. For \"what if\", keep cases with set_scenario and put them side by side with \
 compare_scenarios, find what an input has to be with goal_seek, and see what matters most with \
 sensitivity, rather than typing trial values into cells. \
 The person comments on cells and asks you things there: get_feedback \
lists what waits for you, and you answer in the thread with reply. Never edit the files of an open workbook by hand.";

#[derive(Clone)]
pub struct SheetModule {
    root: PathBuf,
    kits: KitSearch,
    store: Arc<SheetStore>,
    sources: Arc<Sources>,
    /// The comments that Claude was told of, so waiting never hands one out twice and no answer goes
    /// out past one that Claude has not read.
    told: Arc<Mutex<HashSet<String>>>,
    posted: Arc<listen::Posted>,
    /// Which wait for requests is the last one, by the workbook it is for. One before it ends, since a
    /// call that was given up goes on here and would take a request that nobody hears.
    waits: Arc<Mutex<HashMap<String, u64>>>,
    pictures: Arc<home::Pictures>,
}

impl SheetModule {
    pub fn new(config: &EngineConfig) -> Self {
        Self {
            root: config.root.clone(),
            kits: KitSearch::from_env(config),
            store: Arc::new(SheetStore::new(config.root.clone())),
            sources: Arc::new(Sources::new(config.root.clone())),
            told: Arc::default(),
            posted: Arc::default(),
            waits: Arc::default(),
            pictures: Arc::default(),
        }
    }
}

#[canvas_engine::async_trait]
impl Module for SheetModule {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn owns(&self, path: &str) -> bool {
        Path::new(path).extension().is_some_and(|e| e == "sheet")
    }

    fn persist(&self) -> Arc<dyn Persist> {
        Arc::new(Kept {
            store: self.store.clone(),
            sources: self.sources.clone(),
            posted: self.posted.clone(),
        })
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let mut all = vec![
            ToolSpec::new(
                "list_workbooks",
                "Find the workbooks in this project: folders whose name ends in `.sheet`. Returns each one's path and name.",
                json!({ "type": "object", "properties": { "everything": everything_schema() } }),
            )
            .read_only(),
            ToolSpec::new(
                "list_kits",
                "List the brand kits a workbook can use: the neutral one, and any installed as plugins. Returns each kit's id, name and version, notes on what it leaves out, and kits that cannot be used with the reasons.",
                json!({ "type": "object", "properties": {} }),
            )
            .read_only(),
        ];
        all.extend(tools::specs());
        all.extend(numbers::specs());
        all.push(walk::spec());
        all.extend(converse::specs());
        all.extend(review::specs());
        all.extend(export::specs());
        all.extend(publish::specs());
        all.extend(import::specs());
        all.extend(edits::specs());
        all.extend(view::specs());
        all
    }

    fn files(&self) -> Option<&dyn Files> {
        Some(self)
    }

    fn views(&self) -> Vec<ViewSpec> {
        view::views()
    }

    async fn embed(
        &self,
        engine: &Arc<Engine>,
        request: &EmbedRequest,
    ) -> Result<EmbedView, ToolError> {
        self.sources.serve(engine);
        self.draw_embed(engine, request).await
    }

    async fn embed_views(
        &self,
        engine: &Arc<Engine>,
        src: &str,
    ) -> Result<Vec<EmbedOption>, ToolError> {
        self.sources.serve(engine);
        self.list_embeds(engine, src).await
    }

    fn routes(&self, engine: Arc<Engine>) -> Router {
        // A page can open a workbook before any tool is called.
        self.sources.serve(&engine);
        self.posted.serve(&engine, &self.root, &self.told);
        let (search, root) = (self.kits.clone(), self.root.clone());
        let (all, person) = (root.clone(), root.clone());
        let (exporter, painter, keeper) = (self.clone(), self.clone(), self.clone());
        let (importer, into) = (self.clone(), engine.clone());
        let files = engine.clone();
        let (asker, asked_in) = (self.clone(), engine.clone());
        Router::new()
            .route(
                "/kit",
                get(move |Query(asked): Query<HashMap<String, String>>| {
                    let search = search.clone();
                    // The kit a workbook is drawn with, by what its `workbook.json` says.
                    answer(move || {
                        let text = |key: &str| asked.get(key).map(String::as_str);
                        let kits = kits::Kits::find(&search);
                        let (kit, note) = kits.for_workbook(text("name"), text("version"));
                        Ok(json!({ "kit": kit.sheet, "note": note }))
                    })
                }),
            )
            .route(
                "/workbook",
                get(move |Query(asked): Query<HashMap<String, String>>| {
                    let root = root.clone();
                    // Whether a workbook is there, wherever it is, and what is wrong with it.
                    answer(move || {
                        let path = tools::book_path(asked.get("path").map_or("", String::as_str))?;
                        let book = root.join(&path);
                        Ok(match book.is_dir() {
                            true => {
                                let mut about = describe(&root, &book);
                                about["project"] = project_id(&root).into();
                                about
                            }
                            false => Value::Null,
                        })
                    })
                }),
            )
            .route(
                "/person",
                get(move || {
                    let root = person.clone();
                    answer(move || Ok(json!({ "name": person_in(&root) })))
                }),
            )
            .route(
                "/workbooks",
                get(move || {
                    let root = all.clone();
                    answer(move || home::list(&root))
                }),
            )
            .route(
                "/picture",
                get(move |Query(asked): Query<HashMap<String, String>>| {
                    let module = painter.clone();
                    async move {
                        let path = asked.get("path").map_or("", String::as_str);
                        module.picture(path, asked.contains_key("dark")).await
                    }
                }),
            )
            .route(
                "/files",
                post(move |Json(ask): Json<Value>| {
                    let (module, engine) = (keeper.clone(), files.clone());
                    async move { said(module.change_files(&engine, &ask).await) }
                }),
            )
            // The person asked Claude for the whole workbook, so its draft goes around what they type.
            .route(
                "/draft",
                post(move |Json(ask): Json<Value>| {
                    let (module, engine) = (asker.clone(), asked_in.clone());
                    async move { said(module.expect_draft(&engine, &ask).await) }
                }),
            )
            .route(
                "/import",
                post(move |Query(asked): Query<HashMap<String, String>>, body: Bytes| {
                    let (module, engine) = (importer.clone(), into.clone());
                    async move {
                        let name = asked.get("name").map_or("", String::as_str);
                        let made = module.import_file(&engine, name, body.into()).await;
                        said(made.map(|made| json!({ "path": made.path, "notes": made.notes })))
                    }
                })
                .layer(DefaultBodyLimit::max(import::LARGEST as usize)),
            )
            .route(
                "/export",
                post(move |Json(ask): Json<Value>| {
                    let (module, engine) = (exporter.clone(), engine.clone());
                    async move { module.download(&engine, &ask).await }
                })
                // A snapshot grows with all that was ever typed over.
                .layer(DefaultBodyLimit::max(LARGEST_ASK)),
            )
    }

    async fn call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        self.sources.serve(engine);
        self.posted.serve(engine, &self.root, &self.told);
        let spec = self.tools().into_iter().find(|tool| tool.name == name);
        // A version is sent along by habit, and a tool that only reads has no use for one.
        let mut held = args.clone();
        if let (Some(spec), Some(held)) = (&spec, held.as_object_mut())
            && spec.input_schema["properties"].get("version").is_none()
        {
            held.shift_remove("version");
        }
        if let Some(why) = spec.and_then(|spec| spec.problem(&held)) {
            return Err(ToolError::new(why));
        }
        match name {
            "list_workbooks" if wants_everything(&args) => Ok(everything(engine).await),
            "list_workbooks" => {
                let root = self.root.clone();
                Ok(ToolOutput::json(blocking(move || list_workbooks(&root)).await??))
            }
            "list_kits" => {
                let search = self.kits.clone();
                let found = blocking(move || kits::Kits::find(&search).describe()).await?;
                Ok(ToolOutput::json(found))
            }
            _ => {
                if let Some(answer) = self.view_call(engine, name, &args).await {
                    return answer;
                }
                match self.tool_call(engine, name, args).await {
                    Some(answer) => answer,
                    None => {
                        Err(ToolError::new(format!("sheet-canvas has no tool named `{name}`.")))
                    }
                }
            }
        }
    }
}

/// The name on the person's commits here, which their comments carry as well. Where Claude commits under
/// its own name, that is not the person's.
fn person_in(root: &Path) -> Option<String> {
    let asked = git(root)
        .args(["config", "--get", "user.name"])
        .stdout(std::process::Stdio::piped())
        .output()
        .ok()?;
    let name = String::from_utf8(asked.stdout).ok()?;
    let name = name.trim();
    let is_claude = ["claude", "claude code"].contains(&&*name.to_lowercase());
    (!name.is_empty() && !is_claude).then(|| name.chars().take(80).collect())
}

/// Answers the page with work on files, or with why it could not be done.
async fn answer(
    work: impl FnOnce() -> Result<Value, ToolError> + Send + 'static,
) -> (StatusCode, Json<Value>) {
    said(blocking(work).await.and_then(|done| done))
}

fn said(done: Result<Value, ToolError>) -> (StatusCode, Json<Value>) {
    match done {
        Ok(found) => (StatusCode::OK, Json(found)),
        Err(why) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "problem": why.0 }))),
    }
}

/// Run file work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ToolError::new(format!("The work stopped before it finished: {e}")))
}

/// Every workbook under `root`, sorted by path, and the folders that could not be searched. Hidden
/// folders, links, installed packages and caches that mark themselves as such are skipped.
fn list_workbooks(root: &Path) -> Result<Value, ToolError> {
    let (found, unread) = find_workbooks(root)?;
    let books: Vec<Value> = found.iter().map(|path| describe(root, &root.join(path))).collect();
    let mut out = json!({ "workbooks": books });
    if !unread.is_empty() {
        out["unreadableFolders"] = json!(unread);
    }
    Ok(out)
}

/// The paths of the workbooks, and of the folders that could not be searched.
fn find_workbooks(root: &Path) -> Result<(Vec<String>, Vec<String>), ToolError> {
    std::fs::read_dir(root).map_err(|e| {
        ToolError::new(format!("The project folder `{}` cannot be read: {e}.", root.display()))
    })?;
    let mut found = Vec::new();
    let mut unread = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if folder.join("CACHEDIR.TAG").is_file() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            unread.push(relative(root, &folder));
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // `file_type` does not follow links, so a link back up the tree cannot loop.
            let is_folder = entry.file_type().is_ok_and(|t| t.is_dir());
            if !is_folder || name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let path = entry.path();
            if name.ends_with(".sheet") {
                found.push(relative(root, &path));
            } else {
                folders.push(path);
            }
        }
    }
    found.sort();
    Ok((found, unread))
}

fn relative(root: &Path, path: &Path) -> String {
    slashed(path.strip_prefix(root).unwrap_or(path))
}

/// Git in `root`, asked without a word on the screen.
pub(crate) fn git(root: &Path) -> Command {
    let mut git = Command::new("git");
    // Without it a console window opens for a moment on Windows (CREATE_NO_WINDOW).
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut git, 0x0800_0000);
    git.arg("-C").arg(root);
    git.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    git
}

/// A path inside the project as every system writes it here, which is also how the tools take it.
pub(crate) fn slashed(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() }
}

/// Stands for a project where its page keeps things in the browser, as others can have the same address.
fn project_id(root: &Path) -> String {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// A workbook's path in the project and its name, or what is wrong with it.
fn describe(root: &Path, book: &Path) -> Value {
    let path = relative(root, book);
    let read = std::fs::read_to_string(book.join("workbook.json"))
        .map_err(|e| {
            let what = match e.kind() {
                ErrorKind::NotFound => "is missing",
                ErrorKind::PermissionDenied => "is not open to you",
                ErrorKind::InvalidData => "is not a text file",
                _ => "cannot be read",
            };
            (what.to_string(), e.to_string())
        })
        .and_then(|text| {
            // As strict as opening it is.
            sheet_model::json::read_json::<serde_json::Map<String, Value>>(&text)
                .map_err(|e| (damage(&text, e.line()), e.to_string()))
        });
    match read {
        Ok(file) => json!({ "path": path, "name": file.get("name") }),
        Err((problem, detail)) => json!({
            "path": path, "problem": format!("workbook.json {problem}"), "detail": detail,
        }),
    }
}

/// What happened to a file that does not read, for a person. The parser's own words are for Claude.
fn damage(text: &str, line: usize) -> String {
    let conflict = ["<<<<<<< ", ">>>>>>> "];
    if text.trim_start_matches('\u{feff}').trim().is_empty() {
        "is empty".into()
    } else if conflict.iter().all(|mark| text.lines().any(|line| line.starts_with(mark))) {
        "has two versions in it, which Git could not merge".into()
    } else if line > 1 {
        format!("is damaged near line {line}")
    } else {
        "is damaged".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbooks_are_found_wherever_a_person_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        for (book, text) in [
            ("plans/fleet.sheet", r#"{"version": 1, "name": "Fleet"}"#),
            ("vendor/budget.sheet", "{"),
            ("cache/copy.sheet", "{}"),
            ("node_modules/x/demo.sheet", "{}"),
            (".cache/old.sheet", "{}"),
        ] {
            let book = dir.path().join(book);
            std::fs::create_dir_all(&book).unwrap();
            std::fs::write(book.join("workbook.json"), text).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join("plans/loop")).unwrap();

        std::fs::write(dir.path().join("cache/CACHEDIR.TAG"), "").unwrap();

        for (text, problem) in [
            ("[]", "is damaged"),
            (r#"{"name": "A", "name": "B"}"#, "is damaged"),
            ("{\n  \"version\": 1,\n  name\n}", "is damaged near line 3"),
            (" \n", "is empty"),
            (
                "{\n<<<<<<< HEAD\n\"name\": \"A\"\n=======\n\"name\": \"B\"\n>>>>>>> other\n}",
                "has two versions in it, which Git could not merge",
            ),
        ] {
            let book = dir.path().join("plans/odd.sheet");
            std::fs::create_dir_all(&book).unwrap();
            std::fs::write(book.join("workbook.json"), text).unwrap();
            let said = describe(dir.path(), &book);
            assert_eq!(said["problem"], format!("workbook.json {problem}"), "{text}");
            std::fs::remove_file(book.join("workbook.json")).unwrap();
            assert_eq!(describe(dir.path(), &book)["problem"], "workbook.json is missing");
            std::fs::remove_dir_all(book).unwrap();
        }

        let out = list_workbooks(dir.path()).unwrap();
        let books = out["workbooks"].as_array().unwrap();
        assert_eq!(books.len(), 2, "{books:?}");
        assert_eq!(books[0], json!({ "path": "plans/fleet.sheet", "name": "Fleet" }));
        assert_eq!(books[1]["path"], "vendor/budget.sheet");
        assert_eq!(books[1]["problem"], "workbook.json is damaged");
        assert!(books[1]["detail"].as_str().unwrap().contains("EOF"));

        assert!(list_workbooks(&dir.path().join("gone")).is_err());
    }
}
