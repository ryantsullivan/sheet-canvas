//! Walkthroughs: Claude lights up cells, charts or tiles one stop at a time, with a few words on each,
//! and the person steps through them on the page. One is shown from the root map `walk`, which is no part
//! of the files. One with a name is kept as well, in `walkthroughs/<id>.json`, for anyone to take later.

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_model::files::{WalkStop, Walkthrough};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};
use yrs::TransactionMut;

use crate::board;
use crate::build::{given, read_args};
use crate::chart;
use crate::comments::kept as left;
use crate::page::Rect;
use crate::route::not_approved;
use crate::session::{Refused, Session};
use crate::suggest::Stamp;
use crate::target::{self, Target};
use crate::wire::{self, Change};

const FOLDER: &str = "walkthroughs/";
/// The key of the walkthrough that shows now.
const NOW: &str = "now";
const MOST_STOPS: usize = 30;
const MOST_WORDS: usize = 600;
const MOST_LIT: usize = 12;

pub(crate) fn file(id: &str) -> String {
    format!("{FOLDER}{id}.json")
}

/// A piece of what a stop says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    Plain(&'a str),
    /// `[words](place)`.
    Cells {
        words: &'a str,
        place: &'a str,
    },
}

/// Takes apart what a stop says. A sheet's name in quotes can have a bracket in it.
pub(crate) fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(open) = text[at..].find('[').map(|i| at + i) {
        at = open + 1;
        let Some(middle) = text[at..].find("](").map(|i| at + i) else { break };
        // The nearest bracket before it, so that another one earlier stays as it is.
        let open = text[open..middle].rfind('[').map_or(open, |i| open + i);
        let start = middle + 2;
        let (in_quotes, mut open_quote) = (text[start..].starts_with('\''), false);
        // A column's name can have a bracket as well, as in `Trips[Revenue (USD)]`.
        let mut in_column = false;
        let end = text[start..].find(|c| {
            open_quote ^= in_quotes && c == '\'';
            if !open_quote && matches!(c, '[' | ']') {
                in_column = c == '[';
            }
            c == ')' && !open_quote && !in_column
        });
        let Some(end) = end.map(|i| start + i) else { continue };
        let (words, place) = (&text[open + 1..middle], text[start..end].trim());
        if words.trim().is_empty() || place.is_empty() {
            continue;
        }
        if open > from {
            out.push(Piece::Plain(&text[from..open]));
        }
        out.push(Piece::Cells { words, place });
        (from, at) = (end + 1, end + 1);
    }
    if from < text.len() {
        out.push(Piece::Plain(&text[from..]));
    }
    out
}

/// What a stop says with its places written anew. Words whose place is gone stay as words.
pub(crate) fn with_places(text: &str, to: impl Fn(&str) -> Option<String>) -> String {
    let piece = |piece| match piece {
        Piece::Plain(text) => text.to_string(),
        Piece::Cells { words, place } => match to(place) {
            Some(place) => format!("[{words}]({place})"),
            None => words.to_string(),
        },
    };
    pieces(text).into_iter().map(piece).collect()
}

/// Whether a stop names a chart or a tile, which keep their ids wherever cells go.
pub(crate) fn is_shown(text: &str) -> bool {
    text.starts_with("chart:") || text.starts_with("tile:")
}

/// Whether a text is cells by their address, on whatever sheet.
fn is_address(text: &str) -> bool {
    target::split(text).is_some_and(|(_, rest)| target::range(rest).is_some())
}

/// What a stop lights up.
#[derive(Clone, Debug, PartialEq)]
enum Lit {
    Cells(Target),
    Chart { sheet: String, id: String },
    Tile { sheet: String, id: String },
}

impl Lit {
    fn sheet(&self) -> &str {
        match self {
            Self::Cells(at) => &at.sheet,
            Self::Chart { sheet, .. } | Self::Tile { sheet, .. } => sheet,
        }
    }
}

/// The corners of a range, by the ids of its sheet, rows and columns. Cells keep them when rows go in.
fn corners(session: &Session, at: &Target) -> Value {
    let axes = session.wire().axes(&at.sheet);
    let CellRange { start, end } = at.range;
    // With its size, for when one of the corners goes.
    json!([
        at.sheet,
        axes.rows.id(start.row),
        axes.cols.id(start.col),
        axes.rows.id(end.row),
        axes.cols.id(end.col),
        at.range.rows(),
        at.range.cols(),
    ])
}

