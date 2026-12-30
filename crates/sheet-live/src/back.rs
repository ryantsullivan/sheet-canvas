//! Taking a change back around what others did since: theirs stays, and what comes back reads the cells
//! where they are now. The page does it with a person's steps and with Claude's last change, and Claude's
//! own tool with what Claude changed itself.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_model::{CellPos, CellRange};
use yrs::TransactionMut;

use crate::build::{Done, MOST_ANSWERED, answer, errors, read_args, refuse};
use crate::comments::shown_name;
use crate::route::{not_approved, sheet_under};
use crate::session::{Made, Session, rectangles};
use crate::suggest::Pick;
use crate::target::Target;
use crate::wire::{self, Axes, Change, PARTS, Wins, Wire, sheet_of};

const STYLES: &str = "styles.json";

/// What it takes to go back.
pub(crate) enum Around {
    /// There is nothing left to change.
    Nothing,
    /// Others built on it, so all of it stays.
    Stays,
    /// `kept` says that some of it stays, since others changed that too.
    Changes { changes: Vec<Change>, kept: bool },
}

fn backwards(changes: &[Change]) -> Vec<Change> {
    let back = |change: &Change| Change {
        before: change.after.clone(),
        after: change.before.clone(),
        ..change.clone()
    };
    changes.iter().map(back).collect()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UndoChange {
    version: Option<String>,
    suggestion: Option<String>,
}

/// Takes back what Claude did: a change that it made itself, by the version that came with it, or a
/// suggestion of its own that is still open.
pub fn undo_change(session: &mut Session, txn: &mut TransactionMut, args: Value) -> Done {
    let args: UndoChange = read_args(args)?;
    session.sync_in(txn);
    match (args.version, args.suggestion) {
        (Some(version), None) => undo(session, txn, &version),
        (None, Some(id)) => withdraw(session, txn, &id),
        _ => refuse("Give the `version` that came with the change, or the id of a `suggestion`."),
    }
}

fn withdraw(session: &mut Session, txn: &mut TransactionMut, id: &str) -> Done {
    let open = session.suggestions();
    let Some(open) = open.iter().find(|open| open.id == id) else {
        return refuse(format!(
            "There is no open suggestion `{id}`. Once it is accepted, only the person can undo it."
        ));
    };
    if !open.author.is_claude() {
        return refuse(format!(
            "`{id}` is a suggestion of {}, not yours.",
            shown_name(&open.author)
        ));
    }
    let places: Vec<String> =
        open.changes.iter().map(|fit| fit.change.place(session)).take(MOST_ANSWERED).collect();
    session.settle(txn, &[Pick::all(id)], false)?;
    Ok(json!({ "version": session.version(), "withdrawn": places }))
}

fn undo(session: &mut Session, txn: &mut TransactionMut, version: &str) -> Done {
    not_approved(session)?;
    let made = session.made();
    let Some(at) = made.iter().rposition(|made| made.version.as_deref() == Some(version)) else {
        return refuse(format!(
            "There is no change `{version}` of yours to take back. Give the `version` that came with a \
             change you made directly and have not taken back since. After a restart only the person can \
             undo it."
        ));
    };
    let later = made.iter().skip(at + 1).filter(|made| !made.undoes && !made.changes.is_empty());
    let later: Vec<&str> = later.filter_map(|made| made.version.as_deref()).collect();
    if let Some(last) = later.last() {
        return refuse(format!(
            "You made {} after that one, which may build on it. Take the last one back first: \
             `{last}`.",
            if later.len() == 1 { "a change" } else { "changes" },
        ));
    }
    if made[at].changes.is_empty() {
        session.made().remove(at);
        return refuse(
            "Nothing was changed: your last write with this version wrote nothing, as all of it was there \
             already. The change before it has the same version. Give it once more only to take that \
             one back.",
        );
    }
    let made = std::mem::take(session.made());
    let since = made.iter().skip(at + 1).rev().map(|made| &*made.changes);
    let around = around(session, &made[at].changes, since, at + 1 == made.len(), false);
    let moved = made[at].changes.iter().any(is_moves);
    *session.made() = made;
    let (mut changes, kept) = match around {
        Around::Nothing => {
            session.made()[at].version = None;
            return refuse("Nothing was changed: all of it was taken back or changed since.");
        }
        Around::Stays => {
            return refuse(
                "Nothing was changed: someone has built on this change since, so taking it back would \
                 take their work away as well. Change only what is wrong instead.",
            );
        }
        Around::Changes { changes, kept } => (changes, kept),
    };
    if moved {
        changes.push(session.new_moves());
    }
    let (before, watched) = (errors(session), session.watched_cells());
    session.write(txn, &changes);
    let is_it = |made: &&mut Made| made.version.as_deref() == Some(version);
    let undoes = session.made().iter_mut().find(is_it).is_none_or(|made| {
        made.version = None;
        !made.undoes
    });
    session.wrote = changes.iter().filter(|change| change.before != change.after).count();
    session.unsigned.clone_from(&changes);
    session.sign(txn);
    if let Some(last) = session.made().back_mut() {
        last.undoes = undoes;
    }
    let out = session.moved(&watched);
    let mut out = answer(session, &before, &written(session, &changes), &out);
    out["undone"] = version.into();
    if kept {
        out["note"] = "What someone else changed since was left as it is.".into();
    }
    Ok(out)
}

/// The cells that some changes are about, where they are now.
fn written(session: &Session, changes: &[Change]) -> Vec<Target> {
    let mut cells: BTreeMap<&str, Vec<CellPos>> = BTreeMap::new();
    for change in changes {
        let Some(id) = sheet_of(&change.map) else { continue };
        if session.files().sheets.contains_key(id) {
            cells.entry(id).or_default().extend(session.wire().axes(id).pos(&change.key));
        }
    }
    let each = cells.into_iter().flat_map(|(id, mut cells)| {
        cells.sort_unstable();
        rectangles(&cells).into_iter().map(|range| Target { sheet: id.into(), range })
    });
    each.collect()
}

/// Works out how to take back a step. `since` is what came after it, the last first, and `alone` says that
/// none of that matters. `last` says that everything later of whoever goes back was taken back already.
pub(crate) fn around<'a>(
    session: &Session,
    step: &[Change],
    since: impl Iterator<Item = &'a [Change]>,
    alone: bool,
    last: bool,
) -> Around {
    let mut back = backwards(step);
    back.retain(|change| !is_moves(change));
    let mut kept = false;
    let changes = if alone {
        back
    } else {
        // The workbook as the step left it, with taking it back as one side and what others did as the
        // other.
        let now = session.wire();
        let mut base = now.clone();
        for changes in since {
            base.apply(&backwards(changes));
        }
        let mut then = base.clone();
        // What someone wrote over the step stays.
        let theirs = wire::rewritten(&base, now);
        let all = back.len();
        back.retain(|change| !theirs(&change.map, &change.key));
        drop(theirs);
        if !last {
            if is_built_on(session, &base, now, &back) {
                return Around::Stays;
            }
            keep_whole(&base, now, &mut back);
        }
        kept = back.len() < all;
        for change in back.iter_mut().filter(|c| c.map == PARTS && c.key == STYLES) {
            // Someone may use a style or a format of the step by now.
            change.after = with_all(change.after.as_deref(), change.before.as_deref());
        }
        then.apply(&back);
        if !last {
            wire::bring_lists(&mut base, &mut then, now);
        }
        let changes = wire::merge_for(&base, now, &then, Wins::Doc);
        let mut merged = now.clone();
        merged.apply(&changes);
        kept |= !last && stays(&base, now, &then, &merged, &back);
        if takes_away(&base, now, &merged) {
            // Others have put something in the sheet or the rows that would go.
            return Around::Stays;
        }
        changes
    };
    if changes.is_empty() {
        return Around::Nothing;
    }
    Around::Changes { changes, kept }
}

