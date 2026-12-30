//! The page of all workbooks: what it lists, their pictures, and what a person does to a whole workbook
//! there.

use std::collections::{BTreeMap, HashMap};
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use canvas_engine::axum::http::{StatusCode, header};
use canvas_engine::axum::response::{IntoResponse, Response};
use canvas_engine::docs::StillOpen;
use canvas_engine::files::{Brought, Place, place_for};
use canvas_engine::render::svg_to_png;
use canvas_engine::serde_json::{Value, json};
use canvas_engine::tools::arg_str;
use canvas_engine::yrs::{Doc, Transact};
use canvas_engine::{Engine, Passage, Persist, ToolError, doc_key};
use sheet_kit::{SheetKit, Theme};
use sheet_live::draw::{self, Options};
use sheet_live::page::ORIGIN_PERSON;
use sheet_live::route::UNTITLED;
use sheet_live::{Draft, Session, Target, board, scene};
use sheet_model::reference::quoted;
use sheet_model::style::Color;
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use canvas_engine::kits::KitSearch;

use crate::files::not;
use crate::kits::Kits;
use crate::store::{self, SheetStore};
use crate::tools::{book_kit, book_path, fonts, timezone, width};
use crate::{KIND, SheetModule, blocking, find_workbooks, sources};

/// The picture of a workbook, twice as large as a card shows it.
const CARD: (f64, f64) = (640.0, 360.0);
/// How wide a dashboard is drawn before it is made to fit.
const BOARD: f64 = 1280.0;
/// A workbook with more bytes than this has no picture, as it would have to be calculated for it.
const LARGEST: u64 = 4 << 20;
/// How many pictures are kept.
const KEPT: usize = 200;

/// A PNG, or none where a workbook cannot be drawn.
type Picture = Option<Arc<Vec<u8>>>;

/// The pictures by path and whether the page is dark, each with the time of the change that it shows.
#[derive(Default)]
pub struct Pictures {
    made: Mutex<HashMap<(String, bool), (u64, Picture)>>,
    /// One at a time, since each calculates a workbook.
    turn: tokio::sync::Mutex<()>,
}

/// The size of a workbook's files and of the data files that it links, and when the last of them changed, in
/// milliseconds.
fn weigh(root: &Path, book: &Path) -> (u64, u64) {
    let (mut bytes, mut changed) = (0, 0);
    let mut add = |about: &Metadata| {
        bytes += about.len();
        let at = about.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let at = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        changed = changed.max(at);
    };
    let mut folders = vec![book.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(about) = entry.metadata() else { continue };
            if about.is_dir() {
                folders.push(entry.path());
            } else if about.is_file() {
                add(&about);
            }
        }
    }
    for source in linked(book) {
        if let Ok(about) = root.join(source).metadata() {
            add(&about);
        }
    }
    (bytes, changed)
}

/// The data files that a workbook links, in the project. One that leaves it is none.
pub(crate) fn linked(book: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(book.join("data")).into_iter().flatten().flatten();
    let path = |file: std::fs::DirEntry| {
        let text = std::fs::read(file.path()).ok()?;
        let file: Value = canvas_engine::serde_json::from_slice(&text).ok()?;
        let path = PathBuf::from(file.get("source")?.get("path")?.as_str()?);
        let is_inside = |part| matches!(part, Component::Normal(_) | Component::CurDir);
        (path.components().all(is_inside) && path.file_name().is_some()).then_some(path)
    };
    files.filter_map(path).collect()
}

/// How many sheets a workbook has.
pub(crate) fn sheets(book: &Path) -> usize {
    let files = std::fs::read_dir(book.join("sheets")).into_iter().flatten().flatten();
    files.filter(|file| file.path().extension().is_some_and(|e| e == "cells")).count()
}

