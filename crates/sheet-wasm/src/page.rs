//! The requests a page makes, as JSON.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use sheet_chart::{Frame, Look};
use sheet_kit::{SheetKit, Theme};
use sheet_live::board::{self, Asked};
use sheet_live::explain::{self, Spot};
use sheet_live::nocalc::NoCalc;
use sheet_live::page::{At, Chosen, Now, On, Page, Rect, Say, SheetEdit, SheetsEdit};
use sheet_live::print;
use sheet_live::scenario::ScenarioEdit;
use sheet_live::{Change, Session, chart, walk};
use sheet_model::CellValue;
use sheet_model::calc::CalcEngine;
use sheet_model::entry::Locale;
use sheet_model::files::Mode;
use sheet_whatif::Job;

#[derive(Deserialize)]
struct OnSheet {
    sheet: String,
    edits: Vec<SheetEdit>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    /// Starts with an empty workbook. Everything else needs this first.
    Open {
        kit: Option<Box<SheetKit>>,
        timezone: Option<String>,
        /// This year, for a date typed without one.
        year: u32,
        #[serde(rename = "dayFirst")]
        day_first: bool,
        /// Whether the person writes 3,5 for three and a half.
        #[serde(default, rename = "decimalComma")]
        decimal_comma: bool,
        /// A random number.
        chance: u64,
        /// False after the calculation failed: then every formula shows an error.
        calculate: bool,
    },
    Kit {
        kit: Box<SheetKit>,
    },
    Workbook,
    Sheet {
        sheet: String,
    },
    Cells {
        sheet: String,
        range: Rect,
    },
    Input {
        sheet: String,
        at: At,
    },
    /// A day or a time as it shows, and null for a cell that holds neither.
    Moment {
        sheet: String,
        at: At,
    },
    /// What a cell with a day or a time is to hold once this is typed, and null when that is neither.
    #[serde(rename = "momentTyped")]
    MomentTyped {
        sheet: String,
        at: At,
        text: String,
    },
    /// What can be chosen in a cell.
    Choices {
        sheet: String,
        at: At,
    },
    /// The values of a table's column, for the menu of its header. Null when it is gone.
    Column {
        sheet: String,
        table: String,
        column: String,
        #[serde(default)]
        words: String,
    },
    /// A chart as its file has it, to copy. Null when it is gone.
    #[serde(rename = "chartFile")]
    ChartFile {
        id: String,
    },
    /// Why a cell does not take what is typed in it. Null when it does.
    Check {
        sheet: String,
        at: At,
        input: String,
    },
    /// What is typed in a cell, as the formula that it stands for when it is one without a `=`.
    Entered {
        sheet: String,
        at: At,
        input: String,
    },
    /// What a cell would show in some number formats, given by their codes.
    Examples {
        sheet: String,
        at: At,
        codes: Vec<String>,
        /// Goes by what the cell holds, whatever the format is for.
        #[serde(default)]
        own: bool,
    },
    /// A sheet on paper, or only a range of it.
    Print {
        sheet: String,
        #[serde(default)]
        range: Option<Rect>,
    },
    Summary {
        sheet: String,
        ranges: Vec<Rect>,
    },
    Apply {
        sheet: String,
        edits: Vec<SheetEdit>,
    },
    /// Edits to several sheets, as one step.
    Together {
        changes: Vec<OnSheet>,
    },
    Arrange {
        edit: SheetsEdit,
    },
    /// What a dashboard shows. `asked` has the order of its tables.
    Dashboard {
        sheet: String,
        #[serde(default)]
        asked: Asked,
    },
    /// Sets filters and controls of a dashboard, each by its cell or label, as one step.
    Filter {
        sheet: String,
        values: Vec<(String, Value)>,
        /// Whether it goes on with the last one, as while a slider is dragged.
        #[serde(default)]
        more: bool,
    },
    /// The values of a tile, as CSV.
    Csv {
        sheet: String,
        tile: String,
        #[serde(default)]
        asked: Asked,
    },
    /// How the value of a cell is made.
    Explain {
        cell: String,
        /// Which one that was, from an answer before.
        #[serde(default)]
        spot: Option<Spot>,
    },
    /// The values that stand where a formula was.
    TypedOver,
    /// The findings of an audit of the whole workbook, with their cells.
    Audit,
    /// The figures on a tile, each with the cell to explain it by.
    Figures {
        sheet: String,
        tile: String,
        #[serde(default)]
        asked: Asked,
    },
    /// A chart as a picture.
    Chart {
        chart: String,
        theme: Theme,
        frame: Frame,
    },
    /// A line without axes, for a trend. Null when there is too little to draw.
    Spark {
        values: Vec<CellValue>,
        theme: Theme,
        width: f64,
        height: f64,
    },
    /// The scenarios and their values, with rows for the cells with these keys as well.
    Scenarios {
        also: Vec<String>,
    },
    /// What a scenario comes to. Calculates a copy of the workbook, so it takes longer.
    Outcome {
        id: String,
    },
    /// The keys of the cells of a selection that a scenario can change.
    Inputs {
        sheet: String,
        ranges: Vec<Rect>,
    },
    Scenario {
        edit: ScenarioEdit,
    },
    /// A selected cell as a result to look at.
    Figure {
        sheet: String,
        range: Rect,
    },
    /// Begins to rank the inputs behind an output, in the place of a ranking before.
    Rank {
        output: String,
        by: f64,
    },
    /// Begins to look for the input that gives an output a value, in the place of a search before.
    Goal {
        output: String,
        target: String,
        input: String,
    },
    /// Goes on with one of the two by a calculation. Null until there is an answer.
    Step {
        job: Kind,
    },
    /// The walkthrough that Claude shows, and those that are kept.
    Walks,
    /// The open suggestions and the comments.
    Review,
    /// Keeps hold of cells for a comment that is being written.
    Pin {
        on: Vec<On>,
    },
    /// What the suggestions would do to one cell.
    Suggested {
        sheet: String,
        at: At,
    },
    /// What suggestions would do to the watched outputs.
    Impact {
        picks: Vec<Chosen>,
    },
    /// Takes suggestions, or leaves them.
    Settle {
        picks: Vec<Chosen>,
        take: bool,
    },
    /// How Claude's changes land.
    Mode {
        mode: Mode,
    },
    /// Starts a comment thread, answers in it or resolves it.
    Say {
        say: Say,
        by: Now,
    },
    Undo,
    Redo,
    /// Takes back the last change that Claude made itself.
    UndoClaude,
    /// Says that the connection is gone. What was done just before may not have arrived, and is done
    /// again after `receive` with `restart`.
    Lost,
    /// What the server may not have of what the person did, for a page to keep.
    Unsent,
    /// Of that, what a server that stopped may have received and not saved.
    Unsaved,
    /// Does again what an earlier page kept.
    #[serde(rename = "redoKept")]
    RedoKept {
        kept: Vec<Vec<Change>>,
    },
    /// Brings `NOW` and `TODAY` up to date.
    Refresh,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Rank,
    Goal,
}