/// The sheet that shows a change.
pub(crate) fn sheet_changed(session: &Session, change: &Change) -> Option<String> {
    match change.map.as_str() {
        wire::SHEETS => change.key.split('/').next().map(str::to_string),
        wire::PARTS => {
            let text = change.after.as_deref().or(change.before.as_deref())?;
            sheet_under(session, &change.key, &serde_json::from_str(text).ok()?)
        }
        map => sheet_of(map).map(str::to_string),
    }
}

/// Whether taking back a step would take away a sheet, a table or a chart that someone has changed or
/// used since, in any way.
fn is_built_on(session: &Session, base: &Wire, now: &Wire, back: &[Change]) -> bool {
    // A table or a chart that someone changed would stand over the cells that go.
    let edited = wire::edited(base, now);
    let made = back.iter().filter(|c| c.map == PARTS && c.after.is_none());
    let mut made = made.filter(|c| c.key != STYLES && !c.key.starts_with("sheets/"));
    if made.any(|change| edited(&change.key)) {
        return true;
    }
    let gone = back.iter().filter(|c| c.map == wire::SHEETS && c.after.is_none());
    // Every sheet has a list of its rows.
    let gone: BTreeSet<&str> = gone.filter_map(|c| c.key.strip_suffix("/rows")).collect();
    if gone.is_empty() {
        return false;
    }
    // Hidden, or read by what stands elsewhere.
    let entry = |wire: &Wire, id: &str| {
        let text = wire.get(wire::BOOK, "sheets")?;
        let list: Vec<Value> = serde_json::from_str(text).ok()?;
        list.into_iter().find(|entry| entry["id"] == id)
    };
    let names = |id: &&str| {
        let name = base.get(wire::SHEETS, &format!("{id}/name"));
        let name = name.map_or(String::new(), |name| name.to_lowercase());
        [
            format!("\"{id}\"").to_lowercase(),
            format!("{name}!"),
            format!("{}'!", name.replace('\'', "''")),
        ]
    };
    let names: Vec<String> = gone.iter().flat_map(names).collect();
    let reads = |text: &Option<String>| {
        let text = text.as_ref().map(|text| text.to_lowercase());
        text.is_some_and(|text| names.iter().any(|name| text.contains(name)))
    };
    if gone.iter().any(|id| entry(base, id) != entry(now, id)) {
        return true;
    }
    let theirs = wire::rewritten(base, now);
    Wire::changes(base, now).iter().any(|change| {
        if reads(&change.after) && !reads(&change.before) {
            return true;
        }
        let changed = match change.map.as_str() {
            PARTS => edited(&change.key),
            wire::SHEETS => true,
            map => theirs(map, &change.key),
        };
        changed && sheet_changed(session, change).is_some_and(|id| gone.contains(id.as_str()))
    })
}

