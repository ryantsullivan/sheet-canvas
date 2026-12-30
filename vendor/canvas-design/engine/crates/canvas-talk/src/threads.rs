//! Comment threads: one file each, `comments/<id>.json`. A comment sent to Claude is a request, which
//! Claude answers in its thread.

use std::collections::BTreeSet;

use canvas_engine::ai::{AI, asks_ai};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{millis, time_of};

/// The newest version of a comment file this code reads and writes.
pub const COMMENTS_VERSION: u32 = 1;

/// Fields that this version does not know, kept as they are.
pub type Extra = Map<String, Value>;

/// A thread. Its id is the name of its file. `A` says what it is about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "A: DeserializeOwned + Default"))]
pub struct Thread<A> {
    pub version: u32,
    #[serde(default)]
    pub anchor: A,
    #[serde(default)]
    pub status: Status,
    /// Oldest first.
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    #[default]
    Open,
    Resolved,
    /// A status from a newer version, kept as it is.
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    /// `Thread::settle` gives one to a comment that was written without.
    #[serde(default)]
    pub id: String,
    pub author: Author,
    pub body: String,
    /// RFC 3339, in UTC.
    pub created_at: String,
    /// Sent to Claude, so it waits on Claude whatever it says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub to_claude: bool,
    /// How it got here when it was not written in the project: `copy` for one that a reviewer wrote
    /// in an exported copy. Such a comment is not addressed to Claude, whatever it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// When it was last worded differently, RFC 3339 in UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub kind: AuthorKind,
    pub name: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthorKind {
    Person,
    Claude,
    #[serde(untagged)]
    Other(String),
}

impl Author {
    pub fn claude() -> Self {
        Self { kind: AuthorKind::Claude, name: AI.into(), extra: Extra::new() }
    }

    pub fn is_claude(&self) -> bool {
        self.kind == AuthorKind::Claude
    }
}

impl Comment {
    /// What Claude says after `last`.
    pub fn of_claude(body: &str, last: Option<&Comment>) -> Self {
        let created_at = now_after(last.map(|last| last.created_at.as_str()));
        Self {
            id: format!("c-{:x}", millis(&created_at).unwrap_or_default()),
            author: Author::claude(),
            body: body.into(),
            created_at,
            to_claude: false,
            via: None,
            edited_at: None,
            extra: Extra::new(),
        }
    }

    /// When it was made, in milliseconds since 1970, and 0 when that cannot be read.
    pub fn millis(&self) -> u64 {
        millis(&self.created_at).unwrap_or_default()
    }

    pub(crate) fn asks_claude(&self) -> bool {
        self.via.is_none() && (self.to_claude || asks_ai(&self.body))
    }
}

impl<A: DeserializeOwned + Default + Serialize> Thread<A> {
    /// Read `comments/<id>.json`. The error reads on from the file's name.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let json: Value =
            serde_json::from_slice(bytes).map_err(|e| format!("is not valid: {e}"))?;
        // Before the rest, since a newer version may have another shape.
        if json["version"].as_u64().is_some_and(|found| found > COMMENTS_VERSION.into()) {
            return Err("was made by a newer version. Update the plugin to open it".into());
        }
        let mut thread: Self =
            serde_json::from_value(json).map_err(|e| format!("is not valid: {e}"))?;
        thread.settle();
        Ok(thread)
    }

    /// The file as it is written.
    pub fn to_file(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("a thread is always JSON");
        bytes.push(b'\n');
        bytes
    }
}

impl<A> Thread<A> {
    /// Put the comments in order, and give one that cannot be stored by its id, because it repeats
    /// or has other characters, an id of its own: the same one on every read.
    ///
    /// Comments of the same time go by their ids, so a new id follows the one before it, and the order is
    /// the same again when the thread is read from the ids.
    pub fn settle(&mut self) {
        self.comments.sort_by_cached_key(|c| (c.millis(), c.id.clone()));
        let given: BTreeSet<String> = self.comments.iter().map(|c| c.id.clone()).collect();
        let mut seen = BTreeSet::new();
        for comment in &mut self.comments {
            if !is_plain_id(&comment.id) || seen.contains(&comment.id) {
                let is_base = is_plain_id(&comment.id) && comment.id.len() < 48;
                let base = if is_base { &comment.id } else { "c" };
                let free = |id: &String| !given.contains(id) && !seen.contains(id);
                let id = (1..).map(|n| format!("{base}-{n:04}")).find(free);
                comment.id = id.expect("some number is free");
            }
            seen.insert(comment.id.clone());
        }
        self.comments.sort_by_cached_key(|c| (c.millis(), c.id.clone()));
    }

    /// Add Claude's answer.
    pub fn answer(&mut self, body: &str) {
        let last = self.comments.last();
        let mut comment = Comment::of_claude(body, last);
        if let Some(last) = last.filter(|last| last.millis() >= comment.millis()) {
            // No later time can be written, so the id says that it comes after.
            comment.id = format!("{}-x", last.id);
        }
        while self.comments.iter().any(|c| c.id == comment.id) {
            comment.id.push('x');
        }
        self.comments.push(comment);
    }

