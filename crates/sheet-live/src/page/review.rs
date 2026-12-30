//! Suggestions and comments on the page: what the person sees of them, and what they decide.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sheet_model::cells::{CellLine, Content, SheetCells};
use sheet_model::files::{Arrangement, Author, Comment, Mode, Proposed, Status};
use sheet_model::style::CellStyle;
use sheet_model::{CellPos, CellRange, CellValue, MAX_COLS, MAX_ROWS, Words};
use yrs::TransactionMut;

use super::{At, ORIGIN_PERSON, Page, Rect, Step};
use crate::arrange::filled;
use crate::comments::{Talk, is_to_claude, kept, shown_name};
use crate::session::Place;
use crate::suggest::{Change, Fit, Open, Part, Pick, Settled, Stamp, capital};
use crate::{Moved, Refused, Session, Target, arrange};

/// How many cells of a change its card names.
const SAMPLE: usize = 3;
/// How many of them the grid draws with what they would hold.
const DRAWN: usize = 500;

/// What a cell holds, without how its words look.
fn plain(content: &Content) -> Content {
    match content {
        Content::Text(words) => Content::Text(words.as_str().into()),
        other => other.clone(),
    }
}

/// A suggestion, one change of it, or its cells in a range.
#[derive(Clone, Debug, Deserialize)]
pub struct Chosen {
    id: String,
    key: Option<String>,
    range: Option<On>,
}

/// Cells of a sheet.
#[derive(Clone, Debug, Deserialize)]
pub struct On {
    sheet: String,
    range: Rect,
}

impl On {
    fn target(self) -> Target {
        Target { sheet: self.sheet, range: self.range.range() }
    }
}

/// Cells by the ids of the rows and columns at their corners, so that a comment stays with them while it
/// is written.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pin {
    sheet: String,
    /// A row and a column.
    from: (String, String),
    to: (String, String),
    /// How many rows and columns there are.
    size: (u32, u32),
}

/// Who is at the page, and when. The page has the clock and the chance.
#[derive(Clone, Debug, Deserialize)]
pub struct Now {
    name: String,
    /// RFC 3339, UTC.
    now: String,
    chance: u64,
}

impl Now {
    fn stamp(self) -> Stamp {
        Stamp { author: Author::person(self.name), now: self.now, seed: self.chance }
    }
}

/// What a person says in the comments.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Say {
    /// Starts a thread, on the whole workbook when there are no cells.
    Start {
        on: Vec<Pin>,
        text: String,
        #[serde(rename = "toClaude")]
        to_claude: bool,
    },
    Reply {
        id: String,
        text: String,
    },
    Resolve {
        id: String,
        resolved: bool,
    },
}

fn picks(chosen: Vec<Chosen>) -> Vec<Pick> {
    let pick = |chosen: Chosen| {
        let part = match (chosen.key, chosen.range) {
            (Some(key), _) => Part::Key(key),
            (None, Some(on)) => Part::Range(on.target()),
            (None, None) => Part::All,
        };
        Pick { id: chosen.id, part }
    };
    chosen.into_iter().map(pick).collect()
}

type Styles = BTreeMap<String, CellStyle>;

/// The cells that a change to rows, columns or a table is on, or none when it is on the whole sheet.
fn arranged(sheet: &str, edit: &Arrangement) -> Option<CellRange> {
    arrange::places(sheet, edit).into_iter().find_map(|place| match place {
        Place::Range(_, range) => Some(range),
        _ => None,
    })
}

fn author(author: &Author) -> Value {
    json!({ "name": shown_name(author), "claude": author.is_claude() })
}

/// The JSON that a page reads for a list of moved outputs.
fn moved(list: &[Moved]) -> Value {
    let each = list.iter();
    each.map(|m| json!({ "name": m.name, "before": m.shown_before, "after": m.shown_after }))
        .collect()
}