/// The workbooks for the page, the last changed first.
pub fn list(root: &Path) -> Result<Value, ToolError> {
    let mut books: Vec<(u64, Value)> = (find_workbooks(root)?.0.iter())
        .map(|path| {
            let book = root.join(path);
            let mut about = crate::describe(root, &book);
            let (bytes, changed) = weigh(root, &book);
            about["changed"] = changed.into();
            about["picture"] = (bytes <= LARGEST).into();
            about["sheets"] = sheets(&book).into();
            (changed, about)
        })
        .collect();
    books.sort_by_key(|(changed, _)| std::cmp::Reverse(*changed));
    Ok(json!({ "workbooks": books.into_iter().map(|(_, book)| book).collect::<Vec<_>>() }))
}

/// A free place in `folder` for a new workbook with this title.
fn free_path(engine: &Engine, folder: &str, title: &str) -> String {
    place_for(engine, KIND, folder, title, "workbook", ".sheet")
}

/// A workbook as it is on the disk, with what it shows of its data files.
fn read(root: &Path, path: &str) -> Option<Session> {
    let doc = Doc::new();
    // A store of its own, so that nothing here counts as open.
    SheetStore::new(root.to_path_buf()).load(path, &doc).ok()?;
    let mut session =
        Session::new("home", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    session.set_timezone(timezone());
    sources::answer_all(root, &doc, &mut session);
    Some(session)
}

/// The beginning of the first sheet that shows, as a PNG.
fn draw(root: &Path, path: &str, search: &KitSearch, dark: bool) -> Option<Vec<u8>> {
    let mut session = read(root, path)?;
    let kits = Kits::find(search);
    let kit = book_kit(&kits, &session).0;
    session.set_kit(kit.sheet.clone());
    let fonts = fonts(kit);
    let family = session.kit().font.family.clone();
    let measure = |text: &str, bold: bool, size: f64| width(&fonts, &family, text, bold, size);
    let sheet = session.order().iter().find(|id| !session.is_hidden(id))?.clone();
    let theme = if dark { Theme::Dark } else { Theme::Light };
    let ground = session.kit().color(theme, &Color::token("surface"));
    let ground = ground.map_or("#ffffff".to_string(), |rgb| rgb.to_string());
    let (body, scale, edge) = if board::has(&session, &sheet) {
        let options = Options {
            theme,
            most_width: BOARD,
            most_height: BOARD * CARD.1 / CARD.0,
            measure: &measure,
        };
        let scene = scene::scene(&session, &sheet, None, &options).ok()?;
        (scene.svg, CARD.0 / scene.width, 0.0)
    } else {
        let used = session.used(&sheet)?;
        let options = Options { theme, most_width: CARD.0, most_height: CARD.1, measure: &measure };
        let range = CellRange::new(CellPos::new(1, 1), used.end);
        let picture = draw::cells(&session, &Target { sheet, range }, &options);
        let edge = 16.0;
        // A small table is made larger, to be read on a card.
        let fits =
            ((CARD.0 - 2.0 * edge) / picture.width).min((CARD.1 - 2.0 * edge) / picture.height);
        (picture.svg, fits.clamp(1.0, 1.6), edge)
    };
    let (w, h) = CARD;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"{ground}\"/>\
         <g transform=\"translate({edge} {edge}) scale({scale:.4})\">{body}</g></svg>"
    );
    svg_to_png(&svg, &fonts, 1.0).ok()
}

/// The most text of one workbook that is given to be looked through, in bytes. The engine keeps no more.
const WORDS: usize = 400_000;

/// Some cells of a sheet as another page's link names them, and in words.
pub(crate) fn place(sheet: &str, cells: CellRange) -> Place {
    let words = match cells.start.row == cells.end.row && cells.start.col != cells.end.col {
        true => format!("{sheet}, row {}", cells.start.row),
        false => format!("{sheet}, {cells}"),
    };
    Place { at: format!("{}!{cells}", quoted(sheet)), words }
}