/// Where such corners are now.
fn at_corners(session: &Session, corners: &Value) -> Option<Target> {
    let (sheet, top, first, bottom, last, rows, cols): (
        String,
        String,
        String,
        String,
        String,
        _,
        _,
    ) = serde_json::from_value(corners.clone()).ok()?;
    session.index(&sheet)?;
    let axes = session.wire().axes(&sheet);
    let rows = left(&axes.rows, &top, &bottom, rows, MAX_ROWS)?;
    let cols = left(&axes.cols, &first, &last, cols, MAX_COLS)?;
    let range = CellRange::new(CellPos::new(rows.0, cols.0), CellPos::new(rows.1, cols.1));
    Some(Target { sheet, range })
}

/// Reads the places of a walkthrough: by the corners it holds, where it does.
struct Places<'a> {
    session: &'a Session,
    corners: Option<&'a Json<String, Value>>,
}

impl Places<'_> {
    fn cells(&self, text: &str) -> Result<Target, Refused> {
        let gone = || Refused(format!("{text} is not in this workbook any more."));
        let held = self.corners.and_then(|all| all.get(text));
        let held = held.map(|corners| at_corners(self.session, corners).ok_or_else(gone));
        match held {
            Some(held) if is_address(text) => held,
            // A name that is called something else now still had its cells.
            Some(held) => self.named(text).or(held),
            None => self.named(text),
        }
    }

    fn named(&self, text: &str) -> Result<Target, Refused> {
        match text {
            // The rows of a table's column, such as `Stations[Bikes]`.
            _ if text.ends_with(']') => chart::cells(self.session, text),
            _ => target::resolve(self.session, text),
        }
    }

    fn lit(&self, text: &str) -> Result<Lit, Refused> {
        let session = self.session;
        let gone = || Refused(format!("`{text}` is not in this workbook."));
        let lit = if let Some(id) = text.strip_prefix("chart:") {
            let part = session.files().parts.get(&format!("charts/{id}.json")).ok_or_else(gone)?;
            let on = part.get("place").and_then(|place| place.get("sheet")).and_then(Value::as_str);
            match on.filter(|sheet| session.index(sheet).is_some()) {
                Some(sheet) => Lit::Chart { sheet: sheet.into(), id: id.into() },
                // One that floats nowhere can be on a dashboard.
                None => tile_of(session, id).ok_or_else(|| {
                    Refused(format!("The chart `{id}` is on no sheet and no dashboard."))
                })?,
            }
        } else if let Some(place) = text.strip_prefix("tile:") {
            let (sheet, id) = place.split_once('/').ok_or_else(|| {
                Refused(format!(
                    "`{text}` needs a sheet and a tile, such as tile:dashboard/revenue."
                ))
            })?;
            let sheet = target::sheet(session, sheet)?;
            if !tiles(session, &sheet).iter().any(|(own, _)| own == id) {
                return Err(gone());
            }
            Lit::Tile { sheet, id: id.into() }
        } else {
            Lit::Cells(self.cells(text)?)
        };
        if session.is_hidden(lit.sheet()) {
            let name = session.sheet_name(lit.sheet());
            return Err(Refused(format!("{text} is on {name}, a sheet that is hidden.")));
        }
        Ok(lit)
    }

    /// All that a stop lights, which is on one sheet.
    fn all_lit(&self, at: &[String]) -> Result<Vec<Lit>, Refused> {
        let lit: Vec<Lit> = at.iter().map(|text| self.lit(text)).collect::<Result<_, _>>()?;
        let tile = |lit: &Lit| matches!(lit, Lit::Tile { .. });
        let first = lit.first().map(|first| (first.sheet(), tile(first)));
        if lit.iter().any(|one| Some((one.sheet(), tile(one))) != first) {
            return Err(Refused(
                "What one stop lights has to be on one sheet, and either tiles or cells. Make a stop for \
                 each."
                    .into(),
            ));
        }
        Ok(lit)
    }
}

/// The tiles of a dashboard with the chart that each shows.
fn tiles(session: &Session, sheet: &str) -> Vec<(String, Option<String>)> {
    let part = session.files().parts.get(&format!("dashboards/{sheet}.json"));
    let tiles = part.and_then(|part| part.get("tiles")?.as_array()).into_iter().flatten();
    let text = |tile: &Value, key: &str| Some(tile.get(key)?.as_str()?.to_string());
    tiles.filter_map(|tile| Some((text(tile, "id")?, text(tile, "chart")))).collect()
}

