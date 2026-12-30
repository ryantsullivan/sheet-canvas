//! Comment threads: `comments/<id>.json`, one for each. A thread is on the cells it was started on,
//! which it follows by the hidden ids of their rows and columns. Ask AI is a thread whose first
//! comment is addressed to Claude.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_model::cells::Content;
use sheet_model::files::{Anchor, Author, Comment, Status, Thread};
use sheet_model::ids::left;
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};
use yrs::types::EntryChange;
use yrs::{Doc, Observable, Out, ReadTxn, TransactionMut};

use crate::axis::Axis;
use crate::suggest::Stamp;
use crate::wire::{self, Wire};
use crate::{Draft, Refused, Session, Target};

/// An open or resolved thread, and where it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub id: String,
    pub thread: Thread,
    pub spots: Vec<Spot>,
}

/// One place that a thread is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The cells it is on now. None when its sheet, rows or columns are gone.
    pub at: Option<Target>,
    /// Where it was when the thread began.
    pub was: CellRange,
    pub sheet: String,
}

impl Talk {
    /// Whether the thread waits on Claude: it is open, its last word is a person's, and it was
    /// addressed to Claude (Ask AI, `@ai` or `@claude`) or Claude already took part in it.
    pub fn needs_claude(&self) -> bool {
        needs_claude(&self.thread)
    }
}

/// See [`Talk::needs_claude`].
pub fn needs_claude(thread: &Thread) -> bool {
    let of_claude = |c: &Comment| c.author.is_claude() || is_to_claude(c);
    // A reply between people does not answer what one of them asked Claude before.
    thread.status == Status::Open
        && last(thread).is_some_and(|last| !last.author.is_claude())
        && thread.comments.iter().any(of_claude)
}

/// Whether a comment is addressed to Claude, with Ask AI, `@ai` or `@claude`.
pub fn is_to_claude(comment: &Comment) -> bool {
    comment.to_claude || mentions_claude(&comment.body)
}

/// The last comment that says something.
pub fn last(thread: &Thread) -> Option<&Comment> {
    thread.comments.iter().rev().find(|comment| !comment.body.trim().is_empty())
}

/// Tells of each comment that is written or changed in a document from now on: where it came from, and
/// its thread and own id as `t-1/c-1`, and whether it is there still. One that only takes another place
/// in its thread is not told of, nor is a thread whose file does not come apart.
pub fn on_said(doc: &Doc, tell: impl Fn(&[u8], &str, bool) + Send + Sync + 'static) {
    let map = doc.get_or_insert_map(wire::COMMENTS);
    map.observe("said", move |txn, event| {
        let origin = txn.origin().map(|origin| origin.as_ref().to_vec()).unwrap_or_default();
        let read = |entry: &Out| Some(wire::read_comment(&entry.clone().to_string(txn))?.1);
        for (key, change) in event.keys(txn) {
            let (was, now) = match change {
                EntryChange::Inserted(now) => (None, read(now)),
                EntryChange::Updated(was, now) => (read(was), read(now)),
                EntryChange::Removed(was) => (read(was), None),
            };
            if now != was {
                tell(&origin, key, now.is_some());
            }
        }
    });
}

/// The threads in a document by their id, without reading its cells, and what is wrong with others.
pub fn threads<T: ReadTxn>(txn: &T) -> (BTreeMap<String, Thread>, Vec<String>) {
    let wire = Wire::read_only(txn, &[wire::PARTS, wire::COMMENTS]);
    let (mut threads, mut problems) = (BTreeMap::new(), Vec::new());
    for id in wire.threads() {
        match wire.thread(id).map(serde_json::from_value) {
            Some(Ok(thread)) => drop(threads.insert(id.to_string(), thread)),
            Some(Err(why)) => problems.push(format!("{} does not read: {why}", path(id))),
            None if wire.get(wire::PARTS, &path(id)).is_some() => {
                problems.push(format!("{} does not read", path(id)));
            }
            None => {}
        }
    }
    let odd = wire.odd_comments().into_iter();
    problems.extend(odd.map(|(file, _)| format!("{file} has a comment that does not read")));
    (threads, problems)
}

/// The name that Claude's work carries, on the page, in the files and in exports.
const AI: &str = "AI";

