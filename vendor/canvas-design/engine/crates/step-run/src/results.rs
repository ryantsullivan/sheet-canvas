//! Results: for each a Parquet file, and a note beside it that says what it is and where it came from.
//!
//! They are handed over together. New files are written elsewhere first, then a list of what goes where, and then
//! each takes its place. If the program ends in the middle, the next one finishes the list.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use step_plan::{Plan, Step};

use crate::blame::{self, StepError};
use crate::duck::{DUCKDB, Options, Session};
use crate::query::{name, text};
use crate::run::{Runner, Set, described, disk};
use crate::save::{self, Saved, Wrote};
use crate::store::{self, Input, Made, read_json, replace, write_json};

const FORMAT: &str = "table-result.v1";

/// What stands beside a result, as `<name>.json`. Other programs read the parts up to `checks`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub format: String,
    /// The print of the rows. The Parquet file carries it too, under `result`, so that new rows are never read with an
    /// old note. It stays the same while another run would give the same rows.
    pub id: String,
    pub columns: Vec<NoteColumn>,
    pub rows: u64,
    /// When the run that made it ended, as `2026-12-30T09:05:00Z`. The same for all results of one run.
    pub made: String,
    /// Every file it was made from.
    pub from: Vec<NoteInput>,
    /// The exact queries, in the order in which they ran. The last one is the step itself.
    pub by: Vec<NoteStep>,
    /// `passed`, or nothing when there are no checks. Without that nothing is handed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    /// The names of the checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked: Vec<String>,
    /// The values the settings had, as text.
    pub settings: BTreeMap<String, Option<String>>,
    /// The file that people open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<NoteInput>,
    /// The size of the Parquet file.
    pub bytes: u64,
    pub duckdb: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteColumn {
    pub name: String,
    pub kind: Kind,
    /// DuckDB's type in the file. For `other`, which is text in the file, the type that the step gave.
    #[serde(rename = "type")]
    pub of: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Whole,
    Decimal,
    Number,
    Text,
    Bool,
    Date,
    DateTime,
    /// Times of day, intervals, lists and the like. Programs read them from Parquet in different ways, or not at all, so
    /// they are written as text.
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteInput {
    pub name: String,
    /// Of its content. Nothing when there was no such file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteStep {
    pub name: String,
    pub text: String,
}

impl Note {
    /// The step whose rows these are.
    fn step(&self) -> &str {
        self.by.last().map_or("", |step| &step.name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ready,
    /// A step, a setting or a file has changed since.
    Old,
    /// No step hands this over any more.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Handed {
    pub step: String,
    pub state: State,
    pub file: PathBuf,
    pub rows: u64,
    pub made: String,
}

/// Why a step has no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// No step has this name.
    NoStep,
    /// The step is there, and its rows are not a result.
    NotAResult,
    /// Nothing was handed over yet.
    NotRun,
}

pub(crate) struct Ready<'a> {
    pub plan: Plan,
    pub made: &'a Made,
    pub inputs: Vec<Input>,
    /// Where it is saved for people too.
    pub save: Option<String>,
}

/// A file for people, once it is written and before it is in its place.
struct Save {
    step: String,
    path: String,
    /// `None` when what is there is still the same.
    staged: Option<String>,
    wrote: Wrote,
    /// What the last run wrote there.
    before: Option<Wrote>,
}

/// From where to where.
type Move = (String, String);

/// In the list, a path that starts so is one of `Options::files`. No result has a `:` in its name.
const FILE: &str = "file:";

const LIST: &str = ".handing-over.json";

/// The name of the files of a result, without their endings: the words of the step's name in small letters, with `-`
/// between them. Whoever reads results works it out in the same way, so a name that cannot be used is refused, and never
/// changed.
pub(crate) fn file_name(step: &str) -> Result<String, String> {
    let words = step.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let file = words.map(str::to_lowercase).collect::<Vec<_>>().join("-");
    if file.is_empty() {
        return Err("Its result needs a name with a letter or a digit.".into());
    }
    if kept_by_windows(&file) {
        return Err(format!("Windows takes no file called {file}. Give this step another name."));
    }
    // Most systems stop at 255 bytes, with the ending.
    if file.len() > 200 {
        return Err("The name of this step is too long for a file.".into());
    }
    Ok(file)
}

/// Whether Windows keeps a name for itself. It is in small letters and without its ending.
pub(crate) fn kept_by_windows(name: &str) -> bool {
    let port = name.strip_prefix("com").or(name.strip_prefix("lpt"));
    port.is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric))
        || ["con", "prn", "aux", "nul"].contains(&name)
}