/// What a workbook shows, a row at a time, but for sheets that are hidden.
pub(crate) fn passages(root: &Path, path: &str, search: &KitSearch) -> Option<Vec<Passage>> {
    let mut session = read(root, path)?;
    // Cells show in the formats of their kit.
    let kit = book_kit(&Kits::find(search), &session).0.sheet.clone();
    session.set_kit(kit);
    let (mut out, mut left) = (Vec::new(), WORDS);
    let whole = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
    for id in session.order().iter().filter(|id| !session.is_hidden(id)) {
        let sheet = session.sheet_name(id);
        let mut rows: BTreeMap<u32, Vec<(CellPos, String)>> = BTreeMap::new();
        for (at, line) in session.held(id, whole) {
            let shown = session.show(Some(&line), &session.value(id, at)).text;
            if !shown.is_empty() {
                left = left.saturating_sub(shown.len());
                rows.entry(at.row).or_default().push((at, shown));
            }
            if left == 0 {
                break;
            }
        }
        out.extend(rows.into_values().map(|cells| {
            let place = place(sheet, CellRange::new(cells[0].0, cells[cells.len() - 1].0));
            let text = cells.into_iter().map(|(_, text)| text).collect::<Vec<_>>().join("\t");
            Passage { place, text }
        }));
    }
    Some(out)
}

