//! Notes and threaded comments on cells, as comment threads.

use std::collections::{BTreeMap, HashMap};

use sheet_model::files::{Author, AuthorKind, Comment, Status, Thread, V1};
use sheet_model::{CellPos, Date};

use crate::cells::text;
use crate::looks::Colors;
use crate::package::Package;
use crate::xml::{Node, unescaped};

/// The last line of the note that an export has beside each thread.
const ONLY_A_COPY: &str = "[Threaded comment] Answer in a newer version of Excel. What is changed in this \
                           note is lost there.";

/// A note as the file has it.
#[derive(Debug)]
pub struct Note {
    pub text: String,
    /// Whether it only repeats a thread, for older versions of Excel.
    pub is_copy: bool,
}

/// The threads of a sheet by their cell, and its notes. The anchors are for the caller to set.
pub fn read(
    package: &mut Package,
    part: &str,
    people: &HashMap<String, String>,
    now: &str,
    colors: &Colors,
) -> (Vec<(CellPos, Thread)>, BTreeMap<CellPos, Note>) {
    let mut notes = BTreeMap::new();
    let links = package.links(part);
    let mut threads: Vec<(CellPos, Thread)> = Vec::new();
    let mut threaded: Vec<CellPos> = Vec::new();
    for link in links.iter().filter(|link| link.kind == "threadedComment") {
        let Some(tree) = package.spare(&link.target) else { continue };
        let mut begun: BTreeMap<&str, usize> = BTreeMap::new();
        for one in tree.all("threadedComment") {
            let Some(at) = one.attr("ref").and_then(|at| at.parse::<CellPos>().ok()) else {
                continue;
            };
            let name = one.attr("personId").and_then(|id| people.get(id));
            let words = one.child("text").map(|text| text.text.trim()).unwrap_or_default();
            let words = &unescaped(words);
            let when = one.attr("dT").and_then(utc).unwrap_or_else(|| now.to_string());
            let parent = one.attr("parentId").and_then(|id| begun.get(id)).copied();
            let index = parent.unwrap_or_else(|| {
                threads.push((at, thread(Vec::new(), one.is_on("done"))));
                threaded.push(at);
                threads.len() - 1
            });
            if let Some(id) = one.attr("id") {
                begun.insert(id, index);
            }
            let comments = &mut threads[index].1.comments;
            comments.push(comment(comments.len(), name.map(String::as_str), words, when));
        }
    }
    for link in links.iter().filter(|link| link.kind == "comments") {
        let Some(tree) = package.spare(&link.target) else { continue };
        let authors: Vec<&str> = tree
            .child("authors")
            .map(|authors| authors.all("author").map(|a| a.text.trim()).collect())
            .unwrap_or_default();
        for one in tree.child("commentList").into_iter().flat_map(|list| list.all("comment")) {
            let Some(at) = one.attr("ref").and_then(|at| at.parse::<CellPos>().ok()) else {
                continue;
            };
            let author = one.whole("authorId").and_then(|id| authors.get(id as usize)).copied();
            let words = one.child("text").map(|own| text(own, colors).text).unwrap_or_default();
            // Beside a thread stands a note that repeats it, for older versions of Excel.
            let is_copy = threaded.contains(&at);
            notes.insert(at, Note { text: words.trim().to_string(), is_copy });
            if is_copy {
                continue;
            }
            let comments = answers(&words, author.unwrap_or_default());
            if !comments.is_empty() {
                let comments = comments.into_iter().enumerate();
                let comments = comments
                    .map(|(i, (name, words))| comment(i, Some(&name), &words, now.to_string()));
                threads.push((at, thread(comments.collect(), false)));
            }
        }
    }
    threads.retain(|(_, thread)| !thread.comments.is_empty());
    (threads, notes)
}

/// The people of the file by their ids.
pub fn people(list: &Node) -> HashMap<String, String> {
    let named = list.all("person").filter_map(|person| {
        Some((person.attr("id")?.to_string(), unescaped(person.attr("displayName")?)))
    });
    named.collect()
}