/// The results of `plan` that cannot be handed over because of their names.
pub(crate) fn refused(plan: &Plan) -> Vec<StepError> {
    let results: Vec<_> =
        plan.steps.iter().filter(|s| s.result).map(|s| (&s.name, file_name(&s.name))).collect();
    let mut all = Vec::new();
    for (i, (step, file)) in results.iter().enumerate() {
        let message = match file {
            Err(why) => why.clone(),
            Ok(file) => {
                let mut others = results.iter().enumerate().filter(|(j, _)| *j != i);
                let Some((_, (other, _))) = others.find(|(_, (_, f))| f.as_ref() == Ok(file))
                else {
                    continue;
                };
                format!(
                    "The results of {step} and {other} would both be {file}.parquet. Give one of them another name."
                )
            }
        };
        all.push(StepError::new(step, message));
    }
    all
}

pub(crate) fn kind(of: &str) -> Kind {
    match of {
        "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "HUGEINT" | "UTINYINT" | "USMALLINT"
        | "UINTEGER" | "UBIGINT" | "UHUGEINT" => Kind::Whole,
        "FLOAT" | "DOUBLE" => Kind::Number,
        "VARCHAR" => Kind::Text,
        "BOOLEAN" => Kind::Bool,
        "DATE" => Kind::Date,
        "TIMESTAMP"
        | "TIMESTAMP_S"
        | "TIMESTAMP_MS"
        | "TIMESTAMP_NS"
        | "TIMESTAMP WITH TIME ZONE" => Kind::DateTime,
        _ if of.starts_with("DECIMAL(") && of.ends_with(')') => Kind::Decimal,
        _ => Kind::Other,
    }
}

/// How a column is written. DuckDB writes the whole numbers that `sum` gives as `DOUBLE`, because Parquet has no type
/// for them.
fn exact(column: &store::Column) -> String {
    let quoted = name(&column.name);
    match (column.kind.as_str(), kind(&column.kind)) {
        ("HUGEINT", _) => format!("{quoted}::bigint as {quoted}"),
        ("UHUGEINT", _) => format!("{quoted}::ubigint as {quoted}"),
        (_, Kind::Other) => format!("{quoted}::varchar as {quoted}"),
        _ => quoted,
    }
}

