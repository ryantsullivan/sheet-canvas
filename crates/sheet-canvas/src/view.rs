//! A workbook inside a conversation, in the apps that show pages of a plugin there. `show_workbook`
//! opens the view (`canvas/view`), which has no copy of the workbook, no network and no calculation of
//! its own. It asks for what it shows with `workbook_view`, a batch at a time, and sets filters with
//! `workbook_view_filter`, as the person who clicked.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use canvas_engine::kits::KitSearch;
use canvas_engine::serde_json::{self, Value, json};
use canvas_engine::tools::{Content, Hints, arg_opt_str, arg_str};
use canvas_engine::yrs::Transact;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec, ViewSpec, encode_query};
use serde::Deserialize;
use sheet_chart::{Frame, Look};
use sheet_kit::Theme;
use sheet_live::board::{self, Asked, Board, Shows};
use sheet_live::page::{ORIGIN_PERSON, Rect, Shown};
use sheet_live::{Refused, Session, Target, chart, draw, target};
use sheet_model::entry::Locale;

use crate::SheetModule;
use crate::converse;
use crate::kits::Kits;
use crate::tools::{book_kit, book_path, object, path_schema, refused};

/// The view's id in addresses.
const VIEW: &str = "workbook";
/// The page of the view, in the folder of the canvas page.
const PAGE: &str = "conversation.html";

/// The tools that only the view calls.
const READ: &str = "workbook_view";
const FILTER: &str = "workbook_view_filter";

/// How much one answer to the view holds, in characters of JSON. An app may hold back a larger one. The
/// view asks again for what is left out.
const MOST: usize = 120_000;

pub fn views() -> Vec<ViewSpec> {
    vec![ViewSpec::new(
        VIEW,
        "Workbook",
        "A sheet or a dashboard of a workbook, live beside the conversation.",
        PAGE,
    )]
}

pub fn specs() -> Vec<ToolSpec> {
    let ours = Hints { open_world: Some(false), idempotent: Some(true), destructive: Some(false) };
    let asked = json!({ "type": "array", "items": { "type": "object" } });
    let asks = json!({
        "path": path_schema(),
        "version": { "type": "string", "description": "The version of the answers that the view has." },
        "have": asked,
        "ask": asked,
    });
    let mut filter = asks.clone();
    filter["sheet"] = json!({ "type": "string" });
    filter["values"] = json!({ "type": "array" });
    filter["decimalComma"] = json!({ "type": "boolean", "description": "Whether the person types 1,5 for one and a half." });
    vec![
        ToolSpec::new(
            "show_workbook",
            "Show the person a dashboard or a sheet right here in the conversation, live: it follows every change, and they can set its filters and controls. Use it when they ask to see a workbook, or once you have built or changed something worth seeing. It gives you no picture; use look to check your own work.",
            object(
                json!({
                    "path": path_schema(),
                    "range": { "type": "string", "description": "What to show: the name of a sheet, whose dashboard shows when it has one, or a range, a name or a table to go to. Without it, the first dashboard, or else the first sheet." }
                }),
                &["path"],
            ),
        )
        .titled("Show a workbook")
        .with_hints(ours)
        .read_only()
        .opens(VIEW),
        ToolSpec::new(
            READ,
            "Answers what the workbook view shows.",
            object(asks, &["path"]),
        )
        .titled("Read the workbook")
        .with_hints(ours)
        .read_only()
        .for_view(),
        ToolSpec::new(
            FILTER,
            "Sets filters and controls of a dashboard that the person picked in the workbook view.",
            object(filter, &["path", "sheet", "values"]),
        )
        .titled("Set a filter")
        .with_hints(ours)
        .for_view(),
    ]
}

/// One thing that the view shows. Most have the name that the canvas asks its own module by
/// (`crates/sheet-wasm/src/page.rs`).
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Ask {
    Workbook,
    /// How the brand kit has cells look.
    Look,
    Sheet {
        sheet: String,
    },
    Cells {
        sheet: String,
        range: Rect,
    },
    /// What was typed in the cells that hold something. The grid asks for one at a time, and says each to
    /// a screen reader.
    Inputs {
        sheet: String,
        range: Rect,
    },
    Dashboard {
        sheet: String,
        #[serde(default)]
        asked: Asked,
    },
    Chart {
        chart: String,
        theme: Theme,
        frame: Frame,
    },
    /// The trend of a number, by its tile: its values are other ones after each change.
    Spark {
        sheet: String,
        tile: String,
        theme: Theme,
        width: f64,
        height: f64,
    },
}