/// The author of what Claude writes. Its kind in the files is `claude`, as it always was.
pub fn ai() -> Author {
    Author { name: AI.into(), ..Author::claude() }
}

/// The name to show for an author. Files from before Claude was called AI have its old name.
pub fn shown_name(author: &Author) -> &str {
    if author.is_claude() { AI } else { &author.name }
}

/// `@ai` as a word, in any case, or `@claude`, which was the word for it before.
fn mentions_claude(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    ["@ai", "@claude"].iter().any(|name| {
        lower.match_indices(name).any(|(at, found)| {
            let after = &lower[at + found.len()..];
            let after = after.strip_prefix(['/', '.', '-']).unwrap_or(after);
            !word(after.chars().next()) && !word(lower[..at].chars().next_back())
        })
    })
}

fn path(id: &str) -> String {
    format!("comments/{id}.json")
}

fn body(text: &str) -> Result<String, Refused> {
    match text.trim() {
        "" => Err(Refused("A comment needs some words.".into())),
        text => Ok(text.to_string()),
    }
}

impl Session {
    /// Every thread that reads, by when it began.
    pub fn talks(&self) -> Vec<Talk> {
        let ids = self.files().parts.keys();
        let ids = ids.filter_map(|path| wire::thread_of(path));
        let mut out: Vec<Talk> = ids.filter_map(|id| self.talk(id)).collect();
        let began = |talk: &Talk| talk.thread.comments.first().map(|c| c.created_at.clone());
        out.sort_by_cached_key(|talk| (began(talk), talk.id.clone()));
        out
    }

    pub fn talk(&self, id: &str) -> Option<Talk> {
        let value = self.files().parts.get(&path(id))?;
        let thread: Thread = serde_json::from_value(value.clone()).ok()?;
        let spots = thread.anchors.iter().map(|anchor| self.spot(anchor)).collect();
        Some(Talk { id: id.to_string(), thread, spots })
    }

    fn spot(&self, anchor: &Anchor) -> Spot {
        let sheet = &anchor.sheet;
        let range =
            self.files().sheets.contains_key(sheet).then(|| self.anchored(anchor)).flatten();
        let at = range.map(|range| Target { sheet: sheet.clone(), range });
        Spot { at, was: anchor.a1, sheet: sheet.clone() }
    }

    /// The cells of an anchor, without those rows and columns of it that are gone.
    fn anchored(&self, anchor: &Anchor) -> Option<CellRange> {
        let axes = self.wire().axes(&anchor.sheet);
        let rows = kept(&axes.rows, &anchor.from.0, &anchor.to.0, anchor.a1.rows(), MAX_ROWS);
        let cols = kept(&axes.cols, &anchor.from.1, &anchor.to.1, anchor.a1.cols(), MAX_COLS);
        if let (Some(rows), Some(cols)) = (rows, cols) {
            return Some(CellRange::new(
                CellPos::new(rows.0, cols.0),
                CellPos::new(rows.1, cols.1),
            ));
        }
        // The rows or columns were made again, by another program for one. The same formula tells.
        let formula = anchor.formula.as_ref()?;
        let same = |line: &sheet_model::cells::CellLine| matches!(&line.content, Content::Formula(f) if f == formula);
        let cells = self.cells(&anchor.sheet);
        if cells.get(&anchor.a1.start).is_some_and(same) {
            return Some(CellRange::cell(anchor.a1.start));
        }
        let mut found = cells.iter().filter(|(_, line)| same(line));
        match (found.next(), found.next()) {
            (Some((pos, _)), None) => Some(CellRange::cell(*pos)),
            _ => None,
        }
    }