impl Page {
    /// The open suggestions and the comment threads, with where they are now.
    pub fn review(&self) -> Value {
        let session = &self.session;
        let mut suggestions = session.suggestions();
        // As a person reads the sheets, and not as they came. What is on no cells comes after.
        suggestions.sort_by_cached_key(|open| {
            let first = |fit: &Fit| match &fit.change {
                Change::Cells { sheet, ranges, .. } => {
                    let at = ranges.iter().map(|range| (range.start.row, range.start.col)).min()?;
                    Some((session.index(sheet)?, at))
                }
                Change::Other(Proposed::Arrange { sheet, edit }) => {
                    let at = arranged(sheet, edit).map_or((1, 1), |r| (r.start.row, r.start.col));
                    Some((session.index(sheet)?, at))
                }
                _ => None,
            };
            let first = open.changes.iter().filter_map(first).min();
            (first.is_none(), first)
        });
        let suggestions = suggestions.into_iter().map(|open| {
            let styles = self.styles_with(&open);
            let changes = open.changes.iter().map(|fit| self.change_of(fit, &styles));
            json!({
                "id": open.id,
                "author": author(&open.author),
                "createdAt": open.created_at,
                "reason": open.reason,
                "batch": open.batch,
                "changes": changes.collect::<Vec<_>>(),
            })
        });
        let mode = session.files().book.get("mode").and_then(Value::as_str);
        json!({
            "mode": mode.unwrap_or("auto"),
            "suggestions": suggestions.collect::<Vec<_>>(),
            "threads": session.talks().iter().map(|talk| thread_of(session, talk)).collect::<Vec<_>>(),
        })
    }

    /// The styles of the workbook, with those that a suggestion brings.
    fn styles_with(&self, open: &Open) -> Styles {
        let mut styles = self.session.styles();
        let listed = open.changes.iter().filter_map(|fit| match &fit.change {
            Change::Other(change) => Some(change),
            _ => None,
        });
        for change in open.with.iter().chain(listed) {
            let Proposed::Style { list, name, after: Some(after), .. } = change else { continue };
            if let (true, Ok(style)) = (list == "styles", serde_json::from_value(after.clone())) {
                styles.insert(name.clone(), style);
            }
        }
        styles
    }

    /// `styles` are those that count once the suggestion is taken.
    fn change_of(&self, fit: &Fit, styles: &Styles) -> Value {
        let mut out = json!({ "key": fit.key, "place": fit.change.place(&self.session) });
        if let Some(why) = &fit.stale {
            out["stale"] = why.as_str().into();
        }
        let text = |value: &Value| match value {
            Value::String(text) => text.clone(),
            value => value.to_string(),
        };
        match &fit.change {
            Change::Cells { sheet, ranges, before, after } => {
                out["sheet"] = sheet.as_str().into();
                out["ranges"] = json!(ranges.iter().copied().map(Rect::of).collect::<Vec<_>>());
                let (before, after) = (before.expand(), after.expand());
                let cells = ranges.iter().flat_map(|range| range.cells());
                let mut differ = cells.filter(|pos| before.get(pos) != after.get(pos));
                let first = differ.by_ref().take(SAMPLE);
                let first: Vec<Value> = first
                    .map(|pos| self.pair(pos, before.get(&pos), after.get(&pos), styles))
                    .collect();
                out["more"] = differ.count().into();
                out["cells"] = first.into();
                // Words that only look different are no other text to draw.
                let content = |line: Option<&CellLine>| line.map(|line| plain(&line.content));
                let cells = ranges.iter().flat_map(|range| range.cells());
                let drawn = cells.filter(|pos| content(before.get(pos)) != content(after.get(pos)));
                let drawn = drawn.take(DRAWN).map(|pos| {
                    let (text, number) = self.drawn(after.get(&pos));
                    json!([pos.row, pos.col, text, number])
                });
                out["drawn"] = drawn.collect();
            }
            Change::Sheet { after, .. } => out["adds"] = after.expand().len().into(),
            Change::Other(Proposed::Name { before, after, .. }) => {
                out["before"] = before.as_ref().map(|name| name.refers_to.clone()).into();
                out["after"] = after.as_ref().map(|name| name.refers_to.clone()).into();
            }
            Change::Other(
                Proposed::Style { before, after, .. } | Proposed::Workbook { before, after, .. },
            ) => {
                out["before"] = before.as_ref().map(text).into();
                out["after"] = after.as_ref().map(text).into();
            }
            Change::Other(Proposed::File { before, after, .. }) => {
                let title = |file: &Option<Value>| {
                    let file = file.as_ref()?;
                    let title = file.get("title").or_else(|| file.get("name"))?;
                    title.as_str().map(str::to_string)
                };
                let words = match (before, after) {
                    (None, _) => "New",
                    (_, None) => "Removed",
                    _ => "Changed",
                };
                out["what"] = words.into();
                out["title"] = title(after).or_else(|| title(before)).into();
            }
            Change::Other(Proposed::Watched { after, .. }) => {
                out["what"] = if *after { "Watched" } else { "Not watched any more" }.into();
            }
            Change::Other(Proposed::Arrange { sheet, edit }) => {
                out["place"] = capital(&fit.change.place(&self.session)).into();
                out["sheet"] = sheet.as_str().into();
                if let Some(range) = arranged(sheet, edit) {
                    out["ranges"] = json!([Rect::of(range)]);
                }
                out["whole"] = true.into();
                match edit {
                    Arrangement::Insert { after, .. } if !after.is_empty() => {
                        out["adds"] = filled(after).into();
                    }
                    Arrangement::Delete { before, .. } | Arrangement::Remove { before } => {
                        out["removes"] = filled(before).into();
                    }
                    _ => {}
                }
            }
            Change::Other(_) => {}
        }
        out
    }