impl SheetModule {
    /// `GET /api/sheet/picture`, of the workbook at `path`, as a light or a dark page shows it. The
    /// address has the time of its last change, so the browser can keep what it got.
    pub(crate) async fn picture(&self, path: &str, dark: bool) -> Response {
        match self.drawn(path, dark).await {
            Ok(Some(png)) => {
                let headers = [
                    (header::CONTENT_TYPE, "image/png"),
                    (header::CACHE_CONTROL, "private, max-age=86400"),
                ];
                (headers, png.to_vec()).into_response()
            }
            // Of an empty workbook there is none, which is no mistake to tell the browser of.
            Ok(None) => StatusCode::NO_CONTENT.into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }

    /// The picture of a workbook as its files are now, kept until they change.
    pub(crate) async fn drawn(&self, path: &str, dark: bool) -> Result<Picture, ToolError> {
        let path = book_path(path)?;
        let _turn = self.pictures.turn.lock().await;
        let (root, search, of) = (self.root.clone(), self.kits.clone(), path.clone());
        let (files, folder) = (root.clone(), root.join(&path));
        let (bytes, changed) = blocking(move || weigh(&files, &folder)).await?;
        let known = self.pictures.made.lock().unwrap().get(&(path.clone(), dark)).cloned();
        if let Some((_, picture)) = known.filter(|(at, _)| *at == changed) {
            return Ok(picture);
        }
        if bytes > LARGEST {
            return Ok(None);
        }
        let picture = blocking(move || draw(&root, &of, &search, dark)).await?.map(Arc::new);
        let mut all = self.pictures.made.lock().unwrap();
        if all.len() >= KEPT {
            all.clear();
        }
        all.insert((path, dark), (changed, picture.clone()));
        Ok(picture)
    }

    /// `POST /api/sheet/import`, with an Excel file from the person's computer. Makes a workbook of it.
    pub(crate) async fn import_file(
        &self,
        engine: &Engine,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<Brought, ToolError> {
        let stem = Path::new(name).file_stem().map(|stem| stem.to_string_lossy().into_owned());
        let title = stem.map(|stem| stem.trim().to_string()).filter(|stem| !stem.is_empty());
        let title = title.unwrap_or_else(|| "Workbook".into());
        let path = free_path(engine, "", &title);
        let import = self.bring_in(&path, title, None, name.to_string(), || Ok(bytes)).await?;
        Ok(Brought { path, notes: import.notes })
    }

    /// Makes a workbook with one empty sheet, and says where it is. Without a title it says that it has
    /// none, until Claude or the person gives it one.
    pub(crate) async fn begin_book(
        &self,
        engine: &Arc<Engine>,
        title: &str,
    ) -> Result<String, ToolError> {
        let title = if title.trim().is_empty() { UNTITLED } else { title };
        let path = free_path(engine, "", title);
        self.create(engine, &json!({ "path": path, "name": title })).await
    }

    /// Gives a workbook another title. Its folder keeps its name.
    pub(crate) async fn rename_book(
        &self,
        engine: &Arc<Engine>,
        path: &str,
        title: &str,
    ) -> Result<(), ToolError> {
        let title = title.to_string();
        self.on(engine, path, move |session, live| {
            let mut txn = live.doc().transact_mut_with(ORIGIN_PERSON);
            let rename = |draft: &mut Draft, title: String| {
                draft.book.insert("name".into(), title.into());
            };
            let named = session.change_for_person(&mut txn, |_| Ok(title), rename);
            named.map_err(crate::tools::refused)
        })
        .await
        .map_err(not("renamed"))?;
        // The open workbook has the title by now, and is saved as soon as that works.
        engine.docs.flush(&doc_key(KIND, path)).await.map_err(|why| {
            ToolError::new(format!("The new title is there, but it cannot be saved yet: {why:#}."))
        })?;
        Ok(())
    }

    /// Makes a copy with this title beside a workbook, and says where it is.
    pub(crate) async fn copy_book(
        &self,
        engine: &Arc<Engine>,
        from: &str,
        title: &str,
    ) -> Result<String, ToolError> {
        let folder = from.rsplit_once('/').map_or("", |(own, _)| own);
        let path = free_path(engine, folder, title);
        self.create(engine, &json!({ "path": path, "name": title, "from": from })).await
    }

    /// `POST /api/sheet/files`, with what to `do`: `new` from a `title`, or `rename`, `copy`, `delete` or
    /// `restore` the one at `path`.
    pub(crate) async fn change_files(
        &self,
        engine: &Arc<Engine>,
        ask: &Value,
    ) -> Result<Value, ToolError> {
        let deleted = engine.config.state_dir.join("deleted");
        let path = || book_path(arg_str(ask, "path")?);
        match arg_str(ask, "do")? {
            "new" => {
                let title = arg_str(ask, "title")?.trim();
                Ok(json!({ "path": self.begin_book(engine, title).await? }))
            }
            "rename" => {
                let (path, title) = (path()?, arg_str(ask, "title")?.trim());
                if title.is_empty() {
                    return Err(ToolError::new("A workbook needs a title."));
                }
                self.rename_book(engine, &path, title).await?;
                Ok(json!({ "path": path }))
            }
            "copy" => {
                let from = path()?;
                engine.docs.flush(&doc_key(KIND, &from)).await?;
                let book = self.root.join(&from);
                let files = blocking(move || store::read(&book)).await??;
                let name = files.book.get("name").and_then(Value::as_str).unwrap_or("Workbook");
                let path = self.copy_book(engine, &from, &format!("{name} copy")).await?;
                Ok(json!({ "path": path }))
            }
            "delete" => {
                let path = path()?;
                let taken = engine.docs.take_away(&doc_key(KIND, &path), &deleted).await;
                let back = taken.map_err(|why| match why.is::<StillOpen>() {
                    true => ToolError::new(
                        "The workbook was not deleted, because it is open in another tab. Close that first.",
                    ),
                    false => ToolError::new(format!("The workbook was not deleted: {why:#}.")),
                })?;
                self.sources.forget(&path);
                Ok(json!({ "back": back }))
            }
            "restore" => {
                let back = engine.docs.put_back(arg_str(ask, "back")?, &deleted).await;
                back.map_err(|why| {
                    ToolError::new(format!("It could not be brought back: {why:#}."))
                })?;
                Ok(Value::Null)
            }
            other => Err(ToolError::new(format!("There is nothing called `{other}` to do."))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_what_the_workbook_reads_from_its_data_files() {
        // From where tests run: Windows gets them built on another machine, whose folders it does not have.
        let root = Path::new("../..");
        let session = read(root, "examples/bike-share.sheet").unwrap();
        assert!(!session.blocks().is_empty());
        for id in session.order() {
            let Some(used) = session.used(id) else { continue };
            for row in 1..=used.end.row {
                for col in 1..=used.end.col {
                    let text = session.shown(id, CellPos::new(row, col)).text;
                    assert!(!text.starts_with('#'), "{id} {row} {col}: {text}");
                }
            }
        }
        // A data file counts, so the picture is made again when it changes.
        let book = root.join("examples/bike-share.sheet");
        assert_eq!(linked(&book), [PathBuf::from("examples/data/bike-rides.csv")]);
        let rides = root.join("examples/data/bike-rides.csv").metadata().unwrap().len();
        assert_eq!(weigh(root, &book).0, weigh(&book, &book).0 + rides);
    }
}