    /// Starts a thread on some cells, or on the whole workbook when there are none. Gives its id.
    pub fn start_talk(
        &mut self,
        txn: &mut TransactionMut,
        on: &[Target],
        text: &str,
        to_claude: bool,
        stamp: &Stamp,
    ) -> Result<String, Refused> {
        self.sync_in(txn);
        let text = body(text)?;
        let mut anchors = Vec::new();
        for at in on {
            if !self.files().sheets.contains_key(&at.sheet) {
                return Err(Refused("The sheet of this comment is not there any more.".into()));
            }
            let axes = self.wire().axes(&at.sheet);
            let corner = |pos: CellPos| (axes.rows.id(pos.row), axes.cols.id(pos.col));
            let line = self.cells(&at.sheet).get(&at.range.start);
            let formula = line.and_then(|line| match &line.content {
                Content::Formula(formula) => Some(formula.clone()),
                _ => None,
            });
            anchors.push(Anchor {
                sheet: at.sheet.clone(),
                from: corner(at.range.start),
                to: corner(at.range.end),
                a1: at.range,
                formula,
                other: Default::default(),
            });
        }
        let id = stamp.id('t', |id| self.files().parts.contains_key(&path(id)));
        let first = comment(stamp, text, to_claude, |_| false);
        self.change(txn, |draft| {
            let part = draft.part(&path(&id));
            part.insert("status".into(), "open".into());
            part.insert("anchors".into(), json!(anchors));
            part.insert("comments".into(), json!([first]));
            Ok(())
        })?;
        Ok(id)
    }

    /// Answers in a thread. A person's answer opens a resolved one again.
    pub fn reply(
        &mut self,
        txn: &mut TransactionMut,
        id: &str,
        text: &str,
        to_claude: bool,
        stamp: &Stamp,
    ) -> Result<Talk, Refused> {
        self.sync_in(txn);
        let text = body(text)?;
        let talk = self.known(id)?;
        let taken = |id: &str| talk.thread.comments.iter().any(|c| c.id == id);
        let mut next = comment(stamp, text, to_claude, taken);
        // Comments go by their time, and the clock of one computer can be behind another's.
        let latest = talk.thread.comments.iter().map(|c| &c.created_at).max();
        if let Some(latest) = latest.filter(|latest| **latest > next.created_at) {
            next.created_at = latest.clone();
        }
        let next = json!(next);
        self.in_talk(txn, id, |part| {
            if !stamp.author.is_claude() {
                part.insert("status".into(), "open".into());
            }
            if let Some(Value::Array(list)) = part.get_mut("comments") {
                list.push(next);
            }
        })
    }

    /// Resolves a thread, or opens it again.
    pub fn resolve(
        &mut self,
        txn: &mut TransactionMut,
        id: &str,
        resolved: bool,
    ) -> Result<Talk, Refused> {
        self.sync_in(txn);
        self.known(id)?;
        let status = if resolved { "resolved" } else { "open" };
        self.in_talk(txn, id, |part| drop(part.insert("status".into(), status.into())))
    }

    /// Takes a comment out of its thread, and the thread with its last one.
    pub fn delete_comment(
        &mut self,
        txn: &mut TransactionMut,
        id: &str,
        comment: &str,
    ) -> Result<(), Refused> {
        self.sync_in(txn);
        let talk = self.known(id)?;
        let left = talk.thread.comments.iter().filter(|c| c.id != comment).count();
        self.change(txn, |draft: &mut Draft| {
            if left == 0 {
                draft.drop_part(&path(id));
            } else if let Some(Value::Array(list)) = draft.part(&path(id)).get_mut("comments") {
                list.retain(|c| c.get("id").and_then(Value::as_str) != Some(comment));
            }
            Ok(())
        })?;
        Ok(())
    }

    fn known(&self, id: &str) -> Result<Talk, Refused> {
        self.talk(id).ok_or_else(|| {
            Refused(format!(
                "There is no comment thread `{id}` in this workbook. get_feedback lists them."
            ))
        })
    }

    fn in_talk(
        &mut self,
        txn: &mut TransactionMut,
        id: &str,
        change: impl FnOnce(&mut serde_json::Map<String, Value>),
    ) -> Result<Talk, Refused> {
        self.change(txn, |draft| {
            change(draft.part(&path(id)));
            Ok(())
        })?;
        self.known(id)
    }
}

/// Those of some rows or columns that are left on the sheet, by the ids of both ends and how many there
/// were.
pub(crate) fn kept(axis: &Axis, from: &str, to: &str, count: u32, most: u32) -> Option<(u32, u32)> {
    let (first, last) = left(|id| axis.place(id), from, to, count)?;
    // A whole column goes past the end of the sheet when rows come in.
    (first <= most).then_some((first, last.min(most)))
}