    /// What a cell would show, and whether that is a number. A formula shows as it is written, as only
    /// taking it calculates it.
    fn drawn(&self, line: Option<&CellLine>) -> (String, bool) {
        let Some(line) = line else { return Default::default() };
        let value = match &line.content {
            Content::Number(n) => CellValue::Number(*n),
            Content::Date(date) => CellValue::Number(date.serial()),
            other => return (self.shown().as_typed(other, self.format_of(line)), false),
        };
        (self.session.show(Some(line), &value).text, true)
    }

    /// What of a cell's look is another one, in words.
    fn looks(
        &self,
        before: Option<&CellLine>,
        after: Option<&CellLine>,
        styles: &Styles,
    ) -> Vec<&'static str> {
        let part =
            |line: Option<&CellLine>, own: fn(&CellLine) -> Option<String>| line.and_then(own);
        let mut out = Vec::new();
        if part(before, |line| line.format.clone()) != part(after, |line| line.format.clone()) {
            out.push("number format");
        }
        if before.and_then(|line| line.role) != after.and_then(|line| line.role) {
            out.push("cell style");
        }
        let own = self.session.styles();
        let style = |line: Option<&CellLine>, styles: &Styles| {
            let own = line.and_then(|line| styles.get(line.style.as_ref()?));
            own.and_then(|style| serde_json::to_value(style).ok()).unwrap_or_else(|| json!({}))
        };
        let (was, is) = (style(before, &own), style(after, styles));
        for (key, words) in [
            ("bold", "bold"),
            ("italic", "italic"),
            ("underline", "underline"),
            ("strike", "strikethrough"),
            ("size", "text size"),
            ("color", "text color"),
            ("fill", "fill color"),
            ("align", "alignment"),
            ("vertical", "alignment"),
            ("indent", "indent"),
            ("wrap", "text wrap"),
            ("border", "borders"),
        ] {
            if was.get(key) != is.get(key) && !out.contains(&words) {
                out.push(words);
            }
        }
        let words = |line: Option<&CellLine>| match line.map(|line| &line.content) {
            Some(Content::Text(words)) => words.clone(),
            _ => Words::default(),
        };
        let (was, is) = (words(before), words(after));
        if *was == *is && was != is {
            out.push(if was.links() == is.links() { "some words" } else { "links in the text" });
        }
        out
    }

    /// One cell before and after, as it shows it. Where that looks the same, as a person would type it.
    fn pair(
        &self,
        pos: CellPos,
        before: Option<&CellLine>,
        after: Option<&CellLine>,
        styles: &Styles,
    ) -> Value {
        let content = |line: Option<&CellLine>| line.map(|line| plain(&line.content));
        let blank = |content: Option<Content>| content.unwrap_or(Content::Blank);
        let show = |line: Option<&CellLine>| {
            line.map(|line| self.shown().as_typed(&line.content, self.format_of(line)))
                .unwrap_or_default()
        };
        let (mut was, mut is) = (self.drawn(before).0, self.drawn(after).0);
        if was == is {
            (was, is) = (show(before), show(after));
        }
        json!({
            "row": pos.row,
            "col": pos.col,
            "at": pos.to_string(),
            "before": was,
            "after": is,
            // Only how the cell looks is another one.
            "look": blank(content(before)) == blank(content(after)),
            "looks": self.looks(before, after, styles),
        })
    }

    /// What the open suggestions would do to one cell.
    pub fn suggested_at(&self, sheet: &str, at: At) -> Value {
        let pos = CellPos::new(at.row, at.col);
        let mut out = Vec::new();
        for open in self.session.suggestions() {
            let styles = self.styles_with(&open);
            for fit in &open.changes {
                let Change::Cells { sheet: on, ranges, before, after } = &fit.change else {
                    continue;
                };
                if on != sheet || !ranges.iter().any(|range| range.contains(pos)) {
                    continue;
                }
                let line = |cells: &SheetCells| cells.expand().get(&pos).cloned();
                let (before, after) = (line(before), line(after));
                if before == after {
                    continue;
                }
                let mut cell = self.pair(pos, before.as_ref(), after.as_ref(), &styles);
                cell["id"] = open.id.as_str().into();
                cell["key"] = fit.key.as_str().into();
                cell["reason"] = open.reason.as_str().into();
                cell["author"] = author(&open.author);
                cell["stale"] = fit.stale.clone().into();
                out.push(cell);
            }
        }
        out.into()
    }

    /// What suggestions would do to the numbers. It calculates a copy of the whole workbook.
    pub fn impact(&self, chosen: Vec<Chosen>) -> Result<Value, Refused> {
        let open = self.session.suggestions();
        let (impact, takes, stay) = self.session.preview_open(&open, &picks(chosen))?;
        // Each change already says so itself when it is out of date.
        let is_stale = |id: &str, key: &str| {
            let open = open.iter().find(|open| open.id == id);
            let fit = open.and_then(|open| open.changes.iter().find(|fit| fit.key == key));
            fit.is_some_and(|fit| fit.stale.is_some())
        };
        let stay = stay.iter().filter(|(id, key, _)| !is_stale(id, key)).map(|(_, _, why)| why);
        let stay: Vec<&String> = stay.collect();
        let named =
            |cells: &crate::suggest::Named| json!({ "first": cells.first, "count": cells.count });
        Ok(json!({
            "watched": moved(&impact.watched),
            "of": impact.of,
            "outputs": moved(&impact.outputs),
            "results": { "first": moved(&impact.results), "count": impact.results_count },
            "checks": named(&impact.checks),
            "errors": named(&impact.errors),
            "problem": impact.problem,
            "takes": takes,
            "stay": stay,
        }))
    }

    /// Takes suggestions or leaves them, as one step that undo takes back.
    pub fn settle(&mut self, chosen: Vec<Chosen>, take: bool) -> Result<Value, Refused> {
        let picks = picks(chosen);
        let open = self.session.suggestions();
        let sheet_of = |change: &Change| match change {
            Change::Cells { sheet, .. } | Change::Sheet { sheet, .. } => Some(sheet.clone()),
            Change::Other(Proposed::Arrange { sheet, .. }) => Some(sheet.clone()),
            Change::Other(_) => None,
        };
        let sheet = picks.iter().find_map(|pick| {
            let mut fits = open.iter().filter(|open| open.id == pick.id).flat_map(|o| &o.changes);
            match &pick.part {
                Part::Range(target) => Some(target.sheet.clone()),
                Part::Key(key) => sheet_of(&fits.find(|fit| fit.key == *key)?.change),
                Part::All => fits.find_map(|fit| sheet_of(&fit.change)),
            }
        });
        let settled: Settled =
            self.decide(sheet, |session, txn| session.settle(txn, &picks, take))?;
        let skipped = settled.skipped.iter().map(|(id, _, why)| json!({ "id": id, "why": why }));
        Ok(json!({
            "done": settled.done.len(),
            "skipped": skipped.collect::<Vec<_>>(),
            "moved": moved(&settled.moved),
        }))
    }

    /// How Claude's changes land from now on.
    pub fn set_mode(&mut self, mode: Mode) -> Result<(), Refused> {
        let mode = serde_json::to_value(mode).map_err(|e| Refused(e.to_string()))?;
        self.step(None, |draft| {
            draft.book.insert("mode".into(), mode);
            Ok(())
        })
    }

    /// Runs something of the session that writes, as one step.
    fn decide<R>(
        &mut self,
        sheet: Option<String>,
        act: impl FnOnce(&mut Session, &mut TransactionMut) -> Result<R, Refused>,
    ) -> Result<R, Refused> {
        let at = self.next;
        let (out, changed) = self.record(act)?;
        if changed {
            self.push_step(Step { sheet, at, of_claude: false });
        }
        Ok(out)
    }

    /// Runs something of the session that writes, and sends it. True when it changed anything.
    fn record<R>(
        &mut self,
        act: impl FnOnce(&mut Session, &mut TransactionMut) -> Result<R, Refused>,
    ) -> Result<(R, bool), Refused> {
        let mut txn = yrs::Transact::transact_mut_with(&self.doc, ORIGIN_PERSON);
        self.session.recorded = Some(Vec::new());
        let out = act(&mut self.session, &mut txn);
        let changes = self.session.recorded.take().unwrap_or_default();
        let out = out?;
        if changes.is_empty() {
            return Ok((out, false));
        }
        self.waiting.push_back(txn.encode_update_v1());
        drop(txn);
        self.note(changes, true);
        Ok((out, true))
    }

    /// Keeps hold of cells for a comment that is still being written.
    pub fn pin(&self, on: Vec<On>) -> Value {
        let pin = |on: On| {
            let axes = self.session.wire().axes(&on.sheet);
            let range = on.range.range();
            let corner = |pos: CellPos| (axes.rows.id(pos.row), axes.cols.id(pos.col));
            let (from, to) = (corner(range.start), corner(range.end));
            Pin { sheet: on.sheet, from, to, size: (range.rows(), range.cols()) }
        };
        json!(on.into_iter().map(pin).collect::<Vec<_>>())
    }

    /// Says something in the comments, and gives the thread's id and that of the new comment. Undo leaves
    /// comments alone: someone may have read them.
    pub fn say(&mut self, say: Say, now: Now) -> Result<(String, Option<String>), Refused> {
        let said = |session: &Session, thread: &str| -> Vec<String> {
            let talks = session.talks();
            let talk = talks.into_iter().find(|talk| talk.id == thread);
            talk.map(|t| t.thread.comments.into_iter().map(|c| c.id).collect()).unwrap_or_default()
        };
        let before = match &say {
            Say::Start { .. } => Vec::new(),
            Say::Reply { id, .. } | Say::Resolve { id, .. } => said(&self.session, id),
        };
        let stamp = now.stamp();
        let act = |session: &mut Session, txn: &mut TransactionMut| match say {
            Say::Start { on, text, to_claude } => {
                let gone = "The cells of this comment are not there any more. Select others.";
                let held = on.into_iter().map(|pin| {
                    let axes = session.wire().axes(&pin.sheet);
                    let rows = kept(&axes.rows, &pin.from.0, &pin.to.0, pin.size.0, MAX_ROWS)?;
                    let cols = kept(&axes.cols, &pin.from.1, &pin.to.1, pin.size.1, MAX_COLS)?;
                    let start = CellPos::new(rows.0, cols.0);
                    let range = CellRange::new(start, CellPos::new(rows.1, cols.1));
                    Some(Target { sheet: pin.sheet, range })
                });
                let on: Option<Vec<Target>> = held.collect();
                let on = on.ok_or_else(|| Refused(gone.into()))?;
                session.start_talk(txn, &on, &text, to_claude, &stamp)
            }
            Say::Reply { id, text } => {
                // The page says so beside the field, by the same rule.
                let with_claude = |c: &Comment| c.author.is_claude() || is_to_claude(c);
                let talk = session.talk(&id);
                let to_claude = talk.is_some_and(|t| t.thread.comments.iter().any(with_claude));
                session.reply(txn, &id, &text, to_claude, &stamp)?;
                Ok(id)
            }
            Say::Resolve { id, resolved } => {
                session.resolve(txn, &id, resolved)?;
                Ok(id)
            }
        };
        let thread = self.record(act)?.0;
        let new = said(&self.session, &thread).into_iter().find(|id| !before.contains(id));
        Ok((thread, new))
    }
}