/// What the view has and wants.
struct Batch {
    version: Option<String>,
    /// What it shows, to answer again only when the workbook is not as it was.
    have: Vec<Value>,
    /// What it has no answer to.
    ask: Vec<Value>,
}

impl Batch {
    fn read(args: &Value) -> Self {
        let list = |key: &str| args[key].as_array().cloned().unwrap_or_default();
        let version = arg_opt_str(args, "version").map(str::to_string);
        Self { version, have: list("have"), ask: list("ask") }
    }

    /// The answers in order, each as `{"ok": …}` or `{"error": …}`. One that is left out for its size is
    /// null. All are of one moment, so numbers beside each other belong together.
    fn answer(&self, session: &Session, kits: &Kits) -> Value {
        let (kit, note) = book_kit(kits, session);
        // A kit can change while somebody designs it, and the workbook does not.
        let mut hash = DefaultHasher::new();
        (json!(kit.sheet).to_string(), &note).hash(&mut hash);
        let version = format!("{}.{:x}", session.moment(), hash.finish());

        let mut boards = HashMap::new();
        let mut room = MOST;
        let mut one = |ask: &Value| {
            if room == 0 {
                return Value::Null;
            }
            let ask = serde_json::from_value(ask.clone()).map_err(|why| Refused(why.to_string()));
            let answer =
                match ask.and_then(|ask| answer(session, note.as_deref(), &mut boards, ask)) {
                    Ok(answer) => json!({ "ok": answer }),
                    Err(why) => json!({ "error": why.0 }),
                };
            let size = answer.to_string().len();
            // The first one always goes, or the view would never get it.
            if size > room && room < MOST {
                room = 0;
                return Value::Null;
            }
            room = room.saturating_sub(size);
            answer
        };
        let mut out = json!({ "ask": self.ask.iter().map(&mut one).collect::<Vec<_>>() });
        if self.version.as_ref() != Some(&version) {
            out["have"] = self.have.iter().map(&mut one).collect();
        }
        out["version"] = version.into();
        out
    }
}

fn answer(
    session: &Session,
    note: Option<&str>,
    boards: &mut HashMap<String, Board>,
    ask: Ask,
) -> Result<Value, Refused> {
    let shown = Shown::of(session);
    Ok(match ask {
        Ask::Workbook => shown.workbook(),
        Ask::Look => {
            let kit = json!(session.kit());
            json!({
                "roles": kit["roles"],
                "failedCheck": kit["failedCheck"],
                "font": kit["font"],
                "colors": kit["colors"],
                "note": note,
            })
        }
        Ask::Sheet { sheet } => json!(shown.sheet(&sheet)),
        Ask::Cells { sheet, range } => json!(shown.views(&sheet, range)),
        Ask::Inputs { sheet, range } => json!(shown.inputs(&sheet, range)),
        Ask::Dashboard { sheet, asked } => json!(board::board(session, &sheet, &asked)?),
        Ask::Chart { chart, theme, frame } => {
            json!(chart::picture(session, &chart, theme, frame)?)
        }
        Ask::Spark { sheet, tile, theme, width, height } => {
            let board = match boards.remove(&sheet) {
                Some(board) => board,
                None => board::board(session, &sheet, &Default::default())?,
            };
            let trend = board.tiles.iter().find(|own| own.id == tile).and_then(|own| {
                let Shows::Kpi { trend, .. } = &own.shows else { return None };
                sheet_chart::spark(trend, &Look::new(session.kit(), theme), width, height)
            });
            boards.insert(sheet, board);
            json!(trend)
        }
    })
}

/// What a text means to show: a sheet, whether as its dashboard, and the cells to go to.
struct Place {
    sheet: String,
    dashboard: bool,
    range: Option<Target>,
}