/// The lists of names in `styles.json`, with the ones only the other version has.
fn with_all(styles: Option<&str>, other: Option<&str>) -> Option<String> {
    let read = |text: &str| serde_json::from_str::<Json<String, Value>>(text).ok();
    let (Some(mut styles), Some(other)) = (styles.and_then(read), other.and_then(read)) else {
        return styles.or(other).map(str::to_string);
    };
    for (list, names) in other {
        match (styles.get_mut(&list), names) {
            (Some(Value::Object(known)), Value::Object(names)) => {
                for (name, look) in names {
                    known.entry(name).or_insert(look);
                }
            }
            (Some(_), _) => {}
            (None, names) => drop(styles.insert(list, names)),
        }
    }
    Some(Value::Object(styles).to_string())
}

/// Whether cells that were written after `base` have no place any more in `merged`.
fn takes_away(base: &Wire, now: &Wire, merged: &Wire) -> bool {
    let mut places: BTreeMap<&str, Option<Axes>> = BTreeMap::new();
    let new = Wire::changes(base, now);
    new.iter().filter(|change| change.after.is_some()).any(|change| {
        let Some(id) = sheet_of(&change.map) else { return false };
        let axes = places.entry(id).or_insert_with(|| {
            merged.get(wire::SHEETS, &format!("{id}/name")).map(|_| merged.axes(id))
        });
        let there = axes.as_ref().is_some_and(|axes| axes.pos(&change.key).is_some());
        // One that was gone before is not lost now.
        !there && now.axes(id).pos(&change.key).is_some()
    })
}

