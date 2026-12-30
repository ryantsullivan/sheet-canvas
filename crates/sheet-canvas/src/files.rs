//! What the page of all files in a project asks about workbooks, and does with them there.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use canvas_engine::axum::body::Bytes;
use canvas_engine::files::{About, Brings, Brought, Can, Files, Waiting};
use canvas_engine::links::{Use, link_target};
use canvas_engine::serde_json::Value;
use canvas_engine::{Engine, Passage, ToolError};
use sheet_live::comments;
use sheet_model::CellRange;
use sheet_model::cells::Content;
use sheet_model::files::{Status, Thread};

use crate::converse::threads_on_disk;
use crate::{SheetModule, home, import, store};

/// Says what did not happen, and then why.
pub(crate) fn not(done: &str) -> impl Fn(ToolError) -> ToolError {
    move |why| ToolError::new(format!("The workbook was not {done}. {}", why.0))
}

/// What in a workbook waits for the person: Claude's suggestions, and threads in which it had the last word.
fn waiting(book: &Path) -> Waiting {
    let files = std::fs::read_dir(book.join("suggestions")).into_iter().flatten().flatten();
    let suggestions = files.filter(|file| file.path().extension().is_some_and(|e| e == "json"));
    let (threads, _) = threads_on_disk(book);
    let is_answered = |thread: &&Thread| {
        let last = comments::last(thread);
        thread.status == Status::Open && last.is_some_and(|last| last.author.is_claude())
    };
    Waiting {
        suggestions: suggestions.count() as u32,
        answers: threads.values().filter(is_answered).count() as u32,
    }
}

#[canvas_engine::async_trait]
impl Files for SheetModule {
    fn can(&self) -> Can {
        Can { show: true, ..Can::ALL }
    }

    fn about(&self, _engine: &Engine, path: &str) -> Option<About> {
        let book = self.root.join(path);
        if !book.is_dir() {
            return None;
        }
        let about = crate::describe(&self.root, &book);
        let text = |key: &str| about.get(key).and_then(Value::as_str);
        if let Some(problem) = text("problem") {
            let detail = text("detail").map(|detail| format!(" ({detail})")).unwrap_or_default();
            return Some(About {
                problem: Some(format!("Its file {problem}.")),
                ask: Some(format!(
                    "Please repair the workbook `{path}`. The canvas says: {problem}{detail}"
                )),
                ..About::default()
            });
        }
        let size = match home::sheets(&book) {
            0 => None,
            1 => Some("1 sheet".into()),
            n => Some(format!("{n} sheets")),
        };
        Some(About {
            title: text("name").unwrap_or_default().into(),
            size,
            cover: true,
            dark_cover: true,
            waiting: waiting(&book),
            ..About::default()
        })
    }

    fn passages(&self, _engine: &Engine, path: &str) -> Option<Vec<Passage>> {
        home::passages(&self.root, path, &self.kits)
    }

    /// The data files that its pivots and tables show.
    fn reads(&self, _engine: &Engine, path: &str) -> Vec<PathBuf> {
        home::linked(&self.root.join(path))
    }

    /// The links of its cells. A workbook shows no other files.
    fn uses(&self, _engine: &Engine, path: &str) -> Option<Vec<Use>> {
        let files = store::read(&self.root.join(path)).ok()?;
        let mut out = Vec::new();
        for (id, sheet) in &files.sheets {
            let name = if sheet.name.is_empty() { id } else { &sheet.name };
            for (at, line) in &sheet.cells {
                let words = match &line.content {
                    Content::Text(words) => words.links(),
                    _ => Vec::new(),
                };
                let words = words.into_iter().map(str::to_string);
                for link in sheet_model::link::of(line).into_iter().chain(words) {
                    let Some(to) = link_target(path, &link) else { continue };
                    let place = Some(home::place(name, CellRange::cell(*at)));
                    out.push(Use { place, ..to });
                }
            }
        }
        Some(out)
    }

    fn brings(&self) -> Option<Brings> {
        Some(Brings {
            one: "an Excel file".into(),
            endings: vec![".xlsx".into(), ".xlsm".into()],
            largest: import::LARGEST,
        })
    }

    async fn bring(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        bytes: Bytes,
    ) -> Result<Brought, ToolError> {
        self.import_file(engine, name, bytes.into()).await
    }

    async fn begin(&self, engine: &Arc<Engine>, title: &str) -> Result<String, ToolError> {
        self.begin_book(engine, title).await.map_err(not("made"))
    }

    async fn rename(&self, engine: &Arc<Engine>, path: &str, title: &str) -> Result<(), ToolError> {
        self.rename_book(engine, path, title).await
    }

    async fn copy(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        title: &str,
    ) -> Result<String, ToolError> {
        // One without a title of its own is known by its folder.
        let own = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".sheet");
        let title = if title == "copy" { &format!("{own} copy") } else { title };
        self.copy_book(engine, path, title).await.map_err(not("copied"))
    }

    fn moved(&self, _engine: &Arc<Engine>, path: &str) {
        // Another one can come to its place.
        self.sources.forget(path);
    }

    async fn cover(
        &self,
        _engine: &Arc<Engine>,
        path: &str,
        dark: bool,
    ) -> Result<Option<Vec<u8>>, ToolError> {
        Ok(self.drawn(path, dark).await?.map(|png| png.to_vec()))
    }
}
