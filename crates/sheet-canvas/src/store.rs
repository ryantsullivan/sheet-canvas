//! A workbook folder on disk, read into and written from its live document.
//!
//! The folder is the source. A file is written only when something in it changed, and a file that
//! does not read is reported and left alone, so nothing a person or git put there is lost.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use canvas_engine::Persist;
use canvas_engine::docs::{ORIGIN_DISK, remove_file, write_atomic};
use canvas_engine::yrs::{Doc, Transact, Uuid};
use serde_json::{Map as Json, Value};
use sheet_live::wire::{self, Axes, Entries};
use sheet_live::{Files, Following, Wire};
use sheet_model::CellPos;
use sheet_model::cells::{CellLine, Cells, Note, SheetCells};
use sheet_model::json::{read_json, write_json};

pub const BOOK_FILE: &str = "workbook.json";
const STYLES_FILE: &str = "styles.json";

/// The folders whose JSON files belong to the live workbook. `publish/` is an output.
const FOLDERS: [&str; 10] = [
    "sheets",
    "tables",
    "charts",
    "scenarios",
    "walkthroughs",
    "comments",
    "pivots",
    "data",
    "dashboards",
    "suggestions",
];

/// The fields of `workbook.json` in the order a new one has them.
const BOOK_FIELDS: [&str; 8] =
    ["version", "name", "sheets", "names", "watched", "kit", "mode", "state"];

/// What the document and the folder last agreed on.
#[derive(Clone, Debug, Default)]
struct Base {
    /// Every file as it was read or written, by its path in the folder.
    texts: BTreeMap<String, String>,
    files: Files,
    /// What is wrong with a file, by its path.
    problems: BTreeMap<String, Vec<String>>,
    /// The files that do not read. They are never written over; what the document changes there is
    /// written once they read again.
    unread: BTreeSet<String>,
    /// The files whose changes in the document are not saved, because the file did not read.
    waiting: BTreeSet<String>,
    /// The files for which the document holds something that does not read, so they are left alone.
    odd: BTreeSet<String>,
}

/// Reads and writes workbook folders under the project root.
pub struct SheetStore {
    root: PathBuf,
    /// By workbook. Two first calls at once load a workbook twice and one document is dropped, so each
    /// base is kept with its own document's id until one of them is saved or merged.
    bases: Mutex<HashMap<String, Vec<(Uuid, Base)>>>,
    /// What the document of each workbook held the last time, by workbook. It is held across a whole
    /// save or merge, so the two never interleave.
    seen: Mutex<HashMap<String, Seen>>,
}

/// A document as it was read last, so that the next save reads only what changed since.
#[derive(Default)]
struct Seen {
    following: Following,
    wire: Wire,
    files: Files,
}

impl Seen {
    fn read(&mut self, doc: &Doc) {
        let changes = self.following.news(doc, &self.wire);
        if !changes.is_empty() {
            let mut now = self.wire.clone();
            now.apply(&changes);
            self.files = now.files_after(&self.wire, &self.files);
            self.wire = now;
        }
    }
}

impl SheetStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root, bases: Mutex::default(), seen: Mutex::default() }
    }

    /// What is wrong with an open workbook's files, as sentences that name the file.
    pub fn problems(&self, path: &str) -> Vec<String> {
        let bases = self.bases.lock().unwrap();
        let Some((_, base)) = bases.get(path).and_then(|all| all.last()) else { return Vec::new() };
        let odd = base.odd.iter().map(|file| {
            format!("{file}: the open workbook holds something for it that does not read, so it is left as it is")
        });
        let listed = base
            .problems
            .iter()
            .flat_map(|(file, list)| list.iter().map(move |problem| format!("{file}: {problem}")));
        listed.chain(odd).collect()
    }

    /// The files with changes that cannot be saved, because the file on disk does not read.
    pub fn waiting(&self, path: &str) -> Vec<String> {
        let bases = self.bases.lock().unwrap();
        let last = bases.get(path).and_then(|all| all.last());
        last.into_iter().flat_map(|(_, base)| base.waiting.iter().cloned()).collect()
    }

    /// Every file of an open workbook, on disk now or when it was last read.
    pub fn files(&self, path: &str) -> HashSet<PathBuf> {
        let folder = self.root.join(path);
        let known =
            self.bases.lock().unwrap().get(path).and_then(|all| all.last()).map(|(_, base)| {
                base.texts.keys().chain(&base.unread).cloned().collect::<Vec<_>>()
            });
        let now = list(&folder).unwrap_or_default().into_iter();
        now.chain(known.into_iter().flatten()).map(|file| folder.join(file)).collect()
    }

    fn base(&self, key: &str, doc: &Doc) -> Option<Base> {
        let bases = self.bases.lock().unwrap();
        let mut all = bases.get(key)?.iter();
        all.find(|(id, _)| *id == doc.guid()).map(|(_, base)| base.clone())
    }

    /// A document that is saved or merged is the one in use, so what others loaded goes.
    fn set_base(&self, key: &str, doc: &Doc, base: Base) {
        self.bases.lock().unwrap().insert(key.to_string(), vec![(doc.guid(), base)]);
    }
}

