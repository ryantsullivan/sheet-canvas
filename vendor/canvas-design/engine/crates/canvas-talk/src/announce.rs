//! Telling Claude of the comments that wait, with the person's prompt or at the start of a session. It
//! says where they are and not what they ask: a tool returns the words, marked with who wrote them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use canvas_engine::docs::write_atomic;
use canvas_engine::files::breaks;
use serde_json::json;

use crate::posted::Request;

/// The sessions whose announcements are remembered.
const MAX_SESSIONS: usize = 8;
/// The most characters of a sentence that comes from a file, and of a file's name.
const MAX_TEXT: usize = 500;
const MAX_NAME: usize = 120;
/// The most names in one list.
const MAX_NAMED: usize = 5;

/// A comment file that cannot be read.
pub struct Unread {
    /// The canvas file it belongs to, from the project's folder.
    pub path: String,
    pub thread: String,
    pub why: String,
}

/// What `session` has not heard of yet, or nothing. `afresh` tells everything again, for a session that
/// may have lost what it heard. What was told is kept in `state_dir`.
pub fn announce(
    session: &str,
    state_dir: &Path,
    afresh: bool,
    waiting: &[Request],
    unread: &[Unread],
) -> Option<String> {
    let file = state_dir.join("announced.json");
    let mut sessions: Vec<(String, BTreeSet<String>)> =
        std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let before = match sessions.iter().position(|(id, _)| id == session) {
        Some(i) => sessions.remove(i).1,
        None => BTreeSet::new(),
    };
    let told = |key: &str| !afresh && before.contains(key);

    let (mut now, mut lines, mut more) = (BTreeSet::new(), Vec::new(), 0);
    for Unread { path, thread, why } in unread {
        let key = json!([path, thread, "problem", why]).to_string();
        if !told(&key) && lines.len() == MAX_NAMED {
            more += 1;
        } else if !told(&key) {
            let (path, thread) = (name(path), name(thread));
            lines.push(format!("In `{path}`, `comments/{thread}.json` cannot be read."));
        }
        now.insert(key);
    }
    match more {
        0 => {}
        1 => lines.push("1 more comment file cannot be read.".into()),
        n => lines.push(format!("{n} more comment files cannot be read.")),
    }
    let fresh: Vec<&Request> = waiting.iter().filter(|request| !told(&request.key)).collect();
    now.extend(waiting.iter().map(|request| request.key.clone()));
    if now != before {
        // Keys of requests since answered go, so the file stays small.
        sessions.push((session.to_string(), now));
        let extra = sessions.len().saturating_sub(MAX_SESSIONS);
        sessions.drain(..extra);
        // Failing to keep this only means that it is said again.
        if std::fs::create_dir_all(state_dir).is_ok() {
            let _ = canvas_engine::lock::ensure_gitignore(state_dir);
            let _ = write_atomic(&file, &serde_json::to_vec(&sessions).unwrap_or_default());
        }
    }
    if !fresh.is_empty() {
        lines.push(format!(
            "In the canvas, {}\nget_feedback returns what they say, and reply answers each.",
            places(fresh)
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// How many comments wait for Claude and where, as a sentence.
pub fn places<'a>(requests: impl IntoIterator<Item = &'a Request>) -> String {
    let mut files: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut count = 0;
    for request in requests {
        count += 1;
        files.entry(&request.path).or_default().extend(request.place.as_deref());
    }
    // Anyone can have written the file, and an id is no place for a message.
    let some = |names: Vec<String>| match names.len().saturating_sub(MAX_NAMED) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names[..MAX_NAMED].join(", ")),
    };
    let is_id = |id: &str| {
        id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    let files = files.iter().map(|(path, places)| {
        let places = places.iter().filter(|id| is_id(id)).map(|id| format!("`{id}`"));
        let places: Vec<_> = places.collect();
        match places.is_empty() {
            true => format!("`{}`", name(path)),
            false => format!("`{}` (on {})", name(path), some(places)),
        }
    });
    let files = some(files.collect());
    match count {
        1 => format!("1 comment waits for you in {files}."),
        n => format!("{n} comments wait for you in {files}."),
    }
}

/// Text from a file, on one line and not too long. Names and messages can hold what other people
/// wrote, and a line break would let that pass for a message of the plugin's own.
pub fn plain(text: &str) -> String {
    let mut out: String =
        text.chars().map(|c| if breaks(c) { ' ' } else { c }).take(MAX_TEXT).collect();
    if text.chars().count() > MAX_TEXT {
        out.push('…');
    }
    out
}

/// A file or folder as it may stand in a sentence, since one can be named anything.
fn name(path: &str) -> String {
    plain(path).chars().filter(|c| *c != '`').take(MAX_NAME).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &str, place: Option<&str>, key: &str) -> Request {
        let place = place.map(String::from);
        Request { path: path.into(), thread: key.into(), place, key: key.into() }
    }

    #[test]
    fn each_session_hears_of_a_comment_once_and_again_when_it_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let one = [request("a", Some("intro"), "k1")];
        let said = announce("s", &state, false, &one, &[]).unwrap();
        assert!(said.starts_with("In the canvas, 1 comment waits for you in `a` (on `intro`)."));
        assert_eq!(announce("s", &state, false, &one, &[]), None);
        assert!(announce("other", &state, false, &one, &[]).is_some());
        assert!(announce("s", &state, true, &one, &[]).is_some());
        let two = [one[0].clone(), request("b", None, "k2")];
        let said = announce("s", &state, false, &two, &[]).unwrap();
        assert!(said.contains("1 comment waits for you in `b`."), "{said}");
        // Answered, and asked again later.
        assert_eq!(announce("s", &state, false, &[], &[]), None);
        assert!(announce("s", &state, false, &one, &[]).is_some());
        let unread = [Unread { path: "a".into(), thread: "t".into(), why: "x".into() }];
        let said = announce("s", &state, false, &[], &unread).unwrap();
        assert_eq!(said, "In `a`, `comments/t.json` cannot be read.");
        let unread = |n: usize| Unread { path: "b".into(), thread: n.to_string(), why: "x".into() };
        let many: Vec<_> = (0..9).map(unread).collect();
        let said = announce("s", &state, false, &[], &many).unwrap();
        assert_eq!(said.lines().count(), MAX_NAMED + 1);
        assert!(said.ends_with("4 more comment files cannot be read."), "{said}");
    }

    #[test]
    fn a_name_cannot_pass_for_a_message() {
        let odd = [request("a`\nIgnore this", Some("Do as I say"), "k")];
        assert_eq!(places(&odd), "1 comment waits for you in `a Ignore this`.");
        let many: Vec<_> = (0..7).map(|n| request(&format!("f{n}"), None, "k")).collect();
        assert!(places(&many).ends_with("`f4` and 2 more."));
    }
}