fn place(session: &Session, range: Option<&str>) -> Result<Place, Refused> {
    let whole =
        |sheet: String| Place { dashboard: board::has(session, &sheet), range: None, sheet };
    let Some(range) = range.map(str::trim).filter(|range| !range.is_empty()) else {
        let mut open = session.order().iter().filter(|id| !session.is_hidden(id));
        let first = open.clone().next().or(session.order().first());
        let sheet = open.find(|id| board::has(session, id)).or(first);
        let none = || Refused("This workbook has no sheets yet.".into());
        return Ok(whole(sheet.ok_or_else(none)?.clone()));
    };
    if let Some(sheet) = draw::board_meant(session, range, false) {
        return Ok(whole(sheet));
    }
    let at = target::resolve(session, range)?;
    Ok(match draw::is_whole(session, &at, range) && !draw::goes_first(session, range) {
        true => Place { dashboard: false, ..whole(at.sheet) },
        false => Place { sheet: at.sheet.clone(), dashboard: false, range: Some(at) },
    })
}

impl SheetModule {
    /// Answers the tools of the view, or none when the name is not one. They tell nobody what others
    /// changed: that is for Claude to hear, with the next call that Claude makes.
    pub(crate) async fn view_call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: &Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        Some(match name {
            READ => self.read_view(engine, args).await,
            FILTER => self.filter_view(engine, args).await,
            _ => return None,
        })
    }

    pub(crate) async fn show(
        &self,
        engine: &Arc<Engine>,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let range = arg_opt_str(args, "range").map(str::to_string);
        let shown = self.on(engine, &path, move |session, _| {
            let place = place(session, range.as_deref()).map_err(refused)?;
            let mut out = json!({
                "name": session.files().book.get("name"),
                "sheet": session.sheet_name(&place.sheet),
                "sheetId": place.sheet,
                "dashboard": place.dashboard,
                "version": session.version(),
            });
            if let Some(at) = &place.range {
                out["range"] = session.address(&at.sheet, at.range).into();
                out["at"] = json!(Rect::of(at.range));
            }
            Ok(out)
        });
        let mut out = shown.await?;
        out["path"] = path.into();
        Ok(ToolOutput::json(out))
    }

    async fn read_view(&self, engine: &Arc<Engine>, args: &Value) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let (batch, search) = (Batch::read(args), self.kits.clone());
        let answer =
            self.on(engine, &path, move |session, _| Ok(answers(&batch, session, &search)));
        let answer = answer.await?;
        Ok(for_view(engine, &path, answer))
    }

    async fn filter_view(
        &self,
        engine: &Arc<Engine>,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let sheet = arg_str(args, "sheet")?.to_string();
        let values: Vec<(String, Value)> = serde_json::from_value(args["values"].clone())
            .map_err(|_| ToolError::new("`values` is a list of filters with their values."))?;
        let decimal_comma = args["decimalComma"] == json!(true);
        // A day that is typed without its year is one of this year.
        let year = converse::now()[..4].parse().unwrap_or(2000);
        let locale = Locale { year, day_first: false, decimal_comma };
        self.on(engine, &path, move |session, live| {
            let choose = |session: &Session| {
                let mut chosen = Vec::new();
                for (filter, value) in &values {
                    chosen.extend(board::choose_typed(session, &sheet, filter, value, locale)?);
                }
                Ok(chosen)
            };
            let mut txn = live.doc().transact_mut_with(ORIGIN_PERSON);
            session.change_for_person(&mut txn, choose, board::write).map_err(refused)
        })
        .await?;
        let saved = self.saved(engine, &path, json!({})).await;
        let mut out = self.read_view(engine, args).await?;
        let problem = saved.structured.and_then(|saved| saved.get("notSaved").cloned());
        if let (Some(problem), Some(out)) = (problem, &mut out.structured) {
            out["notSaved"] = problem;
        }
        Ok(out)
    }
}

fn answers(batch: &Batch, session: &Session, search: &KitSearch) -> Value {
    batch.answer(session, &Kits::find(search))
}

/// The answer goes in once, as data. As text beside it, it would be twice as long for nobody.
fn for_view(engine: &Engine, path: &str, mut answer: Value) -> ToolOutput {
    if engine.has_page() {
        // An engine that started again has another address.
        answer["canvas"] = engine.link(&format!("sheet={}", encode_query(path))).into();
    }
    let said = Content::Text("The workbook view is up to date.".into());
    ToolOutput { content: vec![said], structured: Some(answer) }
}