fn comment(stamp: &Stamp, body: String, to_claude: bool, taken: impl Fn(&str) -> bool) -> Comment {
    Comment {
        id: stamp.id('c', taken),
        author: stamp.author.clone(),
        body,
        created_at: stamp.now.clone(),
        to_claude,
        other: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use sheet_kit::SheetKit;
    use sheet_model::cells::SheetCells;
    use sheet_model::files::{Author, AuthorKind};
    use yrs::updates::decoder::Decode;
    use yrs::{Doc, StateVector, Transact, Update};

    use super::*;
    use crate::{Files, NoCalc};

    fn files(cells: &str) -> Files {
        let mut files = Files::default();
        files.book.insert("version".into(), 1.into());
        files.book.insert("sheets".into(), json!([{ "id": "plan" }]));
        files.sheets.insert("plan".into(), SheetCells::read(cells).0);
        files
    }

    fn open(files: &Files) -> (Doc, Session) {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let session = on(&doc);
        (doc, session)
    }

    fn on(doc: &Doc) -> Session {
        let mut session = Session::new("t", SheetKit::neutral(), Box::new(NoCalc::default()));
        session.sync(doc);
        session
    }

    fn stamp(name: &str, seed: u64) -> Stamp {
        let author = match name {
            "AI" => ai(),
            // As files from before have it.
            "Claude" => Author::claude(),
            name => {
                Author { kind: AuthorKind::Person, name: name.into(), other: Default::default() }
            }
        };
        Stamp { author, now: format!("2026-12-22T10:00:{seed:02}Z"), seed }
    }

    fn at(range: &str) -> Target {
        Target { sheet: "plan".into(), range: range.parse().unwrap() }
    }

    fn start(doc: &Doc, session: &mut Session, on: &str, text: &str, ask: bool) -> String {
        let txn = &mut doc.transact_mut();
        session.start_talk(txn, &[at(on)], text, ask, &stamp("Sam", 1)).unwrap()
    }

    fn say(doc: &Doc, session: &mut Session, id: &str, who: &str, seed: u64, text: &str) -> Talk {
        session.reply(&mut doc.transact_mut(), id, text, false, &stamp(who, seed)).unwrap()
    }

    fn update(doc: &Doc) -> Update {
        let all = doc.transact().encode_state_as_update_v1(&StateVector::default());
        Update::decode_v1(&all).unwrap()
    }

    fn words(talk: &Talk) -> Vec<&str> {
        talk.thread.comments.iter().map(|c| c.body.as_str()).collect()
    }

    #[test]
    fn a_thread_waits_on_claude_when_it_is_for_claude() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\n"));
        let waits = |session: &Session, id: &str| session.talk(id).unwrap().needs_claude();
        let id = start(&doc, &mut session, "A1", "Is this right?", false);
        assert!(!waits(&session, &id), "a note between people");
        say(&doc, &mut session, &id, "Kim", 2, "sam@claude.example knows");
        assert!(!waits(&session, &id));
        say(&doc, &mut session, &id, "Kim", 3, "@Claude, please check");
        assert!(waits(&session, &id));
        say(&doc, &mut session, &id, "Claude", 4, "It is.");
        assert!(!waits(&session, &id));
        assert!(say(&doc, &mut session, &id, "Sam", 5, "And A2?").needs_claude());
        assert!(!session.resolve(&mut doc.transact_mut(), &id, true).unwrap().needs_claude());
        assert!(say(&doc, &mut session, &id, "Sam", 6, "Once more").needs_claude());

        let id = start(&doc, &mut session, "A1", "jo@ai.example said @aim or @ai_two", false);
        assert!(!waits(&session, &id));
        assert!(say(&doc, &mut session, &id, "Kim", 7, "Hi @AI, is it?").needs_claude());
        let answer = say(&doc, &mut session, &id, "AI", 8, "It is.");
        assert!(!answer.needs_claude());
        let author = &answer.thread.comments[2].author;
        assert_eq!(json!(author), json!({ "kind": "claude", "name": "AI" }));

        let ask = start(&doc, &mut session, "A1", "Round it", true);
        assert_ne!(ask, id);
        assert!(waits(&session, &ask));
        let mut txn = doc.transact_mut();
        assert!(session.reply(&mut txn, &ask, "  ", false, &stamp("Sam", 7)).is_err());
        assert!(session.reply(&mut txn, "t-none", "Hi", false, &stamp("Sam", 7)).is_err());
    }

    #[test]
    fn a_thread_stays_on_its_cells() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\nA2 2\nB3 =A1+A2\n"));
        let id = start(&doc, &mut session, "A2:B3", "These", false);
        let other = start(&doc, &mut session, "B3", "This one", false);
        let now = |session: &Session, id: &str| {
            session.talk(id).unwrap().spots[0].at.as_ref().map(|at| at.range.to_string())
        };
        let rows = |session: &mut Session, rows: &str| {
            let change = crate::Change {
                map: wire::SHEETS.into(),
                key: "plan/rows".into(),
                before: None,
                after: Some(rows.into()),
            };
            session.write(&mut doc.transact_mut(), &[change]);
        };
        rows(&mut session, "r1 r9 r2 r3");
        assert_eq!(now(&session, &id).unwrap(), "A3:B4");
        assert_eq!(now(&session, &other).unwrap(), "B4");
        // One of its rows goes, and then the other.
        rows(&mut session, "r1 r9 r3");
        assert_eq!(now(&session, &id).unwrap(), "A3:B3");
        rows(&mut session, "r1 r9 r8");
        assert_eq!(now(&session, &id), None);
        assert_eq!(session.talk(&id).unwrap().spots[0].was.to_string(), "A2:B3");
    }

    #[test]
    fn a_thread_on_a_long_range_keeps_what_is_left_of_it() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA2 2\nA6 6\n"));
        let id = start(&doc, &mut session, "A2:A6", "All of these", false);
        for (rows, left) in [
            ("r1 r2 r3 r4 r5 r7", "A2:A5"),
            ("r1 r3 r4 r8 r5 r7", "A2:A5"),
            ("r1 next=r3", "A2:A5"),
        ] {
            let change = crate::Change {
                map: wire::SHEETS.into(),
                key: "plan/rows".into(),
                before: None,
                after: Some(rows.into()),
            };
            session.write(&mut doc.transact_mut(), &[change]);
            let at = session.talk(&id).unwrap().spots[0].at.clone().unwrap();
            assert_eq!(at.range.to_string(), left, "{rows}");
        }
    }

    #[test]
    fn two_answers_at_once_both_stay() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\n"));
        let id = start(&doc, &mut session, "A1", "Is this right?", false);
        let other = Doc::new();
        other.transact_mut().apply_update(update(&doc)).unwrap();
        let mut theirs = on(&other);
        say(&doc, &mut session, &id, "Claude", 3, "It is.");
        say(&other, &mut theirs, &id, "Kim", 2, "I think so");
        doc.transact_mut().apply_update(update(&other)).unwrap();
        session.sync(&doc);
        assert_eq!(words(&session.talk(&id).unwrap()), ["Is this right?", "I think so", "It is."]);
        // The next one comes last, whatever the clock of its writer says.
        let talk = say(&doc, &mut session, &id, "Sam", 1, "Thanks");
        assert_eq!(words(&talk)[3], "Thanks");
        assert_eq!(session.files(), &session.wire().files());

        // And so do one in the document and one in the files.
        let base = session.wire().clone();
        let mut disk = session.files().clone();
        let thread = disk.parts.get_mut(&path(&id)).unwrap();
        let more = json!({ "id": "c-disk", "author": { "kind": "person", "name": "Lee" },
            "body": "From a branch", "createdAt": "2026-12-22T11:00:00Z" });
        thread["comments"].as_array_mut().unwrap().push(more);
        thread["status"] = "resolved".into();
        say(&doc, &mut session, &id, "Claude", 9, "Any time");
        let changes = wire::merge(&base, session.wire(), &disk.wire());
        session.write(&mut doc.transact_mut(), &changes);
        let talk = session.talk(&id).unwrap();
        assert_eq!(words(&talk)[3..], ["Thanks", "Any time", "From a branch"]);
        assert_eq!(talk.thread.status, Status::Resolved);
    }

    #[test]
    fn a_thread_goes_with_its_last_comment() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\n"));
        let id = start(&doc, &mut session, "A1", "One", false);
        let talk = say(&doc, &mut session, &id, "Kim", 2, "Two");
        let [one, two] = &talk.thread.comments[..] else { panic!("{talk:?}") };
        session.delete_comment(&mut doc.transact_mut(), &id, &one.id).unwrap();
        assert_eq!(words(&session.talk(&id).unwrap()), ["Two"]);
        assert_eq!(session.files(), &session.wire().files());
        session.delete_comment(&mut doc.transact_mut(), &id, &two.id).unwrap();
        assert!(session.talks().is_empty());
        assert_eq!(on(&doc).files(), session.files());
    }

    #[test]
    fn what_two_people_do_at_once_to_a_thread_all_counts() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\n"));
        let id = start(&doc, &mut session, "A1", "One", false);
        say(&doc, &mut session, &id, "Kim", 2, "Two");
        let three = say(&doc, &mut session, &id, "Kim", 3, "Three").thread.comments;
        let copy = |doc: &Doc| {
            let other = Doc::new();
            other.transact_mut().apply_update(update(doc)).unwrap();
            let session = on(&other);
            (other, session)
        };
        let both = |session: &mut Session, other: &Doc| {
            doc.transact_mut().apply_update(update(other)).unwrap();
            session.sync(&doc);
            assert_eq!(session.files(), &session.wire().files());
        };
        let (other, mut theirs) = copy(&doc);
        session.delete_comment(&mut doc.transact_mut(), &id, &three[0].id).unwrap();
        theirs.delete_comment(&mut other.transact_mut(), &id, &three[1].id).unwrap();
        both(&mut session, &other);
        assert_eq!(words(&session.talk(&id).unwrap()), ["Three"]);

        // An answer to a thread that is taken away at the same moment brings it back.
        let (other, mut theirs) = copy(&doc);
        session.delete_comment(&mut doc.transact_mut(), &id, &three[2].id).unwrap();
        assert!(session.talks().is_empty());
        say(&other, &mut theirs, &id, "Lee", 4, "Agreed");
        both(&mut session, &other);
        assert_eq!(words(&session.talk(&id).unwrap()), ["Agreed"]);
        assert_eq!(threads(&doc.transact()).0.len(), 1);
    }

    #[test]
    fn a_comment_that_does_not_read_is_named() {
        let (doc, mut session) = open(&files("# sheet: Plan\nA1 1\n"));
        let id = start(&doc, &mut session, "A1", "One", false);
        let change = crate::Change {
            map: wire::COMMENTS.into(),
            key: format!("{id}/c-new"),
            before: None,
            after: Some("{".into()),
        };
        wire::write(&mut doc.transact_mut(), &[change]);
        let (threads, problems) = threads(&doc.transact());
        assert_eq!(threads.len(), 1);
        assert_eq!(problems, [format!("{} has a comment that does not read", path(&id))]);
    }

    #[test]
    fn comments_without_an_id_of_their_own_stay_in_the_file() {
        let mut files = files("# sheet: Plan\nA1 1\n");
        let one = json!({ "id": "c-1", "author": { "kind": "person", "name": "Lee" },
            "body": "Twice", "createdAt": "2026-12-22T11:00:00Z" });
        let thread =
            json!({ "version": 1, "status": "open", "anchors": [], "comments": [one, one] });
        files.parts.insert("comments/t-1.json".into(), thread);
        let (doc, mut session) = open(&files);
        assert_eq!(session.files().parts, files.parts);
        assert_eq!(words(&say(&doc, &mut session, "t-1", "Kim", 2, "Third")).len(), 3);
        assert_eq!(on(&doc).files(), session.files());
    }

    #[test]
    fn a_reply_between_people_leaves_a_question_to_claude() {
        let comment = |id: &str, to_claude: bool| {
            serde_json::json!({"id": id, "author": {"kind": "person", "name": "Sam"},
                "body": "Fine?", "createdAt": "2026-12-22T09:30:00Z", "toClaude": to_claude})
        };
        let waits = |comments: &[serde_json::Value]| {
            let thread = serde_json::json!({"version": 1, "status": "open", "anchors": [],
                "comments": comments});
            needs_claude(&serde_json::from_value(thread).unwrap())
        };
        assert!(waits(&[comment("c-1", false), comment("c-2", true), comment("c-3", false)]));
        assert!(!waits(&[comment("c-1", false), comment("c-3", false)]));
    }
}