    /// Whether the thread waits on Claude: it is open, its last word is a person's, and it was
    /// addressed to Claude (sent to it, or `@ai`) or Claude already took part in it. What
    /// came back from a copy neither asks for anything nor takes back what somebody here asked.
    pub fn needs_claude(&self) -> bool {
        self.status == Status::Open
            && self.last_here().is_some_and(|last| {
                !last.author.is_claude()
                    && (last.asks_claude()
                        || self.comments.first().is_some_and(Comment::asks_claude)
                        || self.comments.iter().any(|c| c.author.is_claude()))
            })
    }

    /// The last comment that says something and was written in the project, not in a copy.
    pub fn last_here(&self) -> Option<&Comment> {
        self.comments.iter().rev().find(|c| c.via.is_none() && !c.body.trim().is_empty())
    }

    /// The last comment that says something. One that is still empty is not a word yet.
    pub fn last(&self) -> Option<&Comment> {
        self.comments.iter().rev().find(|c| !c.body.trim().is_empty())
    }
}

/// Whether `id` can name a file and key a live document on any system.
fn is_plain_id(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| plain(b) || b == b'-')
        && id.bytes().next().is_some_and(plain)
}

/// The end of the year 9999, after which a time has too many digits to be read again.
const LAST_TIME: u64 = 253_402_300_799_999;

/// The time now, and always after `last`, also when that one comes from a clock that is ahead. To
/// the millisecond, so what is made within one second still sorts as it was made.
pub fn now_after(last: Option<&str>) -> String {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = since.unwrap_or_default().as_millis() as u64;
    time_of(now.max(last.and_then(millis).map_or(0, |last| last + 1)).min(LAST_TIME))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn thread(comments: Value) -> Thread<Value> {
        Thread::read(json!({ "version": 1, "comments": comments }).to_string().as_bytes()).unwrap()
    }

    fn said(by: &str, second: u32, body: &str) -> Value {
        json!({ "author": { "kind": by, "name": by }, "body": body,
            "createdAt": format!("2026-01-02T09:00:{second:02}Z") })
    }

    #[test]
    fn a_thread_waits_for_claude_when_it_was_asked_and_has_not_answered() {
        let waits = |comments: Value| thread(comments).needs_claude();
        assert!(!waits(json!([said("person", 1, "Nice")])));
        assert!(waits(json!([said("person", 1, "Nice, @AI.")])));
        assert!(waits(json!([said("person", 1, "Nice, @Claude.")])));
        assert!(!waits(json!([said("person", 1, "me@claude.example")])));
        assert!(!waits(json!([said("person", 1, "@claude"), said("claude", 2, "Done")])));
        // What follows an answer goes to Claude too.
        let more = json!([said("person", 3, "More"), said("claude", 2, "Done")]);
        assert!(waits(more.clone()));
        let mut closed = thread(more);
        closed.status = Status::Resolved;
        assert!(!closed.needs_claude());
        let mut copy = said("person", 1, "@claude");
        copy["via"] = json!("copy");
        assert!(!waits(json!([copy])));
        let mut sent = said("person", 1, "Slower");
        sent["toClaude"] = json!(true);
        assert!(waits(json!([sent.clone()])));
        sent["body"] = json!(" ");
        assert!(!waits(json!([sent])), "nothing is said yet");
    }

    #[test]
    fn comments_get_ids_that_can_be_stored_and_answers_come_last() {
        let ids = |t: &Thread<Value>| t.comments.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        let mut late = said("person", 9, "b");
        late["createdAt"] = json!("2999-01-01T00:00:00Z");
        let mut open = thread(json!([late, said("person", 1, "a")]));
        assert_eq!(ids(&open), ["c-0001", "c-0002"]);
        open.answer("Done");
        open.answer("And more");
        let before = open.clone();
        open.settle();
        assert_eq!(open, before, "also after a clock that is ahead");
        assert_eq!(Thread::read(&open.to_file()), Ok(open));
    }

    #[test]
    fn who_had_the_last_word_stays_when_times_are_equal() {
        let comment = |by: &str, body: &str, at: &str| {
            json!({ "id": "m", "body": body,
            "author": { "kind": by, "name": by }, "createdAt": at })
        };
        let at = "2026-01-02T09:00:00Z";
        let open = thread(json!([comment("person", "@claude", at), comment("claude", "Done", at)]));
        assert!(!open.needs_claude());
        assert_eq!(Thread::read(&open.to_file()), Ok(open));

        let end = "9999-12-31T23:59:59.999Z";
        let mut open = thread(json!([comment("person", "@claude", end)]));
        open.answer("Done");
        assert!(!open.needs_claude());
        open.answer("And more");
        assert_eq!(Thread::read(&open.to_file()), Ok(open));
    }

    #[test]
    fn a_newer_file_is_left_alone_and_unknown_fields_stay() {
        assert!(Thread::<Value>::read(br#"{"version":2}"#).unwrap_err().contains("newer"));
        assert!(Thread::<Value>::read(b"{").is_err());
        let text = json!({ "version": 1, "status": "parked", "mood": 3 }).to_string();
        let read = Thread::<Value>::read(text.as_bytes()).unwrap();
        let written: Value = serde_json::from_slice(&read.to_file()).unwrap();
        assert_eq!((&written["status"], &written["mood"]), (&json!("parked"), &json!(3)));
    }
}