/// Leaves out of taking a step back what someone changed since and `merge_for` has no place for: a file
/// that the step added, a setting of the workbook, and every cell of a fill run that is broken into.
fn keep_whole(base: &Wire, now: &Wire, back: &mut Vec<Change>) {
    let edited = wire::edited(base, now);
    back.retain(|change| match change.map.as_str() {
        PARTS => change.after.is_some() || !edited(&change.key),
        wire::BOOK => {
            LISTS.contains(&change.key.as_str())
                || base.get(wire::BOOK, &change.key) == now.get(wire::BOOK, &change.key)
        }
        _ => true,
    });
    let (theirs, since) = (wire::rewritten(base, now), Wire::changes(base, now));
    let maps: BTreeSet<String> = back.iter().map(|change| change.map.clone()).collect();
    for (map, id) in maps.iter().filter_map(|map| Some((map, sheet_of(map)?))) {
        let axes = base.axes(id);
        // A fill run is written in its first cell, and holds the others too.
        let covers = |change: &Change| -> Vec<CellRange> {
            let Some(from) = axes.pos(&change.key) else { return vec![] };
            let texts = [&change.before, &change.after].into_iter().flatten();
            let ends = texts.filter_map(|text| axes.pos(&wire::run_end(text)?));
            ends.map(|end| CellRange::new(from, end)).collect()
        };
        let mut runs: Vec<CellRange> =
            back.iter().filter(|c| c.map == *map).flat_map(covers).collect();
        let since = since.iter().filter(|c| c.map == *map && theirs(map, &c.key));
        let changed: Vec<CellRange> = since
            .flat_map(|c| {
                let own = axes.pos(&c.key).map(CellRange::cell);
                covers(c).into_iter().chain(own)
            })
            .collect();
        let mut whole = Vec::new();
        // One that shares cells with a run that stays has to stay as well.
        loop {
            let (stay, rest): (Vec<_>, Vec<_>) = runs
                .into_iter()
                .partition(|run| changed.iter().chain(&whole).any(|other| other.overlaps(run)));
            runs = rest;
            if stay.is_empty() {
                break;
            }
            whole.extend(stay);
        }
        back.retain(|change| {
            let pos = axes.pos(&change.key).filter(|_| change.map == *map);
            !pos.is_some_and(|pos| whole.iter().chain(&changed).any(|run| run.contains(pos)))
        });
    }
}

/// The lists in `workbook.json`, which merge item by item.
const LISTS: [&str; 3] = ["sheets", "names", "watched"];

/// Whether a file or a setting still has some of a step that was taken back, since someone changed the
/// same field.
fn stays(base: &Wire, now: &Wire, then: &Wire, merged: &Wire, back: &[Change]) -> bool {
    let fields: Vec<&Change> =
        back.iter().filter(|change| change.map == PARTS || change.map == wire::BOOK).collect();
    if fields.is_empty() {
        return false;
    }
    // Where both changed one field, it depends on who wins.
    let mut other = now.clone();
    other.apply(&wire::merge_for(base, now, then, Wins::Disk));
    let read = |wire: &Wire, key: &str| -> Vec<Value> {
        let text = wire.get(wire::BOOK, key);
        text.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default()
    };
    // A file with nothing but its version is as good as none.
    let part = |text: Option<&String>| {
        let file = text.map(|text| serde_json::from_str::<Value>(text).unwrap_or_default());
        file.filter(|file| file.as_object().is_none_or(|f| f.keys().any(|key| key != "version")))
    };
    let has = |list: &[Value], item: &Value| {
        let name = |item: &Value| match item {
            Value::Object(fields) => ["id", "name", "sheet"].map(|key| fields.get(key).cloned()),
            item => [Some(item.clone()), None, None],
        };
        list.iter().any(|other| name(other) == name(item))
    };
    fields.into_iter().any(|change| {
        let (map, key) = (&change.map, &change.key);
        if map != wire::BOOK || !LISTS.contains(&key.as_str()) {
            return part(merged.get(map, key)) != part(other.get(map, key));
        }
        let (one, two) = (read(merged, key), read(&other, key));
        // The order can differ without anyone having changed an item.
        if one.len() != two.len() || !one.iter().all(|item| two.contains(item)) {
            return true;
        }
        // An item that the step added stays when someone changed it.
        let (then, merged) = (read(then, key), read(merged, key));
        read(base, key).iter().any(|item| !has(&then, item) && has(&merged, item))
    })
}

/// Whether taking a change back does something. A suggestion is answered, and a comment stays.
pub(crate) fn can_go_back(change: &Change) -> bool {
    let aside = [wire::CLAUDE, wire::WALK, wire::COMMENTS, wire::RESULTS, wire::MOVES];
    !aside.contains(&change.map.as_str())
        && !(change.map == PARTS && change.key.starts_with("suggestions/"))
}