/// The paths in the folder that a live workbook is made of.
fn list(folder: &Path) -> anyhow::Result<Vec<String>> {
    let mut out: Vec<String> = [BOOK_FILE, STYLES_FILE]
        .into_iter()
        .filter(|name| folder.join(name).is_file())
        .map(str::to_string)
        .collect();
    for name in FOLDERS {
        let entries = match std::fs::read_dir(folder.join(name)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("{name}/ cannot be read")),
        };
        for entry in entries {
            let file = entry?.file_name().to_string_lossy().into_owned();
            let path = format!("{name}/{file}");
            let cells = name == "sheets" && file.ends_with(".cells") && !file.starts_with('.');
            if cells || is_part(&path) {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// The id of the sheet whose cells are in this file.
fn cells_file(path: &str) -> Option<&str> {
    path.strip_prefix("sheets/")?.strip_suffix(".cells")
}

fn is_id(id: &str) -> bool {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&id.len())
        && id.bytes().next().is_some_and(word)
        && id.bytes().all(|b| word(b) || b == b'-')
}

/// Whether a path may be one of the workbook's JSON files. A page can put any key in the document, and
/// none may reach outside the folder.
fn is_part(path: &str) -> bool {
    let Some((folder, file)) = path.split_once('/') else { return path == STYLES_FILE };
    FOLDERS.contains(&folder)
        && file.ends_with(".json")
        && !file.starts_with('.')
        && !file.contains(['/', '\\', '\0'])
}

/// What is wrong with the files of a workbook, by their path in its folder.
pub(crate) fn problems_in(folder: &Path) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    Ok(read_folder(folder, &Base::default())?.problems)
}

/// Reads the folder. What does not read keeps what `last` had for it.
fn read_folder(folder: &Path, last: &Base) -> anyhow::Result<Base> {
    let mut out = Base::default();
    for path in list(folder)? {
        let mut problems = Vec::new();
        let read = std::fs::read(folder.join(&path));
        let text = match read.map(String::from_utf8) {
            // It went while the folder was being read.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => Err(format!("cannot be read ({e})")),
            Ok(Err(_)) => Err("is not UTF-8 text".to_string()),
            Ok(Ok(text))
                if last.texts.get(&path) == Some(&text) && !last.unread.contains(&path) =>
            {
                // Nothing new, so there is nothing to read again.
                keep(&mut out, last, &path);
                if let Some(problems) = last.problems.get(&path) {
                    out.problems.insert(path, problems.clone());
                }
                continue;
            }
            // An editor or git may be halfway through writing it.
            Ok(Ok(text)) if text.trim().is_empty() => Err("is empty".to_string()),
            Ok(Ok(text)) => Ok(text),
        };
        let taken = text.and_then(|text| {
            if let Some(id) = cells_file(&path) {
                if !is_id(id) {
                    return Err(
                        "has a name that is not an id: use lowercase letters, digits and hyphens"
                            .into(),
                    );
                }
                let (sheet, found) = SheetCells::read(&text);
                problems.extend(found.iter().map(ToString::to_string));
                out.files.sheets.insert(id.to_string(), sheet);
            } else {
                let value: Value =
                    read_json(&text).map_err(|e| format!("is not valid JSON ({e})"))?;
                match value {
                    Value::Object(book) if path == BOOK_FILE => out.files.book = book,
                    value if path != BOOK_FILE => {
                        out.files.parts.insert(path.clone(), value);
                    }
                    _ => return Err("is not a JSON object".into()),
                }
            }
            out.texts.insert(path.clone(), text);
            Ok(())
        });
        if let Err(why) = taken {
            keep(&mut out, last, &path);
            if last.waiting.contains(&path) {
                out.waiting.insert(path.clone());
            }
            out.unread.insert(path.clone());
            problems.push(format!("{why}, so it is left as it is"));
        }
        if !problems.is_empty() {
            out.problems.insert(path, problems);
        }
    }
    if !out.texts.contains_key(BOOK_FILE) {
        let why = match out.problems.get(BOOK_FILE) {
            Some(problems) => format!("{BOOK_FILE} {}", problems.join("; ")),
            None => format!("there is no {BOOK_FILE} in {}", folder.display()),
        };
        anyhow::bail!("This is not a workbook that can be opened: {why}.");
    }
    Ok(out)
}

/// Carries one file over from the last read.
fn keep(out: &mut Base, last: &Base, path: &str) {
    let Some(text) = last.texts.get(path) else { return };
    out.texts.insert(path.to_string(), text.clone());
    if path == BOOK_FILE {
        out.files.book = last.files.book.clone();
    } else if let Some(id) = cells_file(path) {
        if let Some(sheet) = last.files.sheets.get(id) {
            out.files.sheets.insert(id.to_string(), sheet.clone());
        }
    } else if let Some(value) = last.files.parts.get(path) {
        out.files.parts.insert(path.to_string(), value.clone());
    }
}

/// `workbook.json` with its fields where they were, and new ones in their usual order.
fn in_order(mut book: Json<String, Value>, last: &Json<String, Value>) -> Json<String, Value> {
    let mut out = Json::new();
    let usual = BOOK_FIELDS.iter().map(ToString::to_string);
    for key in last.keys().cloned().chain(usual) {
        if let Some(value) = book.shift_remove(&key) {
            out.insert(key, value);
        }
    }
    out.extend(book);
    out
}

/// Puts the notes of a sheet's file back above the cells they belong to, wherever those are now.
fn with_notes(mut sheet: SheetCells, last: Option<&SheetCells>) -> SheetCells {
    let Some(last) = last else { return sheet };
    let (then, now) = (Axes::of(last), Axes::of(&sheet));
    // The document holds the lines that could not be read; their place among the notes is here.
    let mut broken: BTreeMap<_, _> = std::mem::take(&mut sheet.notes)
        .into_iter()
        .filter_map(|note| Some((note.before?, note)))
        .collect();
    let moved = |pos| now.pos(&then.key(pos));
    let mut notes = Vec::new();
    // A cell can have several lines that do not read. All of them stay until it is dealt with.
    let still: BTreeSet<CellPos> = broken.keys().copied().collect();
    let lines: BTreeMap<usize, CellPos> =
        last.broken().into_iter().map(|(pos, note)| (note, pos)).collect();
    for (at, note) in last.notes.iter().enumerate() {
        // A cell that is gone leaves its note where it was.
        let before = note.before.map(|pos| moved(pos).unwrap_or(pos));
        let mut note = Note { before, text: note.text.clone() };
        if let Some(pos) = lines.get(&at).copied() {
            match moved(pos).filter(|now| still.contains(now)) {
                Some(now) => {
                    broken.remove(&now);
                    if now != pos {
                        let rest = note.text.trim_start();
                        let rest =
                            rest.split_once(char::is_whitespace).map_or("", |(_, rest)| rest);
                        note.text = format!("{now} {rest}").trim_end().to_string();
                    }
                }
                None => note.set_aside(),
            }
        }
        notes.push(note);
    }
    notes.extend(broken.into_values());
    sheet.notes = notes;
    sheet
}

/// Writes what differs from `last`, and gives back what the folder holds now with the files written.
///
/// The canvas can stop between any two files (`tests/saving.rs`). So all texts are made before the first
/// is written, and nothing goes from one file before it is in another: a sheet that gave cells away comes
/// after the one that got them ([`receivers_first`]), and what goes altogether comes last.
fn write_folder(folder: &Path, now: Files, last: &Base) -> anyhow::Result<(Base, Vec<PathBuf>)> {
    // Without its workbook.json the folder was taken away, or never there, so every file that is
    // missing is written. One that is there may have changed since, and is left alone.
    let lost = !folder.join(BOOK_FILE).exists();
    let missing = |path: &str| lost && !folder.join(path).exists();
    let mut last = last.clone();
    last.unread.retain(|path| !missing(path));
    last.problems.retain(|path, _| !missing(path));
    let last = &last;
    let mut out =
        Base { problems: last.problems.clone(), unread: last.unread.clone(), ..Base::default() };
    for path in &last.unread {
        keep(&mut out, last, path);
    }
    let mut writes: Vec<String> = Vec::new();
    let mut put = |path: String, text: Option<String>, out: &mut Base| {
        let old = last.texts.get(&path);
        let is_new = text.is_some() && text.as_ref() != old;
        if is_new || missing(&path) {
            writes.push(path.clone());
        }
        out.texts.insert(path, text.or_else(|| old.cloned()).unwrap_or_default());
    };
    for (id, sheet) in now.sheets.into_iter().filter(|(id, _)| is_id(id)) {
        let path = format!("sheets/{id}.cells");
        let old = last.files.sheets.get(&id);
        let same = old.is_some_and(|old| wire::is_same_sheet(old, &sheet));
        if last.unread.contains(&path) {
            if !same {
                out.waiting.insert(path);
            }
            continue;
        }
        let (sheet, text) = match old {
            Some(old) if same => (old.clone(), None),
            _ => {
                let cells = sheet.cells.clone();
                let text = with_notes(sheet, old).write(last.texts.get(&path).map(String::as_str));
                let (mut sheet, problems) = SheetCells::read(&text);
                if sheet.cells == cells {
                    // What is shared needs no comparing the next time.
                    sheet.cells = cells;
                }
                out.problems.remove(&path);
                if !problems.is_empty() {
                    let problems = problems.iter().map(ToString::to_string).collect();
                    out.problems.insert(path.clone(), problems);
                }
                (sheet, Some(text))
            }
        };
        put(path, text, &mut out);
        out.files.sheets.insert(id, sheet);
    }
    for (path, value) in now.parts.into_iter().filter(|(path, _)| is_part(path)) {
        let same = last.files.parts.get(&path) == Some(&value);
        if last.unread.contains(&path) {
            if !same {
                out.waiting.insert(path);
            }
            continue;
        }
        put(
            path.clone(),
            (!same).then(|| write_json(&value, last.texts.get(&path).map(String::as_str))),
            &mut out,
        );
        out.files.parts.insert(path, value);
    }
    let book = in_order(now.book, &last.files.book);
    let same = book == last.files.book;
    if last.unread.contains(BOOK_FILE) {
        if !same {
            out.waiting.insert(BOOK_FILE.to_string());
        }
    } else {
        let text = (!same).then(|| {
            write_json(&Value::Object(book.clone()), last.texts.get(BOOK_FILE).map(String::as_str))
        });
        // After all others: a workbook.json that names a sheet always finds it.
        put(BOOK_FILE.to_string(), text, &mut out);
        out.files.book = book;
    }
    let (sheets, others) = writes.into_iter().partition(|path: &String| cells_file(path).is_some());
    let mut written = Vec::new();
    for path in receivers_first(sheets, &last.files, &out.files).into_iter().chain::<Vec<_>>(others)
    {
        let file = folder.join(&path);
        write_atomic(&file, out.texts[&path].as_bytes())
            .with_context(|| format!("{path} could not be written"))?;
        written.push(file);
    }
    let gone = |path: &&String| !out.texts.contains_key(*path) && !last.unread.contains(*path);
    for path in last.texts.keys().filter(gone) {
        remove_file(&folder.join(path)).with_context(|| format!("{path} could not be removed"))?;
    }
    Ok((out, written))
}

/// Puts the files of sheets in an order in which cells that moved are in the sheet that got them before they
/// go from the one that gave them. Two sheets that gave cells to each other cannot both be first, so the one
/// that gave fewer is, and those can be lost when the save stops right after it.
fn receivers_first(mut paths: Vec<String>, before: &Files, now: &Files) -> Vec<String> {
    if paths.len() < 2 {
        return paths;
    }
    let mut changes: Vec<HashMap<u64, i64>> = Vec::new();
    for path in &paths {
        let id = cells_file(path).unwrap_or_default();
        changes.push(contents_changed(before.sheets.get(id), now.sheets.get(id)));
    }
    let given = |from: &HashMap<u64, i64>, to: &HashMap<u64, i64>| -> i64 {
        let lost = from.iter().filter(|(_, count)| **count < 0);
        lost.map(|(what, count)| (-count).min(to.get(what).copied().unwrap_or(0)).max(0)).sum()
    };
    let mut ordered = Vec::new();
    while !paths.is_empty() {
        let to_later = |at: &usize| -> i64 {
            let others = changes.iter().enumerate().filter(|(other, _)| other != at);
            others.map(|(_, to)| given(&changes[*at], to)).sum()
        };
        let next = (0..paths.len()).min_by_key(to_later).unwrap_or(0);
        ordered.push(paths.remove(next));
        changes.remove(next);
    }
    ordered
}

/// How many more cells of a sheet hold each content than before, or fewer. A content is known by its hash.
fn contents_changed(before: Option<&SheetCells>, now: Option<&SheetCells>) -> HashMap<u64, i64> {
    let none = Cells::default();
    let cells = |sheet: Option<&'_ SheetCells>| sheet.map(|sheet| sheet.cells.clone());
    let (before, now) = (cells(before), cells(now));
    let (before, now) = (before.as_ref().unwrap_or(&none), now.as_ref().unwrap_or(&none));
    let mut changed = HashMap::new();
    let mut count = |cell: Option<&CellLine>, by: i64| {
        if let Some(cell) = cell {
            let mut hasher = DefaultHasher::new();
            CellLine::new(cell.content.clone()).text(CellPos::new(1, 1)).hash(&mut hasher);
            *changed.entry(hasher.finish()).or_default() += by;
        }
    };
    for (_, before, now) in before.differences(now) {
        count(before, -1);
        count(now, 1);
    }
    changed
}

/// Makes a new workbook folder. Refuses one that already holds a workbook.
pub fn create(folder: &Path, files: Files) -> anyhow::Result<()> {
    if folder.join(BOOK_FILE).exists() {
        anyhow::bail!("There is already a workbook at {}; open it instead.", folder.display());
    }
    std::fs::create_dir_all(folder)?;
    if let Some(file) = list(folder)?.first() {
        anyhow::bail!(
            "{} has no {BOOK_FILE} but still holds files of a workbook, such as {file}, so nothing was \
             written. Bring back its {BOOK_FILE}, or choose another folder.",
            folder.display()
        );
    }
    write_folder(folder, files, &Base::default())?;
    Ok(())
}

/// A workbook folder's content, to start a new workbook from.
pub fn read(folder: &Path) -> anyhow::Result<Files> {
    let read = read_folder(folder, &Base::default())?;
    if let Some(file) = read.unread.first() {
        let why = read.problems.get(file).map(|list| list.join("; ")).unwrap_or_default();
        anyhow::bail!("{} cannot be copied, because {file} {why}.", folder.display());
    }
    Ok(read.files)
}

/// The files as the document has them. Where it holds something that does not read, the file keeps
/// what it had, since only a value that is gone may take a file away. Names those files too.
fn whole(Seen { wire, files, .. }: &Seen, last: &Base) -> (Files, BTreeSet<String>) {
    let mut wire = Cow::Borrowed(wire);
    let mut odd = BTreeSet::new();
    let shapes = wire.0.get(wire::SHEETS).into_iter().flatten();
    let shapes = shapes.filter(|(_, text)| *text == wire::UNKNOWN).map(|(key, _)| key.clone());
    let shapes: Vec<String> = shapes.collect();
    if !shapes.is_empty() {
        let was = last.files.wire();
        for key in shapes {
            odd.insert(format!("sheets/{}.cells", key.split('/').next().unwrap_or_default()));
            let old = was.get(wire::SHEETS, &key).cloned().unwrap_or_default();
            wire.to_mut().set(wire::SHEETS, &key, old);
        }
    }
    let mut files = match &wire {
        Cow::Borrowed(_) => files.clone(),
        Cow::Owned(wire) => wire.files(),
    };
    for path in wire.0.get(wire::PARTS).into_iter().flat_map(Entries::keys) {
        if !files.parts.contains_key(path) && is_part(path) {
            odd.insert(path.clone());
            if let Some(value) = last.files.parts.get(path) {
                files.parts.insert(path.clone(), value.clone());
            }
        }
    }
    for (path, id) in wire.odd_comments() {
        // The other comments are written, and this one stays as the file has it.
        let saved =
            last.files.parts.get(&path).and_then(|thread| thread.get("comments")?.as_array());
        let was = saved.into_iter().flatten().enumerate();
        let was = was.into_iter().find(|(_, comment)| comment.get("id").is_some_and(|i| i == id));
        if let Some((at, comment)) = was
            && let Some(Value::Object(thread)) = files.parts.get_mut(&path)
            && let Value::Array(list) =
                thread.entry("comments").or_insert_with(|| Value::Array(Vec::new()))
        {
            list.insert(at.min(list.len()), comment.clone());
        }
        odd.insert(path);
    }
    for (field, text) in wire.0.get(wire::BOOK).into_iter().flatten() {
        if serde_json::from_str::<Value>(text).is_err() {
            odd.insert(BOOK_FILE.to_string());
            if let Some(value) = last.files.book.get(field) {
                files.book.insert(field.clone(), value.clone());
            }
        }
    }
    (files, odd)
}

impl Persist for SheetStore {
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()> {
        let base = read_folder(&self.root.join(key), &Base::default())?;
        let changes = Wire::changes(&Wire::default(), &base.files.wire());
        wire::write(&mut doc.transact_mut_with(ORIGIN_DISK), &changes);
        self.bases.lock().unwrap().entry(key.to_string()).or_default().push((doc.guid(), base));
        Ok(())
    }

    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>> {
        let mut seen = self.seen.lock().unwrap();
        let seen = seen.entry(key.to_string()).or_default();
        let folder = self.root.join(key);
        let last = self.base(key, doc).unwrap_or_default();
        seen.read(doc);
        let (now, odd) = whole(seen, &last);
        let (mut base, written) = write_folder(&folder, now, &last)?;
        base.odd = odd;
        self.set_base(key, doc, base);
        Ok(written)
    }

    fn watch_paths(&self, key: &str) -> Vec<PathBuf> {
        vec![self.root.join(key)]
    }

    fn merge_from_disk(&self, key: &str, doc: &Doc, _changed: &[PathBuf]) -> anyhow::Result<()> {
        let mut all = self.seen.lock().unwrap();
        let seen = all.entry(key.to_string()).or_default();
        let last = self.base(key, doc).unwrap_or_default();
        let mut disk = read_folder(&self.root.join(key), &last)?;
        if last.files != disk.files {
            let (was, is) = (last.files.wire(), disk.files.wire());
            let mut txn = doc.transact_mut_with(ORIGIN_DISK);
            let now = Wire::read(&txn);
            wire::write(&mut txn, &wire::merge(&was, &now, &is));
        }
        // Kept until the save below has worked. When it fails, the engine merges again.
        disk.waiting.extend(last.waiting.iter().cloned());
        seen.read(doc);
        disk.odd = whole(seen, &disk).1;
        let fixed = disk.waiting.iter().any(|path| !disk.unread.contains(path));
        self.set_base(key, doc, disk);
        drop(all);
        if fixed {
            // Write what changed in the document while the file could not take it.
            self.save(key, doc)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "bike-share.sheet";

    fn example() -> PathBuf {
        Path::new("../../examples").join(KEY)
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            match entry.path() {
                path if path.is_dir() => copy(&path, &to.join(entry.file_name())),
                path => {
                    std::fs::copy(path, to.join(entry.file_name())).unwrap();
                }
            }
        }
    }

    struct Open {
        dir: tempfile::TempDir,
        store: SheetStore,
        doc: Doc,
    }

    impl Open {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            copy(&example(), &dir.path().join(KEY));
            let store = SheetStore::new(dir.path().to_path_buf());
            let doc = Doc::new();
            store.load(KEY, &doc).unwrap();
            Self { dir, store, doc }
        }

        fn path(&self, file: &str) -> PathBuf {
            self.dir.path().join(KEY).join(file)
        }

        fn text(&self, file: &str) -> String {
            std::fs::read_to_string(self.path(file)).unwrap()
        }

        fn change(&self, map: &str, key: &str, value: Option<&str>) {
            let mut wire = Wire::read(&self.doc.transact());
            let before = wire.clone();
            match value {
                Some(value) => wire.set(map, key, value.to_string()),
                None => {
                    wire.0.get_mut(map).unwrap().remove(key);
                }
            }
            wire::write(&mut self.doc.transact_mut(), &Wire::changes(&before, &wire));
        }

        fn get(&self, map: &str, key: &str) -> Option<String> {
            Wire::read(&self.doc.transact()).get(map, key).cloned()
        }

        fn save(&self) -> Vec<String> {
            let written = self.store.save(KEY, &self.doc).unwrap();
            let folder = self.dir.path().join(KEY);
            let names = written.iter().map(|p| p.strip_prefix(&folder).unwrap());
            names.map(|p| p.display().to_string()).collect()
        }

        fn merge(&self) {
            self.store.merge_from_disk(KEY, &self.doc, &[]).unwrap();
        }
    }

    #[test]
    fn opening_and_saving_changes_no_file() {
        let open = Open::new();
        assert_eq!(open.store.problems(KEY), [""; 0]);
        assert_eq!(open.save(), [""; 0]);
    }

    #[test]
    fn an_edit_changes_one_line_of_one_file() {
        let open = Open::new();
        let before = open.text("sheets/inputs.cells");
        open.change(
            "cells:inputs",
            "r2/c2",
            Some(r#"{"v":450,"role":"input","format":"integer"}"#),
        );
        assert_eq!(open.save(), ["sheets/inputs.cells"]);
        let after = open.text("sheets/inputs.cells");
        let changed: Vec<_> = before.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(changed, [("B2   400  @input fmt:integer", "B2   450  @input fmt:integer")]);

        open.change(wire::BOOK, "state", Some("\"review\""));
        assert_eq!(open.save(), ["workbook.json"]);
        let book: Value = serde_json::from_str(&open.text("workbook.json")).unwrap();
        let fields: Vec<_> = book.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["version", "name", "sheets", "names", "watched", "kit", "state"]);
    }

    #[test]
    fn edits_on_disk_reach_the_document_and_keep_edits_not_saved_yet() {
        let open = Open::new();
        open.change("cells:inputs", "r2/c2", Some(r#"{"v":450}"#));
        let edited = open.text("sheets/inputs.cells").replace("B3   150", "B3   175");
        std::fs::write(open.path("sheets/inputs.cells"), edited).unwrap();
        std::fs::remove_file(open.path("charts/revenue-and-cost.json")).unwrap();
        open.merge();
        assert!(open.get("cells:inputs", "r3/c2").unwrap().contains("175"));
        assert_eq!(open.get("cells:inputs", "r2/c2").unwrap(), r#"{"v":450}"#);
        assert_eq!(open.get(wire::PARTS, "charts/revenue-and-cost.json"), None);
        assert_eq!(open.save(), ["sheets/inputs.cells"]);
        let text = open.text("sheets/inputs.cells");
        assert!(text.contains("B2   450\n") && text.contains("B3   175"), "{text}");
    }

    #[test]
    fn a_file_that_does_not_read_is_left_alone_and_named() {
        let open = Open::new();
        std::fs::write(open.path("styles.json"), "{ not yet").unwrap();
        std::fs::write(open.path("sheets/plan.cells"), "").unwrap();
        open.merge();
        assert!(open.get(wire::PARTS, "styles.json").is_some());
        assert!(open.get("sheets", "plan/name").is_some());
        let problems = open.store.problems(KEY).join("\n");
        assert!(problems.contains("styles.json: is not valid JSON"), "{problems}");
        open.change("cells:inputs", "r2/c2", Some(r#"{"v":450}"#));
        assert_eq!(open.save(), ["sheets/inputs.cells"]);
        let styles = r#"{"version":1,"styles":{}}"#;
        open.change(wire::PARTS, "styles.json", Some(styles));
        assert_eq!(open.save(), [""; 0]);
        assert_eq!(open.text("styles.json"), "{ not yet");
        // Once it reads again, the change made meanwhile is written.
        std::fs::copy(example().join("styles.json"), open.path("styles.json")).unwrap();
        open.merge();
        assert_eq!(open.text("styles.json"), "{\n  \"version\": 1,\n  \"styles\": {}\n}\n");

        std::fs::write(open.path("workbook.json"), "[]").unwrap();
        let fresh = SheetStore::new(open.dir.path().to_path_buf());
        let error = fresh.load(KEY, &Doc::new()).unwrap_err().to_string();
        assert!(error.contains("workbook.json is not a JSON object"), "{error}");
    }

    #[test]
    fn notes_follow_their_cells_and_broken_lines_are_set_aside() {
        let open = Open::new();
        let text = "# sheet: Inputs\n# keep me\nA1 1\nA2 oops\nA3 3\n";
        std::fs::write(open.path("sheets/inputs.cells"), text).unwrap();
        open.merge();
        assert_eq!(open.store.problems(KEY).len(), 1);
        open.change("sheets", "inputs/rows", Some("rnew"));
        open.save();
        let moved = open.text("sheets/inputs.cells");
        assert!(moved.contains("# keep me\nA2   1\nA3 oops\nA4   3\n"), "{moved}");
        open.change("cells:inputs", "r2/c1", Some(r#"{"v":2}"#));
        open.save();
        let fixed = open.text("sheets/inputs.cells");
        assert!(fixed.contains("# duplicate: A3 oops") && fixed.contains("A3   2\n"), "{fixed}");
        open.merge();
        assert_eq!(open.save(), [""; 0]);
    }

    #[test]
    fn a_style_added_while_its_file_did_not_read_joins_the_repaired_one() {
        let open = Open::new();
        std::fs::write(open.path("styles.json"), "<<<<<<< ours").unwrap();
        let store = SheetStore::new(open.dir.path().to_path_buf());
        let open = Open { doc: Doc::new(), store, ..open };
        open.store.load(KEY, &open.doc).unwrap();
        open.change(wire::PARTS, "styles.json", Some(r#"{"styles":{"mine":{"bold":true}}}"#));
        assert_eq!(open.save(), [""; 0]);
        assert_eq!(open.store.waiting(KEY), ["styles.json"]);
        let theirs = r#"{"version":1,"styles":{"strong":{"bold":true}}}"#;
        std::fs::write(open.path("styles.json"), theirs).unwrap();
        // The first try cannot write, so the change goes on waiting and is tried again.
        let unwritable = format!("comments/{}.json", "x".repeat(300));
        open.change(wire::PARTS, &unwritable, Some("{}"));
        assert!(open.store.merge_from_disk(KEY, &open.doc, &[]).is_err());
        assert_eq!(open.store.waiting(KEY), ["styles.json"]);
        open.change(wire::PARTS, &unwritable, None);
        open.merge();
        assert!(open.store.waiting(KEY).is_empty());
        let text = open.text("styles.json");
        assert!(text.contains("mine") && text.contains("strong"), "{text}");
    }

    #[test]
    fn two_lines_that_do_not_read_both_stay_until_their_cell_is_dealt_with() {
        let open = Open::new();
        let text = "# sheet: Inputs\nA1 1\nA2 oops\nA2 1o0\nA3 3\n";
        std::fs::write(open.path("sheets/inputs.cells"), text).unwrap();
        open.merge();
        open.change("cells:inputs", "r5/c1", Some(r#"{"v":5}"#));
        open.change("sheets", "inputs/rows", Some("rnew"));
        open.save();
        let moved = open.text("sheets/inputs.cells");
        assert!(moved.contains("A3 oops\nA3 1o0\n") && !moved.contains("duplicate"), "{moved}");
        open.change("cells:inputs", "r2/c1", Some(r#"{"v":2}"#));
        open.save();
        assert_eq!(open.text("sheets/inputs.cells").matches("# duplicate: A3").count(), 2);
    }

    #[test]
    fn a_comment_that_does_not_read_keeps_none_of_the_others_off_the_disk() {
        let open = Open::new();
        open.change("comments", "t-7k2m/c-1", Some("{ cut"));
        let answer = json!({"id": "c-2", "author": {"kind": "claude", "name": "Claude"},
            "body": "From the operations team.", "createdAt": "2026-12-22T09:31:00Z"});
        open.change("comments", "t-7k2m/c-2", Some(&answer.to_string()));
        open.save();
        let text = open.text("comments/t-7k2m.json");
        let first = text.find("Where does 3.5 come from?").unwrap();
        assert!(first < text.find("From the operations team.").unwrap(), "{text}");
        assert!(open.store.problems(KEY)[0].starts_with("comments/t-7k2m.json"));
    }

    #[test]
    fn what_does_not_read_in_the_document_takes_no_file_away() {
        let open = Open::new();
        let (styles, book) = (open.text("styles.json"), open.text("workbook.json"));
        open.change(wire::PARTS, "styles.json", Some("{ cut"));
        {
            use canvas_engine::yrs::{Map, MapPrelim, WriteTxn};
            let mut txn = open.doc.transact_mut();
            let map = txn.get_or_insert_map(wire::BOOK);
            map.insert(&mut txn, "names", MapPrelim::default());
            let map = txn.get_or_insert_map(wire::SHEETS);
            map.insert(&mut txn, "plan/name", MapPrelim::default());
        }
        assert_eq!(open.save(), [""; 0]);
        assert_eq!((open.text("styles.json"), open.text("workbook.json")), (styles, book));
        assert_eq!(open.store.problems(KEY).len(), 3);
        // A file changed on disk takes the place of what did not read.
        let fixed =
            open.text("styles.json").replace("\"version\": 1", "\"version\": 1, \"note\": 1");
        std::fs::write(open.path("styles.json"), fixed).unwrap();
        open.merge();
        assert_eq!(open.store.problems(KEY).len(), 2);
    }

    #[test]
    fn a_base_belongs_to_the_document_it_was_loaded_into() {
        let open = Open::new();
        let edited = open.text("sheets/inputs.cells").replace("B3   150", "B3   175");
        std::fs::write(open.path("sheets/inputs.cells"), edited).unwrap();
        // A second first call loads the changed file into a document that is then dropped.
        open.store.load(KEY, &Doc::new()).unwrap();
        open.merge();
        assert!(open.get("cells:inputs", "r3/c2").unwrap().contains("175"));
    }

    #[test]
    fn sheets_come_and_go() {
        let open = Open::new();
        open.change("sheets", "extra/name", Some("Extra"));
        open.change("cells:extra", "r1/c1", Some(r#"{"v":1}"#));
        assert_eq!(open.save(), ["sheets/extra.cells"]);
        assert_eq!(
            open.text("sheets/extra.cells"),
            "# sheet: Extra\n# rows: r1\n# cols: c1\nA1   1\n"
        );
        open.change("sheets", "extra/name", None);
        open.save();
        assert!(!open.path("sheets/extra.cells").exists());
        std::fs::remove_file(open.path("sheets/summary.cells")).unwrap();
        open.merge();
        assert_eq!(open.get("sheets", "summary/name"), None);
        assert_eq!(open.get("cells:summary", "r2/c2"), None);
    }

    #[test]
    fn a_new_workbook_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("a/new.sheet");
        let Value::Object(book) = json!({"name": "New", "version": 1}) else { unreachable!() };
        let files = Files { book, ..Files::default() };
        create(&folder, files.clone()).unwrap();
        assert_eq!(read(&folder).unwrap(), files);
        let text = std::fs::read_to_string(folder.join(BOOK_FILE)).unwrap();
        assert_eq!(text, "{\n  \"version\": 1,\n  \"name\": \"New\"\n}\n");
        assert!(create(&folder, files).unwrap_err().to_string().contains("open it instead"));
    }

    #[test]
    fn no_key_of_the_document_reaches_outside_the_folder() {
        for path in ["styles.json", "comments/t1.json", "sheets/plan.json"] {
            assert!(is_part(path), "{path}");
        }
        for path in [
            "../../.mcp.json",
            "comments/../../x.json",
            "x.json",
            "publish/a.json",
            "sheets/.a.json",
            "/x.json",
        ] {
            assert!(!is_part(path), "{path}");
        }
    }

    #[test]
    fn a_folder_that_went_is_written_whole_and_nothing_over_a_change() {
        let dir = tempfile::tempdir().unwrap();
        copy(&example(), dir.path());
        let mut last = read_folder(dir.path(), &Base::default()).unwrap();
        last.unread.insert(STYLES_FILE.into());
        std::fs::remove_file(dir.path().join(BOOK_FILE)).unwrap();
        std::fs::remove_file(dir.path().join(STYLES_FILE)).unwrap();
        let plan = dir.path().join("sheets/plan.cells");
        std::fs::write(&plan, "# sheet: Plan\nA1 1\n").unwrap();
        let (now, _) = write_folder(dir.path(), last.files.clone(), &last).unwrap();
        assert!(now.unread.is_empty());
        for file in [BOOK_FILE, STYLES_FILE] {
            assert_eq!(std::fs::read_to_string(dir.path().join(file)).unwrap(), last.texts[file]);
        }
        assert_eq!(std::fs::read_to_string(plan).unwrap(), "# sheet: Plan\nA1 1\n");
        // A name this version would not write is not its own to remove.
        #[cfg(unix)]
        std::fs::write(dir.path().join("comments/a\\b.json"), "{}").unwrap();
        assert!(!list(dir.path()).unwrap().iter().any(|path| path.contains('\\')));
    }
}