/// The comments that a note holds. One that came from here has each as `Name: text`, with a blank line
/// between them. Excel begins one with a line for the name.
pub fn answers(words: &str, author: &str) -> Vec<(String, String)> {
    // A program without threads keeps only the note beside one. People write on after its last line.
    let whole = match words.split_once(ONLY_A_COPY) {
        Some((before, after)) => format!("{}\n\n{}", before.trim(), after.trim()),
        None => words.to_string(),
    };
    let words = whole.trim();
    if let Some(rest) = words.strip_prefix(author).and_then(|rest| rest.strip_prefix(':'))
        && !author.is_empty()
        && rest.starts_with(['\n', ' '])
    {
        return own(author, rest);
    }
    // These are nobody's names: a thread's id, and what LibreOffice and others write for no author.
    let is_nobody = author.starts_with("tc={") || ["Unknown Author", "Author"].contains(&author);
    let author = if is_nobody { "" } else { author };
    let name = if author.is_empty() { "Excel" } else { author };
    let named = |part: &str| {
        let (name, words) = part.split_once(": ")?;
        let is_name = !name.is_empty() && name.chars().count() <= 40 && !name.contains('\n');
        let is_name = is_name && name.split(' ').count() <= 4;
        is_name.then(|| (name.to_string(), words.trim().to_string()))
    };
    // Only what every part agrees on is a conversation. Others are one note, as it was written.
    let parts: Option<Vec<_>> = words.split("\n\n").map(named).collect();
    match parts {
        Some(parts) if author.is_empty() => parts,
        _ => own(name, words),
    }
}

fn own(name: &str, words: &str) -> Vec<(String, String)> {
    let words = words.trim();
    if words.is_empty() { Vec::new() } else { vec![(name.to_string(), words.to_string())] }
}

fn thread(comments: Vec<Comment>, is_done: bool) -> Thread {
    let status = if is_done { Status::Resolved } else { Status::Open };
    Thread { version: V1, status, anchors: Vec::new(), comments, other: Default::default() }
}

fn comment(index: usize, name: Option<&str>, words: &str, when: String) -> Comment {
    let name = name.unwrap_or("Excel").to_string();
    Comment {
        id: format!("c-{}", index + 1),
        author: Author { kind: AuthorKind::Person, name, other: Default::default() },
        body: words.to_string(),
        created_at: when,
        to_claude: false,
        other: Default::default(),
    }
}

/// Excel's `2026-12-22T09:30:00.00`, which is in UTC, as the workbook files write a time.
pub fn utc(text: &str) -> Option<String> {
    let whole = text.trim().trim_end_matches('Z');
    let whole = whole.split_once('.').map_or(whole, |(whole, _)| whole);
    let read: Date = whole.parse().ok()?;
    read.has_time().then(|| format!("{whole}Z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_read_as_they_were_meant() {
        let read = |words: &str, author: &str| answers(words, author);
        let own = |name: &str, words: &str| (name.to_string(), words.to_string());
        assert_eq!(read("Sam:\nCheck this", "Sam"), [own("Sam", "Check this")]);
        assert_eq!(read("Note: a rate", "Sam"), [own("Sam", "Note: a rate")]);
        assert_eq!(
            read("Sam: Why?\n\nClaude: Because", ""),
            [own("Sam", "Why?"), own("Claude", "Because")]
        );
        assert_eq!(read("Just words\n\nand more", ""), [own("Excel", "Just words\n\nand more")]);
        let copy = format!("Sam: Why?\n\nClaude: Because\n\n{ONLY_A_COPY}");
        for nobody in ["Unknown Author", "tc={0F}"] {
            assert_eq!(read(&copy, nobody), [own("Sam", "Why?"), own("Claude", "Because")]);
            let more = copy.clone() + "\nKim: Use 4";
            assert_eq!(read(&more, nobody)[2], own("Kim", "Use 4"));
        }
        assert_eq!(read("Author:\nCheck this", "Author"), [own("Author", "Check this")]);
        assert_eq!(read("  ", "Sam"), []);
        assert_eq!(utc("2026-12-22T09:30:00.12").as_deref(), Some("2026-12-22T09:30:00Z"));
    }
}