/// One workbook that is open in a page.
#[derive(Default)]
pub struct Workbook {
    page: Option<Page>,
    rank: Option<Job>,
    goal: Option<Job>,
}

impl Workbook {
    pub fn answer(&mut self, request: &[u8]) -> String {
        let answer = match serde_json::from_slice(request) {
            Ok(request) => self.run(request),
            Err(why) => Err(format!("The request does not read: {why}.")),
        };
        written(answer)
    }

    pub fn receive(&mut self, update: &[u8], restart: bool) -> String {
        let answer = self.page().and_then(|page| {
            let done = match restart {
                true => page.restart(update).map(|left| json!(left)),
                false => page.receive(update).map(Value::from),
            };
            done.map_err(|refused| refused.0)
        });
        written(answer)
    }

    pub fn send(&mut self) -> Option<Vec<u8>> {
        self.page.as_mut()?.send()
    }

    fn page(&mut self) -> Result<&mut Page, String> {
        self.page.as_mut().ok_or_else(|| "No workbook is open yet.".to_string())
    }

    fn run(&mut self, request: Request) -> Result<Value, String> {
        if let Request::Open { kit, timezone, year, day_first, decimal_comma, chance, calculate } =
            request
        {
            let calc: Box<dyn CalcEngine> = match calculate {
                true => Box::new(sheet_calc::Engine::new()),
                false => Box::new(NoCalc::default()),
            };
            let kit = kit.map_or_else(SheetKit::neutral, |kit| *kit);
            let mut session = Session::new("page", kit, calc);
            session.set_timezone(timezone);
            self.page = Some(Page::new(session, Locale { year, day_first, decimal_comma }, chance));
            return Ok(Value::Null);
        }
        let refused = |refused: sheet_live::Refused| refused.0;
        // A copy of the calculation stays in memory for as long as one of these is not done.
        match request {
            Request::Rank { output, by } => {
                self.rank = None;
                let session = self.page()?.session();
                self.rank = Some(Job::rank(session, &output, by).map_err(refused)?);
                return Ok(Value::Null);
            }
            Request::Goal { output, target, input } => {
                self.goal = None;
                let page = self.page()?;
                let target = page.number_for(&output, &target).map_err(refused)?;
                let job = Job::goal(page.session(), &output, target, &input);
                self.goal = Some(job.map_err(refused)?);
                return Ok(Value::Null);
            }
            Request::Step { job } => {
                let page = self.page.as_mut().ok_or("No workbook is open yet.")?;
                let slot = match job {
                    Kind::Rank => &mut self.rank,
                    Kind::Goal => &mut self.goal,
                };
                let running = slot.as_mut().ok_or("Nothing is being worked out.")?;
                let answer = running.step(page.session());
                if !matches!(answer, Ok(None)) {
                    *slot = None;
                }
                return Ok(json!(answer.map_err(refused)?));
            }
            _ => {}
        }
        let page = self.page()?;
        Ok(match request {
            Request::Open { .. }
            | Request::Rank { .. }
            | Request::Goal { .. }
            | Request::Step { .. } => unreachable!("it was answered above"),
            Request::Kit { kit } => {
                page.session().set_kit(*kit);
                Value::Null
            }
            Request::Workbook => page.workbook(),
            Request::Sheet { sheet } => json!(page.sheet(&sheet)),
            Request::Cells { sheet, range } => json!(page.views(&sheet, range)),
            Request::Input { sheet, at } => page.input(&sheet, at).into(),
            Request::Moment { sheet, at } => json!(page.moment(&sheet, at)),
            Request::MomentTyped { sheet, at, text } => {
                json!(page.moment_typed(&sheet, at, &text))
            }
            Request::Choices { sheet, at } => json!(page.choices(&sheet, at)),
            Request::Column { sheet, table, column, words } => {
                page.column(&sheet, &table, &column, &words).unwrap_or_default()
            }
            Request::ChartFile { id } => json!(page.chart_file(&id)),
            Request::Check { sheet, at, input } => json!(page.refusal(&sheet, at, &input)),
            Request::Entered { sheet, at, input } => page.entered(&sheet, at, &input).into(),
            Request::Examples { sheet, at, codes, own } => {
                json!(page.examples(&sheet, at, &codes, own))
            }
            Request::Summary { sheet, ranges } => page.summary(&sheet, &ranges),
            Request::Apply { sheet, edits } => {
                page.apply(&sheet, edits).map_err(refused)?;
                Value::Null
            }
            Request::Together { changes } => {
                let changes = changes.into_iter().map(|on| (on.sheet, on.edits)).collect();
                page.apply_together(changes).map_err(refused)?;
                Value::Null
            }
            Request::Arrange { edit } => {
                page.arrange(edit).map_err(refused)?;
                Value::Null
            }
            Request::Dashboard { sheet, asked } => {
                json!(board::board(page.session(), &sheet, &asked).map_err(refused)?)
            }
            Request::Filter { sheet, values, more } => {
                page.filter(&sheet, &values, more).map_err(refused)?;
                Value::Null
            }
            Request::Csv { sheet, tile, asked } => {
                board::csv(page.session(), &sheet, &tile, &asked).map_err(refused)?.into()
            }
            Request::Explain { cell, spot } => {
                explain::followed(page.session(), &cell, spot).map_err(refused)?
            }
            Request::TypedOver => json!(explain::typed_over(page.session())),
            Request::Audit => json!(sheet_live::check::check(page.session())),
            Request::Figures { sheet, tile, asked } => {
                json!(explain::figures(page.session(), &sheet, &tile, &asked).map_err(refused)?)
            }
            Request::Chart { chart, theme, frame } => {
                json!(chart::picture(page.session(), &chart, theme, frame).map_err(refused)?)
            }
            Request::Print { sheet, range } => {
                json!(print::pages(page.session(), &sheet, range.map(Rect::range)))
            }
            Request::Spark { values, theme, width, height } => {
                let look = Look::new(page.session().kit(), theme);
                json!(sheet_chart::spark(&values, &look, width, height))
            }
            Request::Scenarios { also } => sheet_whatif::overview(page.session(), &also),
            Request::Outcome { id } => {
                sheet_whatif::outcome(page.session(), &id).map_err(refused)?
            }
            Request::Inputs { sheet, ranges } => {
                let ranges: Vec<_> = ranges.into_iter().map(Rect::range).collect();
                let cells = sheet_whatif::inputs_in(page.session(), &sheet, &ranges);
                let key = |at| page.session().cell_key(&sheet, at);
                cells.map_err(refused)?.into_iter().map(key).collect()
            }
            Request::Scenario { edit } => {
                page.scenario(edit).map_err(refused)?;
                Value::Null
            }
            Request::Figure { sheet, range } => {
                sheet_whatif::figure(page.session(), &sheet, range.range().start)
                    .map_err(refused)?
            }
            Request::Walks => walk::shown(page.session()),
            Request::Review => page.review(),
            Request::Pin { on } => page.pin(on),
            Request::Suggested { sheet, at } => page.suggested_at(&sheet, at),
            Request::Impact { picks } => page.impact(picks).map_err(refused)?,
            Request::Settle { picks, take } => page.settle(picks, take).map_err(refused)?,
            Request::Mode { mode } => {
                page.set_mode(mode).map_err(refused)?;
                Value::Null
            }
            Request::Say { say, by } => {
                let (thread, comment) = page.say(say, by).map_err(refused)?;
                json!({ "thread": thread, "comment": comment })
            }
            Request::Undo => json!(page.undo()),
            Request::Redo => json!(page.redo()),
            Request::UndoClaude => json!(page.undo_claude()),
            Request::Lost => {
                page.lose();
                Value::Null
            }
            Request::Unsent => json!(page.unsent()),
            Request::Unsaved => json!(page.unsaved()),
            Request::RedoKept { kept } => json!(page.redo_kept(kept)),
            Request::Refresh => page.session().refresh(Duration::ZERO).into(),
        })
    }
}