/// Seconds since 1970 as `2026-12-30T09:05:00Z`.
fn moment(at: u64) -> String {
    // Counts years from March, so that a leap day is the last day of one.
    let days = at / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = era * 400 + year + u64::from(month < 3);
    let (hour, minute, second) = (at / 3600 % 24, at / 60 % 60, at % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub(crate) fn hand_over(
    runner: &Runner,
    session: &mut Session,
    results: &[Ready],
    set: &[Set],
    checks: &[&str],
) -> Result<(Vec<Handed>, Vec<Saved>), StepError> {
    let (to, files) = (&runner.options.results, &runner.options.files);
    let staged = to.join(format!(".new-{}", std::process::id()));
    // What an earlier run could not finish comes first, since its files may still wait in `staged`.
    runner.store.locked(|| finish(&runner.options)).map_err(|err| disk("", &err))?;
    let done =
        stage(runner, session, results, set, checks, &staged).and_then(|(mut moves, saves)| {
            let moved = runner.store.locked(|| {
                finish(&runner.options)?;
                let mut done = Vec::new();
                for save in &saves {
                    let mut aside = None;
                    if let Some(staged) = &save.staged {
                        let path = format!("{FILE}{}", save.path);
                        if let Some(there) = save::there(files, &save.path)
                            && !save::untouched(&there, save.before.as_ref())
                        {
                            let free = save::beside(files, &save.path)?;
                            moves.push((path.clone(), format!("{FILE}{free}")));
                            aside = Some(free);
                        }
                        moves.push((staged.clone(), path));
                    }
                    let (step, file) = (save.step.clone(), save.path.clone());
                    done.push(Saved { step, file, moved: aside });
                }
                // Better to find out before the first one is replaced than halfway.
                for (_, into) in &moves {
                    let into = place(&runner.options, into);
                    free(&into)?;
                    if let Some(folder) = into.parent() {
                        fs::create_dir_all(folder)?;
                    }
                }
                write_json(&to.join(LIST), &moves)?;
                finish(&runner.options)?;
                let mut known = runner.store.saved();
                known.extend(saves.into_iter().map(|save| (save.path, save.wrote)));
                // The notes have it too.
                let _ = runner.store.set_saved(&known);
                Ok(done)
            });
            moved.map_err(|err| disk("", &err))
        });
    if !to.join(LIST).exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let saved = done?;
    if runner.options.only_these {
        let kept = results.iter().filter_map(|r| file_name(&r.plan.steps.last()?.name).ok());
        let kept = kept.collect();
        // One that is still in use is no reason to fail.
        let _ = runner.store.locked(|| {
            clear(to, &kept);
            Ok(())
        });
    }
    let ours: HashMap<String, Option<String>> = results
        .iter()
        .filter_map(|r| {
            Some((r.plan.steps.last()?.name.to_lowercase(), Some(r.made.print.clone())))
        })
        .collect();
    let mut handed = list(to, &ours).map_err(|err| disk("", &err))?;
    handed.retain(|h| h.state != State::Gone);
    Ok((handed, saved))
}

/// Write everything that is new to `staged`, and say where it goes.
fn stage(
    runner: &Runner,
    session: &mut Session,
    results: &[Ready],
    set: &[Set],
    checks: &[&str],
    staged: &Path,
) -> Result<(Vec<Move>, Vec<Save>), StepError> {
    let to = &runner.options.results;
    let _ = fs::remove_dir_all(staged);
    fs::create_dir_all(staged).map_err(|err| disk("", &err))?;
    let within = staged.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let made_at = moment(store::now());
    let (mut moves, mut saves) = (Vec::new(), Vec::new());
    let written = runner.store.saved();
    for Ready { plan, made, inputs, save } in results {
        let Some(step) = plan.steps.last() else { continue };
        let short = file_name(&step.name).map_err(|why| StepError::new(&step.name, why))?;
        let file = format!("{short}.parquet");
        let old = read_json::<Note>(&to.join(format!("{short}.json")));
        let mut saved = None;
        if let Some(path) = save {
            let before = written.get(path).cloned().or_else(|| old.as_ref()?.wrote(path));
            let known = before.clone().filter(|b| b.id == made.print);
            let mut new = Save {
                step: step.name.clone(),
                path: path.clone(),
                staged: None,
                wrote: Wrote { id: made.print.clone(), print: String::new() },
                before,
            };
            match known.filter(|k| save::untouched(&runner.options.files.join(path), Some(k))) {
                Some(known) => new.wrote = known,
                None => {
                    let end = path.rsplit('.').next().unwrap_or_default();
                    let staging = format!("saved {}.{end}", saves.len());
                    let at = staged.join(&staging);
                    open(runner, session, step, made, |session| {
                        save::write(session, &step.name, made, "handed.t", &at)
                    })?;
                    new.wrote.print =
                        store::read_print(&at).map_err(|err| disk(&step.name, &err))?;
                    new.staged = Some(format!("{within}/{staging}"));
                }
            }
            let fingerprint = Some(format!("{SUM}{}", new.wrote.print));
            saved = Some(NoteInput { name: path.clone(), fingerprint });
            saves.push(new);
        }
        let known = old.filter(|note| note.id == made.print && note.has_rows(&to.join(&file)));
        let (columns, bytes) = match known {
            Some(note) => (note.columns, note.bytes),
            None => {
                let at = staged.join(&file);
                let said = |said| blame::read(&step.name, "", &said, 0);
                let all: Vec<String> = made.columns.iter().map(exact).collect();
                let path = text(&at.to_string_lossy());
                open(runner, session, step, made, |session| {
                    let copy = format!(
                        "copy (select {} from handed.t) to {path} \
                         (format parquet, compression zstd, kv_metadata {{result: {}}})",
                        all.join(", "),
                        text(&made.print)
                    );
                    session.ask(&copy).map_err(said)
                })?;
                let written = described(session, &format!("read_parquet({path})")).map_err(said)?;
                let columns = made.columns.iter().zip(written).map(|(gave, wrote)| {
                    let kind = kind(&gave.kind);
                    let of = if kind == Kind::Other { gave.kind.clone() } else { wrote.kind };
                    NoteColumn { name: wrote.name, kind, of }
                });
                let bytes = fs::metadata(&at).map_err(|err| disk(&step.name, &err))?.len();
                moves.push((format!("{within}/{file}"), file.clone()));
                (columns.collect(), bytes)
            }
        };
        let note = Note {
            format: FORMAT.into(),
            id: made.print.clone(),
            columns,
            rows: made.count,
            made: made_at.clone(),
            from: inputs.iter().map(source).collect(),
            by: plan
                .steps
                .iter()
                .map(|s| NoteStep { name: s.name.clone(), text: s.sql.clone() })
                .collect(),
            checks: (!checks.is_empty()).then(|| "passed".into()),
            checked: checks.iter().map(|c| c.to_string()).collect(),
            settings: set.iter().map(|s| (s.name.clone(), s.value.clone())).collect(),
            saved,
            bytes,
            duckdb: DUCKDB.into(),
        };
        // Right after its rows, since until then a reader has new rows and an old note.
        let file = format!("{short}.json");
        write_json(&staged.join(&file), &note).map_err(|err| disk(&step.name, &err))?;
        moves.push((format!("{within}/{file}"), file));
    }
    Ok((moves, saves))
}

/// Have the rows of a step at hand as `handed.t`.
fn open<T>(
    runner: &Runner,
    session: &mut Session,
    step: &Step,
    made: &Made,
    work: impl FnOnce(&mut Session) -> Result<T, StepError>,
) -> Result<T, StepError> {
    let said = |said| blame::read(&step.name, "", &said, 0);
    let from = text(&runner.store.rows(&made.print).to_string_lossy());
    session.ask(&format!("attach {from} as handed (read_only)")).map_err(said)?;
    let done = work(session);
    session.tell("detach handed").map_err(said)?;
    done
}

/// Says of a fingerprint what it is.
const SUM: &str = "sha256:";

fn source(input: &Input) -> NoteInput {
    let name = if cfg!(windows) { input.path.replace('\\', "/") } else { input.path.clone() };
    let there = !input.print.is_empty();
    NoteInput { name, fingerprint: there.then(|| format!("{SUM}{}", input.print)) }
}

impl Note {
    /// What this result wrote to `path` for people.
    fn wrote(&self, path: &str) -> Option<Wrote> {
        let saved = self.saved.as_ref().filter(|saved| saved.name == path)?;
        let print = saved.fingerprint.as_ref()?.strip_prefix(SUM)?.to_string();
        Some(Wrote { id: self.id.clone(), print })
    }

    /// Whether the file at `path` is the one that was written with this note, going by its size.
    fn has_rows(&self, path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == self.bytes)
    }
}

/// Take away the results that only an earlier plan had. A file without a note of ours is somebody else's, and so are
/// rows that are not those of the note. What is in use now goes the next time.
fn clear(folder: &Path, kept: &HashSet<String>) {
    for (path, note) in notes(folder) {
        let ours = path.file_stem().and_then(|n| n.to_str());
        if ours.is_none_or(|n| kept.contains(n) || file_name(note.step()).as_deref() != Ok(n)) {
            continue;
        }
        let rows = path.with_extension("parquet");
        // The rows first: without its note nobody would know that they are ours.
        if !rows.exists() || (note.has_rows(&rows) && fs::remove_file(&rows).is_ok()) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Every note of ours in a folder.
fn notes(folder: &Path) -> Vec<(PathBuf, Note)> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    files
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| read_json::<Note>(&path).map(|note| (path, note)))
        .filter(|(_, note)| note.format == FORMAT)
        .collect()
}

/// Whether `step` has a result in `folder`, with its note.
pub(crate) fn has(folder: &Path, step: &str) -> bool {
    file_name(step).is_ok_and(|file| {
        let note = read_json::<Note>(&folder.join(format!("{file}.json")));
        note.is_some_and(|note| {
            note.format == FORMAT && folder.join(format!("{file}.parquet")).is_file()
        })
    })
}

/// Names the file that could not be replaced, and what to do about it.
fn held(file: &Path, err: &io::Error) -> io::Error {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    // Access denied, a sharing violation or a lock.
    let open = cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32 | 33));
    let why = if open {
        "Another program may have it open. Close it there and run again.".to_string()
    } else {
        format!("{err}.")
    };
    io::Error::new(err.kind(), format!("The result {name} could not be replaced. {why}"))
}