pub(crate) fn is_moves(change: &Change) -> bool {
    change.map == wire::MOVES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::tests::room;
    use crate::arrange::{edit_rows, edit_sheet};
    use crate::build::write_range;
    use crate::shape::set_table;
    use yrs::Transact;

    #[test]
    fn claude_takes_back_its_changes_from_the_last_one() {
        let mut room = room();
        let start = room.session.files().clone();
        let steps: Vec<(crate::route::Tool, Value)> = vec![
            (write_range, json!({"blocks": [{"at": "Plan!B2", "values": [[70]]}]})),
            (edit_rows, json!({"sheet": "Plan", "action": "insert", "rows": 3})),
            (edit_rows, json!({"sheet": "Plan", "action": "move", "rows": 2, "to": 6})),
            (set_table, json!({"at": "Plan!A1:B5", "name": "Costs"})),
            (edit_sheet, json!({"sheet": "Plan", "action": "rename", "name": "Budget"})),
        ];
        let mut versions = Vec::new();
        for (tool, args) in steps {
            versions.push(room.make(tool, "direct", args)["version"].clone());
        }
        let undo = |room: &mut crate::arrange::tests::Room, version: &Value| {
            let txn = &mut room.doc.transact_mut();
            undo_change(&mut room.session, txn, json!({"version": version}))
        };
        let early = undo(&mut room, &versions[0]).unwrap_err().0;
        assert!(early.contains(versions[4].as_str().unwrap()), "{early}");
        for version in versions.iter().rev() {
            let out = undo(&mut room, version).unwrap();
            assert_eq!(out["undone"], *version);
            // The page can still tell that each was Claude's.
            assert!(room.session.wire().get(wire::CLAUDE, wire::SIGNED).is_some());
        }
        assert_eq!(room.session.files().sheets, start.sheets);
        let again = undo(&mut room, &versions[0]).unwrap_err().0;
        assert!(again.contains("no change"), "{again}");
        // An undo is a change of its own.
        let out = room.make(
            write_range,
            "direct",
            json!({"blocks": [{"at": "Plan!B2", "values": [[70]]}]}),
        );
        let back = undo(&mut room, &out["version"]).unwrap();
        assert_eq!(back["changed"], json!(["Plan!B2"]));
        assert_eq!(back["watchedMoved"][0]["to"], "340");
        undo(&mut room, &back["version"]).unwrap();
        assert_eq!(room.value("plan", "B2"), sheet_model::CellValue::Number(70.0));
    }

    #[test]
    fn a_write_that_changed_nothing_does_not_take_the_one_before_it_back() {
        let mut room = room();
        let args = json!({"blocks": [{"at": "Plan!B2", "values": 999}]});
        let first = room.make(write_range, "direct", args.clone());
        let again = room.make(write_range, "direct", args);
        assert_eq!(first["version"], again["version"]);
        let undo = |room: &mut crate::arrange::tests::Room| {
            let args = json!({"version": again["version"]});
            undo_change(&mut room.session, &mut room.doc.transact_mut(), args)
        };
        let crate::Refused(why) = undo(&mut room).unwrap_err();
        assert!(why.contains("wrote nothing"), "{why}");
        assert_eq!(room.value("plan", "B2"), sheet_model::CellValue::Number(999.0));
        undo(&mut room).unwrap();
        assert_eq!(room.value("plan", "B2"), sheet_model::CellValue::Number(100.0));
    }

    #[test]
    fn what_others_changed_since_stays() {
        let mut room = room();
        let write = json!({"blocks": [{"at": "Plan!B2:B3", "values": [[1], [2]]}]});
        let mine = room.make(write_range, "direct", write);
        let other = |draft: &mut crate::Draft, ()| {
            let sheet = draft.sheet("plan").unwrap();
            let pos = "B3".parse().unwrap();
            let line = sheet.at(pos).unwrap();
            let content = sheet_model::cells::Content::Number(9.0);
            sheet.put(pos, Some(sheet_model::cells::CellLine { content, ..line }));
        };
        let txn = &mut room.doc.transact_mut();
        room.session.change_for_person(txn, |_| Ok(()), other).unwrap();
        let args = json!({"version": mine["version"]});
        let out = undo_change(&mut room.session, txn, args).unwrap();
        assert!(out["note"].as_str().unwrap().contains("someone else"));
        assert_eq!(out["changed"], json!(["Plan!B2"]));
        assert_eq!(room.value("plan", "B2"), sheet_model::CellValue::Number(100.0));
        assert_eq!(room.value("plan", "B3"), sheet_model::CellValue::Number(9.0));
    }

    #[test]
    fn claude_withdraws_its_own_suggestion() {
        let mut room = room();
        let write = json!({"blocks": [{"at": "Plan!B2", "values": [[1]]}]});
        let mine = room.make(write_range, "suggest", write);
        let txn = &mut room.doc.transact_mut();
        let args = json!({"suggestion": mine["suggestion"]});
        let out = undo_change(&mut room.session, txn, args.clone()).unwrap();
        assert_eq!(out["withdrawn"], json!(["Plan!B2"]));
        assert!(room.session.suggestions().is_empty());
        assert!(undo_change(&mut room.session, txn, args).is_err());
        assert!(undo_change(&mut room.session, txn, json!({})).is_err());
    }
}
