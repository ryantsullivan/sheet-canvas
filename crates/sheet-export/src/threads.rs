//! Writes the comments of cells as Excel's threaded comments, which rust_xlsxwriter does not have.
//!
//! A sheet has a part with its comments, replies included, and the workbook one with the people who wrote
//! them. Beside each thread stands a note on the same cell, which versions of Excel before threads, and
//! other programs, show in its place. The writer below us makes those notes, with an author that says
//! which thread a note stands for. Excel takes the two together by that.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sheet_model::{CellPos, Date};

use crate::book::{Book, Comment, Sheet};
use crate::patch::{attribute, escape, unescape};
use crate::pivots::{HEAD, Parts};

const THREADS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const LINKS: &str = "http://schemas.microsoft.com/office/2017/10/relationships";
const TYPES: &str = "application/vnd.ms-excel";
/// The most characters of a cell's text, and so of a comment.
pub const LONGEST: usize = 32_000;
/// Ends the note beside a thread. Its first words are Excel's own for such a note, and the import looks
/// for the whole line.
const ONLY_A_COPY: &str = "\n\n[Threaded comment] Answer in a newer version of Excel. What is changed in \
                           this note is lost there.";

/// An id that is the same each time for the same words.
fn guid(words: &[&str]) -> String {
    let hash = |start: u64| {
        let bytes = words.iter().flat_map(|word| word.bytes().chain([0xff]));
        bytes.fold(start, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
    };
    let (a, b) = (hash(0xcbf2_9ce4_8422_2325), hash(0x6c62_272e_07bb_0142));
    // The fixed digits say that it is a made-up id, version 4.
    format!(
        "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
        a >> 32,
        a >> 16 & 0xffff,
        a & 0xfff,
        0x8000 | (b >> 48 & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// The ids of the comments of a cell. The first is the thread's.
fn ids(sheet: &str, at: CellPos, thread: &[Comment]) -> Vec<String> {
    let place = format!("{sheet}!{at}");
    let id = |(i, own): (usize, &Comment)| {
        guid(&[&place, &i.to_string(), &own.author, &own.text, own.at.as_deref().unwrap_or("")])
    };
    thread.iter().enumerate().map(id).collect()
}

/// The author and the words of the note beside a thread.
pub fn note(sheet: &str, at: CellPos, thread: &[Comment]) -> (String, String) {
    let words: Vec<_> = thread.iter().map(|own| format!("{}: {}", own.author, own.text)).collect();
    let words = words.join("\n\n");
    let most = LONGEST - ONLY_A_COPY.len();
    let words = crate::workbook::shortened(&words, most).unwrap_or(words);
    (format!("tc={}", ids(sheet, at, thread)[0]), words + ONLY_A_COPY)
}

/// Text as Excel keeps it, where `_x000D_` would be a sign of its own.
fn kept(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        let is_sign = c == '_'
            && text.as_bytes().get(i..i + 7).is_some_and(|sign| {
                sign[1] == b'x' && sign[2..6].iter().all(u8::is_ascii_hexdigit) && sign[6] == b'_'
            });
        // The code for the line under a word, which begins the sign.
        if is_sign { out.push_str("_x005F_") } else { out.push(c) }
    }
    out
}

/// A time in UTC as Excel writes it, or nothing for what is none.
fn time(at: &str) -> Option<String> {
    let whole = at.strip_suffix('Z')?;
    let whole = whole.split_once('.').map_or(whole, |(whole, _)| whole);
    let read: Date = whole.parse().ok()?;
    read.has_time().then(|| format!("{whole}.00"))
}

fn part(sheet: &Sheet, people: &mut BTreeMap<String, String>) -> Option<String> {
    let mut out = String::new();
    for (at, cell) in &sheet.cells {
        let ids = ids(&sheet.name, *at, &cell.comments);
        for (i, own) in cell.comments.iter().enumerate() {
            let person = people.entry(own.author.clone()).or_insert_with(|| guid(&[&own.author]));
            let _ = write!(out, "<threadedComment ref=\"{at}\"");
            if let Some(time) = own.at.as_deref().and_then(time) {
                let _ = write!(out, " dT=\"{time}\"");
            }
            let _ = write!(out, " personId=\"{person}\" id=\"{}\"", ids[i]);
            if i > 0 {
                let _ = write!(out, " parentId=\"{}\"", ids[0]);
            }
            let _ = write!(out, "><text>{}</text></threadedComment>", escape(&kept(&own.text)));
        }
    }
    let head = format!("{HEAD}<ThreadedComments xmlns=\"{THREADS}\">");
    (!out.is_empty()).then(|| format!("{head}{out}</ThreadedComments>"))
}

/// Adds the threads of every sheet, and their people, to a package.
pub fn add(book: &Book, parts: &mut Parts) {
    let mut people = BTreeMap::new();
    let mut n = 0;
    for (i, sheet) in book.sheets.iter().enumerate() {
        let Some(xml) = part(sheet, &mut people) else { continue };
        n += 1;
        let name = format!("threadedComments/threadedComment{n}.xml");
        let link = link("rIdThreads", "threadedComment", &format!("../{name}"));
        parts.extend_by(&format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1), &link);
        parts.add(format!("xl/{name}"), &format!("{TYPES}.threadedcomments+xml"), xml);
    }
    if people.is_empty() {
        return;
    }
    let mut xml = format!("{HEAD}<personList xmlns=\"{THREADS}\">");
    for (name, id) in &people {
        let name = attribute(&kept(name));
        let _ = write!(
            xml,
            "<person displayName=\"{name}\" id=\"{id}\" userId=\"{name}\" providerId=\"None\"/>"
        );
    }
    xml.push_str("</personList>");
    parts.extend_by(
        "xl/_rels/workbook.xml.rels",
        &link("rIdPeople", "person", "persons/person.xml"),
    );
    parts.add("xl/persons/person.xml".into(), &format!("{TYPES}.person+xml"), xml);
}

fn link(id: &str, kind: &str, target: &str) -> String {
    format!("<Relationship Id=\"{id}\" Type=\"{LINKS}/{kind}\" Target=\"{target}\"/>")
}

/// Gives each note of a part the id of its thread, which its author names.
pub fn tie(xml: String) -> String {
    let authors: Vec<String> = xml
        .split("<author>")
        .skip(1)
        .map(|rest| unescape(rest.split("</author>").next().unwrap_or_default()))
        .collect();
    let mut parts = xml.split("<comment ref=");
    let mut out = parts.next().unwrap_or_default().replacen(
        "<comments ",
        "<comments xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
         xmlns:xr=\"http://schemas.microsoft.com/office/spreadsheetml/2014/revision\" \
         mc:Ignorable=\"xr\" ",
        1,
    );
    for part in parts {
        let (tag, rest) = part.split_once('>').unwrap_or((part, ""));
        let _ = write!(out, "<comment ref={tag}");
        let author = tag.split_once("authorId=\"").and_then(|(_, id)| {
            let id: usize = id.split('"').next()?.parse().ok()?;
            authors.get(id)?.strip_prefix("tc=")
        });
        if let Some(id) = author {
            let _ = write!(out, " shapeId=\"0\" xr:uid=\"{id}\"");
        }
        let _ = write!(out, ">{rest}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_signs_are_excels() {
        assert_eq!(time("2026-12-22T09:30:00Z").as_deref(), Some("2026-12-22T09:30:00.00"));
        assert_eq!(time("2026-12-22T09:30:00.123Z").as_deref(), Some("2026-12-22T09:30:00.00"));
        assert_eq!(time("yesterday"), None);
        assert_eq!(time("2026-12-22Z"), None);
        assert_eq!(kept("a_x000D_b _x é_xyz_"), "a_x005F_x000D_b _x é_xyz_");
        assert_eq!(kept("_x000D_x000D_"), "_x005F_x000D_x005F_x000D_");
        let id = guid(&["a", "b"]);
        assert!(id.len() == 38 && id != guid(&["ab", ""]), "{id}");
    }
}