fn tile_of(session: &Session, chart: &str) -> Option<Lit> {
    let boards = session.order().iter().filter(|id| board::has(session, id));
    let mut all =
        boards.flat_map(|sheet| tiles(session, sheet).into_iter().map(move |tile| (sheet, tile)));
    let (sheet, (id, _)) = all.find(|(_, (_, shows))| shows.as_deref() == Some(chart))?;
    Some(Lit::Tile { sheet: sheet.clone(), id })
}

/// A place as a file has it: a name or a table by its name, which still means the same when it grows,
/// and cells by their address.
fn spelled(session: &Session, text: &str, at: &Target) -> String {
    let text = text.trim();
    let is_range = is_address(text);
    let named = || {
        let lower = text.to_lowercase();
        text.ends_with(']')
            || matches!(target::named(session, text), Ok(Some(_)))
            || session.named_tables().iter().any(|table| table.name.to_lowercase() == lower)
    };
    if !is_range && named() { text.to_string() } else { session.address(&at.sheet, at.range) }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WalkThrough {
    stops: Option<Vec<Stop>>,
    #[serde(default, deserialize_with = "given")]
    name: Option<Option<String>>,
    #[serde(default)]
    remove: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    at: Lights,
    say: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Lights {
    One(String),
    Some(Vec<String>),
}

/// A stop that Claude gives, checked against the workbook and spelled as a file has it. `corners` gets
/// those of its cells.
fn checked(
    session: &Session,
    stop: Stop,
    corners_of: &mut Json<String, Value>,
) -> Result<WalkStop, Refused> {
    let places = Places { session, corners: None };
    let at = match stop.at {
        Lights::One(at) => vec![at],
        Lights::Some(at) => at,
    };
    if at.is_empty() || at.len() > MOST_LIT {
        return Err(Refused(format!("`at` names 1 to {MOST_LIT} places.")));
    }
    let say = stop.say.trim();
    if say.is_empty() || say.chars().count() > MOST_WORDS {
        return Err(Refused(format!("`say` is 1 to {MOST_WORDS} characters.")));
    }
    let mut spell = |text: &str, at: &Target| {
        let text = spelled(session, text, at);
        corners_of.insert(text.clone(), corners(session, at));
        text
    };
    let at: Vec<String> = at.iter().map(|text| text.trim().to_string()).collect();
    let lit = places.all_lit(&at)?;
    let at = at.iter().zip(&lit).map(|(text, lit)| match lit {
        Lit::Cells(at) => spell(text, at),
        // By its sheet's id, since the sheet can get another name.
        Lit::Tile { sheet, id } if text.starts_with("tile:") => format!("tile:{sheet}/{id}"),
        _ => text.clone(),
    });
    let at = at.collect();
    let mut wrong = None;
    let mut to = |place: &str| match places.cells(place) {
        Ok(at) => Some(spell(place, &at)),
        Err(why) => {
            wrong.get_or_insert(why);
            None
        }
    };
    let mut out = String::new();
    for piece in pieces(say) {
        match piece {
            Piece::Plain(text) => out.push_str(text),
            Piece::Cells { words, place } => {
                let place = to(place).unwrap_or_default();
                out.push_str(&format!("[{words}]({place})"));
            }
        }
    }
    match wrong {
        Some(why) => Err(why),
        None => Ok(WalkStop { at, say: out, other: Default::default() }),
    }
}

/// Shows a walkthrough on the page, and keeps, shows again or removes one with a name.
pub fn walk_through(
    session: &mut Session,
    txn: &mut TransactionMut,
    stamp: &Stamp,
    args: Value,
) -> Result<Value, Refused> {
    let WalkThrough { stops, name, remove } = read_args(args)?;
    session.sync_in(txn);
    let name = name.flatten().map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
    if let Some(name) = &name
        && name.chars().count() > 100
    {
        return Err(Refused("A walkthrough's name is at most 100 characters.".into()));
    }
    let found = name.as_ref().and_then(|name| {
        let lower = name.to_lowercase();
        kept(session).into_iter().find(|(_, walk)| walk.name.to_lowercase() == lower)
    });
    let missing = |name: &str| {
        let all: Vec<String> = kept(session).into_iter().map(|(_, walk)| walk.name).collect();
        Refused(match all.is_empty() {
            true => format!("There is no walkthrough `{name}`. Give its `stops` to make it."),
            false => {
                format!("There is no walkthrough `{name}`. The workbook has {}.", all.join(", "))
            }
        })
    };
    if remove {
        let (Some(name), None) = (&name, &stops) else {
            return Err(Refused("Give `remove` alone with the walkthrough's `name`.".into()));
        };
        let (id, _) = found.ok_or_else(|| missing(name))?;
        not_approved(session)?;
        let version = session.version();
        session.edit(
            txn,
            &version,
            |_| Ok(vec![]),
            |draft| {
                draft.drop_part(&file(&id));
                Ok(())
            },
        )?;
        session.sign(txn);
        return Ok(json!({ "version": session.version(), "removed": name }));
    }
    let mut now = json!({ "id": stamp.id('w', |_| false) });
    let count = match (stops, &name) {
        (None, None) => {
            return Err(Refused(
                "Give `stops`, or the `name` of a walkthrough that is kept.".into(),
            ));
        }
        (None, Some(name)) => {
            let (id, walk) = found.ok_or_else(|| missing(name))?;
            now["kept"] = id.into();
            walk.stops.len()
        }
        (Some(stops), name) => {
            if stops.is_empty() || stops.len() > MOST_STOPS {
                return Err(Refused(format!("A walkthrough has 1 to {MOST_STOPS} stops.")));
            }
            let mut corners = Json::new();
            let mut read = Vec::new();
            for (n, stop) in stops.into_iter().enumerate() {
                let stop = checked(session, stop, &mut corners);
                read.push(stop.map_err(|Refused(why)| Refused(format!("Stop {}: {why}", n + 1)))?);
            }
            let count = read.len();
            match name {
                Some(name) => {
                    not_approved(session)?;
                    let taken = |id: &str| session.files().parts.contains_key(&file(id));
                    let id = found.map_or_else(|| target::new_id(name, taken), |(id, _)| id);
                    let version = session.version();
                    session.edit(
                        txn,
                        &version,
                        |_| Ok(vec![]),
                        |draft| {
                            let part = draft.part(&file(&id));
                            part.insert("name".into(), name.as_str().into());
                            part.insert("stops".into(), json!(read));
                            Ok(())
                        },
                    )?;
                    session.sign(txn);
                    now["kept"] = id.into();
                }
                None => {
                    now["stops"] = json!(read);
                    now["corners"] = corners.into();
                }
            }
            count
        }
    };
    session.show_walk(txn, now);
    let mut out = json!({ "version": session.version(), "stops": count });
    if let Some(name) = name {
        out["name"] = name.into();
    }
    Ok(out)
}

/// The walkthroughs that the workbook keeps, by their names. One that does not read is left out, and is
/// told of where the files are read.
pub fn kept(session: &Session) -> Vec<(String, Walkthrough)> {
    let parts = session.files().parts.iter().filter_map(|(path, value)| {
        let id = path.strip_prefix(FOLDER)?.strip_suffix(".json")?;
        Some((id.to_string(), serde_json::from_value(value.clone()).ok()?))
    });
    let mut all: Vec<(String, Walkthrough)> = parts.collect();
    all.sort_by_key(|(_, walk)| walk.name.to_lowercase());
    all
}

/// What the page shows: the walkthrough that Claude gave last, and those that are kept.
pub fn shown(session: &Session) -> Value {
    let kept = kept(session);
    let now = session.walk().and_then(|now| {
        let id = now.get("id")?.as_str()?;
        if let Some(own) = now.get("kept") {
            let (_, walk) = kept.iter().find(|(id, _)| own == id.as_str())?;
            let mut shown = shown_walk(session, id, Some(&walk.name), &walk.stops, None);
            shown["kept"] = own.clone();
            return Some(shown);
        }
        let stops: Vec<WalkStop> = serde_json::from_value(now.get("stops")?.clone()).ok()?;
        Some(shown_walk(session, id, None, &stops, now.get("corners").and_then(Value::as_object)))
    });
    let kept = kept.iter().map(|(id, walk)| {
        let mut shown = shown_walk(session, id, Some(&walk.name), &walk.stops, None);
        shown["kept"] = id.as_str().into();
        shown
    });
    json!({ "now": now, "kept": kept.collect::<Vec<_>>() })
}

fn shown_walk(
    session: &Session,
    id: &str,
    name: Option<&str>,
    stops: &[WalkStop],
    corners: Option<&Json<String, Value>>,
) -> Value {
    let places = Places { session, corners };
    let stops = stops.iter().map(|stop| shown_stop(&places, stop));
    json!({ "id": id, "name": name, "stops": stops.collect::<Vec<_>>() })
}

fn shown_stop(places: &Places, stop: &WalkStop) -> Value {
    let session = places.session;
    let say = pieces(&stop.say).into_iter().map(|piece| match piece {
        Piece::Plain(text) => json!(text),
        Piece::Cells { words, place } => match places.cells(place) {
            Ok(at) => {
                let one = at.range.start == at.range.end;
                json!({
                    "words": words,
                    "address": session.address(&at.sheet, at.range),
                    "value": one.then(|| session.shown(&at.sheet, at.range.start).text),
                })
            }
            Err(_) => json!(words),
        },
    });
    let mut out = json!({ "say": say.collect::<Vec<_>>() });
    match places.all_lit(&stop.at) {
        Ok(lit) => {
            out["sheet"] = lit.first().map(Lit::sheet).into();
            out["lit"] = lit.iter().map(|lit| shown_lit(session, lit)).collect();
        }
        Err(Refused(why)) => {
            out["lit"] = json!([]);
            out["gone"] = why.into();
        }
    }
    out
}

fn shown_lit(session: &Session, lit: &Lit) -> Value {
    match lit {
        Lit::Cells(at) => {
            json!({ "range": Rect::of(at.range), "label": session.address(&at.sheet, at.range) })
        }
        Lit::Chart { id, .. } => {
            let part = session.files().parts.get(&format!("charts/{id}.json"));
            let title = part.and_then(|part| part.get("title")?.as_str());
            json!({ "chart": id, "label": title.unwrap_or(id) })
        }
        Lit::Tile { sheet, id } => json!({ "tile": id, "label": tile_label(session, sheet, id) }),
    }
}

/// What a person calls a tile: its title, or that of its chart.
fn tile_label(session: &Session, sheet: &str, id: &str) -> String {
    let board = board::board(session, sheet, &Default::default()).ok();
    let tile = board.and_then(|board| board.tiles.into_iter().find(|tile| tile.id == id));
    let title = tile.and_then(|tile| tile.title).map(|title| title.text);
    title.filter(|title| !title.trim().is_empty()).unwrap_or_else(|| id.to_string())
}

impl Session {
    /// Puts a walkthrough in the place of the last one. It is nothing that the workbook holds, so its
    /// version stays.
    fn show_walk(&mut self, txn: &mut TransactionMut, now: Value) {
        let before = self.wire().get(wire::WALK, NOW).cloned();
        let after = Some(now.to_string());
        self.write_aside(txn, &[Change { map: wire::WALK.into(), key: NOW.into(), before, after }]);
    }

    fn walk(&self) -> Option<Value> {
        serde_json::from_str(self.wire().get(wire::WALK, NOW)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_stop_says_comes_apart_at_its_cells() {
        let cells = |words, place| Piece::Cells { words, place };
        assert_eq!(pieces("Only words."), [Piece::Plain("Only words.")]);
        assert_eq!(
            pieces("The [margin](Plan!B4) is [low]( Low )."),
            [
                Piece::Plain("The "),
                cells("margin", "Plan!B4"),
                Piece::Plain(" is "),
                cells("low", "Low"),
                Piece::Plain("."),
            ]
        );
        assert_eq!(
            pieces("[one]('Costs (new)'!B2)(x)"),
            [cells("one", "'Costs (new)'!B2"), Piece::Plain("(x)")]
        );
        assert_eq!(
            pieces("[sum](Trips[Revenue (USD)]) (all)"),
            [cells("sum", "Trips[Revenue (USD)]"), Piece::Plain(" (all)")]
        );
        assert_eq!(pieces("[a] and [b](C1)"), [Piece::Plain("[a] and "), cells("b", "C1")]);
        for text in ["[a](", "[](B2)", "[a]()", "a](B2)", "[a] (B2)", "[é](", "['](')"] {
            assert_eq!(pieces(text), [Piece::Plain(text)], "{text}");
        }
        assert_eq!(pieces(""), []);
    }

    #[test]
    fn places_are_written_anew_and_words_stay() {
        let to = |place: &str| (place != "B1").then(|| format!("{place}0"));
        assert_eq!(with_places("[a](B1) and [é](B2).", to), "a and [é](B20).");
    }
}