fn thread_of(session: &Session, talk: &Talk) -> Value {
    let spots = talk.spots.iter().map(|spot| {
        let name = session.index(&spot.sheet).map(|_| session.sheet_name(&spot.sheet));
        match &spot.at {
            Some(at) => json!({
                "sheet": at.sheet,
                "range": Rect::of(at.range),
                "name": session.address(&at.sheet, at.range),
            }),
            None => json!({
                "gone": true,
                "name": match name {
                    Some(_) => session.address(&spot.sheet, spot.was),
                    None => spot.was.to_string(),
                },
            }),
        }
    });
    let said = talk.thread.comments.iter().filter(|c| !c.body.trim().is_empty());
    let comments = said.map(|c| {
        json!({
            "id": c.id,
            "author": author(&c.author),
            "body": c.body,
            "createdAt": c.created_at,
            "toClaude": crate::comments::is_to_claude(c),
        })
    });
    json!({
        "id": talk.id,
        "resolved": talk.thread.status == Status::Resolved,
        "waits": talk.needs_claude(),
        "spots": spots.collect::<Vec<_>>(),
        "comments": comments.collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::{input, page_on_doc, plan, suggest, suggest_with, sync_to};
    use super::*;
    use crate::Draft;

    fn all(id: &str) -> Vec<Chosen> {
        serde_json::from_value(json!([{ "id": id }])).unwrap()
    }

    fn sam(seed: u64) -> Now {
        Now { name: "Sam".into(), now: "2026-12-22T10:00:00Z".into(), chance: seed }
    }

    #[test]
    fn a_suggestion_shows_what_it_changes_and_undo_brings_it_back() {
        let (mut page, doc) = plan();
        let id = suggest(&mut page, &doc, "A3 7  @input");
        let review = page.review();
        let [change] = &review["suggestions"][0]["changes"].as_array().unwrap()[..] else {
            panic!("{review}")
        };
        assert_eq!((&change["place"], &change["more"]), (&json!("Plan!A3"), &json!(0)));
        assert_eq!(change["ranges"][0], json!({"top": 3, "left": 1, "bottom": 3, "right": 1}));
        let cell = &change["cells"][0];
        assert_eq!((&cell["before"], &cell["after"]), (&json!("2"), &json!("7")));
        assert_eq!(change["drawn"], json!([[3, 1, "7", true]]));
        // It is written with the name that files had before.
        assert_eq!(review["suggestions"][0]["author"], json!({ "name": "AI", "claude": true }));

        let there = page.suggested_at("plan", At { row: 3, col: 1 });
        assert_eq!((&there[0]["id"], &there[0]["after"]), (&json!(id), &json!("7")));
        assert_eq!(page.suggested_at("plan", At { row: 4, col: 1 }), json!([]));

        let out = page.settle(all(&id), true).unwrap();
        assert_eq!((&out["done"], input(&page, "plan", "A3")), (&json!(1), "7".into()));
        assert_eq!(page.review()["suggestions"], json!([]));
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!(input(&page, "plan", "A3"), "2");
        assert_eq!(page.review()["suggestions"][0]["id"], json!(id));
        page.redo();
        assert_eq!(input(&page, "plan", "A3"), "7");
        assert!(page.settle(all(&id), true).unwrap_err().0.contains("no open suggestion"));
    }

    #[test]
    fn a_suggestion_for_how_words_look_is_no_other_text() {
        let (mut page, doc) = plan();
        suggest_with(&mut page, &doc, |draft| {
            let (cells, _) = SheetCells::read("# sheet: S\nA1 md\"**Rent** due\"\n");
            draft
                .sheet("plan")
                .unwrap()
                .put(CellPos::new(9, 1), cells.cells.values().next().cloned());
        });
        let there = page.suggested_at("plan", At { row: 9, col: 1 });
        assert_eq!((&there[0]["look"], &there[0]["after"]), (&json!(false), &json!("Rent due")));
        let id = page.review()["suggestions"][0]["id"].as_str().unwrap().to_string();
        page.settle(all(&id), true).unwrap();
        suggest_with(&mut page, &doc, |draft| {
            let (cells, _) = SheetCells::read("# sheet: S\nA1 md\"Rent *due*\"\n");
            draft
                .sheet("plan")
                .unwrap()
                .put(CellPos::new(9, 1), cells.cells.values().next().cloned());
        });
        let there = page.suggested_at("plan", At { row: 9, col: 1 });
        assert_eq!((&there[0]["look"], &there[0]["looks"]), (&json!(true), &json!(["some words"])));
    }

    #[test]
    fn a_suggestion_names_what_a_style_of_its_own_changes() {
        let (mut page, doc) = plan();
        suggest_with(&mut page, &doc, |draft| {
            let own = json!({ "loud": { "bold": true, "fill": "#ffff00" } });
            draft.part("styles.json").insert("styles".into(), own);
            let (cells, _) = SheetCells::read("# sheet: S\nA3 2  @input style:loud\n");
            for (pos, line) in &cells.cells {
                draft.sheet("plan").unwrap().put(*pos, Some(line.clone()));
            }
        });
        let there = page.suggested_at("plan", At { row: 3, col: 1 });
        assert_eq!(there[0]["looks"], json!(["bold", "fill color"]), "{there}");
    }

    #[test]
    fn a_deletion_counts_every_filled_cell_and_none_that_only_has_a_look() {
        let plan = "# sheet: Plan\nA1 1\nC1 =A1  fill:C1:C50\nC60  @input\n";
        let mut room = arrange::tests::with(plan);
        let args = json!({ "sheet": "Plan", "action": "delete", "columns": "C" });
        room.make(arrange::edit_rows, "suggest", args);
        let review = page_on_doc(&room.doc).review();
        assert_eq!(review["suggestions"][0]["changes"][0]["removes"], 50, "{review}");
    }

    #[test]
    fn deleted_rows_wait_with_what_they_hold_and_undo_brings_them_back() {
        let mut room = arrange::tests::room();
        let args = json!({ "sheet": "Plan", "action": "delete", "rows": 3 });
        let out = room.make(arrange::edit_rows, "suggest", args);
        let id = out["suggestion"].as_str().unwrap().to_string();
        let mut page = page_on_doc(&room.doc);
        let was = input(&page, "plan", "A4");
        let review = page.review();
        let change = &review["suggestions"][0]["changes"][0];
        assert_eq!(change["place"], "Deleting row 3 of Plan", "{review}");
        assert_eq!((&change["sheet"], &change["whole"]), (&json!("plan"), &json!(true)));
        assert_eq!(change["ranges"][0]["top"], 3);
        assert!(change["removes"].as_u64().unwrap() > 0, "{change}");
        page.settle(all(&id), true).unwrap();
        assert_eq!(input(&page, "plan", "A3"), was);
        assert_eq!(page.undo().as_deref(), Some("plan"));
        assert_eq!(input(&page, "plan", "A4"), was);
        assert_eq!(page.review()["suggestions"][0]["id"], json!(id));
    }

    #[test]
    fn a_part_of_a_suggestion_can_be_taken() {
        let (mut page, doc) = plan();
        let id = suggest(&mut page, &doc, "A3 7  @input\nA4 8  @input");
        let part = json!([{ "id": id, "range": { "sheet": "plan",
            "range": { "top": 4, "left": 1, "bottom": 4, "right": 1 } } }]);
        page.settle(serde_json::from_value(part).unwrap(), true).unwrap();
        assert_eq!(
            (input(&page, "plan", "A3"), input(&page, "plan", "A4")),
            ("2".into(), "8".into())
        );
        page.settle(all(&id), false).unwrap();
        assert_eq!(page.review()["suggestions"], json!([]));
        assert_eq!(input(&page, "plan", "A3"), "2");
    }

    /// The key of the one change of the open suggestions that is on a sheet or has a title.
    fn key(page: &Page, place: &str) -> Value {
        let review = page.review();
        let open = review["suggestions"].as_array().unwrap().iter();
        let mut keys = open.flat_map(|open| {
            let changes = open["changes"].as_array().unwrap().iter();
            let on = changes.filter(|change| change["place"].as_str().unwrap().contains(place));
            on.map(|change| json!([{ "id": open["id"], "key": change["key"] }]))
        });
        keys.next().unwrap_or_else(|| panic!("{review}"))
    }

    fn put(draft: &mut Draft, sheet: &str, line: &str) {
        let (cells, _) = SheetCells::read(&format!("# sheet: S\n{line}\n"));
        for (pos, line) in &cells.cells {
            draft.sheet(sheet).unwrap().put(*pos, Some(line.clone()));
        }
    }

    #[test]
    fn undo_goes_to_the_sheet_of_the_change_that_was_taken() {
        let (mut page, doc) = plan();
        suggest_with(&mut page, &doc, |draft| {
            put(draft, "plan", "A3 7  @input");
            put(draft, "costs", "A4 7  @input");
        });
        let one = serde_json::from_value(key(&page, "Costs!")).unwrap();
        assert_eq!(page.settle(one, true).unwrap()["done"], json!(1));
        assert_eq!(page.undo().as_deref(), Some("costs"));
    }

    #[test]
    fn a_change_that_waits_for_another_says_so_before_it_is_taken() {
        let (mut page, doc) = plan();
        suggest_with(&mut page, &doc, |draft| {
            let names = draft.book.get_mut("names").unwrap().as_array_mut().unwrap();
            names.push(json!({ "name": "Rate", "ref": "Plan!$A$3" }));
        });
        suggest_with(&mut page, &doc, |draft| put(draft, "plan", "D1 =A2*Rate"));
        let one = || serde_json::from_value(key(&page, "Plan!D1")).unwrap();
        let impact = page.impact(one()).unwrap();
        assert_eq!(impact["takes"], json!(0), "{impact}");
        assert!(impact["stay"][0].as_str().unwrap().contains("Rate"), "{impact}");
        let all: Vec<Value> = page.review()["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|open| json!({ "id": open["id"] }))
            .collect();
        let impact = page.impact(serde_json::from_value(json!(all)).unwrap()).unwrap();
        assert_eq!((&impact["takes"], &impact["stay"]), (&json!(2), &json!([])));
    }

    #[test]
    fn a_person_sets_how_changes_land() {
        let (mut page, _) = plan();
        assert_eq!(page.review()["mode"], "auto");
        page.set_mode(Mode::Suggest).unwrap();
        assert_eq!(page.review()["mode"], "suggest");
        page.undo();
        assert_eq!(page.review()["mode"], "auto");
    }

    #[test]
    fn a_person_asks_answers_and_resolves_and_undo_leaves_it() {
        let (mut page, doc) = plan();
        page.apply("plan", super::super::tests::typed("A3", "5")).unwrap();
        let on = json!([
            { "sheet": "plan", "range": { "top": 2, "left": 2, "bottom": 3, "right": 2 } }]);
        let on = page.pin(serde_json::from_value(on).unwrap());
        // Rows that come in while the comment is written move its cells along.
        let row = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", serde_json::from_value(row).unwrap()).unwrap();
        let start = json!({"type": "start", "text": "Why so low?", "toClaude": true, "on": on});
        let (id, first) = page.say(serde_json::from_value(start).unwrap(), sam(1)).unwrap();
        let thread = page.review()["threads"][0].clone();
        assert_eq!(
            (&thread["waits"], &thread["spots"][0]["name"]),
            (&json!(true), &json!("Plan!B3:B4"))
        );
        assert_eq!(thread["comments"][0]["author"], json!({ "name": "Sam", "claude": false }));

        // Undo takes back the rows and the typing, not the words.
        page.undo();
        page.undo();
        assert_eq!(page.review()["threads"][0]["id"], json!(id));
        assert_eq!(input(&page, "plan", "A3"), "2");

        // A whole column stays one when rows come in, also while the comment is written.
        let on = json!([{ "sheet": "plan",
            "range": { "top": 1, "left": 1, "bottom": MAX_ROWS, "right": 1 } }]);
        let on = page.pin(serde_json::from_value(on).unwrap());
        let row = json!([{"type": "insert", "axis": "row", "at": 1, "count": 1}]);
        page.apply("plan", serde_json::from_value(row).unwrap()).unwrap();
        let start = json!({"type": "start", "text": "All", "toClaude": false, "on": on});
        let whole = page.say(serde_json::from_value(start).unwrap(), sam(9)).unwrap().0;
        assert_eq!(page.session.talk(&whole).unwrap().spots.len(), 1);

        let reply = Say::Reply { id: id.clone(), text: "Never mind".into() };
        let second = page.say(reply, sam(2)).unwrap().1;
        assert!(first.is_some() && second.is_some() && first != second);
        // The page says beside the field that such a reply goes to Claude, and that this one does not.
        let last = |page: &Page, id: &str| page.session.talk(id).unwrap().thread.comments.pop();
        assert!(last(&page, &id).unwrap().to_claude);
        page.say(Say::Reply { id: whole.clone(), text: "Same".into() }, sam(5)).unwrap();
        assert!(!last(&page, &whole).unwrap().to_claude);
        let resolved = page.say(Say::Resolve { id: id.clone(), resolved: true }, sam(3)).unwrap();
        assert_eq!(resolved, (id.clone(), None));
        sync_to(&mut page, &doc);
        let thread = page.review()["threads"][0].clone();
        assert_eq!((&thread["resolved"], &thread["waits"]), (&json!(true), &json!(false)));
        assert_eq!(thread["comments"].as_array().unwrap().len(), 2);
        let empty = Say::Reply { id, text: " ".into() };
        assert!(page.say(empty, sam(4)).is_err());
    }
}