/// Whether the file at `path` can be replaced now. Only Windows lets a reader keep it in its place.
#[cfg(windows)]
fn free(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 7;
    // Without it a folder cannot be opened, and would look like a file in use.
    const ALSO_FOLDERS: u32 = 0x0200_0000;
    let mut options = fs::OpenOptions::new();
    options.access_mode(DELETE).share_mode(SHARE_ALL).custom_flags(ALSO_FOLDERS);
    let mut tries = 0;
    loop {
        match options.open(path) {
            Ok(_) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) => return Err(held(path, &err)),
        }
    }
}

#[cfg(not(windows))]
fn free(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Where a path in the list leads.
fn place(options: &Options, path: &str) -> PathBuf {
    match path.strip_prefix(FILE) {
        Some(path) => options.files.join(path),
        None => options.results.join(path),
    }
}

/// Do what the list says, if there is one.
pub(crate) fn finish(options: &Options) -> io::Result<()> {
    let to = &options.results;
    let at = to.join(LIST);
    let Some(moves) = read_json::<Vec<Move>>(&at) else { return Ok(()) };
    for (from, into) in &moves {
        // Somebody's file that was moved aside before the program ended. What is in its old place now is ours.
        let done = from.starts_with(FILE) && fs::symlink_metadata(place(options, into)).is_ok();
        let (from, into) = (place(options, from), place(options, into));
        if !done && from.exists() {
            replace(&from, &into).map_err(|err| held(&into, &err))?;
        }
    }
    for (from, _) in moves.iter().filter(|(from, _)| !from.starts_with(FILE)) {
        if let Some(folder) = to.join(from).parent().filter(|f| f != to) {
            let _ = fs::remove_dir(folder);
        }
    }
    fs::remove_file(at)
}

/// The results in a folder. `prints` has what each would be made from now, by its step's name in lower case.
pub(crate) fn list(
    folder: &Path,
    prints: &HashMap<String, Option<String>>,
) -> io::Result<Vec<Handed>> {
    fs::read_dir(folder)?;
    let mut all = Vec::new();
    for (path, note) in notes(folder) {
        let state = match prints.get(&note.step().to_lowercase()) {
            None => State::Gone,
            Some(Some(print)) if *print == note.id => State::Ready,
            Some(_) => State::Old,
        };
        let file = path.with_extension("parquet");
        let step = note.step().to_string();
        all.push(Handed { step, state, file, rows: note.rows, made: note.made });
    }
    all.sort_by(|a, b| a.step.cmp(&b.step));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files_as_readers_do() {
        let named = |step| file_name(step).unwrap();
        assert_eq!(named("clean_orders"), "clean-orders");
        assert_eq!(named("  Größe, 2026 (new) "), "größe-2026-new");
        assert_eq!(named("con_men"), "con-men");
        assert_eq!(named("com10"), "com10");
        for step in ["_", "", "NUL", "LPT9", "com¹"] {
            assert!(file_name(step).is_err(), "{step}");
        }
        assert!(file_name(&"long ".repeat(60)).is_err());
    }

    #[test]
    fn tells_the_time() {
        assert_eq!(moment(0), "1970-01-01T00:00:00Z");
        assert_eq!(moment(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(moment(1_798_621_500), "2026-12-30T09:05:00Z");
        assert_eq!(moment(4_107_542_399), "2100-02-28T23:59:59Z");
        assert_eq!(moment(4_107_542_400), "2100-03-01T00:00:00Z");
    }
}