fn written(answer: Result<Value, String>) -> String {
    match answer {
        Ok(ok) => json!({ "ok": ok }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opens_types_and_calculates() {
        let mut page = Workbook::default();
        let mut ask = |request: Value| -> Value {
            serde_json::from_str(&page.answer(request.to_string().as_bytes())).unwrap()
        };
        assert_eq!(ask(json!({"op": "workbook"}))["error"], "No workbook is open yet.");
        let kit = serde_json::to_value(SheetKit::neutral()).unwrap();
        let open = json!({"op": "open", "kit": kit, "timezone": "UTC", "year": 2027,
            "dayFirst": false, "chance": 9_007_199_254_740_991_u64, "calculate": true});
        assert_eq!(ask(open), json!({ "ok": null }));
        let add = json!({"type": "add", "id": "plan", "name": "Plan"});
        assert_eq!(ask(json!({"op": "arrange", "edit": add})), json!({ "ok": null }));
        let edits = json!([{"type": "set", "cells": [{"row": 1, "col": 1, "input": "$1,200"},
            {"row": 2, "col": 1, "input": "=A1*2"}]}]);
        assert_eq!(ask(json!({"op": "apply", "sheet": "plan", "edits": edits}))["ok"], Value::Null);
        let at = json!([{"top": 3, "left": 1, "bottom": 3, "right": 1}]);
        let words = json!([{"type": "look", "ranges": at, "format": "@"},
            {"type": "set", "cells": [{"row": 3, "col": 1, "input": "007"}]}]);
        assert_eq!(ask(json!({"op": "apply", "sheet": "plan", "edits": words}))["ok"], Value::Null);
        let range = json!({"top": 1, "left": 1, "bottom": 9, "right": 9});
        let cells = ask(json!({"op": "cells", "sheet": "plan", "range": range}));
        assert_eq!(
            cells["ok"],
            json!([
                [1, 1, {"text": "$1,200", "kind": "number", "format": "$#,##0",
                    "formatName": "currency0"}],
                [2, 1, {"text": "$2,400", "kind": "number", "format": "$#,##0",
                    "formatName": "currency0", "value": "2400"}],
                [3, 1, {"text": "007", "kind": "text", "format": "@", "formatName": "text",
                    "value": "'007"}]
            ])
        );
        assert_eq!(ask(json!({"op": "undo"})), json!({ "ok": "plan" }));
        assert_eq!(ask(json!({"op": "lost"})), json!({ "ok": null }));
        assert!(ask(json!({"op": "nothing"}))["error"].is_string());
        assert!(page.send().is_some());
    }
}
